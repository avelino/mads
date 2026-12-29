use unicode_normalization::UnicodeNormalization;

/// Comparison form: NFC, lowercase, trimmed, internal whitespace collapsed to one space.
pub fn normalize(s: &str) -> String {
    let nfc: String = s.nfc().collect();
    nfc.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `normalize` without accents: `Carménère` is `carmenere`. Google serves both spellings as one
/// search, so a keyword that repeats a live one (E52) is compared this way. Typographic
/// apostrophes become `'`, so `d’alamo` is `d'alamo`; other punctuation stays.
/// Not `input::slug::fold`: it strips punctuation, so E52 would refuse more than accent twins.
pub fn fold_accents(s: &str) -> String {
    normalize(s)
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' | '\u{2bc}' | '\u{b4}' | '`' => '\'',
            c => c,
        })
        .collect()
}

/// Length as Google counts it for Latin text: Unicode scalar values after NFC.
pub fn char_len(s: &str) -> usize {
    s.nfc().count()
}

/// True when the words of `needle` appear contiguously, in order, in `haystack`.
/// Both arguments are expected to be `normalize`d.
pub fn contains_word_sequence(haystack: &str, needle: &str) -> bool {
    let h: Vec<&str> = haystack.split_whitespace().collect();
    let n: Vec<&str> = needle.split_whitespace().collect();
    !n.is_empty() && h.windows(n.len()).any(|w| w == n.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_lowercases_trims_and_collapses_whitespace() {
        assert_eq!(normalize("  Alamos   MALBEC \t"), "alamos malbec");
    }

    #[test]
    fn normalize_unifies_nfc_and_nfd() {
        assert_eq!(normalize("Seleção"), normalize("Selec\u{327}a\u{303}o"));
    }

    #[test]
    fn fold_accents_drops_diacritics_and_keeps_the_rest() {
        assert_eq!(fold_accents("  Vinho CARMÉNÈRE "), "vinho carmenere");
        assert_eq!(fold_accents("Carme\u{301}ne\u{300}re"), "carmenere");
        assert_eq!(fold_accents("Rótulo de Ação"), "rotulo de acao");
        assert_eq!(fold_accents("d.v. catena"), "d.v. catena");
        for apostrophe in ['\u{2019}', '\u{2018}', '\u{2bc}', '\u{b4}', '`'] {
            let text = format!("Bodega D{apostrophe}Alamo");
            assert_eq!(fold_accents(&text), "bodega d'alamo", "{text}");
        }
        assert_eq!(fold_accents("d'alamo"), "d'alamo");
    }

    #[test]
    fn char_len_counts_scalars_after_nfc() {
        assert_eq!(char_len("Angélica"), 8);
        assert_eq!(char_len("Ange\u{301}lica"), 8);
    }

    #[test]
    fn contains_word_sequence_is_contiguous_and_word_bounded() {
        assert!(contains_word_sequence(
            "alamos malbec review",
            "malbec review"
        ));
        assert!(!contains_word_sequence(
            "alamos malbec review",
            "malbec alamos"
        ));
        assert!(!contains_word_sequence("alamosa malbec", "alamos"));
        assert!(contains_word_sequence("a b c", "a b c"));
    }
}
