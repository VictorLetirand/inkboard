//! An S3-compatible bucket (Cloudflare R2, AWS S3, MinIO): requests signed with AWS Signature Version 4, path-style addresses
//! (`<endpoint>/<bucket>/<prefix><name>`), conditions through `If-Match` / `If-None-Match`, which R2 and S3 both honour.
//!
//! What is not atomic: a delete at a version is a check of the version, then the delete (providers differ on conditional deletes).

use crate::{Condition, Entry, Storage, StorageError, Stored, Version, check_name};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::fmt::{self, Write as _};
use std::time::Duration;

/// Objects asked for in one page of a listing.
const PAGE: u32 = 1000;

/// Where the bucket is and how to get in. The secret is never shown by `Debug`.
#[derive(Clone)]
pub struct Settings {
    /// `https://<account>.r2.cloudflarestorage.com` (a plain `http://` address is for tests and local servers only).
    pub endpoint: String,
    /// `auto` for R2.
    pub region: String,
    pub bucket: String,
    /// What comes before every name, `""` or ending with `/`.
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings").field("region", &self.region).finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct S3 {
    settings: Settings,
    host: String,
    http: reqwest::blocking::Client,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    // any key length is accepted by HMAC
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// Percent-encoding of `SigV4`: everything but `A-Z`, `a-z`, `0-9` and `-_.~`, and `/` when `keep_slash`.
fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') || (keep_slash && b == b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The `Authorization` header of a request. `date` is `YYYYMMDDTHHMMSSZ`; `headers` are the signed ones, lower-case names, sorted.
#[allow(clippy::too_many_arguments, reason = "the fields of the canonical request, in its order")]
fn authorization(
    settings: &Settings,
    method: &str,
    path: &str,
    query: &[(String, String)],
    headers: &[(&str, String)],
    payload_hash: &str,
    date: &str,
) -> String {
    let mut query: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k, false), encode(v, false))).collect();
    query.sort();
    let query = query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let canonical_headers = headers.iter().fold(String::new(), |mut out, (k, v)| {
        let _ = writeln!(out, "{k}:{}", v.trim());
        out
    });
    let signed = headers.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(";");
    let canonical = format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed}\n{payload_hash}");
    let day = &date[..8];
    let scope = format!("{day}/{}/s3/aws4_request", settings.region);
    let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
    let key = hmac(&hmac(&hmac(&hmac(format!("AWS4{}", settings.secret_key).as_bytes(), day), &settings.region), "s3"), "aws4_request");
    let signature = hex(&hmac(&key, &to_sign));
    format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}", settings.access_key)
}

/// `YYYYMMDDTHHMMSSZ` of the system clock (UTC).
fn now_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    stamp(secs)
}

fn stamp(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", rem / 3_600, rem % 3_600 / 60, rem % 60)
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let entity = &rest[1..end];
        match entity {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                let code =
                    entity.strip_prefix("#x").and_then(|h| u32::from_str_radix(h, 16).ok()).or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()));
                match code.and_then(char::from_u32) {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[..=end]),
                }
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The text of the first `<tag>…</tag>` of `xml`.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let start = xml.find(&open)? + open.len();
    Some(&xml[start..start + xml[start..].find(&close)?])
}

fn unquote(etag: &str) -> String {
    etag.trim().trim_start_matches("W/").trim_matches('"').to_owned()
}

impl S3 {
    /// # Errors
    /// When the endpoint or the bucket make no address, or the client cannot be built.
    pub fn new(settings: Settings) -> Result<Self, StorageError> {
        // reqwest is built without a crypto provider of its own
        let _ = rustls::crypto::ring::default_provider().install_default();
        let url = reqwest::Url::parse(&settings.endpoint).map_err(|e| StorageError::InvalidName(format!("endpoint ({e})")))?;
        let host = match (url.host_str(), url.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_owned(),
            _ => return Err(StorageError::InvalidName("endpoint (no host)".to_owned())),
        };
        if settings.bucket.is_empty() || settings.bucket.contains('/') || !(settings.prefix.is_empty() || settings.prefix.ends_with('/')) {
            return Err(StorageError::InvalidName("bucket or prefix".to_owned()));
        }
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| StorageError::Unavailable(format!("client ({e})")))?;
        Ok(Self { settings, host, http })
    }

    /// Sends one signed request. `key` is the object name, or `""` for the bucket.
    fn send(
        &self,
        method: reqwest::Method,
        key: &str,
        query: &[(String, String)],
        body: &[u8],
        extra: &[(&str, String)],
    ) -> Result<reqwest::blocking::Response, StorageError> {
        let object = if key.is_empty() { String::new() } else { format!("{}{key}", self.settings.prefix) };
        let path = format!("/{}/{}", encode(&self.settings.bucket, false), encode(&object, true));
        let path = path.trim_end_matches('/').to_owned() + if key.is_empty() { "/" } else { "" };
        let (date, payload) = (now_stamp(), sha256_hex(body));
        let signed = [("host", self.host.clone()), ("x-amz-content-sha256", payload.clone()), ("x-amz-date", date.clone())];
        let auth = authorization(&self.settings, method.as_str(), &path, query, &signed, &payload, &date);
        let scheme_host = self.settings.endpoint.trim_end_matches('/');
        let mut url = format!("{scheme_host}{path}");
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query.iter().map(|(k, v)| format!("{}={}", encode(k, false), encode(v, false))).collect::<Vec<_>>().join("&"));
        }
        let mut request = self.http.request(method, url).header("x-amz-content-sha256", payload).header("x-amz-date", date).header("authorization", auth);
        for (k, v) in extra {
            request = request.header(*k, v);
        }
        request.body(body.to_vec()).send().map_err(|e| StorageError::Unavailable(format!("{key} ({})", e.without_url())))
    }
}

/// What a status means for the call of `name`.
fn failed(status: reqwest::StatusCode, name: &str) -> StorageError {
    match status.as_u16() {
        404 => StorageError::NotFound(name.to_owned()),
        409 | 412 => StorageError::Conflict(name.to_owned()),
        401 | 403 => StorageError::Denied(name.to_owned()),
        429 | 500..=599 => StorageError::Unavailable(format!("{name} (status {status})")),
        _ => StorageError::Corrupt(format!("{name} (unexpected status {status})")),
    }
}

impl Storage for S3 {
    fn list(&self, prefix: &str) -> Result<Vec<Entry>, StorageError> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![
                ("list-type".to_owned(), "2".to_owned()),
                ("max-keys".to_owned(), PAGE.to_string()),
                ("prefix".to_owned(), format!("{}{prefix}", self.settings.prefix)),
            ];
            if let Some(t) = &token {
                query.push(("continuation-token".to_owned(), t.clone()));
            }
            let response = self.send(reqwest::Method::GET, "", &query, b"", &[])?;
            if !response.status().is_success() {
                return Err(failed(response.status(), "(listing)"));
            }
            let xml = response.text().map_err(|e| StorageError::Unavailable(format!("(listing) ({})", e.without_url())))?;
            for item in xml.split("<Contents>").skip(1) {
                let item = item.split("</Contents>").next().unwrap_or(item);
                let (Some(key), Some(size), Some(etag)) = (tag(item, "Key"), tag(item, "Size"), tag(item, "ETag")) else {
                    return Err(StorageError::Corrupt("(listing) (an entry without key, size or ETag)".to_owned()));
                };
                let key = unescape(key);
                // not one of ours: another prefix, or a name this crate would refuse
                let Some(name) = key.strip_prefix(&self.settings.prefix) else { continue };
                if check_name(name).is_ok() {
                    out.push(Entry { name: name.to_owned(), size: size.parse().unwrap_or(0), version: Version(unquote(&unescape(etag))) });
                }
            }
            token = if tag(&xml, "IsTruncated") == Some("true") { tag(&xml, "NextContinuationToken").map(unescape) } else { None };
            if token.is_none() {
                break;
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn get(&self, name: &str) -> Result<Stored, StorageError> {
        check_name(name)?;
        let response = self.send(reqwest::Method::GET, name, &[], b"", &[])?;
        if !response.status().is_success() {
            return Err(failed(response.status(), name));
        }
        let version = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|v| Version(unquote(v)))
            .ok_or_else(|| StorageError::Corrupt(format!("{name} (no ETag)")))?;
        let bytes = response.bytes().map_err(|e| StorageError::Unavailable(format!("{name} ({})", e.without_url())))?.to_vec();
        Ok(Stored { bytes, version })
    }

    fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<Version, StorageError> {
        check_name(name)?;
        let extra = match cond {
            Condition::Any => Vec::new(),
            Condition::IfAbsent => vec![("if-none-match", "*".to_owned())],
            Condition::IfVersion(v) => vec![("if-match", format!("\"{}\"", v.0))],
        };
        let response = self.send(reqwest::Method::PUT, name, &[], bytes, &extra)?;
        let status = response.status();
        if status.is_success() {
            return response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(|v| Version(unquote(v)))
                .ok_or_else(|| StorageError::Corrupt(format!("{name} (no ETag)")));
        }
        // a missing object does not meet "at this version"
        Err(if status.as_u16() == 404 && matches!(cond, Condition::IfVersion(_)) { StorageError::Conflict(name.to_owned()) } else { failed(status, name) })
    }

    fn delete(&self, name: &str, if_version: Option<&Version>) -> Result<(), StorageError> {
        check_name(name)?;
        let head = self.send(reqwest::Method::HEAD, name, &[], b"", &[])?;
        if !head.status().is_success() {
            return Err(failed(head.status(), name));
        }
        if let Some(wanted) = if_version {
            let there = head.headers().get("etag").and_then(|v| v.to_str().ok()).map(unquote);
            if there.as_deref() != Some(wanted.0.as_str()) {
                return Err(StorageError::Conflict(name.to_owned()));
            }
        }
        let response = self.send(reqwest::Method::DELETE, name, &[], b"", &[])?;
        if response.status().is_success() { Ok(()) } else { Err(failed(response.status(), name)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aws_example() -> Settings {
        Settings {
            endpoint: "https://examplebucket.s3.amazonaws.com".into(),
            region: "us-east-1".into(),
            bucket: "b".into(),
            prefix: String::new(),
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        }
    }

    /// The "GET Object" example of the AWS documentation (Signature Version 4, `Authorization` header), without the `range` header:
    /// the published signature is for the request with it, so the headers of the example are all signed here.
    #[test]
    fn the_signature_is_the_one_of_the_aws_documentation() {
        let empty = sha256_hex(b"");
        assert_eq!(empty, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let headers = [
            ("host", "examplebucket.s3.amazonaws.com".to_owned()),
            ("range", "bytes=0-9".to_owned()),
            ("x-amz-content-sha256", empty.clone()),
            ("x-amz-date", "20130524T000000Z".to_owned()),
        ];
        let auth = authorization(&aws_example(), "GET", "/test.txt", &[], &headers, &empty, "20130524T000000Z");
        assert!(auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{auth}");
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"
        ));
    }

    #[test]
    fn the_listing_signature_matches_the_aws_documentation() {
        // "GET Bucket (List Objects)" example: query `max-keys=2&prefix=J`
        let empty = sha256_hex(b"");
        let headers =
            [("host", "examplebucket.s3.amazonaws.com".to_owned()), ("x-amz-content-sha256", empty.clone()), ("x-amz-date", "20130524T000000Z".to_owned())];
        let query = [("max-keys".to_owned(), "2".to_owned()), ("prefix".to_owned(), "J".to_owned())];
        let auth = authorization(&aws_example(), "GET", "/", &query, &headers, &empty, "20130524T000000Z");
        assert!(auth.ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"), "{auth}");
    }

    #[test]
    fn dates_and_names_are_written_as_s3_wants() {
        assert_eq!(stamp(0), "19700101T000000Z");
        assert_eq!(stamp(1_369_353_600), "20130524T000000Z");
        assert_eq!(stamp(1_709_164_799), "20240228T235959Z");
        assert_eq!(stamp(1_709_251_200), "20240301T000000Z", "after a leap day");
        assert_eq!(encode("a b/\u{e9}+~", true), "a%20b/%C3%A9%2B~");
        assert_eq!(encode("a/b", false), "a%2Fb");
        assert_eq!(unescape("a&amp;b &lt;c&gt; &#233;&#x41; &unknown;"), "a&b <c> \u{e9}A &unknown;");
    }

    #[test]
    fn the_secret_is_not_in_the_debug_text() {
        let text = format!("{:?}", aws_example());
        assert!(!text.contains("wJalr") && !text.contains("AKIA"), "{text}");
    }
}
