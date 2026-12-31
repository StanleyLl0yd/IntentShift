use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

const EN_SRC: &str = include_str!("../../../dictionaries/en_common.txt");
const RU_SRC: &str = include_str!("../../../dictionaries/ru_common.txt");
const TECH_SRC: &str = include_str!("../../../dictionaries/tech_terms.txt");

struct Tables {
    en_list: Vec<&'static str>,
    ru_list: Vec<&'static str>,
    en_set: HashSet<&'static str>,
    ru_set: HashSet<Cow<'static, str>>,
    tech_set: HashSet<String>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let en_list: Vec<&'static str> = EN_SRC
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let ru_list: Vec<&'static str> = RU_SRC
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let tech_list: Vec<&'static str> = TECH_SRC
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let en_set = en_list.iter().copied().collect();
        let ru_set = ru_list.iter().copied().map(ru_key).collect();
        let tech_set = tech_list.iter().map(|t| t.to_lowercase()).collect();
        Tables {
            en_list,
            ru_list,
            en_set,
            ru_set,
            tech_set,
        }
    })
}

pub fn en_words() -> &'static [&'static str] {
    &tables().en_list
}

pub fn ru_words() -> &'static [&'static str] {
    &tables().ru_list
}

pub fn is_en(word_lower: &str) -> bool {
    tables().en_set.contains(word_lower)
}

fn ru_key(word: &str) -> Cow<'_, str> {
    if word.contains('ё') {
        Cow::Owned(word.replace('ё', "е"))
    } else {
        Cow::Borrowed(word)
    }
}

pub fn is_ru(word_lower: &str) -> bool {
    tables().ru_set.contains(ru_key(word_lower).as_ref())
}

/// Case-insensitive technical term lookup (single token or space-joined phrase).
pub fn is_tech(phrase_lower: &str) -> bool {
    tables().tech_set.contains(phrase_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_keys_ignore_diaeresis() {
        assert_eq!(ru_key("ёлка"), ru_key("елка"));
        assert!(is_ru("всё") && is_ru("все"));
        assert!(is_ru("ещё") && is_ru("еще"));
    }
}
