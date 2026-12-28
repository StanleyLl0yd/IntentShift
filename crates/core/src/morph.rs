use crate::dict;
use crate::types::Language;

const EN_SUFFIXES: &[&str] = &[
    "ing", "est", "ies", "ied", "ely", "ed", "es", "er", "ly", "s",
];

const RU_SUFFIXES: &[&str] = &[
    "ться", "тся", "ого", "его", "ому", "ему", "ыми", "ими", "ами", "ями", "ешь", "ишь", "ете",
    "ите", "ах", "ях", "ов", "ев", "ей", "ий", "ый", "ой", "ая", "яя", "ое", "ее", "ые", "ие",
    "ую", "юю", "ем", "им", "ом", "ых", "их", "ам", "ям", "ет", "ют", "ит", "ят", "ла", "ли", "ло",
    "ал", "ил", "ел", "я", "а", "о", "е", "ы", "и", "у", "ю", "ь", "й", "м", "х",
];

/// Dictionary/morphological evidence for a lowercase word. Strength 1.0 is an exact
/// dictionary hit; stem-based matches are weaker so real words always win.
pub fn lookup(lang: Language, word_lower: &str) -> Option<f64> {
    if word_lower.chars().count() < 2 {
        if lang == Language::Ru {
            match word_lower {
                "я" | "и" | "в" | "с" | "к" | "о" | "у" | "а" => return Some(1.0),
                _ => return None,
            }
        }
        return None;
    }
    match lang {
        Language::En => {
            if dict::is_en(word_lower) {
                return Some(1.0);
            }
            lookup_en_morph(word_lower)
        }
        Language::Ru => {
            if dict::is_ru(word_lower) {
                return Some(1.0);
            }
            lookup_ru_morph(word_lower)
        }
    }
}

fn lookup_en_morph(word: &str) -> Option<f64> {
    if !word.is_ascii() {
        return None;
    }
    for suffix in EN_SUFFIXES {
        if !word.ends_with(suffix) || word.len() <= suffix.len() + 1 {
            continue;
        }
        let stem = &word[..word.len() - suffix.len()];
        if stem.chars().count() < 3 {
            continue;
        }
        let mut candidates: Vec<String> = vec![stem.to_owned()];
        if *suffix == "ies" || *suffix == "ied" {
            candidates.push(format!("{}y", &word[..word.len() - 3]));
        }
        if *suffix == "ing" || *suffix == "ed" {
            candidates.push(format!("{stem}e"));
        }
        if *suffix == "es" || *suffix == "s" {
            // "es" can attach to a word ending in s (e.g. "closes" -> "close").
            if word.len() > suffix.len() + 1 {
                candidates.push(word[..word.len() - 1].to_owned());
            }
        }
        if *suffix == "ly" && word.len() > 4 {
            candidates.push(format!("{stem}e"));
        }
        for cand in candidates {
            if cand.chars().count() >= 3 && dict::is_en(&cand) {
                let score = 0.62 + 0.04 * (suffix.len().min(4) as f64);
                return Some(score.min(0.82f64));
            }
        }
    }
    None
}

fn lookup_ru_morph(word: &str) -> Option<f64> {
    for suffix in RU_SUFFIXES {
        let Some(stem) = word.strip_suffix(suffix) else {
            continue;
        };
        if stem.chars().count() < 3 {
            continue;
        }
        if dict::is_ru(stem) {
            let score = 0.60 + 0.05 * (suffix.chars().count().min(3) as f64);
            return Some(score.min(0.85));
        }
        // Some verbs drop a suffix vowel before the ending (e.g. "проверяет" -> "проверя").
        if suffix.len() >= 2
            && let Some(alt) = stem.strip_suffix('а')
            && alt.chars().count() >= 3
            && dict::is_ru(alt)
        {
            return Some(0.62);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_beats_morph() {
        assert_eq!(lookup(Language::En, "hello"), Some(1.0));
        assert_eq!(lookup(Language::Ru, "привет"), Some(1.0));
    }

    #[test]
    fn morph_russian_forms() {
        assert!(lookup(Language::Ru, "сервере").is_some());
        assert!(lookup(Language::Ru, "настройками").is_some());
        assert!(lookup(Language::Ru, "проверь").is_some());
    }

    #[test]
    fn morph_english_forms() {
        assert!(lookup(Language::En, "servers").is_some());
        assert!(lookup(Language::En, "making").is_some());
        assert!(lookup(Language::En, "updated").is_some());
    }

    #[test]
    fn nonsense_not_matched() {
        assert!(lookup(Language::En, "ghbdtn").is_none());
        assert!(lookup(Language::Ru, "руддщ").is_none());
    }
}
