//! Text that comes from a person or a guest and ends up somewhere that matters: display names (cleaned by `inkboard-host`, shared by the
//! host and guest sides) and the file name proposed for a document (security review S-17 and S-19).

use inkboard_host::names::is_hidden;
pub use inkboard_host::names::{NAME_MAX, clean_name};

/// Longest file name stem proposed for a document, in characters.
const FILE_STEM_MAX: usize = 100;

fn is_reserved_windows_name(stem: &str) -> bool {
    // the device name counts even with an extension ("CON.txt"), and trailing spaces are ignored by Windows
    let base = stem.split('.').next().unwrap_or("").trim_end().to_uppercase();
    match base.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let digits = base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT"));
            digits.is_some_and(|d| d.chars().count() == 1 && d.chars().all(|c| matches!(c, '0'..='9' | '¹' | '²' | '³')))
        }
    }
}

/// A document name made safe to be proposed as a file name: no path separators or characters Windows refuses (`\ / : * ? " < > |`), no
/// controls or bidirectional marks, no leading or trailing dot or space, not a reserved device name (`CON`, `NUL`, `COM1`...), at most 100 characters.
pub fn file_stem(raw: &str) -> String {
    let kept: String = raw.chars().filter(|c| !is_hidden(*c) && !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    let cut: String = kept.trim_matches(['.', ' ']).chars().take(FILE_STEM_MAX).collect();
    let mut stem = cut.trim_end_matches(['.', ' ']).to_owned();
    if stem.is_empty() {
        "board".clone_into(&mut stem);
    }
    if is_reserved_windows_name(&stem) {
        stem.insert(0, '_');
    }
    stem
}

/// `<safe stem>.<ext>`: the file name proposed in a "Save" dialog for the document called `doc_name`.
pub fn file_name(doc_name: &str, ext: &str) -> String {
    format!("{}.{ext}", file_stem(doc_name))
}

/// Output files of a multi-page export: `<board>-<NN>-<page name>.<ext>` for each ticked page (`ticked`: page indices, in order).
/// `NN` is the page number padded to at least two digits; an empty page name leaves `<board>-<NN>.<ext>`; a name already taken
/// (compared without case, as Windows does) gets `-2`, `-3`... Returns `(file name, page index)`; out-of-range indices are dropped.
pub fn page_file_names(board: &str, ext: &str, page_names: &[&str], ticked: &[usize]) -> Vec<(String, usize)> {
    let width = page_names.len().to_string().len().max(2);
    let stem = file_stem(board);
    let mut taken = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &i in ticked.iter().filter(|&&i| i < page_names.len()) {
        let raw = page_names[i];
        let page = if clean_name(raw).is_some() { file_stem(raw) } else { String::new() };
        let base = if page.is_empty() { format!("{stem}-{:0width$}", i + 1) } else { format!("{stem}-{:0width$}-{page}", i + 1) };
        let mut name = format!("{base}.{ext}");
        let mut n = 1;
        while !taken.insert(name.to_lowercase()) {
            n += 1;
            name = format!("{base}-{n}.{ext}");
        }
        out.push((name, i));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_on_windows() {
        assert_eq!(file_name("Plan", "inkboard"), "Plan.inkboard");
        assert_eq!(file_stem("..\\..\\Windows/evil"), "Windowsevil");
        assert_eq!(file_stem("a:b*c?d\"e<f>g|h"), "abcdefgh");
        assert_eq!(file_stem("gpj\u{202E}fdp"), "gpjfdp");
        assert_eq!(file_stem("tab\there\u{7}"), "tabhere");
        assert_eq!(file_stem("report. . "), "report");
        for reserved in ["CON", "con", "Nul", "AUX", "PRN", "COM1", "lpt9", "COM\u{b9}", "CON.txt", "nul ", "COM0"] {
            assert!(file_stem(reserved).starts_with('_'), "{reserved:?} is a Windows device name");
        }
        for fine in ["COM10", "CONSOLE", "Aux2", "console"] {
            assert_eq!(file_stem(fine), fine);
        }
        assert_eq!(file_stem(""), "board");
        assert_eq!(file_stem("///"), "board");
        assert_eq!(file_stem("\u{3164}"), "board");
        assert_eq!(file_stem(&"x".repeat(500)).chars().count(), 100);
        assert_eq!(file_name("a/b", "svg"), "ab.svg");
    }

    #[test]
    fn multi_page_file_names_are_padded_sanitized_and_unique() {
        let names = ["Intro", "", "a/b:c", "CON", "intro", "Intro"];
        let got = page_file_names("My board", "png", &names, &[0, 1, 2, 3, 4, 5, 9]);
        let files: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            files,
            ["My board-01-Intro.png", "My board-02.png", "My board-03-abc.png", "My board-04-_CON.png", "My board-05-intro.png", "My board-06-Intro.png"]
        );
        assert_eq!(got.iter().map(|(_, i)| *i).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        // only the ticked pages, in the order given; the board name is sanitized too
        let got = page_file_names("a/b", "svg", &["x", "y", "z"], &[2, 0]);
        assert_eq!(got, [("ab-03-z.svg".to_owned(), 2), ("ab-01-x.svg".to_owned(), 0)]);
        // more than 99 pages: wider numbers
        let many: Vec<&str> = vec!["p"; 120];
        assert_eq!(page_file_names("b", "svg", &many, &[4])[0].0, "b-005-p.svg");
        // a repeated index or a name that collides once sanitized gets a suffix
        let got = page_file_names("b", "svg", &["x"], &[0, 0]);
        assert_eq!(got[1].0, "b-01-x-2.svg");
        assert!(page_file_names("b", "svg", &["x"], &[]).is_empty());
    }
}
