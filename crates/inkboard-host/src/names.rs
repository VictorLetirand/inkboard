//! Display names that come from a person or a guest: the host and guest sides share ONE function (security review S-17).

/// Longest display name, in characters.
pub const NAME_MAX: usize = 40;

/// Unicode category `Cf` (format characters, among them every bidirectional mark) as of Unicode 15.
fn is_format(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// Characters that draw nothing but are not white space for Unicode (so a name made of them would look empty): Hangul and Khmer
/// fillers, braille blank, combining grapheme joiner.
fn is_blank_lookalike(c: char) -> bool {
    matches!(u32::from(c), 0x034F | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x2800 | 0x3164 | 0xFFA0)
}

/// Controls, format characters and blank look-alikes: never kept in a name.
#[must_use]
pub fn is_hidden(c: char) -> bool {
    c.is_control() || is_format(c) || is_blank_lookalike(c)
}

/// Cleans a display name: hidden characters removed, runs of white space collapsed, at most [`NAME_MAX`] characters.
/// `None` when no visible character is left. This is the only name cleaner (host and guest).
#[must_use]
pub fn clean_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut space = false;
    for c in raw.chars().filter(|c| !is_hidden(*c)) {
        if c.is_whitespace() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    let cut: String = out.chars().take(NAME_MAX).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_and_bidi_characters_are_removed_and_nameless_input_is_refused() {
        for blank in [
            "\u{3164}",
            "\u{2800}",
            "\u{115F}",
            "\u{1160}",
            "\u{034F}",
            "\u{061C}",
            "\u{FFA0}",
            "\u{200B}\u{200E}",
            "\u{202E}",
            "\u{00AD}",
            "\u{2800} \u{3164}",
            "\t\n",
            "",
        ] {
            assert_eq!(clean_name(blank), None, "{blank:?} has no visible character");
        }
        assert_eq!(clean_name("Anna\u{3164}"), Some("Anna".to_owned()));
        assert_eq!(clean_name("\u{2800}Anna\u{2800}"), Some("Anna".to_owned()));
        assert_eq!(clean_name("An\u{061C}na"), Some("Anna".to_owned()));
        assert_eq!(clean_name("\u{202E}evil\u{202C}"), Some("evil".to_owned()));
        assert_eq!(clean_name("a\u{2066}b\u{2069}c\u{E0041}"), Some("abc".to_owned()));
        assert_eq!(clean_name("  Anna   Bob  "), Some("Anna Bob".to_owned()));
        assert_eq!(clean_name("An\u{7}na\n\tBob"), Some("AnnaBob".to_owned()));
        assert_eq!(clean_name(&"é".repeat(100)).map(|n| n.chars().count()), Some(NAME_MAX));
        assert_eq!(clean_name(&format!("{} b", "a".repeat(39))), Some("a".repeat(39)));
    }
}
