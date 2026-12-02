//! The rules that protect the home page, each as a pure piece with a clock given by the test.

use inkboard_server::auth::{
    BLOCK_MS, Gate, Limiter, MAX_PASSWORD_BYTES, MAX_SESSIONS, Password, Rules, SESSION_IDLE_MS, SESSION_MAX_MS, Sessions, WINDOW_MS, clear_cookie,
    cookie_values, listen_allowed, same_secret, set_cookie,
};
use inkboard_session::crypto::SeededEntropy;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;

const GOOD: &str = "correct horse battery";

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str, content: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!("inkboard-auth-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn a_password_has_twelve_characters_at_least_and_no_control_character() {
    for short in ["", "a", "elevenchars", "ééééééééééé"] {
        assert!(Password::new(short).is_err(), "{short:?}");
    }
    // characters are counted, not bytes
    assert!(Password::new("twelve chars").is_ok());
    assert!(Password::new("éééééééééééé").is_ok());
    for odd in ["twelve chars\n and more", "twelve\0chars!", "twelve\tchars!"] {
        assert!(Password::new(odd).is_err(), "{odd:?}");
    }
    assert!(Password::new(&"a".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
}

#[test]
fn only_the_password_matches_and_it_is_never_shown() {
    let password = Password::new(GOOD).unwrap();
    assert!(password.matches(GOOD));
    for wrong in ["", "correct horse batter", "correct horse battery ", "Correct horse battery"] {
        assert!(!password.matches(wrong), "{wrong:?}");
    }
    assert!(!format!("{password:?}").contains("horse"));
    let why = format!("{:#}", Password::new("secret-few").unwrap_err());
    assert!(!why.contains("secret-few"), "{why}");
}

#[test]
fn the_password_comes_from_a_file_without_its_end_of_line_or_from_the_environment() {
    for (name, content) in [("lf", format!("{GOOD}\n")), ("crlf", format!("{GOOD}\r\n")), ("bom", format!("\u{feff}{GOOD}")), ("bare", GOOD.to_owned())] {
        let file = Temp::new(name, content.as_bytes());
        assert!(Password::read(Some(&file.0), None).unwrap().matches(GOOD), "{name}");
    }
    assert!(Password::read(None, Some(OsString::from(GOOD))).unwrap().matches(GOOD));
    // the file wins over the environment
    let file = Temp::new("wins", GOOD.as_bytes());
    assert!(Password::read(Some(&file.0), Some(OsString::from("another password"))).unwrap().matches(GOOD));
    assert!(Password::read(None, None).is_err());
    assert!(Password::read(None, Some(OsString::from("too short"))).is_err());
    for (name, content) in [("empty", &b""[..]), ("short", b"elevenchars\n"), ("two", b"first line long\nsecond line"), ("binary", &[0xff; 20])] {
        let file = Temp::new(name, content);
        // a file that cannot be used is not replaced by the environment
        assert!(Password::read(Some(&file.0), Some(OsString::from(GOOD))).is_err(), "{name}");
    }
    let huge = Temp::new("huge", &vec![b'a'; 100_000]);
    assert!(Password::read(Some(&huge.0), None).is_err());
}

#[test]
fn five_failures_slow_the_tries_down_one_second_each() {
    let mut limit = Limiter::default();
    for n in 0..5 {
        assert_eq!(limit.gate(n), Gate::Open, "try {n}");
        assert!(!limit.failed(n));
    }
    assert_eq!(limit.gate(10), Gate::Wait(1_000));
    // tries at once wait one after the other
    assert_eq!(limit.gate(10), Gate::Wait(2_000));
    // a minute later, all is forgotten
    assert_eq!(limit.gate(WINDOW_MS + 10_000), Gate::Open);
}

#[test]
fn tries_that_queue_and_leave_cannot_push_the_wait_without_end() {
    let mut limit = Limiter::default();
    for _ in 0..5 {
        limit.failed(0);
    }
    for _ in 0..1_000 {
        let _ = limit.gate(0);
    }
    assert!(matches!(limit.gate(0), Gate::Blocked(left) if left <= 11_000));
    assert!(matches!(limit.gate(20_000), Gate::Wait(1_000)));
}

#[test]
fn twenty_failures_in_a_minute_block_every_try_for_five_minutes() {
    let mut limit = Limiter::default();
    for n in 0..19 {
        assert!(!limit.failed(n * 100), "failure {n}");
    }
    assert!(limit.blocked(1_900).is_none());
    // said once: the twentieth starts the block
    assert!(limit.failed(2_000));
    assert_eq!(limit.gate(2_000), Gate::Blocked(BLOCK_MS));
    assert_eq!(limit.gate(2_000 + BLOCK_MS - 1), Gate::Blocked(1));
    assert!(!limit.failed(3_000), "one block, said once");
    assert_eq!(limit.gate(2_000 + BLOCK_MS), Gate::Open);
}

#[test]
fn failures_spread_over_more_than_a_minute_do_not_block() {
    let mut limit = Limiter::default();
    for n in 0..100 {
        assert!(!limit.failed(n * 3_200), "failure {n}");
    }
}

#[test]
fn a_session_ends_after_eight_idle_hours_seven_days_or_a_logout() {
    let mut sessions = Sessions::default();
    let mut entropy = SeededEntropy::new(1);
    let token = sessions.open(0, &mut entropy).unwrap();
    assert_eq!(token.len(), 64);
    let csrf = sessions.check(&token, 1).unwrap();
    assert!(csrf.len() == 64 && csrf != token);
    for wrong in ["", "0", &csrf, &token[..63], &token.to_uppercase()] {
        assert!(sessions.check(wrong, 2).is_none(), "{wrong:?}");
    }
    // used just in time, again and again
    let mut now = 1;
    while now + SESSION_IDLE_MS - 1 < SESSION_MAX_MS {
        now += SESSION_IDLE_MS - 1;
        assert!(sessions.check(&token, now).is_some(), "at {now}");
    }
    assert!(sessions.check(&token, SESSION_MAX_MS).is_none(), "seven days at most");

    let idle = sessions.open(0, &mut entropy).unwrap();
    assert!(sessions.check(&idle, SESSION_IDLE_MS).is_none(), "eight hours without a request");
    assert!(sessions.check(&idle, 1).is_none(), "it does not come back");

    let out = sessions.open(0, &mut entropy).unwrap();
    sessions.close(&out);
    assert!(sessions.check(&out, 1).is_none());
    assert!(!format!("{sessions:?}").contains(&token));
}

#[test]
fn sixteen_sessions_at_most_and_the_oldest_leaves() {
    let mut sessions = Sessions::default();
    let mut entropy = SeededEntropy::new(2);
    let tokens: Vec<String> = (0..=MAX_SESSIONS as u64).map(|n| sessions.open(n, &mut entropy).unwrap()).collect();
    assert!(sessions.check(&tokens[0], 100).is_none());
    for token in &tokens[1..] {
        assert!(sessions.check(token, 100).is_some());
    }
}

#[test]
fn secrets_are_compared_whole() {
    assert!(same_secret("abc", "abc"));
    assert!(!same_secret("abc", "abd") && !same_secret("abc", "ab") && !same_secret("abc", "") && !same_secret("", "abc"));
}

#[test]
fn the_cookie_is_out_of_reach_of_scripts_and_of_other_sites() {
    assert_eq!(set_cookie(false, "T"), "inkboard_session=T; HttpOnly; SameSite=Strict; Path=/");
    assert_eq!(set_cookie(true, "T"), "__Host-inkboard=T; HttpOnly; SameSite=Strict; Path=/; Secure");
    assert_eq!(clear_cookie(false), "inkboard_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
    let sent = "a=1; inkboard_session=first; xinkboard_session=no; inkboard_session=second";
    assert_eq!(cookie_values(sent, false).collect::<Vec<_>>(), ["first", "second"]);
    // behind https only the cookie that a plain page could not have set counts
    assert_eq!(cookie_values(sent, true).count(), 0);
}

fn at(addr: &str) -> SocketAddr {
    addr.parse().unwrap()
}

#[test]
fn the_server_answers_to_its_own_names_only() {
    let rules = Rules::new(at("127.0.0.1:8090"), None, &[]).unwrap();
    for host in ["127.0.0.1:8090", "localhost:8090", "LocalHost:8090", "[::1]:8090"] {
        assert!(rules.host_allowed(host), "{host}");
    }
    for host in
        ["", "evil.example", "evil.example:8090", "127.0.0.1", "127.0.0.1:8091", "localhost.evil.example:8090", "127.0.0.1:8090.evil", "user@localhost:8090"]
    {
        assert!(!rules.host_allowed(host), "{host}");
    }
    let lan = Rules::new(at("192.168.1.5:80"), None, &["nas.local".to_owned(), "box:9000".to_owned()]).unwrap();
    for host in ["192.168.1.5:80", "192.168.1.5", "nas.local", "nas.local:80", "box:9000"] {
        assert!(lan.host_allowed(host), "{host}");
    }
    assert!(!lan.host_allowed("box"));
    let every = Rules::new(at("0.0.0.0:8090"), None, &[]).unwrap();
    assert!(every.host_allowed("localhost:8090") && !every.host_allowed("0.0.0.0:8090") && !every.host_allowed("192.168.1.5:8090"));
    assert!(Rules::new(at("127.0.0.1:8090"), None, &["http://x".to_owned()]).is_err());
    // a browser leaves the default port out
    let default_port = Rules::new(at("127.0.0.1:80"), None, &[]).unwrap();
    for host in ["127.0.0.1", "localhost", "[::1]", "localhost:80"] {
        assert!(default_port.host_allowed(host), "{host}");
    }
}

#[test]
fn an_origin_must_be_the_page_itself() {
    let rules = Rules::new(at("127.0.0.1:8090"), None, &[]).unwrap();
    assert!(!rules.secure());
    assert!(rules.origin_allowed("http://127.0.0.1:8090", "127.0.0.1:8090"));
    assert!(rules.origin_allowed("http://localhost:8090", "localhost:8090"));
    for origin in
        ["", "null", "http://evil.example", "http://localhost:8090", "https://127.0.0.1:8090", "http://127.0.0.1:3000", "http://127.0.0.1:8090.evil.example"]
    {
        assert!(!rules.origin_allowed(origin, "127.0.0.1:8090"), "{origin}");
    }
    assert!(!rules.origin_allowed("http://evil.example", "evil.example"));
}

#[test]
fn behind_a_proxy_the_public_address_is_the_only_origin() {
    let rules = Rules::new(at("127.0.0.1:8090"), Some("https://Boards.Example/"), &[]).unwrap();
    assert!(rules.secure());
    assert_eq!(rules.public_origin(), Some("https://boards.example"));
    for host in ["boards.example", "boards.example:443", "127.0.0.1:8090", "localhost:8090"] {
        assert!(rules.host_allowed(host), "{host}");
    }
    assert!(rules.origin_allowed("https://boards.example", "boards.example"));
    assert!(!rules.origin_allowed("http://boards.example", "boards.example"));
    assert!(!rules.origin_allowed("http://127.0.0.1:8090", "127.0.0.1:8090"));
    for url in [
        "http://boards.example",
        "boards.example",
        "https://",
        "https://a.example/boards",
        "https://u@a.example",
        "https://a.example?x",
        "https://a.example#x",
        "https://a b",
        "https://a.example\"",
    ] {
        assert!(Rules::new(at("127.0.0.1:8090"), Some(url), &[]).is_err(), "{url}");
    }
}

#[test]
fn beyond_this_machine_only_with_https_in_front_or_by_saying_so() {
    for local in ["127.0.0.1:8090", "127.8.9.1:80", "[::1]:8090"] {
        assert!(listen_allowed(at(local), false, false).is_ok(), "{local}");
    }
    for outside in ["0.0.0.0:8090", "[::]:8090", "192.168.1.5:8090", "10.0.0.1:80", "[::ffff:127.0.0.1]:80"] {
        assert!(listen_allowed(at(outside), false, false).is_err(), "{outside}");
        assert!(listen_allowed(at(outside), true, false).is_ok(), "{outside}");
        assert!(listen_allowed(at(outside), false, true).is_ok(), "{outside}");
    }
}
