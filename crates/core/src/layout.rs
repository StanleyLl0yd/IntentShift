use crate::types::LayoutId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    UsToRu,
    RuToEn,
}

/// Pairs (US QWERTY char, RU JCUKEN char) for non-identity keys.
/// Both directions are derived from this table; it is a bijection between the
/// US-side alphabet and the RU-side alphabet (sets may overlap in ASCII punctuation
/// characters, but each direction has a single well-defined mapping per char).
const PAIRS: &[(char, char)] = &[
    // Lowercase letters.
    ('q', 'й'),
    ('w', 'ц'),
    ('e', 'у'),
    ('r', 'к'),
    ('t', 'е'),
    ('y', 'н'),
    ('u', 'г'),
    ('i', 'ш'),
    ('o', 'щ'),
    ('p', 'з'),
    ('a', 'ф'),
    ('s', 'ы'),
    ('d', 'в'),
    ('f', 'а'),
    ('g', 'п'),
    ('h', 'р'),
    ('j', 'о'),
    ('k', 'л'),
    ('l', 'д'),
    ('z', 'я'),
    ('x', 'ч'),
    ('c', 'с'),
    ('v', 'м'),
    ('b', 'и'),
    ('n', 'т'),
    ('m', 'ь'),
    // Uppercase letters.
    ('Q', 'Й'),
    ('W', 'Ц'),
    ('E', 'У'),
    ('R', 'К'),
    ('T', 'Е'),
    ('Y', 'Н'),
    ('U', 'Г'),
    ('I', 'Ш'),
    ('O', 'Щ'),
    ('P', 'З'),
    ('A', 'Ф'),
    ('S', 'Ы'),
    ('D', 'В'),
    ('F', 'А'),
    ('G', 'П'),
    ('H', 'Р'),
    ('J', 'О'),
    ('K', 'Л'),
    ('L', 'Д'),
    ('Z', 'Я'),
    ('X', 'Ч'),
    ('C', 'С'),
    ('V', 'М'),
    ('B', 'И'),
    ('N', 'Т'),
    ('M', 'Ь'),
    // Brackets and punctuation.
    ('[', 'х'),
    ('{', 'Х'),
    (']', 'ъ'),
    ('}', 'Ъ'),
    ('`', 'ё'),
    ('~', 'Ё'),
    ('@', '"'),
    ('#', '№'),
    ('$', ';'),
    ('^', ':'),
    ('&', '?'),
    (';', 'ж'),
    (':', 'Ж'),
    ('\'', 'э'),
    ('"', 'Э'),
    (',', 'б'),
    ('<', 'Б'),
    ('.', 'ю'),
    ('>', 'Ю'),
    ('/', '.'),
    ('?', ','),
    ('|', '/'),
    // Identity keys that are physically identical in both layouts.
    ('\\', '\\'),
    (' ', ' '),
    ('0', '0'),
    ('1', '1'),
    ('2', '2'),
    ('3', '3'),
    ('4', '4'),
    ('5', '5'),
    ('6', '6'),
    ('7', '7'),
    ('8', '8'),
    ('9', '9'),
    ('-', '-'),
    ('_', '_'),
    ('=', '='),
    ('+', '+'),
    ('(', '('),
    (')', ')'),
    ('*', '*'),
    ('!', '!'),
    ('%', '%'),
];

/// Convert text positionally between US QWERTY and RU JCUKEN.
/// Characters outside the layout map are preserved unchanged.
pub fn convert(text: &str, direction: Direction) -> String {
    text.chars()
        .map(|c| map_char(c, direction).unwrap_or(c))
        .collect()
}

pub fn map_char(ch: char, direction: Direction) -> Option<char> {
    match direction {
        Direction::UsToRu => PAIRS
            .iter()
            .find(|(us, _)| *us == ch)
            .map(|(_, ru)| *ru),
        Direction::RuToEn => PAIRS
            .iter()
            .find(|(_, ru)| *ru == ch)
            .map(|(us, _)| *us),
    }
}

pub fn detect_dominant_script(text: &str) -> Option<LayoutId> {
    let mut ru = 0usize;
    let mut en = 0usize;
    for c in text.chars() {
        if matches!(c, '\u{0400}'..='\u{052F}' | '\u{2DE0}'..='\u{2DFF}' | '\u{A640}'..='\u{A69F}')
        {
            ru += 1;
        } else if c.is_ascii_alphabetic() {
            en += 1;
        }
    }
    if ru == 0 && en == 0 {
        None
    } else if ru >= en {
        Some(LayoutId::RuJcuken)
    } else {
        Some(LayoutId::UsQwerty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn converts_known_examples() {
        assert_eq!(convert("Ghbdtn", Direction::UsToRu), "Привет");
        assert_eq!(convert("GHBDTN", Direction::UsToRu), "ПРИВЕТ");
        assert_eq!(convert("руддщ", Direction::RuToEn), "hello");
        assert_eq!(convert("щл", Direction::RuToEn), "ok");
        assert_eq!(
            convert("ghjdthm ljcneg", Direction::UsToRu),
            "проверь доступ"
        );
        assert_eq!(convert("yf cthdtht", Direction::UsToRu), "на сервере");
    }

    #[test]
    fn preserves_non_mapped_chars() {
        let ru_text = "Привет мир! 😀 你好";
        assert_eq!(convert(ru_text, Direction::UsToRu), ru_text);
        let en_text = "Hello world! 😀 你好";
        assert_eq!(convert(en_text, Direction::RuToEn), en_text);
        let ctrl = "a\nb\tc";
        assert_eq!(convert(ctrl, Direction::UsToRu), "ф\nи\tс");
    }

    #[test]
    fn table_is_bijective() {
        let mut us_seen = std::collections::HashSet::new();
        let mut ru_seen = std::collections::HashSet::new();
        for (us, ru) in PAIRS {
            assert!(us_seen.insert(*us), "duplicate us char {us}");
            assert!(ru_seen.insert(*ru), "duplicate ru char {ru}");
        }
        for (us, ru) in PAIRS {
            assert_eq!(map_char(*us, Direction::UsToRu), Some(*ru));
            assert_eq!(map_char(*ru, Direction::RuToEn), Some(*us));
            assert_eq!(convert(&us.to_string(), Direction::UsToRu), ru.to_string());
            assert_eq!(convert(&ru.to_string(), Direction::RuToEn), us.to_string());
        }
    }

    #[test]
    fn roundtrip_all_mapped_chars() {
        for (us, ru) in PAIRS {
            let to_ru = convert(&us.to_string(), Direction::UsToRu);
            assert_eq!(to_ru, ru.to_string());
            assert_eq!(convert(&to_ru, Direction::RuToEn), us.to_string());
            let to_en = convert(&ru.to_string(), Direction::RuToEn);
            assert_eq!(to_en, us.to_string());
            assert_eq!(convert(&to_en, Direction::UsToRu), ru.to_string());
        }
    }

    #[test]
    fn all_cyrillic_letters_reachable_and_roundtrip() {
        for ch in ('а'..='я').chain(['ё']) {
            let Some(us) = map_char(ch, Direction::RuToEn) else {
                panic!("cyrillic letter {ch} not mapped");
            };
            assert!(us.is_ascii(), "{ch} must map to ASCII, got {us}");
            assert_eq!(convert(&us.to_string(), Direction::UsToRu), ch.to_string());
        }
    }

    #[test]
    fn all_printable_ascii_roundtrip() {
        for code in 0x20u8..=0x7E {
            let ch = char::from(code);
            let Some(mapped) = map_char(ch, Direction::UsToRu) else {
                panic!("printable ascii {code:#x} not mapped");
            };
            let ru = convert(&ch.to_string(), Direction::UsToRu);
            assert_eq!(ru, mapped.to_string(), "UsToRu mismatch for {ch:?}");
            assert_eq!(
                convert(&ru, Direction::RuToEn),
                ch.to_string(),
                "RuToEn roundtrip mismatch for {ch:?}"
            );
        }
    }

    proptest::proptest! {
        #[test]
        fn prop_roundtrip_ascii(s in "[\\x20-\\x7e]{0,40}") {
            let ru = convert(&s, Direction::UsToRu);
            let back = convert(&ru, Direction::RuToEn);
            // Only chars present in the US side of the table round-trip.
            let mapped: String = s.chars().filter(|c| map_char(*c, Direction::UsToRu).is_some()).collect();
            prop_assert_eq!(back, mapped);
        }

        #[test]
        fn prop_roundtrip_non_ascii_preserved(s in "[\\u{0400}-\\u{04FF}]{1,20}") {
            let en = convert(&s, Direction::RuToEn);
            // Convert back only chars that were mapped; Cyrillic in RuToEn source maps out.
            let ru = convert(&en, Direction::UsToRu);
            prop_assert_eq!(ru, s);
        }
    }
}
