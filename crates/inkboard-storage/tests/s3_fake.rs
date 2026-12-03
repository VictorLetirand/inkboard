//! The S3 backend against a small fake server of the S3 calls it uses (listing in pages, get, head, put with `If-Match` /
//! `If-None-Match`, delete). It cannot tell what a real bucket does; it tells that what is sent is what the backend means to send.
#![cfg(feature = "s3")]
#![allow(clippy::format_collect, clippy::format_push_string, reason = "a test server, written for being short")]

use inkboard_storage::{Condition, Mirror, S3, S3Settings, Storage, StorageError, conformance};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const BUCKET: &str = "bkt";

#[derive(Default)]
struct Bucket {
    objects: BTreeMap<String, (Vec<u8>, u64)>,
    counter: u64,
    requests: Vec<String>,
}

struct Fake {
    addr: String,
    bucket: Arc<Mutex<Bucket>>,
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn serve(mut stream: TcpStream, bucket: &Mutex<Bucket>) {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buf).unwrap();
        data.extend_from_slice(&buf[..n]);
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        assert!(n > 0, "request cut short");
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap().to_owned();
    let header = |name: &str| lines.clone().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned()));
    let length: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    while data.len() < head_end + length {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "body cut short");
        data.extend_from_slice(&buf[..n]);
    }
    let body = data[head_end..head_end + length].to_vec();

    let mut parts = request_line.split(' ');
    let (method, target) = (parts.next().unwrap(), parts.next().unwrap());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let auth = header("authorization").unwrap_or_default();
    let signed_ok = auth.starts_with("AWS4-HMAC-SHA256 Credential=KEY/") && auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date");
    let hash_ok = header("x-amz-content-sha256").is_some_and(|h| h == Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect::<String>());
    let (status, extra, reply): (u16, Vec<(String, String)>, Vec<u8>) = if !signed_ok || !hash_ok {
        (403, vec![], b"bad signature headers".to_vec())
    } else {
        let mut b = bucket.lock().unwrap();
        b.requests.push(format!("{method} {target}"));
        let rest = path.strip_prefix(&format!("/{BUCKET}/")).map(unpercent);
        let etag = |n: u64| ("ETag".to_owned(), format!("\"{n:x}\""));
        match (method, rest.as_deref()) {
            ("GET", Some("")) => {
                let q: BTreeMap<String, String> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (unpercent(k), unpercent(v))).collect();
                let prefix = q.get("prefix").cloned().unwrap_or_default();
                let after = q.get("continuation-token").cloned().unwrap_or_default();
                let mut keys: Vec<_> = b.objects.iter().filter(|(k, _)| k.starts_with(&prefix) && **k > after).collect();
                let truncated = keys.len() > 2;
                keys.truncate(2); // pages of two, whatever max-keys says
                let mut xml = String::from("<?xml version=\"1.0\"?><ListBucketResult>");
                for (k, (bytes, n)) in &keys {
                    xml += &format!("<Contents><Key>{}</Key><Size>{}</Size><ETag>&quot;{n:x}&quot;</ETag></Contents>", escape(k), bytes.len());
                }
                xml += &format!("<IsTruncated>{truncated}</IsTruncated>");
                if truncated {
                    xml += &format!("<NextContinuationToken>{}</NextContinuationToken>", escape(keys.last().unwrap().0));
                }
                (200, vec![], (xml + "</ListBucketResult>").into_bytes())
            }
            ("GET" | "HEAD", Some(key)) => match b.objects.get(key) {
                Some((bytes, n)) => (200, vec![etag(*n)], if method == "GET" { bytes.clone() } else { Vec::new() }),
                None => (404, vec![], Vec::new()),
            },
            ("PUT", Some(key)) => {
                let there = b.objects.get(key).map(|(_, n)| format!("\"{n:x}\""));
                let status = match (header("if-none-match").as_deref(), header("if-match")) {
                    (Some("*"), _) if there.is_some() => 412,
                    (_, Some(_)) if there.is_none() => 404,
                    (_, Some(want)) if there.as_deref() != Some(want.as_str()) => 412,
                    _ => 200,
                };
                if status == 200 {
                    b.counter += 1;
                    let n = b.counter;
                    b.objects.insert(key.to_owned(), (body, n));
                    (200, vec![etag(n)], Vec::new())
                } else {
                    (status, vec![], Vec::new())
                }
            }
            ("DELETE", Some(key)) => {
                b.objects.remove(key);
                (204, vec![], Vec::new())
            }
            _ => (400, vec![], Vec::new()),
        }
    };
    let mut out = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", reply.len());
    for (k, v) in extra {
        out += &format!("{k}: {v}\r\n");
    }
    out += "\r\n";
    stream.write_all(out.as_bytes()).unwrap();
    if method != "HEAD" {
        stream.write_all(&reply).unwrap();
    }
}

impl Fake {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let bucket = Arc::new(Mutex::new(Bucket::default()));
        let shared = bucket.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        Self { addr, bucket }
    }

    fn s3(&self, prefix: &str) -> S3 {
        S3::new(S3Settings {
            endpoint: self.addr.clone(),
            region: "auto".into(),
            bucket: BUCKET.into(),
            prefix: prefix.into(),
            access_key: "KEY".into(),
            secret_key: "SECRET".into(),
        })
        .unwrap()
    }
}

#[test]
fn keeps_the_rules_of_a_storage() {
    let fake = Fake::start();
    conformance::run(&fake.s3("boards/"));
}

#[test]
fn a_listing_goes_through_every_page_and_stays_in_its_prefix() {
    let fake = Fake::start();
    let (mine, other) = (fake.s3("mine/"), fake.s3("other/"));
    for i in 0..5 {
        mine.put(&format!("b{i}.inkboard"), b"x", &Condition::Any).unwrap();
    }
    other.put("elsewhere.inkboard", b"y", &Condition::Any).unwrap();
    let names: Vec<_> = mine.list("").unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["b0.inkboard", "b1.inkboard", "b2.inkboard", "b3.inkboard", "b4.inkboard"], "five objects, pages of two");
    assert_eq!(other.list("").unwrap().len(), 1);
    assert!(mine.get("elsewhere.inkboard").is_err(), "another prefix is another place");
}

#[test]
fn names_with_spaces_accents_and_ampersands_survive_the_signature_and_the_xml() {
    let fake = Fake::start();
    let s3 = fake.s3("");
    let name = "Plan & caf\u{e9}/\u{e9}t\u{e9} 1.inkboard";
    s3.put(name, b"data", &Condition::Any).unwrap();
    assert_eq!(s3.get(name).unwrap().bytes, b"data");
    assert_eq!(s3.list("").unwrap().into_iter().map(|e| e.name).collect::<Vec<_>>(), [name]);
    s3.delete(name, None).unwrap();
    assert!(matches!(s3.get(name), Err(StorageError::NotFound(_))));
}

#[test]
fn a_wrong_answer_is_an_error_of_the_right_kind() {
    let fake = Fake::start();
    let bad = S3::new(S3Settings {
        endpoint: fake.addr.clone(),
        region: "auto".into(),
        bucket: "other-bucket".into(),
        prefix: String::new(),
        access_key: "KEY".into(),
        secret_key: "SECRET".into(),
    })
    .unwrap();
    assert!(matches!(bad.put("a", b"x", &Condition::Any), Err(StorageError::Corrupt(_))), "a 400 is not something to try again");
    let down = S3::new(S3Settings {
        endpoint: "http://127.0.0.1:9".into(),
        region: "auto".into(),
        bucket: BUCKET.into(),
        prefix: String::new(),
        access_key: "K".into(),
        secret_key: "S".into(),
    })
    .unwrap();
    assert!(matches!(down.get("a"), Err(StorageError::Unavailable(_))), "no server: try again later");
    assert!(
        S3::new(S3Settings {
            endpoint: "not a url".into(),
            region: String::new(),
            bucket: BUCKET.into(),
            prefix: String::new(),
            access_key: String::new(),
            secret_key: String::new()
        })
        .is_err()
    );
}

#[test]
fn a_folder_is_mirrored_to_the_bucket_and_comes_back_on_an_empty_disk() {
    let fake = Fake::start();
    let base = std::env::temp_dir().join(format!("inkboard-s3-mirror-{}", std::process::id()));
    let (first, second) = (base.join("first"), base.join("second"));
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    std::fs::write(first.join("Plan.inkboard"), "the board").unwrap();
    std::fs::write(first.join(".inkboard-server.json"), "{\"identity\":1}").unwrap();

    let mut a = Mirror::new(&first, Box::new(fake.s3("srv/"))).unwrap();
    assert_eq!(a.push().unwrap().uploaded.len(), 2);
    assert!(a.push().unwrap().is_quiet());

    // a new machine: an empty folder, the same bucket
    let mut b = Mirror::new(&second, Box::new(fake.s3("srv/"))).unwrap();
    assert_eq!(b.pull().unwrap().downloaded.len(), 2);
    assert_eq!(std::fs::read_to_string(second.join("Plan.inkboard")).unwrap(), "the board");
    assert_eq!(std::fs::read_to_string(second.join(".inkboard-server.json")).unwrap(), "{\"identity\":1}");
    assert!(b.push().unwrap().is_quiet());
    let _ = std::fs::remove_dir_all(&base);
    assert!(fake.bucket.lock().unwrap().requests.iter().all(|r| r.contains(BUCKET)));
}
