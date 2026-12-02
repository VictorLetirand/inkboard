//! The built web client, served as it is to whoever asks: a guest has no password, only a link. Nothing outside its folder can be
//! reached, and no symbolic link is followed in it.

use crate::folder::check_id;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Written by the build of the client (`scripts/build_web`): the version it was built from.
pub const VERSION_FILE: &str = "inkboard-version.txt";

/// A folder holding a built client of this version.
#[derive(Debug)]
pub struct WebDir(PathBuf);

/// A file of the client, ready to be sent.
#[derive(Debug)]
pub struct Asset {
    pub file: File,
    pub length: u64,
    pub content_type: &'static str,
    pub cache_control: &'static str,
}

impl WebDir {
    /// # Errors
    /// When `dir` holds no client, or one built from another version than `version`.
    pub fn open(dir: &Path, version: &str) -> Result<Self> {
        let root = dir.canonicalize().with_context(|| format!("cannot open the web client folder {}", dir.display()))?;
        let web = Self(root);
        if web.asset("index.html").is_none() {
            bail!("{} holds no web client: there is no index.html in it", dir.display());
        }
        let Some(found) = web.asset(VERSION_FILE) else {
            bail!("{} does not say which version it is ({VERSION_FILE}): build the web client with scripts/build_web", dir.display());
        };
        let mut built = String::new();
        found.file.take(64).read_to_string(&mut built).with_context(|| format!("cannot read {VERSION_FILE} in {}", dir.display()))?;
        if built.trim() != version {
            bail!("the web client of {} is of version {:?}, this server of {version}: give it the client of its own version", dir.display(), built.trim());
        }
        Ok(web)
    }

    /// Whether `path` is in the folder, so that anybody could ask for it.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        path.canonicalize().is_ok_and(|real| real.starts_with(&self.0))
    }

    /// The file at `path`, relative to the folder, as written in the address: nothing is decoded, and only the plain names a build
    /// makes are accepted.
    #[must_use]
    pub fn asset(&self, path: &str) -> Option<Asset> {
        let mut found = self.0.clone();
        let mut names = path.split('/').peekable();
        let mut last = "";
        while let Some(name) = names.next() {
            let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
            // no empty name, no `.` or `..`, no hidden file, no device of Windows
            if !plain || check_id(name).is_err() {
                return None;
            }
            found.push(name);
            let kind = std::fs::symlink_metadata(&found).ok()?.file_type();
            if if names.peek().is_some() { !kind.is_dir() } else { !kind.is_file() } {
                return None;
            }
            last = name;
        }
        let file = File::open(&found).ok()?;
        let length = file.metadata().ok()?.len();
        Some(Asset { file, length, content_type: content_type(last), cache_control: cache_control(last) })
    }
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A name that carries the hash of its content (as Trunk makes them) never changes; anything else is asked for again.
fn cache_control(name: &str) -> &'static str {
    let hashed = name.split('-').skip(1).any(|part| {
        let hex = part.bytes().take_while(u8::is_ascii_hexdigit).count();
        hex >= 16 && matches!(part.as_bytes().get(hex), Some(b'.' | b'_'))
    });
    if hashed { "public, max-age=31536000, immutable" } else { "no-cache" }
}
