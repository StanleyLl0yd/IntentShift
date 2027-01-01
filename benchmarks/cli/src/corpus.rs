use super::{apply_decision, replay_words, wilson};
use intentshift_core::layout::{self, Direction};
use intentshift_core::smart::{self, ManualInput, SmartInput};
use intentshift_core::types::{LayoutId, Mode};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
struct Counts {
    sentences: usize,
    exact: usize,
    untouched: usize,
    clean_changed: usize,
    total: usize,
    fixed: usize,
    partial: usize,
    missed: usize,
    false_positives: usize,
    punctuation_changes: usize,
    misses: BTreeMap<String, usize>,
}

fn rate(count: usize, total: usize) -> Value {
    let (fraction, low, high) = wilson(count, total);
    json!({"count": count, "total": total, "fraction": fraction, "wilson95": [low, high]})
}

impl Counts {
    fn report(self, vocabulary: &HashSet<&str>) -> Value {
        let n = self.total;
        let mut misses: Vec<_> = self.misses.into_iter().collect();
        misses.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let absent: Vec<_> = misses
            .iter()
            .filter(|(word, _)| !vocabulary.contains(word.as_str()))
            .take(30)
            .cloned()
            .collect();
        misses.truncate(30);
        json!({
            "sentence": {
                "corrected": rate(self.exact, self.sentences),
                "mixed": rate(self.sentences - self.exact - self.untouched, self.sentences),
                "unchanged": rate(self.untouched, self.sentences),
                "false_positives": rate(self.clean_changed, self.sentences),
            },
            "corrected": rate(self.fixed, n),
            "partial": rate(self.partial, n),
            "unchanged": rate(self.missed, n),
            "other": rate(n - self.fixed - self.partial - self.missed, n),
            "precision_on_changed": rate(self.fixed, n - self.missed),
            "false_positives": rate(self.false_positives, n),
            "clean_nonletter_edits": self.punctuation_changes,
            "top_unchanged": misses,
            "top_absent": absent,
        })
    }

    fn score(&mut self, text: &str, wrong: &str, result: &str, clean: &str) -> Result<(), String> {
        let source: Vec<_> = text.chars().collect();
        let input: Vec<_> = wrong.chars().collect();
        let output: Vec<_> = result.chars().collect();
        let control: Vec<_> = clean.chars().collect();
        let n = source.len();
        if input.len() != n || output.len() != n || control.len() != n {
            return Err("layout conversion changed character count".into());
        }
        self.sentences += 1;
        self.exact += usize::from(result == text);
        self.untouched += usize::from(result == wrong && result != text);
        self.clean_changed += usize::from(clean != text);
        let mut i = 0;
        while i < n {
            if !source[i].is_alphabetic() {
                self.punctuation_changes += usize::from(source[i] != control[i]);
                i += 1;
                continue;
            }
            let start = i;
            let mut letters = 0;
            let mut restored = 0;
            while i < n {
                if source[i].is_alphabetic() {
                    letters += 1;
                    restored += usize::from(source[i] == output[i]);
                } else if !matches!(source[i], '\'' | '’' | '-')
                    || i + 1 == n
                    || !source[i + 1].is_alphabetic()
                {
                    break;
                }
                i += 1;
            }
            self.total += 1;
            self.false_positives += usize::from(source[start..i] != control[start..i]);
            if source[start..i] == output[start..i] {
                self.fixed += 1;
            } else if input[start..i] == output[start..i] {
                self.missed += 1;
                let key = source[start..i].iter().collect::<String>().to_lowercase();
                *self.misses.entry(key).or_default() += 1;
            } else if restored > 0 && restored < letters {
                self.partial += 1;
            }
        }
        Ok(())
    }
}

fn evaluate(text: &str, layout: LayoutId) -> Result<[String; 3], String> {
    let phrase = smart::decide(&SmartInput {
        fragment: text,
        active_range: None,
        current_layout: layout,
        mode: Mode::Automatic,
    });
    let manual = smart::decide_manual(&ManualInput {
        fragment: text,
        target_range: None,
        cursor_utf16: text.encode_utf16().count(),
        selection_utf16: None,
        current_layout: layout,
    });
    let online = replay_words(text, layout, &mut Vec::new())?;
    Ok([
        apply_decision(text, &phrase)?,
        apply_decision(text, &manual)?,
        apply_decision(text, &online)?,
    ])
}

fn distort(text: &str, direction: Direction) -> String {
    layout::convert(text, direction)
}

fn measure(
    data: &str,
    target: LayoutId,
    typed: LayoutId,
    direction: Direction,
) -> Result<Value, String> {
    let mut counts: [Counts; 3] = Default::default();
    let mut unchanged_ids = Vec::new();
    let mut online_false_ids = Vec::new();
    let mut mixed_ids = BTreeMap::new();
    let mut mixed_causes = BTreeMap::<&str, usize>::new();
    let mut terminal_misses = 0;
    let mut only_punctuation = 0;
    let mut ids = HashSet::new();
    let mut sentences = HashSet::new();
    for row in data.lines() {
        let (id, text) = row.split_once('\t').ok_or("missing sentence ID")?;
        if !ids.insert(id) || !sentences.insert(text.to_lowercase()) {
            return Err("duplicate corpus row".into());
        }
        let wrong = distort(text, direction);
        let results = evaluate(&wrong, typed)?;
        let online = &results[2];
        if target == LayoutId::RuJcuken && online != text && online != &wrong {
            let full = format!("{wrong} ");
            let once = smart::decide_online_prefix(&full, typed, Mode::Automatic);
            let restored = apply_decision(&full, &once)?;
            let cause = if restored.trim_end() == text {
                "early_edits"
            } else if wrong.ends_with('!') {
                "exclamation"
            } else if wrong.contains(". ") || wrong.contains("? ") {
                "ambiguous_boundary"
            } else if results[0] == text {
                "completion_guard"
            } else {
                "no_phrase_support"
            };
            mixed_ids.insert(id, cause);
            *mixed_causes.entry(cause).or_default() += 1;
        }
        terminal_misses += usize::from(
            text.ends_with(['.', '?', '!'])
                && online.chars().next_back() != text.chars().next_back(),
        );
        if online != text
            && text
                .chars()
                .zip(online.chars())
                .all(|(a, b)| !a.is_alphabetic() || a == b)
        {
            only_punctuation += 1;
        }
        let clean = evaluate(text, target)?;
        if online == &wrong {
            unchanged_ids.push(id);
        }
        if clean[2] != text {
            online_false_ids.push(id);
        }
        for (i, counter) in counts.iter_mut().enumerate() {
            counter.score(text, &wrong, &results[i], &clean[i])?;
        }
    }
    if ids.len() != 1000 {
        return Err("incomplete corpus".into());
    }
    let dictionary = if target == LayoutId::RuJcuken {
        super::RU_SRC
    } else {
        super::EN_SRC
    };
    let vocabulary = dictionary.lines().collect();
    let [phrase, manual, online] = counts;
    Ok(json!({
        "sentences": ids.len(),
        "online_unchanged_ids": unchanged_ids,
        "online_false_ids": online_false_ids,
        "online_mixed_ids": mixed_ids,
        "online_mixed_causes": mixed_causes,
        "online_terminal_misses": terminal_misses,
        "online_only_punctuation": only_punctuation,
        "phrase": phrase.report(&vocabulary),
        "manual": manual.report(&vocabulary),
        "online": online.report(&vocabulary),
    }))
}

fn chat<'a>(data: &'a str, seen: &mut HashSet<&'a str>) -> Result<Value, String> {
    let mut rows = Vec::new();
    for row in data.lines() {
        let (lang, text) = row.split_once('\t').ok_or("invalid chat row")?;
        if !seen.insert(text) || text.split_whitespace().count() < 2 {
            return Err("invalid chat phrase".into());
        }
        let ru = LayoutId::RuJcuken;
        let en = LayoutId::UsQwerty;
        let (target, typed, direction) = match lang {
            "ru" => (ru, en, Direction::RuToEn),
            "en" => (en, ru, Direction::UsToRu),
            _ => return Err("unknown chat language".into()),
        };
        let wrong = distort(text, direction);
        let answers = evaluate(&wrong, typed)?;
        let controls = evaluate(text, target)?;
        rows.push(json!({
            "lang": lang, "exact": answers.map(|s| s == text),
            "changed": controls.map(|s| s != text)
        }));
    }
    Ok(json!(rows))
}

fn clean(data: &str) -> Result<Value, String> {
    let mut rows = json!({});
    let mut seen = HashSet::new();
    for (index, row) in data.lines().enumerate() {
        let mut fields = row.splitn(3, '\t');
        let lang = fields.next().ok_or("missing language")?;
        let category = fields.next().ok_or("missing category")?;
        let text = fields.next().ok_or("missing control")?;
        if text.is_empty() || !seen.insert(text) {
            return Err("invalid clean row".into());
        }
        let layout = match lang {
            "ru" => LayoutId::RuJcuken,
            "en" => LayoutId::UsQwerty,
            _ => return Err("unknown language".into()),
        };
        let outputs = evaluate(text, layout)?;
        rows[index.to_string()] = json!({
            "lang": lang, "category": category, "changed": outputs.map(|s| s != text)
        });
    }
    Ok(rows)
}

pub(super) fn run() -> Result<(), String> {
    let ru = LayoutId::RuJcuken;
    let en = LayoutId::UsQwerty;
    let russian = measure(
        include_str!("../../corpus/rus.tsv"),
        ru,
        en,
        Direction::RuToEn,
    )?;
    let english = measure(
        include_str!("../../corpus/eng.tsv"),
        en,
        ru,
        Direction::UsToRu,
    )?;
    let mut probes = Vec::new();
    for word in ["хочу", "хотим", "буферы"] {
        let input = distort(word, Direction::RuToEn);
        let [phrase, manual, online] = evaluate(&input, en)?;
        probes.push(json!({
            "word": word, "input": input, "phrase": phrase, "manual": manual, "online": online,
        }));
    }
    let mut pairs = String::new();
    for prefix in ["щас", "ща"] {
        for verb in [
            "гляну",
            "приду",
            "буду",
            "иду",
            "проверю",
            "отвечу",
            "напишу",
            "посмотрю",
            "вернусь",
            "скажу",
        ] {
            pairs.push_str(&format!("ru\t{prefix} {verb}\n"));
        }
    }
    let mut commands = String::new();
    for command in [
        "ls", "cp", "mv", "rm", "cd", "du", "df", "ps", "wc", "ln", "sh", "vi", "cat", "git", "pwd",
        "sed", "awk", "ssh", "tar", "cut", "env", "man", "top", "tee",
    ] {
        for arg in ["ghbd.", "ghjdth.", "gjcvjnh.", "data.", "test.", "file."] {
            commands.push_str(&format!("en\t{command} {arg}\n"));
        }
    }
    let mut chat_seen = HashSet::new();
    let report = json!({
        "git_sha": super::git_sha(),
        "data": super::DATA_VERSION,
        "corpus": "tatoeba-cc0-v1",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "ru": russian,
        "en": english,
        "pairs": chat(&pairs, &mut HashSet::new())?,
        "commands": chat(&commands, &mut HashSet::new())?,
        "yet": chat("en\tnot yet\nen\tyes yet\n", &mut HashSet::new())?,
        "chat": chat(include_str!("../../corpus/chat.tsv"), &mut chat_seen)?,
        "chat_reserve": chat(include_str!("../../corpus/chat_reserve.tsv"), &mut chat_seen)?,
        "clean": clean(include_str!("../../corpus/clean.tsv"))?,
        "reserve": clean(include_str!("../../corpus/reserve.tsv"))?,
        "probes_excluded": probes,
    });
    println!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_punctuation() {
        assert_eq!(distort("я, ты.?", Direction::RuToEn), "z? ns/&");
        assert_eq!(distort("a, b.?", Direction::UsToRu), "фб ию,");
    }

    #[test]
    fn score_sentences_including_punctuation() -> Result<(), String> {
        let mut c = Counts::default();
        for output in ["он.", "jy.", "он/", "jн."] {
            c.score("он.", "jy.", output, "он!")?;
        }
        let r = c.report(&HashSet::new());
        assert_eq!(r["sentence"]["corrected"]["count"], 1);
        assert_eq!(r["sentence"]["unchanged"]["count"], 1);
        assert_eq!(r["sentence"]["mixed"]["count"], 2);
        assert_eq!(r["sentence"]["false_positives"]["count"], 4);
        Ok(())
    }

    #[test]
    fn score_original_word_boundaries_and_partial_edits() -> Result<(), String> {
        let mut c = Counts::default();
        c.score(
            "Я хочу хлеб!",
            "Z [jxe [kt,!",
            "Я хочу [ле,!",
            "Я хочу хлеб!",
        )?;
        assert_eq!((c.total, c.fixed, c.partial, c.missed), (3, 2, 1, 0));
        c.score("I'm here.", "Ш'ь руку.", "Ш'ь here.", "I'm руку.")?;
        assert_eq!(
            (c.total, c.fixed, c.missed, c.false_positives),
            (5, 3, 1, 1)
        );
        assert!(c.score("a", "ф", "", "a").is_err());
        Ok(())
    }
}
