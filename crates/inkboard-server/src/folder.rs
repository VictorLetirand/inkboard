//! Every board of a folder, served from one process.

use inkboard_host::names::is_hidden;
use std::fmt;

/// Longest board identifier, in characters.
pub const MAX_ID_CHARS: usize = 100;

/// Why a file name does not make a board identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadId {
    Empty,
    TooLong,
    /// A forbidden or invisible character.
    Character,
    /// A dot or a space at the start or the end.
    Edge,
    /// A device name of Windows.
    Reserved,
}

impl fmt::Display for BadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the name is empty"),
            Self::TooLong => write!(f, "the name is longer than {MAX_ID_CHARS} characters"),
            Self::Character => f.write_str("the name holds a character that is not allowed (\\ / : * ? \" < > |, control or invisible)"),
            Self::Edge => f.write_str("the name starts or ends with a dot or a space"),
            Self::Reserved => f.write_str("the name is reserved by Windows"),
        }
    }
}

impl std::error::Error for BadId {}

/// Whether `id` may name a board: the file `<id>.inkboard` of a served folder. The composed and decomposed forms of an accented
/// letter are two different names.
///
/// # Errors
/// What is wrong with it.
pub fn check_id(id: &str) -> Result<(), BadId> {
    if id.is_empty() {
        return Err(BadId::Empty);
    }
    if id.chars().count() > MAX_ID_CHARS {
        return Err(BadId::TooLong);
    }
    // of the white space only the plain space is a character one can see for what it is
    if id.chars().any(|c| "\\/:*?\"<>|".contains(c) || is_hidden(c) || (c.is_whitespace() && c != ' ')) {
        return Err(BadId::Character);
    }
    if id.starts_with(['.', ' ']) || id.ends_with(['.', ' ']) {
        return Err(BadId::Edge);
    }
    if is_reserved(id) {
        return Err(BadId::Reserved);
    }
    Ok(())
}

/// Windows takes `CON`, `con.v2` or `CON .old` for the console, whatever follows the first dot.
fn is_reserved(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or(id).trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let mut rest = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).unwrap_or_default().chars();
    matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
}

/// What two identifiers that differ only by their case share.
#[must_use]
pub fn fold_id(id: &str) -> String {
    id.to_uppercase().to_lowercase()
}
