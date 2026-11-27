//! What protects the home page: its password, the limit on tries, the sessions with their CSRF tokens, the cookie, and the names the
//! server answers to. Nothing here reads a clock or the network: the caller gives the time (milliseconds of a monotonic clock).

use anyhow::{Context, Result, anyhow, bail};
use inkboard_session::assets::hash_hex;
use inkboard_session::crypto::{Entropy, KEY_LEN, SessionKey};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io::Read as _;
use std::net::SocketAddr;
use std::path::Path;

/// The variable the password is read from when no file is named.
pub const PASSWORD_ENV: &str = "INKBOARD_PASSWORD";
pub const MIN_PASSWORD_CHARS: usize = 12;
/// Longer than anyone types, and still within what the login form may send.
pub const MAX_PASSWORD_BYTES: usize = 1024;
/// Failures within [`WINDOW_MS`] after which each try waits [`WAIT_MS`].
pub const SLOW_AFTER: usize = 5;
/// Failures within [`WINDOW_MS`] after which every try is refused for [`BLOCK_MS`].
pub const BLOCK_AFTER: usize = 20;
pub const WINDOW_MS: u64 = 60_000;
pub const BLOCK_MS: u64 = 5 * 60_000;
pub const WAIT_MS: u64 = 1_000;
/// Tries that queue up longer than this are refused instead.
const MAX_QUEUE_MS: u64 = 10_000;
pub const SESSION_IDLE_MS: u64 = 8 * 3_600_000;
pub const SESSION_MAX_MS: u64 = 7 * 24 * 3_600_000;
pub const MAX_SESSIONS: usize = 16;

/// SHA-256 of `data`, held in the type of the session keys: comparing two takes the same time wherever they differ.
fn digest(data: &[u8]) -> SessionKey {
    let hex = hash_hex(data);
    let mut out = [0u8; KEY_LEN];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        let nibble = |c: u8| if c <= b'9' { c - b'0' } else { c - b'a' + 10 };
        *byte = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    SessionKey::from_bytes(out)
}

/// Whether two secrets are the same, without telling by the time taken where they differ.
#[must_use]
pub fn same_secret(a: &str, b: &str) -> bool {
    digest(a.as_bytes()) == digest(b.as_bytes())
}

/// The password of the home page: only its SHA-256 is kept. Nothing is stored on disk, so a slow hash would protect nothing: the
/// limit on tries does that.
pub struct Password(SessionKey);

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password")
    }
}

impl Password {
    /// # Errors
    /// When it is too short, too long, or holds a character nobody can type in the field. The message never quotes it.
    pub fn new(text: &str) -> Result<Self> {
        if text.chars().count() < MIN_PASSWORD_CHARS {
            bail!("the password must have {MIN_PASSWORD_CHARS} characters at least");
        }
        if text.len() > MAX_PASSWORD_BYTES {
            bail!("the password is longer than {MAX_PASSWORD_BYTES} bytes");
        }
        if text.chars().any(char::is_control) {
            bail!("the password holds a control character (a second line, a tab...)");
        }
        Ok(Self(digest(text.as_bytes())))
    }

    #[must_use]
    pub fn matches(&self, tried: &str) -> bool {
        self.0 == digest(tried.as_bytes())
    }

    /// From `file` (its end of line left out) when one is named, otherwise from `env`, the value of `INKBOARD_PASSWORD`.
    ///
    /// # Errors
    /// When there is none, the file cannot be read, or [`Password::new`] refuses it.
    pub fn read(file: Option<&Path>, env: Option<OsString>) -> Result<Self> {
        let Some(path) = file else {
            let value = env.ok_or_else(|| anyhow!("the home page needs a password: name a file with --password-file, or set INKBOARD_PASSWORD"))?;
            let text = value.into_string().map_err(|_| anyhow!("INKBOARD_PASSWORD is not valid text"))?;
            return Self::new(&text).context("INKBOARD_PASSWORD");
        };
        let mut bytes = Vec::new();
        // room for a byte order mark and an end of line; anything longer is refused whatever it holds
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_PASSWORD_BYTES as u64 + 8).read_to_end(&mut bytes))
            .with_context(|| format!("cannot read the password file {}", path.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| anyhow!("the password file {} is not UTF-8 text", path.display()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let text = text.strip_suffix('\n').unwrap_or(text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        Self::new(text).with_context(|| format!("the password file {}", path.display()))
    }
}

/* ------------------------------------------------------------------------------------------------------------- agent token */

/// Characters a token has at least: 32 random bytes in hexadecimal are 64.
pub const MIN_TOKEN_CHARS: usize = 32;

/// The bearer token of the remote agent (`--mcp-token-file`): only its SHA-256 is kept. It is not the password of the home page, and
/// nothing that opens the page opens the agent.
pub struct McpToken(SessionKey);

impl fmt::Debug for McpToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("McpToken")
    }
}

impl McpToken {
    /// # Errors
    /// When it is too short or too long, holds a character that cannot be sent in a header, or is the password of the home page. The
    /// message never quotes it.
    pub fn new(text: &str, password: &Password) -> Result<Self> {
        if text.chars().count() < MIN_TOKEN_CHARS {
            bail!("the token must have {MIN_TOKEN_CHARS} characters at least (`inkboard-server mcp-token` makes one)");
        }
        if text.len() > MAX_PASSWORD_BYTES {
            bail!("the token is longer than {MAX_PASSWORD_BYTES} bytes");
        }
        if !text.bytes().all(|b| b.is_ascii_graphic()) {
            bail!("the token may hold only visible ASCII characters, without spaces or line breaks");
        }
        if password.matches(text) {
            bail!("the token of the agent must not be the password of the home page");
        }
        Ok(Self(digest(text.as_bytes())))
    }

    /// Read once, from `file` (its end of line left out).
    ///
    /// # Errors
    /// When the file cannot be read or [`McpToken::new`] refuses what it holds.
    pub fn read(file: &Path, password: &Password) -> Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(file)
            .and_then(|f| f.take(MAX_PASSWORD_BYTES as u64 + 8).read_to_end(&mut bytes))
            .with_context(|| format!("cannot read the token file {}", file.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| anyhow!("the token file {} is not UTF-8 text", file.display()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let text = text.strip_suffix('\n').unwrap_or(text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        Self::new(text, password).with_context(|| format!("the token file {}", file.display()))
    }

    #[must_use]
    pub fn matches(&self, presented: &str) -> bool {
        self.0 == digest(presented.as_bytes())
    }
}

/// The token in `Authorization: Bearer <token>`: one value, the scheme in any case, one space.
#[must_use]
pub fn bearer<'a>(values: &[&'a str]) -> Option<&'a str> {
    let [value] = values else { return None };
    let (scheme, token) = value.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() && !token.contains(' ')).then_some(token)
}
/* ----------------------------------------------------------------------------------------------------------------- tries */

/// What a try to log in may do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Open,
    /// Wait this long first.
    Wait(u64),
    /// Refused; try again after this long.
    Blocked(u64),
}

/// The limit on tries, the same for everybody: behind a proxy every address is that of the proxy, and a header saying otherwise can
/// be forged. Whoever tries hard can therefore close the page for a while, never the boards.
#[derive(Debug, Default)]
pub struct Limiter {
    failures: VecDeque<u64>,
    blocked_until: u64,
    /// Where the last try told to wait ends its wait.
    next_slot: u64,
}

impl Limiter {
    /// How long every try is still refused.
    #[must_use]
    pub fn blocked(&self, now: u64) -> Option<u64> {
        self.blocked_until.checked_sub(now).filter(|left| *left > 0)
    }

    fn forget_old(&mut self, now: u64) {
        while self.failures.front().is_some_and(|at| at.saturating_add(WINDOW_MS) <= now) {
            self.failures.pop_front();
        }
    }

    /// To ask before looking at a password. With [`Gate::Open`], the password is looked at and the failure recorded before anybody
    /// else asks.
    pub fn gate(&mut self, now: u64) -> Gate {
        if let Some(left) = self.blocked(now) {
            return Gate::Blocked(left);
        }
        self.forget_old(now);
        if self.failures.len() < SLOW_AFTER {
            return Gate::Open;
        }
        let slot = now.max(self.next_slot).saturating_add(WAIT_MS);
        if slot - now > MAX_QUEUE_MS {
            return Gate::Blocked(self.next_slot - now);
        }
        self.next_slot = slot;
        Gate::Wait(slot - now)
    }

    /// Records a failure. `true` when this one starts a block.
    pub fn failed(&mut self, now: u64) -> bool {
        if self.blocked(now).is_some() {
            return false;
        }
        self.forget_old(now);
        self.failures.push_back(now);
        if self.failures.len() < BLOCK_AFTER {
            return false;
        }
        self.blocked_until = now.saturating_add(BLOCK_MS);
        self.failures.clear();
        true
    }
}

/* -------------------------------------------------------------------------------------------------------------- sessions */

struct Session {
    token: SessionKey,
    csrf: String,
    created: u64,
    used: u64,
}

/// The browsers logged in. Kept in memory only: a restart ends them all.
#[derive(Default)]
pub struct Sessions {
    open: Vec<Session>,
}

impl fmt::Debug for Sessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions").field("open", &self.open.len()).finish()
    }
}

/// 32 random bytes, in hexadecimal.
///
/// # Errors
/// When the system gives no randomness.
pub fn random_token(entropy: &mut dyn Entropy) -> Result<String> {
    let mut bytes = [0u8; 32];
    entropy.fill(&mut bytes)?;
    Ok(bytes.iter().fold(String::with_capacity(64), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    }))
}

impl Sessions {
    fn expire(&mut self, now: u64) {
        self.open.retain(|s| now.saturating_sub(s.used) < SESSION_IDLE_MS && now.saturating_sub(s.created) < SESSION_MAX_MS);
    }

    /// A new session: returns its token, of which only the SHA-256 is kept. The oldest leaves when there are too many.
    ///
    /// # Errors
    /// When the system gives no randomness.
    pub fn open(&mut self, now: u64, entropy: &mut dyn Entropy) -> Result<String> {
        let token = random_token(entropy)?;
        let csrf = random_token(entropy)?;
        self.expire(now);
        while self.open.len() >= MAX_SESSIONS {
            self.open.remove(0);
        }
        self.open.push(Session { token: digest(token.as_bytes()), csrf, created: now, used: now });
        Ok(token)
    }

    /// The CSRF token of the session `token` opens, if it is still open; this counts as a use of it.
    pub fn check(&mut self, token: &str, now: u64) -> Option<String> {
        self.expire(now);
        let wanted = digest(token.as_bytes());
        let session = self.open.iter_mut().find(|s| s.token == wanted)?;
        session.used = now;
        Some(session.csrf.clone())
    }

    pub fn close(&mut self, token: &str) {
        let wanted = digest(token.as_bytes());
        self.open.retain(|s| s.token != wanted);
    }
}

/* ---------------------------------------------------------------------------------------------------------------- cookie */

/// With `secure` (https in front), the `__Host-` prefix makes the browser accept the cookie from this host over https only.
fn cookie_name(secure: bool) -> &'static str {
    if secure { "__Host-inkboard" } else { "inkboard_session" }
}

/// The `Set-Cookie` of a session: no `Max-Age`, so it goes when the browser is closed.
#[must_use]
pub fn set_cookie(secure: bool, token: &str) -> String {
    let flag = if secure { "; Secure" } else { "" };
    format!("{}={token}; HttpOnly; SameSite=Strict; Path=/{flag}", cookie_name(secure))
}

#[must_use]
pub fn clear_cookie(secure: bool) -> String {
    format!("{}; Max-Age=0", set_cookie(secure, ""))
}

/// The values a `Cookie` header gives to our cookie: another program of the same host may have added one of the same name.
pub fn cookie_values(header: &str, secure: bool) -> impl Iterator<Item = &str> {
    header.split(';').filter_map(move |pair| pair.trim().split_once('=').filter(|(name, _)| *name == cookie_name(secure)).map(|(_, value)| value))
}

/* ----------------------------------------------------------------------------------------------------------------- names */

/// The names the server answers to, against DNS rebinding, and the origin its actions must come from, against other sites.
#[derive(Debug)]
pub struct Rules {
    /// Accepted values of `Host`, in lower case.
    hosts: Vec<String>,
    /// The origin of `--public-url`.
    public: Option<String>,
}

fn is_authority(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c))
}

fn has_port(authority: &str) -> bool {
    authority.rsplit_once(':').is_some_and(|(_, port)| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
}

impl Rules {
    /// For a server listening on `listen` (its real port), with `public_url` the https address a proxy shows to browsers.
    ///
    /// # Errors
    /// When `public_url` is not `https://host[:port]`, or an allowed host is not a host name.
    pub fn new(listen: SocketAddr, public_url: Option<&str>, allow_hosts: &[String]) -> Result<Self> {
        let port = listen.port();
        let mut hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}")];
        if !listen.ip().is_unspecified() {
            hosts.push(listen.to_string());
        }
        // a browser leaves the default port out of `Host`
        if port == 80 {
            let bare: Vec<String> = hosts.iter().filter_map(|h| h.strip_suffix(":80")).map(str::to_owned).collect();
            hosts.extend(bare);
        }
        for name in allow_hosts {
            let name = name.to_ascii_lowercase();
            if !is_authority(&name) {
                bail!("--allow-host takes a host name or address, with or without a port (got {name:?})");
            }
            if !has_port(&name) {
                hosts.push(format!("{name}:{port}"));
            }
            hosts.push(name);
        }
        let mut public = None;
        if let Some(url) = public_url {
            let url = url.to_ascii_lowercase();
            let authority = url.strip_prefix("https://").map(|rest| rest.strip_suffix('/').unwrap_or(rest)).filter(|a| is_authority(a));
            let Some(authority) = authority else {
                bail!("--public-url is the https address of the server, without a path: https://host or https://host:port");
            };
            // browsers leave the default port out of the origin
            let authority = authority.strip_suffix(":443").unwrap_or(authority);
            hosts.push(authority.to_owned());
            if !has_port(authority) {
                hosts.push(format!("{authority}:443"));
            }
            public = Some(format!("https://{authority}"));
        }
        Ok(Self { hosts, public })
    }

    /// Whether browsers reach the server over https.
    #[must_use]
    pub fn secure(&self) -> bool {
        self.public.is_some()
    }

    #[must_use]
    pub fn public_origin(&self) -> Option<&str> {
        self.public.as_deref()
    }

    #[must_use]
    pub fn host_allowed(&self, host: &str) -> bool {
        self.hosts.iter().any(|known| known.eq_ignore_ascii_case(host))
    }

    /// Whether a request sent to `host` with this `Origin` comes from a page of this server.
    #[must_use]
    pub fn origin_allowed(&self, origin: &str, host: &str) -> bool {
        match &self.public {
            Some(public) => origin.eq_ignore_ascii_case(public),
            None => self.host_allowed(host) && origin.eq_ignore_ascii_case(&format!("http://{host}")),
        }
    }
}

/// Without TLS, the password, the cookie and the links can be read on the way: listening beyond this machine needs https in front or
/// the owner saying so.
///
/// # Errors
/// When `listen` is not a loopback address and neither was given.
pub fn listen_allowed(listen: SocketAddr, public_https: bool, plain_http: bool) -> Result<()> {
    if listen.ip().is_loopback() || public_https || plain_http {
        return Ok(());
    }
    bail!(
        "{listen} can be reached from other machines: put a proxy with https in front and give its address with --public-url https://..., \
         or add --plain-http knowing that the password, the session and the links can then be read on the network"
    )
}
