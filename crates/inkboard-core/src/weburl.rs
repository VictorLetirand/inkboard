//! Web addresses an object may carry: `http` and `https` only, bounded, without credentials, without control characters, with the host
//! of a name that is not Latin written in punycode so that it can be told from a look-alike. Nothing here reads the network.

/// Longest address kept, in bytes.
pub const MAX_URL_LEN: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError {
    Empty,
    TooLong,
    /// Not `http://` or `https://` (`javascript:`, `file:`, `data:`, a relative address...).
    Scheme,
    /// A space, a line break, any control or invisible character, or one that an address must write as `%XX`.
    Characters,
    /// `user@` or `user:password@` before the host.
    Credentials,
    Host,
    Port,
}

impl std::fmt::Display for UrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "the address is empty",
            Self::TooLong => "the address is too long",
            Self::Scheme => "only addresses that start with http:// or https:// are allowed",
            Self::Characters => "the address holds a space, a control character or a character that must be written as %XX",
            Self::Credentials => "an address with a user name or a password in it is not allowed",
            Self::Host => "the name of the site is not valid",
            Self::Port => "the port is not valid",
        })
    }
}

/// An address that passed [`check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebUrl {
    /// What to open: the scheme and the host in lower case, the host in punycode, the rest as it was written.
    pub text: String,
    pub secure: bool,
    /// The host as it is opened (punycode for a name that is not Latin), with its port when there is one.
    pub host: String,
    /// The host as it was written, when that differs from `host`.
    pub written_host: Option<String>,
    /// What follows the host: path, query, fragment.
    pub rest: String,
}

const BASE: u32 = 36;
const T_MIN: u32 = 1;
const T_MAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const INITIAL_BIAS: u32 = 72;
const INITIAL_N: u32 = 128;

fn digit(d: u32) -> char {
    // 0-25 are a-z, 26-35 are 0-9
    char::from_u32(if d < 26 { u32::from(b'a') + d } else { u32::from(b'0') + d - 26 }).unwrap_or('?')
}

fn adapt(mut delta: u32, points: u32, first: bool) -> u32 {
    delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) / 2 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + (BASE - T_MIN + 1) * delta / (delta + SKEW)
}

/// RFC 3492, for one label that holds a character beyond ASCII.
#[must_use]
pub fn punycode(label: &str) -> String {
    let input: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = u32::try_from(out.len()).unwrap_or(u32::MAX);
    let mut handled = basic;
    if basic > 0 {
        out.push('-');
    }
    let (mut point, mut delta, mut bias) = (INITIAL_N, 0u32, INITIAL_BIAS);
    let total = u32::try_from(input.len()).unwrap_or(u32::MAX);
    while handled < total {
        let Some(next) = input.iter().copied().filter(|&c| c >= point).min() else { break };
        delta = delta.saturating_add((next - point).saturating_mul(handled + 1));
        point = next;
        for &c in &input {
            if c < point {
                delta = delta.saturating_add(1);
            }
            if c == point {
                let mut quotient = delta;
                let mut slot = BASE;
                loop {
                    let weight = if slot <= bias {
                        T_MIN
                    } else if slot >= bias + T_MAX {
                        T_MAX
                    } else {
                        slot - bias
                    };
                    if quotient < weight {
                        break;
                    }
                    out.push(digit(weight + (quotient - weight) % (BASE - weight)));
                    quotient = (quotient - weight) / (BASE - weight);
                    slot += BASE;
                }
                out.push(digit(quotient));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.saturating_add(1);
        point += 1;
    }
    out
}

/// What may follow the host, written as the address will be sent: visible ASCII, without what an address writes as `%XX`.
fn plain_tail(rest: &str) -> bool {
    rest.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '\\' | '"' | '<' | '>' | '^' | '`' | '{' | '|' | '}'))
}

fn name_label(label: &str) -> Result<(String, bool), UrlError> {
    let lower = label.to_lowercase();
    if lower.is_empty() {
        return Err(UrlError::Host);
    }
    let ascii = lower.is_ascii();
    // letters and digits of any script and the hyphen: nothing invisible, no space, no punctuation
    if !lower.chars().all(|c| c == '-' || c.is_alphanumeric()) || lower.starts_with('-') || lower.ends_with('-') {
        return Err(UrlError::Host);
    }
    let encoded = if ascii { lower } else { format!("xn--{}", punycode(&lower)) };
    if encoded.len() > 63 {
        return Err(UrlError::Host);
    }
    Ok((encoded, !ascii))
}

fn host_of(host: &str) -> Result<(String, Option<String>), UrlError> {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        let valid = !inner.is_empty() && inner.contains(':') && inner.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
        return if valid { Ok((host.to_ascii_lowercase(), None)) } else { Err(UrlError::Host) };
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    let (mut labels, mut written, mut changed) = (Vec::new(), Vec::new(), false);
    for label in name.split('.') {
        let (encoded, was_idn) = name_label(label)?;
        written.push(label.to_lowercase());
        labels.push(encoded);
        changed |= was_idn;
    }
    let dot = if name.len() == host.len() { "" } else { "." };
    let ascii = format!("{}{dot}", labels.join("."));
    if ascii.len() > 253 {
        return Err(UrlError::Host);
    }
    Ok((ascii, changed.then(|| format!("{}{dot}", written.join(".")))))
}

/// Checks an address as it was typed or read from a file: nothing is trimmed or repaired.
///
/// # Errors
/// Why it is refused.
pub fn check(input: &str) -> Result<WebUrl, UrlError> {
    if input.is_empty() {
        return Err(UrlError::Empty);
    }
    if input.len() > MAX_URL_LEN {
        return Err(UrlError::TooLong);
    }
    let starts = |scheme: &str| input.len() >= scheme.len() && input.as_bytes()[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes());
    let (secure, after) = if starts("https://") {
        (true, &input[8..])
    } else if starts("http://") {
        (false, &input[7..])
    } else {
        return Err(UrlError::Scheme);
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(end);
    if authority.contains('@') {
        return Err(UrlError::Credentials);
    }
    if !plain_tail(rest) || authority.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(UrlError::Characters);
    }
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']').ok_or(UrlError::Host)?;
        let (host, tail) = authority.split_at(close + 1);
        match tail.strip_prefix(':') {
            Some(port) => (host, Some(port)),
            None if tail.is_empty() => (host, None),
            None => return Err(UrlError::Host),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) || !(1..=65_535).contains(&port.parse::<u32>().unwrap_or(0)))
    {
        return Err(UrlError::Port);
    }
    if host.is_empty() {
        return Err(UrlError::Host);
    }
    let (ascii, written) = host_of(host)?;
    let tail = port.map_or_else(String::new, |p| format!(":{p}"));
    let scheme = if secure { "https" } else { "http" };
    let host_shown = format!("{ascii}{tail}");
    Ok(WebUrl {
        text: format!("{scheme}://{host_shown}{rest}"),
        secure,
        written_host: written.map(|w| format!("{w}{tail}")),
        host: host_shown,
        rest: rest.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> WebUrl {
        check(s).unwrap_or_else(|e| panic!("{s:?}: {e:?}"))
    }

    #[test]
    fn ordinary_addresses_are_kept_as_written_after_the_host() {
        let u = ok("https://example.com/a/b?x=1&y=%20#top");
        assert_eq!(
            (u.text.as_str(), u.secure, u.host.as_str(), u.rest.as_str()),
            ("https://example.com/a/b?x=1&y=%20#top", true, "example.com", "/a/b?x=1&y=%20#top")
        );
        assert_eq!(ok("HTTP://Example.COM:8080/Path").text, "http://example.com:8080/Path", "scheme and host in lower case, path as is");
        assert_eq!(ok("http://example.com").rest, "");
        assert!(ok("https://[::1]:3000/x").host.starts_with('['));
        assert_eq!(ok("https://127.0.0.1/").host, "127.0.0.1");
        assert_eq!(ok("https://example.com.").host, "example.com.");
        assert!(check(&format!("https://example.com/{}", "a".repeat(MAX_URL_LEN - 20))).is_ok());
    }

    #[test]
    fn what_is_not_http_or_https_is_refused() {
        for s in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "ftp://example.com",
            "mailto:a@b.c",
            "blob:https://example.com/x",
            "//example.com",
            "example.com",
            "https:example.com",
            "https:/example.com",
            "http//example.com",
            "view-source:https://x.com",
            "",
        ] {
            assert!(check(s).is_err(), "{s:?}");
        }
        assert_eq!(check("javascript:alert(1)"), Err(UrlError::Scheme));
        assert_eq!(check(""), Err(UrlError::Empty));
    }

    #[test]
    fn spaces_controls_invisible_and_forbidden_characters_are_refused_wherever_they_are() {
        for s in [
            " https://example.com",
            "https://example.com ",
            "https://exa mple.com",
            "https://example.com/a b",
            "https://example.com/a\nb",
            "https://example.com/\r\n",
            "https://example.com/a\tb",
            "https://example.com/\u{0}",
            "https://example.com/\u{7f}",
            "https://exa\u{0}mple.com",
            "https://example.com/\u{202e}txt",
            "https://example.com/\u{200b}",
            "https://exa\u{202e}mple.com",
            "https://example.com/\u{e9}",
            "https://example.com\\evil.com",
            "https://example.com/a\\b",
            "https://example.com/<script>",
            "https://example.com/\"",
            "https://example.com/{x}",
            "https://example.com/|",
            "https://example.com/^",
            "https://example.com/`",
        ] {
            assert!(check(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn credentials_are_refused_even_when_disguised() {
        for s in [
            "https://user@example.com",
            "https://user:pass@example.com",
            "https://a@evil.com@good.com",
            "https://good.com@evil.com",
            "https://@example.com",
            "https://:@example.com",
        ] {
            assert_eq!(check(s), Err(UrlError::Credentials), "{s:?}");
        }
        assert!(check("https://example.com/path@x").is_ok(), "an @ after the host is part of the path");
        assert!(check("https://example.com/?email=a@b.c").is_ok());
    }

    #[test]
    fn hosts_and_ports_are_checked() {
        for s in [
            "https://",
            "https:///path",
            "https://.example.com",
            "https://example..com",
            "https://-example.com",
            "https://example-.com",
            "https://exa_mple.com",
            "https://example.com:",
            "https://example.com:0",
            "https://example.com:65536",
            "https://example.com:80a",
            "https://example.com:-1",
            "https://[::1",
            "https://[zz::1]",
            "https://?x",
            "https://#x",
        ] {
            assert!(check(s).is_err(), "{s:?}");
        }
        assert_eq!(check("https://example.com:99999"), Err(UrlError::Port));
        assert!(check(&format!("https://{}.com", "a".repeat(64))).is_err(), "a label of 64");
        assert!(check(&format!("https://{}.com", "a".repeat(63))).is_ok());
        assert!(check(&format!("https://{}", vec!["a".repeat(60); 5].join("."))).is_err(), "a host over 253 characters");
    }

    #[test]
    fn a_very_long_address_is_refused_before_anything_else() {
        assert_eq!(check(&format!("https://example.com/{}", "a".repeat(MAX_URL_LEN))), Err(UrlError::TooLong));
        assert_eq!(check(&"x".repeat(5_000_000)), Err(UrlError::TooLong));
        assert_eq!(check(&format!("javascript:{}", "a".repeat(MAX_URL_LEN))), Err(UrlError::TooLong));
    }

    #[test]
    fn punycode_matches_the_published_examples() {
        assert_eq!(punycode("b\u{fc}cher"), "bcher-kva");
        assert_eq!(punycode("m\u{fc}nchen"), "mnchen-3ya");
        assert_eq!(punycode("пример"), "e1afmkfd");
        assert_eq!(punycode("рф"), "p1ai");
        assert_eq!(punycode("例え"), "r8jz45g");
        assert_eq!(punycode("ascii"), "ascii-", "a label that is all ASCII (never asked for by check) ends with the delimiter");
    }

    #[test]
    fn a_name_that_is_not_latin_is_opened_and_shown_in_punycode() {
        let u = ok("https://пример.рф/%D1%81");
        assert_eq!(u.host, "xn--e1afmkfd.xn--p1ai");
        assert_eq!(u.written_host.as_deref(), Some("пример.рф"));
        assert!(u.text.starts_with("https://xn--e1afmkfd.xn--p1ai/"), "{}", u.text);
        let u = ok("https://B\u{fc}cher.example:8443/");
        assert_eq!((u.host.as_str(), u.written_host.as_deref()), ("xn--bcher-kva.example:8443", Some("b\u{fc}cher.example:8443")));
        // a look-alike of a Latin name is told apart from it
        let fake = ok("https://аррӏе.com/");
        assert!(fake.host.starts_with("xn--"), "{}", fake.host);
        assert_ne!(fake.host, "apple.com");
        assert_eq!(ok("https://example.com/").written_host, None);
    }
}
