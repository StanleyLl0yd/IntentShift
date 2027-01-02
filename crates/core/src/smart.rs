use crate::dict;
use crate::layout::{self, Direction};
use crate::morph;
use crate::ngrams;
use crate::protect::{self, ProtectedSpan};
use crate::types::{
    Decision, Language, LayoutId, Mode, NextLayout, Range, ReasonCode, utf16_to_utf8_index,
};

#[derive(Debug, Clone, Copy)]
pub struct SmartInput<'a> {
    pub fragment: &'a str,
    pub active_range: Option<Range>,
    pub current_layout: LayoutId,
    pub mode: crate::types::Mode,
}

#[derive(Debug, Clone, Copy)]
pub struct ManualInput<'a> {
    pub fragment: &'a str,
    pub target_range: Option<Range>,
    pub cursor_utf16: usize,
    pub selection_utf16: Option<crate::types::Utf16Range>,
    pub current_layout: LayoutId,
}

const NGRAM_MARGIN_AUTO: f64 = 0.80;
const NGRAM_MARGIN_MANUAL: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
    Other,
    Neutral,
}

#[derive(Debug, Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    script: Script,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Immediate,
    ShortSupport,
    ConflictSupport,
}

#[derive(Debug, Clone, Copy)]
struct ConvertInfo {
    dir: Direction,
    conf: f32,
    reason: ReasonCode,
    gate: Gate,
}

#[derive(Debug, Clone, Copy)]
struct Proposal {
    convert: Option<ConvertInfo>,
    keep_reason: ReasonCode,
}

impl Proposal {
    fn keep(reason: ReasonCode) -> Self {
        Self {
            convert: None,
            keep_reason: reason,
        }
    }
}

pub fn decide(input: &SmartInput<'_>) -> Decision {
    if input.mode == Mode::Manual {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    if input.fragment.is_empty() {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    let (slice, base) = match input.active_range {
        Some(r) => {
            let Some(slice) = r.slice(input.fragment) else {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            };
            (slice, r.start)
        }
        None => (input.fragment, 0),
    };
    if slice.is_empty() {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    let spans = protect::detect_protected(input.fragment);
    let planner = Planner {
        base,
        spans: &spans,
        mode: input.mode,
        manual: false,
        online: false,
        tentative_last: false,
    };
    planner.run(slice)
}

pub fn decide_manual(input: &ManualInput<'_>) -> Decision {
    if input.fragment.is_empty() {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    let Some((start, end)) = manual_scope(input) else {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    };
    let Some(slice) = input.fragment.get(start..end) else {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    };
    if slice.is_empty() {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    let spans = protect::detect_protected(input.fragment);
    let planner = Planner {
        base: start,
        spans: &spans,
        mode: Mode::Automatic,
        manual: true,
        online: false,
        tentative_last: false,
    };
    planner.run(slice)
}

pub fn decide_online_prefix(prefix: &str, current_layout: LayoutId, mode: Mode) -> Decision {
    let _ = current_layout;
    if mode == Mode::Manual || prefix.is_empty() {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    }
    let tentative_last = !prefix.chars().last().is_some_and(|c| c.is_whitespace());
    let line = prefix.rsplit(['\n', '\r']).next().unwrap_or_default();
    if line.split_whitespace().any(|word| word == "=") {
        return Decision::keep(ReasonCode::ProtectedFragment, 0.0);
    }
    let spans = protect::detect_protected(prefix);
    let planner = Planner {
        base: 0,
        spans: &spans,
        mode,
        manual: false,
        online: true,
        tentative_last,
    };
    planner.run(prefix)
}

fn has_russian_vowel(word: &str) -> bool {
    word.contains(['а', 'е', 'ё', 'и', 'о', 'у', 'ы', 'э', 'ю', 'я'])
}

fn ambiguous_command(slice: &str) -> bool {
    let Some((head, arg)) = slice.trim().split_once(' ') else {
        return false;
    };
    let Some(stem) = arg.strip_suffix('.') else {
        return false;
    };
    if !(2..=3).contains(&head.len())
        || !head.bytes().all(|b| b.is_ascii_alphabetic())
        || !stem.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return false;
    }
    let mapped = layout::convert(head, Direction::UsToRu).to_lowercase();
    if dict::is_ru(&mapped) {
        return false;
    }
    // A final period alone cannot disambiguate a short command and its argument.
    let mut letters = mapped.chars();
    let vowels = "аеёиоуыэюя";
    let syllable = letters.next().is_some_and(|c| !vowels.contains(c))
        && letters.next().is_some_and(|c| vowels.contains(c));
    !syllable || !head.contains(['a', 'e', 'i', 'o', 'u', 'y']) || !inflected_pair(head, arg)
}

fn inflected_pair(left: &str, right: &str) -> bool {
    if left.len() < 2
        || !left.bytes().all(|b| b.is_ascii_lowercase())
        || (dict::is_en(left) && left.len() != 2)
        || right.len() < 4
        || right.matches([',', '.', ';']).count() > 1
        || !right
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b",.;".contains(&b))
    {
        return false;
    }
    let stem = right.trim_matches([',', '.', ';']);
    if stem.len() < 3 || dict::is_en(stem) || dict::is_tech(stem) {
        return false;
    }
    let verb = layout::convert(right, Direction::UsToRu);
    if let Some(bare) = right.strip_suffix('.') {
        // A real sentence stop must not inflate evidence against the source word.
        let margin = ngrams::score(Language::Ru, &verb) - ngrams::score(Language::En, bare);
        if dict::is_ru(&layout::convert(bare, Direction::UsToRu))
            || (!dict::is_ru(&verb) && margin < 3.0 * NGRAM_MARGIN_AUTO)
        {
            return false;
        }
    }
    if !(verb.ends_with(['у', 'ю']) || verb.ends_with("усь") || verb.ends_with("юсь"))
        || !ngrams::unseen_english_pair(right)
        || ngrams::score(Language::Ru, &verb) - ngrams::score(Language::En, right)
            < NGRAM_MARGIN_AUTO
    {
        return false;
    }
    let first = layout::convert(left, Direction::UsToRu);
    has_russian_vowel(&first)
        && (left.len() <= 3
            || ngrams::score(Language::Ru, &first) - ngrams::score(Language::En, left)
                >= NGRAM_MARGIN_AUTO)
}

fn supported_pair(slice: &str, online: bool) -> bool {
    let Some((left, right)) = slice.trim().split_once(' ') else {
        return false;
    };
    if online && right.starts_with(',') && script_of(left) == Script::Cyrillic {
        return inflected_pair(&layout::convert(left, Direction::RuToEn), right);
    }
    if inflected_pair(left, right) {
        return true;
    }
    let mut strong = false;
    for word in [left, right] {
        if word.len() < 2 || !word.bytes().all(|b| b.is_ascii_lowercase()) || dict::is_en(word) {
            return false;
        }
        let target = layout::convert(word, Direction::UsToRu);
        if !has_russian_vowel(&target) {
            return false;
        }
        if word.len() >= 5
            && word
                .split(['a', 'e', 'i', 'o', 'u', 'y'])
                .any(|s| s.len() >= 4)
            && ngrams::score(Language::Ru, &target) - ngrams::score(Language::En, word)
                >= NGRAM_MARGIN_AUTO
        {
            strong = true;
        }
    }
    strong
}

fn completed_russian(prefix: &str, spans: &[ProtectedSpan]) -> Option<Decision> {
    let end = prefix.trim_end();
    if !end.ends_with(['/', '&', '!']) {
        return None;
    }
    let start = end[..end.len() - 1]
        .rfind(['\n', '\r', '!'])
        .map_or(0, |i| i + 1);
    let line = end[start..].trim_start();
    if line.len() > 512 || line.contains("/ ") {
        return None;
    }
    let start = line
        .char_indices()
        .rev()
        .find(|&(i, c)| {
            if !matches!(c, '.' | '?') || !line[i + 1..].starts_with(char::is_whitespace) {
                return false;
            }
            let left = line[..i].split_whitespace().next_back().unwrap_or("");
            if !left.is_ascii() || dict::is_en(&left.to_ascii_lowercase()) {
                return true;
            }
            if c == '.' {
                let source = left.to_ascii_lowercase();
                let stem = layout::convert(&source, Direction::UsToRu);
                let full = format!("{stem}ю");
                if dict::is_ru(&full) {
                    return false;
                }
                return source.len() < 3
                    || dict::is_ru(&stem)
                    || dict::is_tech(&source)
                    || !has_russian_vowel(&stem)
                    || ngrams::score(Language::Ru, &full) - ngrams::score(Language::En, &source)
                        < NGRAM_MARGIN_AUTO;
            }
            let continuation = left.bytes().all(|b| b.is_ascii_lowercase())
                && line[i + 1..]
                    .trim_start()
                    .starts_with(|c: char| matches!(c, 'а'..='я' | 'ё'));
            !continuation && !physical_comma(line, i)
        })
        .map_or(0, |(i, _)| i + 1);
    let line = line[start..].trim_start();
    let range = Range {
        start: end.len() - line.len(),
        end: end.len(),
    };
    if protect::overlaps_protected(range, spans) {
        return None;
    }
    // Recover keys for words already corrected by previous prefix decisions.
    let mut keys = String::with_capacity(line.len());
    for c in line.chars() {
        if c.is_ascii() || matches!(c, '—' | '–') {
            keys.push(c);
        } else {
            keys.push(layout::map_char(c, Direction::RuToEn)?);
        }
    }
    let last = keys[..keys.len() - 1].split_whitespace().next_back()?;
    if last.len() < 2 || !line.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let tail = &line[..line.len() - 1];
    let known = dict::is_ru(&layout::convert(last, Direction::UsToRu).to_lowercase());
    let support = tail.split_whitespace().filter(|w| dict::is_ru(w)).count();
    if keys.ends_with('!') {
        // Unlike physical period and question keys, ! supplies no layout evidence.
        let direct = tail.split_whitespace().any(|w| {
            let word = w.trim_end_matches('?').to_ascii_lowercase();
            word.is_ascii()
                && word.len() > 1
                && !dict::is_en(&word)
                && dict::is_ru(&layout::convert(&word, Direction::UsToRu))
        });
        let source = last.to_ascii_lowercase();
        let target = layout::convert(&source, Direction::UsToRu);
        let margin = ngrams::score(Language::Ru, &target) - ngrams::score(Language::En, &source);
        if !direct && (support < 2 || (!known && margin < NGRAM_MARGIN_AUTO)) {
            return None;
        }
    } else if !known && support < 2 && !tail.split_whitespace().any(ambiguous_word) {
        // A physical comma can leave strong words unconverted until completion.
        if !keys.contains("? ") {
            return None;
        }
        let anchors = keys[..keys.len() - 1]
            .split_whitespace()
            .map(|w| w.trim_end_matches('?').to_ascii_lowercase())
            .filter(|w| {
                w.len() > 1
                    && !dict::is_en(w)
                    && dict::is_ru(&layout::convert(w, Direction::UsToRu))
            })
            .take(2)
            .count();
        if anchors < 2 {
            return None;
        }
    }
    let replacement = if keys.contains(['—', '–', '!', '-']) {
        let body = keys.strip_suffix('!').unwrap_or(&keys);
        // Do not split flags or identifiers to manufacture evidence.
        for word in body.split_whitespace().filter(|w| w.contains('-')) {
            let (left, right) = word.trim_end_matches('?').split_once('-')?;
            for part in [left, right] {
                let key = part.to_ascii_lowercase();
                if dict::is_en(&key)
                    || dict::is_tech(&key)
                    || !dict::is_ru(&layout::convert(&key, Direction::UsToRu))
                {
                    return None;
                }
            }
        }
        russian_phrase(&body.replace(['—', '–', '-'], " "))?;
        layout::convert(&keys, Direction::UsToRu)
    } else {
        russian_phrase(&keys)?
    };
    Some(Decision::replace(
        range,
        line.to_owned(),
        replacement,
        NextLayout::Switch(LayoutId::RuJcuken),
        0.8,
        ReasonCode::NeighborContextSupport,
    ))
}

fn physical_comma(body: &str, index: usize) -> bool {
    let right = &body[index + 1..];
    if !right.starts_with(char::is_whitespace) || !right.ends_with(['/', '&', '!']) {
        return false;
    }
    let left = body[..index].split_whitespace().next_back().unwrap_or("");
    !left.is_empty()
        && left.is_ascii()
        && !dict::is_en(&left.to_ascii_lowercase())
        && (dict::is_ru(&layout::convert(left, Direction::UsToRu).to_lowercase())
            || ambiguous_word(left)
            || (left.bytes().all(|b| b.is_ascii_lowercase())
                && right
                    .trim_start()
                    .starts_with(|c: char| c.is_ascii_lowercase())))
}

fn manual_scope(input: &ManualInput<'_>) -> Option<(usize, usize)> {
    let frag = input.fragment;
    let trim = |s: usize, e: usize| -> Option<(usize, usize)> {
        if e <= s || e > frag.len() || !frag.is_char_boundary(s) || !frag.is_char_boundary(e) {
            return None;
        }
        let mut ts = s;
        let mut te = e;
        while ts < te {
            let ch = frag[ts..te].chars().next()?;
            if ch.is_whitespace() {
                ts += ch.len_utf8();
            } else {
                break;
            }
        }
        while te > ts {
            let ch = frag[ts..te].chars().next_back()?;
            if ch.is_whitespace() {
                te -= ch.len_utf8();
            } else {
                break;
            }
        }
        (te > ts).then_some((ts, te))
    };

    if let Some(r) = input.target_range {
        return trim(r.start, r.end);
    }
    if let Some(sel) = input.selection_utf16 {
        let r = Range::from_utf16(frag, sel)?;
        return trim(r.start, r.end);
    }
    let cursor = utf16_to_utf8_index(frag, input.cursor_utf16)?;
    let prefix = frag[..cursor].trim_end();
    if ambiguous_command(prefix) {
        return None;
    }
    // Resolve a letter on the period key before trimming sentence punctuation.
    if prefix.ends_with('.') && supported_pair(prefix, false) {
        return trim(0, prefix.len());
    }
    let body = prefix.trim_end_matches(['.', '!', '?']);
    let mut end = body.len();
    // Prefer the longest dictionary ending (юю before ю), preserving punctuation.
    if prefix[end..].starts_with('.')
        && let Some(word) = body.split_whitespace().next_back()
        && word.is_ascii()
        && !dict::is_en(&word.to_ascii_lowercase())
    {
        let dots = if prefix[end..].starts_with("..") {
            2
        } else {
            1
        };
        let mut mapped = layout::convert(word, Direction::UsToRu).to_lowercase();
        let multi = body.contains(char::is_whitespace);
        for count in 1..=dots {
            mapped.push('ю');
            if dict::is_ru(&mapped) {
                if multi && dots == 1 && prefix.ends_with('.') {
                    return None;
                }
                end = body.len() + count;
            }
        }
        if multi && &prefix[end..] == ".." {
            return None;
        }
    }
    let boundary = body
        .char_indices()
        .filter(|&(i, c)| {
            if c == '?' && physical_comma(body, i) {
                return false;
            }
            if c != '.' {
                return matches!(c, '!' | '?' | '\n');
            }
            if !body[i + 1..].starts_with(char::is_whitespace) {
                return false;
            }
            let word = body[..=i]
                .split_whitespace()
                .next_back()
                .unwrap_or_default();
            !word.is_ascii()
                || !dict::is_ru(&layout::convert(word, Direction::UsToRu).to_lowercase())
        })
        .map(|(i, c)| i + c.len_utf8())
        .next_back()
        .unwrap_or(0);
    if body[..boundary].ends_with('?')
        && body.ends_with(['/', '&'])
        && let Some(left) = body[..boundary - 1].split_whitespace().next_back()
        && left.is_ascii()
        && !dict::is_en(&left.to_ascii_lowercase())
        && !left.starts_with(|c: char| c.is_ascii_uppercase())
    {
        return None;
    }
    if body[..boundary].ends_with('.') {
        let mut previous = body[..boundary - 1].split_whitespace().rev();
        let before = previous.next()?;
        if let Some(left) = previous.next()
            && left.is_ascii()
            && !dict::is_en(&left.to_ascii_lowercase())
            && dict::is_ru(&layout::convert(left, Direction::UsToRu).to_lowercase())
        {
            return None;
        }
        if before.is_ascii()
            && !dict::is_en(&before.to_ascii_lowercase())
            && !dict::is_ru(&layout::convert(before, Direction::UsToRu).to_lowercase())
        {
            return None;
        }
    }
    trim(boundary, end)
}

struct Planner<'a> {
    base: usize,
    spans: &'a [ProtectedSpan],
    mode: Mode,
    manual: bool,
    online: bool,
    tentative_last: bool,
}

impl<'a> Planner<'a> {
    fn run(&self, slice: &str) -> Decision {
        if ambiguous_command(slice) {
            return Decision::keep(ReasonCode::LowMarginAbstain, 0.0);
        }
        let tokens = tokenize(slice, self.online);
        if tokens.is_empty() {
            if !self.spans.is_empty() {
                return Decision::keep(ReasonCode::ProtectedFragment, 0.0);
            }
            return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
        }
        let n = tokens.len();
        let tech_mask = self.tech_mask(slice, &tokens);
        let mut protected_mask = vec![false; n];
        let mut has_protected_or_tech = false;
        let mut all_letter_protected = true;
        for (i, t) in tokens.iter().enumerate() {
            let abs = Range {
                start: self.base + t.start,
                end: self.base + t.end,
            };
            let prot = protect::overlaps_protected(abs, self.spans);
            protected_mask[i] = prot;
            if t.script != Script::Neutral && !prot && !tech_mask[i] {
                all_letter_protected = false;
            }
            if prot || tech_mask[i] {
                has_protected_or_tech = true;
            }
        }

        if !self.manual
            && !self.online
            && self.mode == Mode::Automatic
            && script_of(slice) == Script::Latin
            && slice.trim_end().ends_with(['/', '&', '!'])
        {
            let range = Range {
                start: self.base,
                end: self.base + slice.len(),
            };
            if has_protected_or_tech || protect::overlaps_protected(range, self.spans) {
                return Decision::keep(ReasonCode::ProtectedFragmentMixed, 0.0);
            }
            let body = slice.trim();
            let phrase = body.strip_suffix('!').unwrap_or(body);
            let evidence = phrase.replace(['«', '»', '—', '–', '-', '^', '$'], " ");
            if russian_phrase(evidence.trim()).is_none() {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            }
            return Decision::replace(
                range,
                slice.to_owned(),
                layout::convert(slice, Direction::UsToRu),
                NextLayout::Switch(LayoutId::RuJcuken),
                0.8,
                ReasonCode::NeighborContextSupport,
            );
        }

        if self.manual
            && has_protected_or_tech
            && let Some(decision) = self.manual_prose(slice, &tokens, &tech_mask)
        {
            return decision;
        }

        if !self.manual
            && !self.tentative_last
            && self.mode == Mode::Automatic
            && !has_protected_or_tech
            && slice.trim_end().ends_with(['ю', ','])
            && slice.len() <= 512
            && !slice.contains(['\n', '\r', '.', '!', '?'])
        {
            let body = slice.trim_end();
            let keys: String = body
                .chars()
                .map(|c| {
                    if self.online && c.is_ascii_alphabetic() {
                        layout::map_char(c, Direction::UsToRu).unwrap_or(c)
                    } else {
                        c
                    }
                })
                .collect();
            let range = Range {
                start: self.base,
                end: self.base + body.len(),
            };
            if body.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я'))
                && !protect::overlaps_protected(range, self.spans)
                && let Some(output) = english_phrase(&keys)
            {
                return Decision::replace(
                    range,
                    body.to_owned(),
                    output,
                    NextLayout::Switch(LayoutId::UsQwerty),
                    0.8,
                    ReasonCode::NeighborContextSupport,
                );
            }
        }

        if self.online
            && !self.tentative_last
            && self.mode != Mode::Cautious
            && !has_protected_or_tech
            && let Some(decision) = completed_russian(slice, self.spans)
        {
            return decision;
        }

        if self.mode == Mode::Automatic
            && !self.tentative_last
            && !has_protected_or_tech
            && supported_pair(slice, self.online)
        {
            let range = Range {
                start: self.base,
                end: self.base + slice.len(),
            };
            if !protect::overlaps_protected(range, self.spans) {
                return Decision::replace(
                    range,
                    slice.to_owned(),
                    layout::convert(slice, Direction::UsToRu),
                    NextLayout::Switch(LayoutId::RuJcuken),
                    0.8,
                    ReasonCode::NgramContextAgreement,
                );
            }
        }

        if self.manual
            && (slice.is_ascii() || script_of(slice) == Script::Latin)
            && slice.split_whitespace().nth(1).is_some()
        {
            let range = Range {
                start: self.base,
                end: self.base + slice.len(),
            };
            if has_protected_or_tech || protect::overlaps_protected(range, self.spans) {
                return Decision::keep(ReasonCode::ProtectedFragmentMixed, 0.0);
            }
            let Some(replacement) = russian_phrase(slice) else {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            };
            return Decision::replace(
                range,
                slice.to_owned(),
                replacement,
                NextLayout::Switch(LayoutId::RuJcuken),
                0.8,
                ReasonCode::ManualSmartSelection,
            );
        }

        let mut proposals: Vec<Proposal> = Vec::with_capacity(n);
        for (i, t) in tokens.iter().enumerate() {
            if protected_mask[i] || tech_mask[i] {
                proposals.push(Proposal::keep(ReasonCode::ProtectedFragment));
                continue;
            }
            match t.script {
                Script::Neutral => proposals.push(Proposal::keep(ReasonCode::NoEvidenceAbstain)),
                Script::Other => proposals.push(Proposal::keep(ReasonCode::UnknownOrForeignScript)),
                Script::Latin | Script::Cyrillic => {
                    let text = &slice[t.start..t.end];
                    let is_tentative = self.tentative_last && i + 1 == n;
                    proposals.push(self.eval_token(text, t.script, is_tentative));
                }
            }
        }

        // Tentative short tokens cannot corroborate one another without lexical evidence.
        if !self.manual && n > 1 {
            let anchored = proposals.iter().any(|p| {
                p.convert.is_some_and(|c| {
                    matches!(c.gate, Gate::Immediate)
                        && c.reason != ReasonCode::NgramContextAgreement
                })
            });
            let abbreviations = slice
                .split_whitespace()
                .all(|w| w.len() <= 3 && w.bytes().all(|b| b.is_ascii_alphabetic()));
            let context = tokens.iter().any(|t| {
                let key = slice[t.start..t.end].to_lowercase();
                match t.script {
                    Script::Latin => {
                        let conflict = abbreviations && dict::is_en(&key);
                        !conflict && dict::is_ru(&layout::convert(&key, Direction::UsToRu))
                    }
                    Script::Cyrillic => dict::is_en(&layout::convert(&key, Direction::RuToEn)),
                    _ => false,
                }
            });
            let mixed = self.online && n > 2 && script_of(slice) == Script::Other;
            let compact_id = slice.split_whitespace().any(|w| {
                w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic())
            });
            let implausible = tokens.iter().any(|t| {
                let w = &slice[t.start..t.end];
                if t.script != Script::Cyrillic || w.chars().count() < 2 {
                    return false;
                }
                let mapped = layout::convert(w, Direction::RuToEn).to_lowercase();
                !mapped.contains(['a', 'e', 'i', 'o', 'u', 'y']) && !dict::is_en(&mapped)
            });
            let short_pair = tokens[..2].iter().all(|t| {
                let w = &slice[t.start..t.end];
                w.chars().count() <= 3 && has_russian_vowel(&w.to_lowercase())
            });
            let syntax = compact_id
                || (short_pair && implausible && script_of(slice) == Script::Cyrillic)
                || slice.contains(['=', '(', ')', '/']);
            if n == 2 && short_pair && script_of(slice) == Script::Cyrillic && !anchored {
                let full_pair = context
                    && tokens
                        .iter()
                        .all(|t| slice[t.start..t.end].chars().count() == 3);
                for (token, proposal) in tokens.iter().zip(&mut proposals) {
                    let word = &slice[token.start..token.end];
                    let mapped = layout::convert(word, Direction::RuToEn).to_ascii_lowercase();
                    let bytes = mapped.as_bytes();
                    let nucleus = full_pair && bytes.len() == 3 && b"aeiou".contains(&bytes[1]);
                    if !dict::is_en(&mapped)
                        && !nucleus
                        && word.chars().all(char::is_lowercase)
                        && word
                            .matches(['а', 'е', 'ё', 'и', 'о', 'у', 'ы', 'э', 'ю', 'я'])
                            .count()
                            > 1
                    {
                        *proposal = Proposal::keep(ReasonCode::ShortAmbiguousToken);
                    }
                }
            }
            if !anchored && (syntax || (!mixed && !context)) {
                for (token, proposal) in tokens.iter().zip(&mut proposals) {
                    let word = &slice[token.start..token.end];
                    if let Some(info) = proposal.convert
                        && (info.reason == ReasonCode::NgramContextAgreement
                            || (matches!(info.gate, Gate::ShortSupport)
                                && word.chars().count() < 4
                                && !self.online))
                    {
                        *proposal = Proposal::keep(ReasonCode::LowMarginAbstain);
                    }
                }
            }
        }

        self.resolve_gates(slice, &tokens, &mut proposals, &protected_mask, &tech_mask);

        if self.online {
            let last = n - 1;
            if tokens[last].end != slice.trim_end().len() {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            }
            // Only a short word resolved by its immediate right neighbor may join the edit.
            let mut first = last;
            if last > 0
                && let (Some(left), Some(right)) =
                    (proposals[last - 1].convert, proposals[last].convert)
                && left.dir == right.dir
                && matches!(left.gate, Gate::ShortSupport)
                && gap_single_space(slice, tokens[last - 1], tokens[last])
            {
                first -= 1;
            }
            for proposal in &mut proposals[..first] {
                proposal.convert = None;
            }
        }

        if self.manual {
            if !has_protected_or_tech && let Some(english) = english_phrase(slice) {
                return Decision::replace(
                    Range {
                        start: self.base,
                        end: self.base + slice.len(),
                    },
                    slice.to_owned(),
                    english,
                    NextLayout::Switch(LayoutId::UsQwerty),
                    0.8,
                    ReasonCode::ManualSmartSelection,
                );
            }
            // A partial fallback would mix scripts in a single wrong-layout sentence.
            if tokens.len() > 1
                && tokens.iter().all(|t| t.script == Script::Cyrillic)
                && proposals.iter().any(|p| p.convert.is_none())
                && proposals.iter().any(|p| p.convert.is_some())
            {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            }
            return self.finish_manual(
                slice,
                &tokens,
                &proposals,
                all_letter_protected,
                has_protected_or_tech,
            );
        }

        // Do not publish a partial edit of a single unfinished wrong-layout phrase.
        if !self.manual
            && !self.online
            && self.mode == Mode::Automatic
            && !has_protected_or_tech
            && script_of(slice) == Script::Latin
            && slice.split_whitespace().nth(1).is_some()
            && proposals.iter().any(|p| p.convert.is_some())
            && proposals.iter().any(|p| p.convert.is_none())
            && slice.chars().all(|c| {
                c.is_ascii_alphabetic() || c.is_whitespace() || c == '.' || LETTER_KEYS.contains(c)
            })
            && !slice.contains(':')
        {
            let range = Range {
                start: self.base,
                end: self.base + slice.len(),
            };
            if !protect::overlaps_protected(range, self.spans)
                && let Some(replacement) = russian_phrase(slice.trim())
            {
                let left = slice.len() - slice.trim_start().len();
                let right = slice.trim_end().len();
                return Decision::replace(
                    Range {
                        start: self.base + left,
                        end: self.base + right,
                    },
                    slice[left..right].to_owned(),
                    replacement,
                    NextLayout::Switch(LayoutId::RuJcuken),
                    0.8,
                    ReasonCode::NeighborContextSupport,
                );
            }
            return Decision::keep(ReasonCode::LowMarginAbstain, 0.0);
        }

        // Single replacement spanning the first..last converted token; non-converted
        // tokens (valid words, protected/tech terms) inside that span are preserved.
        let converting: Vec<usize> = proposals
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.convert.map(|_| i))
            .collect();
        if let Some(&first) = converting.first() {
            let last = *converting.last().unwrap_or(&first);
            let Some(first_info) = proposals[first].convert else {
                return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
            };
            let start = self.base + tokens[first].start;
            let end = self.base + tokens[last].end;
            let replacement = self.build_replacement(slice, &tokens, &proposals, first, last);
            let expected_original = slice[tokens[first].start..tokens[last].end].to_owned();
            let mut conf = 1.0f32;
            let mut best_rank = 0u8;
            let mut reason = ReasonCode::UnambiguousDictionary;
            for p in &proposals[first..=last] {
                if let Some(c) = p.convert {
                    conf = conf.min(c.conf);
                    let rank = reason_rank(c.reason);
                    if rank > best_rank {
                        best_rank = rank;
                        reason = c.reason;
                    }
                }
            }
            let next = NextLayout::Switch(layout_for(first_info.dir));
            let range = Range { start, end };
            return Decision::replace(range, expected_original, replacement, next, conf, reason);
        }

        let reason = if all_letter_protected && has_protected_or_tech {
            ReasonCode::ProtectedFragment
        } else if has_protected_or_tech {
            ReasonCode::ProtectedFragmentMixed
        } else if tokens.iter().any(|t| t.script == Script::Other) {
            ReasonCode::UnknownOrForeignScript
        } else {
            proposals
                .iter()
                .map(|p| p.keep_reason)
                .find(|r| {
                    !matches!(
                        r,
                        ReasonCode::NoEvidenceAbstain | ReasonCode::LowMarginAbstain
                    )
                })
                .unwrap_or(ReasonCode::LowMarginAbstain)
        };
        Decision::keep(reason, 0.0)
    }

    fn manual_prose(&self, slice: &str, tokens: &[Token], tech: &[bool]) -> Option<Decision> {
        // A backtick can also be the Russian letter yo.
        if let Some((before, rest)) = slice.split_once('`') {
            let (code, after) = rest.split_once('`')?;
            if !before.ends_with(char::is_whitespace) && !before.is_empty()
                || !after.starts_with(char::is_whitespace) && !after.is_empty()
                || after.contains('`')
                || code.starts_with(char::is_whitespace)
                || code.ends_with(char::is_whitespace)
                || slice
                    .split_whitespace()
                    .any(|w| w.contains('`') && mapped_word(w, true))
            {
                return None;
            }
        }
        let mut words = Vec::new();
        let mut offset = 0;
        for piece in slice.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            let start = offset;
            offset += piece.len();
            if word.is_empty() {
                continue;
            }
            let end = start + word.len();
            let range = Range {
                start: self.base + start,
                end: self.base + end,
            };
            let first = tokens.partition_point(|t| t.end <= start);
            let last = tokens.partition_point(|t| t.start < end);
            let protected = protect::overlaps_protected(range, self.spans);
            let technical = tech[first..last].contains(&true);
            let term = dict::is_tech(&word.to_lowercase());
            if !protected && !technical && !term {
                words.push((start, end, word));
            } else if word.is_ascii() && !term {
                // An acronym or an inferred filename can itself be wrong-layout prose.
                let key = word.trim_end_matches(['/', '&', '?']);
                let inferred_file = key.rsplit_once('.').is_some_and(|(stem, ext)| {
                    stem.bytes().all(|b| b.is_ascii_alphabetic())
                        && ext.len() >= 5
                        && !protect::COMMON_FILE_EXTS.contains(&ext.to_ascii_lowercase().as_str())
                });
                if inferred_file
                    || (!protected && technical && key.chars().any(|c| LETTER_KEYS.contains(c)))
                    || key.bytes().all(|b| b.is_ascii_uppercase())
                    || dict::is_ru(&layout::convert(key, Direction::UsToRu).to_lowercase())
                {
                    return None;
                }
            }
        }
        if words.len() == 1 && slice.contains('`') {
            return None;
        }
        let start = words.first()?.0;
        let end = words.last()?.1;
        let prose = words.iter().map(|w| w.2).collect::<Vec<_>>().join(" ");
        let (converted, layout) = if prose.is_ascii() {
            (russian_phrase(&prose)?, LayoutId::RuJcuken)
        } else {
            (english_phrase(&prose)?, LayoutId::UsQwerty)
        };

        // Copy every intervening byte directly from the original text.
        let mut output = String::new();
        let mut cursor = start;
        let mut mapped = converted.split_whitespace();
        for (from, to, _) in words {
            output.push_str(&slice[cursor..from]);
            output.push_str(mapped.next()?);
            cursor = to;
        }
        if mapped.next().is_some() {
            return None;
        }
        Some(Decision::replace(
            Range {
                start: self.base + start,
                end: self.base + end,
            },
            slice[start..end].to_owned(),
            output,
            NextLayout::Switch(layout),
            0.8,
            ReasonCode::ManualSmartSelection,
        ))
    }

    fn finish_manual(
        &self,
        slice: &str,
        tokens: &[Token],
        proposals: &[Proposal],
        all_letter_protected: bool,
        has_protected_or_tech: bool,
    ) -> Decision {
        let converting: Vec<usize> = proposals
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.convert.map(|_| i))
            .collect();
        let Some(&first) = converting.first() else {
            let reason = if all_letter_protected && has_protected_or_tech {
                ReasonCode::ProtectedFragment
            } else if has_protected_or_tech {
                ReasonCode::ProtectedFragmentMixed
            } else {
                ReasonCode::NoEvidenceAbstain
            };
            return Decision::keep(reason, 0.0);
        };
        let last = *converting.last().unwrap_or(&first);
        let start = self.base + tokens[first].start;
        let end = self.base + tokens[last].end;
        let replacement = self.build_replacement(slice, tokens, proposals, first, last);
        let expected_original = slice[tokens[first].start..tokens[last].end].to_owned();
        let mut conf = 1.0f32;
        let mut dir = Direction::UsToRu;
        if let Some(c) = proposals[first].convert {
            dir = c.dir;
            conf = c.conf;
        }
        for p in &proposals[first..=last] {
            if let Some(c) = p.convert {
                conf = conf.min(c.conf);
            }
        }
        Decision::replace(
            Range { start, end },
            expected_original,
            replacement,
            NextLayout::Switch(layout_for(dir)),
            conf,
            ReasonCode::ManualSmartSelection,
        )
    }

    fn build_replacement(
        &self,
        slice: &str,
        tokens: &[Token],
        proposals: &[Proposal],
        from: usize,
        to: usize,
    ) -> String {
        let mut out = String::new();
        for k in from..=to {
            if k > from {
                let gap = &slice[tokens[k - 1].end..tokens[k].start];
                // Gap between tokens contains only spaces and punctuation.
                // Do not run layout::convert on it: punctuation like ":" or "."
                // would be wrongly mapped (e.g. ":" -> "Ж", "." -> "/").
                out.push_str(gap);
            }
            let text = &slice[tokens[k].start..tokens[k].end];
            match proposals[k].convert {
                Some(info) => {
                    let mut converted = layout::convert(text, info.dir);
                    // In RuToEn, layout::convert maps '.' -> '/' (US '/' = RU '.').
                    // File extensions need '.' not '/', so normalize.
                    if info.dir == Direction::RuToEn {
                        converted = converted.replace('/', ".");
                    }
                    out.push_str(&converted);
                }
                None => out.push_str(text),
            }
        }
        out
    }

    fn resolve_gates(
        &self,
        slice: &str,
        tokens: &[Token],
        proposals: &mut [Proposal],
        protected_mask: &[bool],
        tech_mask: &[bool],
    ) {
        let n = tokens.len();
        for i in 0..n {
            let Some(info) = proposals[i].convert else {
                continue;
            };
            match info.gate {
                Gate::Immediate => {}
                Gate::ShortSupport => {
                    if self.manual {
                        continue;
                    }
                    let mut supported = false;
                    if i > 0 {
                        supported = self.neighbor_candidate(tokens, proposals, i - 1, info.dir)
                            || self.neighbor_target_valid(
                                slice,
                                tokens,
                                i - 1,
                                info.dir,
                                protected_mask,
                                tech_mask,
                            );
                    }
                    if !supported && i + 1 < n {
                        supported = self.neighbor_candidate(tokens, proposals, i + 1, info.dir)
                            || self.neighbor_target_valid(
                                slice,
                                tokens,
                                i + 1,
                                info.dir,
                                protected_mask,
                                tech_mask,
                            );
                    }
                    if !supported {
                        proposals[i] = Proposal::keep(ReasonCode::ShortAmbiguousToken);
                    }
                }
                Gate::ConflictSupport => {
                    let mut both = false;
                    if self.mode != Mode::Cautious || self.manual {
                        let prev_idx = if i > 0 { Some(i - 1) } else { None };
                        let next_idx = if i + 1 < n { Some(i + 1) } else { None };
                        let prev_ok = match prev_idx {
                            Some(p) => {
                                self.neighbor_target_valid(
                                    slice,
                                    tokens,
                                    p,
                                    info.dir,
                                    protected_mask,
                                    tech_mask,
                                ) || self.neighbor_candidate(tokens, proposals, p, info.dir)
                            }
                            None => false,
                        };
                        let next_ok = match next_idx {
                            Some(q) => {
                                self.neighbor_target_valid(
                                    slice,
                                    tokens,
                                    q,
                                    info.dir,
                                    protected_mask,
                                    tech_mask,
                                ) || self.neighbor_candidate(tokens, proposals, q, info.dir)
                            }
                            None => false,
                        };
                        if prev_idx.is_some() && next_idx.is_some() {
                            both = prev_ok && next_ok;
                        } else if prev_idx.is_some() || next_idx.is_some() {
                            // At a boundary, one adjacent wrong-layout neighbour is enough.
                            both = prev_ok || next_ok;
                        }
                    }
                    if !both {
                        proposals[i] = Proposal::keep(ReasonCode::LowMarginAbstain);
                    }
                }
            }
        }
    }

    fn neighbor_candidate(
        &self,
        tokens: &[Token],
        proposals: &[Proposal],
        j: usize,
        dir: Direction,
    ) -> bool {
        let _ = tokens;
        proposals[j].convert.is_some_and(|c| c.dir == dir)
    }

    fn neighbor_target_valid(
        &self,
        slice: &str,
        tokens: &[Token],
        j: usize,
        dir: Direction,
        protected_mask: &[bool],
        tech_mask: &[bool],
    ) -> bool {
        if protected_mask[j] || tech_mask[j] {
            return false;
        }
        let t = tokens[j];
        let text = &slice[t.start..t.end];
        match dir {
            Direction::UsToRu => {
                if t.script != Script::Cyrillic {
                    return false;
                }
                let lower = text.to_lowercase();
                morph::lookup(Language::Ru, &lower).is_some()
            }
            Direction::RuToEn => {
                if t.script != Script::Latin {
                    return false;
                }
                let lower = text.to_ascii_lowercase();
                morph::lookup(Language::En, &lower).is_some()
            }
        }
    }

    fn tech_mask(&self, slice: &str, tokens: &[Token]) -> Vec<bool> {
        let n = tokens.len();
        let mut mask = vec![false; n];
        for i in 0..n {
            for k in 1..=3usize {
                if i + k > n {
                    break;
                }
                if k > 1 && !gap_single_space(slice, tokens[i + k - 2], tokens[i + k - 1]) {
                    break;
                }
                let mut phrase = String::new();
                for (m, t) in tokens[i..i + k].iter().enumerate() {
                    if m > 0 {
                        phrase.push(' ');
                    }
                    phrase.push_str(&slice[t.start..t.end].to_lowercase());
                }
                if dict::is_tech(&phrase) {
                    for m in 0..k {
                        mask[i + m] = true;
                    }
                }
            }
        }
        mask
    }

    fn eval_token(&self, text: &str, script: Script, is_tentative: bool) -> Proposal {
        match script {
            Script::Latin => self.eval_latin(text, is_tentative),
            Script::Cyrillic => self.eval_cyrillic(text, is_tentative),
            _ => Proposal::keep(ReasonCode::UnknownOrForeignScript),
        }
    }

    fn eval_latin(&self, text: &str, is_tentative: bool) -> Proposal {
        let has_mapped_punct = text.chars().any(is_mapped_letter_punct);
        let leading_symbol = text.chars().next().is_some_and(is_mapped_letter_punct);
        let core = text.trim_matches(is_mapped_letter_punct);
        let lower = core.to_ascii_lowercase();
        let converted = layout::convert(text, Direction::UsToRu);
        if converted == text {
            return Proposal::keep(ReasonCode::UnknownOrForeignScript);
        }
        let core_chars: Vec<char> = core.chars().collect();
        if core_chars.len() == 1 && core_chars[0].is_ascii_uppercase() {
            return Proposal::keep(ReasonCode::NoEvidenceAbstain);
        }
        let text_chars: Vec<char> = text.chars().collect();
        if text_chars.len() >= 2
            && text_chars[0].is_ascii_uppercase()
            && text_chars[1..].iter().all(|c| !c.is_ascii_alphabetic())
        {
            return Proposal::keep(ReasonCode::NoEvidenceAbstain);
        }
        let conv_lower = converted.to_lowercase();
        let orig = if lower.is_empty() {
            None
        } else {
            morph::lookup(Language::En, &lower)
        };
        let conv = morph::lookup(Language::Ru, &conv_lower);
        let char_len = text.chars().count();
        match (orig, conv) {
            (None, Some(cv)) => {
                if self.mode == Mode::Cautious && char_len < 4 {
                    return Proposal::keep(ReasonCode::ShortAmbiguousToken);
                }
                let exact = cv >= 1.0;
                if (has_mapped_punct || leading_symbol) && !exact {
                    return Proposal::keep(ReasonCode::LowMarginAbstain);
                }
                if is_tentative && !exact {
                    return Proposal::keep(ReasonCode::LowMarginAbstain);
                }
                let gate = if char_len < 4 && !self.manual {
                    Gate::ShortSupport
                } else {
                    Gate::Immediate
                };
                Proposal {
                    convert: Some(ConvertInfo {
                        dir: Direction::UsToRu,
                        conf: if exact { 0.92 } else { 0.80 },
                        reason: if exact {
                            ReasonCode::UnambiguousDictionary
                        } else {
                            ReasonCode::StrongMorphology
                        },
                        gate,
                    }),
                    keep_reason: ReasonCode::NoEvidenceAbstain,
                }
            }
            (Some(_), None) => Proposal::keep(ReasonCode::LowMarginAbstain),
            (Some(_), Some(_)) => {
                if self.mode == Mode::Cautious || is_tentative {
                    return Proposal::keep(ReasonCode::LowMarginAbstain);
                }
                Proposal {
                    convert: Some(ConvertInfo {
                        dir: Direction::UsToRu,
                        conf: 0.62,
                        reason: ReasonCode::NeighborContextSupport,
                        gate: Gate::ConflictSupport,
                    }),
                    keep_reason: ReasonCode::LowMarginAbstain,
                }
            }
            (None, None) => {
                if has_mapped_punct || leading_symbol {
                    Proposal::keep(ReasonCode::LowMarginAbstain)
                } else if char_len < 4 && !self.manual && !is_tentative {
                    // Short word without dictionary match — create a tentative proposal
                    // with ShortSupport gate so resolve_gates can check neighbor support
                    // (e.g. "hf" -> "ра" next to "gjckt" -> "после").
                    Proposal {
                        convert: Some(ConvertInfo {
                            dir: Direction::UsToRu,
                            conf: 0.50,
                            reason: ReasonCode::NgramContextAgreement,
                            gate: Gate::ShortSupport,
                        }),
                        keep_reason: ReasonCode::NoEvidenceAbstain,
                    }
                } else {
                    self.ngram_proposal(
                        Language::En,
                        &lower,
                        Language::Ru,
                        &conv_lower,
                        Direction::UsToRu,
                        is_tentative,
                        char_len,
                    )
                }
            }
        }
    }

    fn eval_cyrillic(&self, text: &str, is_tentative: bool) -> Proposal {
        let lower = text.to_lowercase();
        let converted = layout::convert(text, Direction::RuToEn);
        if converted == text {
            return Proposal::keep(ReasonCode::UnknownOrForeignScript);
        }
        let conv_lower = converted.to_ascii_lowercase();
        let orig = morph::lookup(Language::Ru, &lower);
        let conv = morph::lookup(Language::En, &conv_lower);
        let char_len = text.chars().count();
        match (orig, conv) {
            (None, Some(cv)) => {
                if self.mode == Mode::Cautious && char_len < 4 {
                    return Proposal::keep(ReasonCode::ShortAmbiguousToken);
                }
                let exact = cv >= 1.0;
                if is_tentative && !exact {
                    return Proposal::keep(ReasonCode::LowMarginAbstain);
                }
                let gate = if char_len < 4 && !self.manual {
                    Gate::ShortSupport
                } else {
                    Gate::Immediate
                };
                Proposal {
                    convert: Some(ConvertInfo {
                        dir: Direction::RuToEn,
                        conf: if exact { 0.92 } else { 0.80 },
                        reason: if exact {
                            ReasonCode::UnambiguousDictionary
                        } else {
                            ReasonCode::StrongMorphology
                        },
                        gate,
                    }),
                    keep_reason: ReasonCode::NoEvidenceAbstain,
                }
            }
            (Some(_), None) => Proposal::keep(ReasonCode::LowMarginAbstain),
            (Some(_), Some(_)) => {
                if self.mode == Mode::Cautious || is_tentative {
                    return Proposal::keep(ReasonCode::LowMarginAbstain);
                }
                Proposal {
                    convert: Some(ConvertInfo {
                        dir: Direction::RuToEn,
                        conf: 0.62,
                        reason: ReasonCode::NeighborContextSupport,
                        gate: Gate::ConflictSupport,
                    }),
                    keep_reason: ReasonCode::LowMarginAbstain,
                }
            }
            (None, None) => {
                if char_len < 4 && !self.manual && !is_tentative {
                    // Short word without dictionary match — create a tentative
                    // proposal with ShortSupport gate so resolve_gates can check
                    // neighbor support (e.g. "ече" -> "txt" next to "ашду" -> "file").
                    Proposal {
                        convert: Some(ConvertInfo {
                            dir: Direction::RuToEn,
                            conf: 0.50,
                            reason: ReasonCode::NgramContextAgreement,
                            gate: Gate::ShortSupport,
                        }),
                        keep_reason: ReasonCode::NoEvidenceAbstain,
                    }
                } else {
                    self.ngram_proposal(
                        Language::Ru,
                        &lower,
                        Language::En,
                        &conv_lower,
                        Direction::RuToEn,
                        is_tentative,
                        char_len,
                    )
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ngram_proposal(
        &self,
        orig_lang: Language,
        orig_lower: &str,
        target_lang: Language,
        target_lower: &str,
        dir: Direction,
        is_tentative: bool,
        char_len: usize,
    ) -> Proposal {
        if is_tentative || char_len < 4 {
            return Proposal::keep(ReasonCode::NoEvidenceAbstain);
        }
        if self.mode == Mode::Cautious && !self.manual {
            return Proposal::keep(ReasonCode::LowMarginAbstain);
        }
        let orig_score = ngrams::score(orig_lang, orig_lower);
        let target_score = ngrams::score(target_lang, target_lower);
        let margin = if self.manual {
            NGRAM_MARGIN_MANUAL
        } else {
            NGRAM_MARGIN_AUTO
        };
        if target_score - orig_score >= margin {
            Proposal {
                convert: Some(ConvertInfo {
                    dir,
                    conf: 0.56,
                    reason: ReasonCode::NgramContextAgreement,
                    gate: Gate::Immediate,
                }),
                keep_reason: ReasonCode::NoEvidenceAbstain,
            }
        } else {
            Proposal::keep(ReasonCode::LowMarginAbstain)
        }
    }
}

// Require a coherent English reading of the whole unprotected phrase.
fn english_phrase(slice: &str) -> Option<String> {
    let mut result = String::new();
    let mut words = 0;
    let mut unfamiliar = 0;
    let mut anchors = 0;
    let mut contextual = false;
    let mut pronoun = false;
    let mut proper = false;
    let mut native = false;
    let ending = match slice.chars().next_back()? {
        'ю' => Some('.'),
        ',' => Some('?'),
        _ => None,
    };
    let body = slice.strip_suffix(['ю', ',']).unwrap_or(slice);
    let normalized = body.replace('б', ",");
    let slice = normalized.as_str();
    for piece in slice.split_inclusive(|c: char| !c.is_alphabetic() && !matches!(c, '\'' | '’')) {
        let word = piece.trim_end_matches(|c: char| !c.is_alphabetic());
        let gap = &piece[word.len()..];
        if !gap
            .chars()
            .all(|c| c.is_whitespace() || ",.?!:;-".contains(c))
        {
            return None;
        }
        if !word.is_empty() {
            if script_of(word) != Script::Cyrillic {
                return None;
            }
            let mut mapped = String::new();
            for c in word.chars() {
                if matches!(c, '\'' | '’') {
                    mapped.push(c);
                } else {
                    mapped.push(layout::map_char(c, Direction::RuToEn)?);
                }
            }
            let mut parts = mapped.split(['\'', '’']);
            let stem = parts.next()?;
            if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_alphabetic()) {
                return None;
            }
            let contraction = parts.clone().next().is_some();
            if !parts.all(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "s" | "t" | "d" | "m" | "ll" | "re" | "ve"
                )
            }) {
                return None;
            }
            let lower = stem.to_ascii_lowercase();
            let known = stem.len() >= 2 && dict::is_en(&lower);
            let short = matches!(lower.as_str(), "a" | "i");
            let name = stem.starts_with(|c: char| c.is_ascii_uppercase())
                && stem.len() > 1
                && stem[1..].bytes().all(|b| b.is_ascii_lowercase())
                && lower.contains(['a', 'e', 'i', 'o', 'u', 'y']);
            let russian = dict::is_ru(&word.to_lowercase());
            if !(known || short || name || contraction) {
                if russian || !lower.contains(['a', 'e', 'i', 'o', 'u', 'y']) {
                    return None;
                }
                unfamiliar += 1;
            }
            native |= russian;
            pronoun |= stem == "I";
            proper |= name;
            anchors += usize::from(known);
            contextual |= (short || name || contraction) && !russian;
            words += 1;
            result.push_str(&mapped);
        }
        result.push_str(gap);
    }
    result.extend(ending);
    let supported = (anchors > 0 && contextual)
        || (!native && (anchors >= 2 || (words >= 3 && pronoun && proper)));
    (words > 1 && supported && unfamiliar * 2 <= words).then_some(result)
}

fn layout_for(dir: Direction) -> LayoutId {
    match dir {
        Direction::UsToRu => LayoutId::RuJcuken,
        Direction::RuToEn => LayoutId::UsQwerty,
    }
}

fn reason_rank(reason: ReasonCode) -> u8 {
    match reason {
        ReasonCode::NeighborContextSupport => 4,
        ReasonCode::NgramContextAgreement => 3,
        ReasonCode::StrongMorphology => 2,
        ReasonCode::UnambiguousDictionary => 1,
        _ => 0,
    }
}

fn gap_single_space(slice: &str, a: Token, b: Token) -> bool {
    let gap = &slice[a.end..b.start];
    gap.chars().all(|c| c == ' ')
}

fn script_of(text: &str) -> Script {
    let mut latin = false;
    let mut cyrillic = false;
    let mut other = false;
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin = true;
        } else if matches!(c, '\u{0400}'..='\u{04FF}') {
            cyrillic = true;
        } else if c.is_alphabetic() {
            other = true;
        }
    }
    if other || (latin && cyrillic) {
        Script::Other
    } else if latin {
        Script::Latin
    } else if cyrillic {
        Script::Cyrillic
    } else {
        Script::Neutral
    }
}

fn is_mapped_letter_punct(c: char) -> bool {
    // Only '.' is included: it's safe to convert (UsToRu: '.' -> 'ю'; RuToEn: '.' -> '/',
    // normalized back to '.' in build_replacement). Other punctuation (':', ';', ',') must
    // not be tokenized because layout::convert would map them to wrong letters.
    c == '.'
}

const LETTER_KEYS: &str = "[]{};:,<>`~'\"";

// Score complete keyboard words, including punctuation keys, before any edit.
fn russian_phrase(slice: &str) -> Option<String> {
    let mut result = String::new();
    let mut words = 0;
    let mut evidence = 0;
    let mut strong = false;
    let mut anchors = 0;
    let mut letter_key = false;
    for quote in ['"', '\''] {
        let paired = slice.matches(quote).count() > 1;
        if paired && slice.split_whitespace().any(|w| w.ends_with(quote)) {
            return None;
        }
    }
    let body = slice.strip_suffix(['/', '&']).unwrap_or(slice);
    for piece in body.split_inclusive(char::is_whitespace) {
        let token = piece.trim_end();
        let word = token.strip_suffix('?').unwrap_or(token);
        if word.is_empty() && !token.is_empty() {
            return None;
        }
        if word.is_empty() {
            result.push_str(piece);
            continue;
        }
        let lower = word.to_ascii_lowercase();
        if dict::is_tech(&lower)
            || !word
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c == '.' || LETTER_KEYS.contains(c))
        {
            return None;
        }
        let mut mapped = layout::convert(word, Direction::UsToRu);
        let mut mark = None;
        if word.ends_with([',', ':']) && !slice.ends_with(['/', '&']) {
            let last = mapped.pop()?;
            let bare = dict::is_ru(&mapped.to_lowercase());
            let full = dict::is_ru(&format!("{mapped}{last}").to_lowercase());
            if bare == full || (bare && ambiguous_word(&word[..word.len() - 1])) {
                return None;
            }
            if bare {
                mark = word.chars().next_back();
            } else {
                mapped.push(last);
            }
        }
        let key = mapped.to_lowercase();
        let exact = dict::is_ru(&key);
        let stem = lower.trim_matches(|c: char| !c.is_ascii_alphabetic());
        if !exact && (dict::is_en(stem) || dict::is_tech(stem)) {
            return None;
        }
        anchors += usize::from(exact);
        letter_key |= word.len() > 2 && ambiguous_word(word) && !dict::is_en(stem);
        if exact || morph::lookup(Language::Ru, &key).is_some() {
            evidence += 1;
            strong |= exact && word.len() > 1 && !dict::is_en(&lower);
        }
        words += 1;
        result.push_str(&mapped);
        result.extend(mark);
        if word != token {
            result.push(',');
        }
        result.push_str(&piece[token.len()..]);
    }
    if slice.ends_with('/') {
        result.push('.');
    } else if slice.ends_with('&') {
        result.push('?');
    }
    // A physical period and a letter on a punctuation key corroborate a short anchor.
    let physical = slice.ends_with(['/', '&']) && anchors > 0 && (strong || letter_key);
    (physical || (strong && (anchors >= 2 || evidence * 2 >= words))).then_some(result)
}

fn yo_context(slice: &str) -> bool {
    slice.contains(['`', '~'])
        && slice.split_whitespace().all(|word| {
            let word = word.trim_end_matches(['!', '?', '.']);
            if !word.is_ascii() {
                return dict::is_ru(&word.to_lowercase());
            }
            !dict::is_en(&word.to_ascii_lowercase())
                && dict::is_ru(&layout::convert(word, Direction::UsToRu).to_lowercase())
        })
}

fn mapped_word(word: &str, allow_yo: bool) -> bool {
    if !word.is_ascii() || word.len() < 2 {
        return false;
    }
    let mut punctuation = false;
    for c in word.chars() {
        if c.is_ascii_alphabetic() || c == '.' {
            continue;
        }
        if !LETTER_KEYS.contains(c) {
            return false;
        }
        punctuation = true;
    }
    if !punctuation {
        return false;
    }
    let stem = word
        .trim_matches(|c: char| !c.is_ascii_alphabetic())
        .to_ascii_lowercase();
    let yo = allow_yo && word.ends_with(['`', '~']) && stem.len() + 1 == word.len();
    if (dict::is_en(&stem) && !yo) || dict::is_tech(&stem) {
        return false;
    }
    dict::is_ru(&layout::convert(word, Direction::UsToRu).to_lowercase())
}

fn ambiguous_word(word: &str) -> bool {
    word.is_ascii()
        && word.chars().any(|c| LETTER_KEYS.contains(c))
        && word.chars().any(|c| c.is_ascii_alphabetic())
        && word
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '.' || LETTER_KEYS.contains(c))
}

fn tokenize(s: &str, online: bool) -> Vec<Token> {
    let allow_yo = yo_context(s);
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    let n = chars.len();
    while i < n {
        let (start, c) = chars[i];
        // Keep unknown punctuation-key words intact instead of scoring their pieces.
        if !c.is_whitespace() && (i == 0 || chars[i - 1].1.is_whitespace()) {
            let word = s[start..].split_whitespace().next().unwrap_or_default();
            let candidate = word.trim_end_matches(['!', '?']);
            let exact = mapped_word(candidate, allow_yo)
                && (!online
                    || candidate.len() >= 4
                    || candidate.contains(['`', '~'])
                    || script_of(&s[..start]) == Script::Cyrillic);
            let unit = if exact {
                candidate
            } else {
                candidate.trim_end_matches(':')
            };
            if exact || ambiguous_word(unit) {
                out.push(Token {
                    start,
                    end: start + unit.len(),
                    script: if exact { Script::Latin } else { Script::Other },
                });
                i += unit.len();
                continue;
            }
        }
        let leading_symbol = is_mapped_letter_punct(c) && {
            let mut k = i;
            while k < n && is_mapped_letter_punct(chars[k].1) {
                k += 1;
            }
            k < n && chars[k].1.is_ascii_alphabetic()
        };
        let is_word_char = c.is_alphanumeric() || c == '_' || leading_symbol;
        if is_word_char {
            let mut j = i + 1;
            while j < n {
                let cj = chars[j].1;
                if cj.is_alphanumeric() || cj == '_' {
                    j += 1;
                    continue;
                }
                if (cj == '-' || cj == '\'')
                    && j > 0
                    && j + 1 < n
                    && chars[j - 1].1.is_alphanumeric()
                    && chars[j + 1].1.is_ascii_alphanumeric()
                {
                    j += 1;
                    continue;
                }
                if is_mapped_letter_punct(cj) {
                    let mut k = j;
                    while k < n && is_mapped_letter_punct(chars[k].1) {
                        k += 1;
                    }
                    if k < n && chars[k].1.is_alphanumeric() {
                        j = k;
                        continue;
                    }
                    // Punctuation at end of word — include it if we already have word chars
                    // (e.g. "pyf." should convert to "знаю.", not "зна.").
                    if j > i + 1 {
                        j = k;
                    }
                    break;
                }
                break;
            }
            let end = if j < n { chars[j].0 } else { s.len() };
            out.push(Token {
                start,
                end,
                script: script_of(&s[start..end]),
            });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Action;

    fn apply(fragment: &str, decision: &Decision) -> String {
        match &decision.action {
            Action::KeepUnchanged => fragment.to_owned(),
            Action::Replace(rep) => {
                let Some(slice) = rep.range.slice(fragment) else {
                    return format!("<invalid-range:{}>", rep.expected_original);
                };
                let mut out = String::new();
                out.push_str(&fragment[..rep.range.start]);
                out.push_str(&rep.replacement);
                out.push_str(&fragment[rep.range.end..]);
                let _ = slice;
                out
            }
        }
    }

    fn auto(fragment: &str, mode: Mode) -> Decision {
        decide(&SmartInput {
            fragment,
            active_range: None,
            current_layout: LayoutId::UsQwerty,
            mode,
        })
    }

    fn manual_all(fragment: &str) -> Decision {
        decide_manual(&ManualInput {
            fragment,
            target_range: None,
            cursor_utf16: fragment.encode_utf16().count(),
            selection_utf16: None,
            current_layout: LayoutId::UsQwerty,
        })
    }

    #[test]
    fn mapped_punctuation_requires_an_exact_word() {
        for (input, expected) in [
            ("hf,jnftn", "работает"),
            ("ye;yj", "нужно"),
            ("[jhjij", "хорошо"),
            (";bpym", "жизнь"),
            ("nt,z", "тебя"),
            ("ctnrf[", "сетках"),
            ("j,]trnt", "объекте"),
        ] {
            let d = decide_online_prefix(input, LayoutId::UsQwerty, Mode::Automatic);
            assert_eq!(apply(input, &d), expected);
            assert_eq!(apply(input, &manual_all(input)), expected);
        }
        for word in ["hello,", "user:admin", "foo[bar]", "a,b", "ghbdtn:"] {
            assert!(!mapped_word(word, false));
        }
    }

    #[test]
    fn simple_words_both_directions() {
        for mode in [Mode::Cautious, Mode::Automatic] {
            assert_eq!(apply("ghbdtn", &auto("ghbdtn", mode)), "привет");
            assert_eq!(apply("Ghbdtn", &auto("Ghbdtn", mode)), "Привет");
            assert_eq!(apply("руддщ", &auto("руддщ", mode)), "hello");
        }
        assert_eq!(apply("ghbdtn", &manual_all("ghbdtn")), "привет");
        assert_eq!(apply("руддщ", &manual_all("руддщ")), "hello");
    }

    #[test]
    fn multi_word_wrong_layout() {
        assert_eq!(
            apply("ghjdthm ljcneg", &auto("ghjdthm ljcneg", Mode::Automatic)),
            "проверь доступ"
        );
    }

    #[test]
    fn mixed_russian_with_tech_and_wrong_prefix() {
        let text = "проверь настройки firewall yf cthdtht";
        let d = auto(text, Mode::Automatic);
        assert_eq!(apply(text, &d), "проверь настройки firewall на сервере");
    }

    #[test]
    fn mixed_russian_with_protected_tech() {
        let text = "ghjdthm доступ к GitHub через VPN";
        let d = auto(text, Mode::Automatic);
        assert_eq!(apply(text, &d), "проверь доступ к GitHub через VPN");
    }

    #[test]
    fn keeps_valid_mixed_tech_sentence() {
        let text = "Проверь status службы Windows Update";
        let d = auto(text, Mode::Automatic);
        assert!(matches!(d.action, Action::KeepUnchanged));
    }

    #[test]
    fn vs_context_auto_and_manual() {
        let text = "сегодня vs работаем";
        let d = auto(text, Mode::Automatic);
        assert_eq!(apply(text, &d), "сегодня мы работаем");
        let dm = manual_all(text);
        assert_eq!(apply(text, &dm), "сегодня мы работаем");
    }

    #[test]
    fn vs_stays_without_russian_context_all_modes() {
        let inputs = ["Windows vs Linux", "vs code", "vs"];
        for text in inputs {
            for mode in [Mode::Cautious, Mode::Automatic, Mode::Advanced] {
                let d = auto(text, mode);
                assert!(
                    matches!(d.action, Action::KeepUnchanged),
                    "{text} mode {mode:?} -> {d:?}"
                );
                let d2 = decide_online_prefix(text, LayoutId::UsQwerty, mode);
                assert!(matches!(d2.action, Action::KeepUnchanged), "online {text}");
            }
            let dm = manual_all(text);
            assert!(
                matches!(dm.action, Action::KeepUnchanged),
                "manual {text} -> {dm:?}"
            );
        }
    }

    #[test]
    fn short_ok_requires_manual_or_context() {
        for mode in [Mode::Cautious, Mode::Automatic] {
            let d = auto("щл", mode);
            assert!(
                matches!(d.action, Action::KeepUnchanged),
                "auto {mode:?} {d:?}"
            );
            let on = decide_online_prefix("щл", LayoutId::RuJcuken, mode);
            assert!(
                matches!(on.action, Action::KeepUnchanged),
                "online {mode:?}"
            );
        }
        let dm = manual_all("щл");
        assert_eq!(apply("щл", &dm), "ok");
    }

    #[test]
    fn protected_powershell_stays_unchanged() {
        let text = "Get-ADUser -Filter * -Properties LastLogonDate";
        for mode in [Mode::Cautious, Mode::Automatic, Mode::Advanced] {
            let d = auto(text, mode);
            assert!(matches!(d.action, Action::KeepUnchanged), "{mode:?} {d:?}");
            assert_eq!(d.reason, ReasonCode::ProtectedFragment);
        }
        let dm = manual_all(text);
        assert!(matches!(dm.action, Action::KeepUnchanged));
    }

    #[test]
    fn online_prefix_complete_and_partial() {
        assert_eq!(
            apply(
                "ghbdtn ",
                &decide_online_prefix("ghbdtn ", LayoutId::UsQwerty, Mode::Automatic)
            ),
            "привет "
        );
        assert_eq!(
            apply(
                "ghbdtn",
                &decide_online_prefix("ghbdtn", LayoutId::UsQwerty, Mode::Automatic)
            ),
            "привет"
        );
        // Partial word should not be converted.
        let partial = decide_online_prefix("ghbd", LayoutId::UsQwerty, Mode::Automatic);
        assert!(matches!(partial.action, Action::KeepUnchanged));
    }

    #[test]
    fn manual_mode_abstains() {
        let text = "ghbdtn";
        let d = auto(text, Mode::Manual);
        assert!(matches!(d.action, Action::KeepUnchanged));
        assert_eq!(d.reason, ReasonCode::NoEvidenceAbstain);
    }

    #[test]
    fn valid_prose_kept() {
        let ru = "Проверь настройки и перезапусти службу после обновления.";
        let en = "Check the settings and restart the service after updating.";
        for text in [ru, en] {
            for mode in [Mode::Cautious, Mode::Automatic, Mode::Advanced] {
                let d = auto(text, mode);
                assert!(
                    matches!(d.action, Action::KeepUnchanged),
                    "{text} {mode:?} -> {d:?}"
                );
            }
            let dm = manual_all(text);
            assert!(
                matches!(dm.action, Action::KeepUnchanged),
                "manual {text} -> {dm:?}"
            );
        }
    }

    #[test]
    fn c_plus_plus_unchanged_and_single_letter_words() {
        let d = auto("C++", Mode::Automatic);
        assert!(matches!(d.action, Action::KeepUnchanged));

        let d2 = auto("z yt pyf.", Mode::Automatic);
        assert_eq!(apply("z yt pyf.", &d2), "я не знаю");
    }

    #[test]
    fn task2_c_plus_plus_and_single_caps() {
        let cases = ["C++", "plan B", "Vitamin C"];
        for case in cases {
            for mode in [Mode::Cautious, Mode::Automatic, Mode::Advanced] {
                let d = auto(case, mode);
                assert!(
                    matches!(d.action, Action::KeepUnchanged),
                    "auto {case} in {mode:?} should be unchanged, got {d:?}"
                );
            }
            let dm = manual_all(case);
            assert!(
                matches!(dm.action, Action::KeepUnchanged),
                "manual {case} should be unchanged, got {dm:?}"
            );
            let dop = decide_online_prefix(case, LayoutId::UsQwerty, Mode::Automatic);
            assert!(
                matches!(dop.action, Action::KeepUnchanged),
                "online_prefix {case} should be unchanged, got {dop:?}"
            );
        }

        // Context sentences
        let sent1 = "gjckt hf,jnftn C++";
        let d_sent1 = auto(sent1, Mode::Automatic);
        assert_eq!(apply(sent1, &d_sent1), "после работает C++");

        // Working normal conversions
        let d_z = auto("z yt pyf.", Mode::Automatic);
        assert_eq!(apply("z yt pyf.", &d_z), "я не знаю");

        let d_d = auto("d ljvt", Mode::Automatic);
        assert_eq!(apply("d ljvt", &d_d), "в доме");
    }

    // ---------------------------------------------------------------------------
    // Task 4: false positives.
    // ---------------------------------------------------------------------------

    #[test]
    fn task4_yaml_like_lines_are_not_protected() {
        // "ghbdtn: vbh" — not YAML, key is all consonants (wrong-layout indicator).
        let d = auto("ghbdtn: vbh", Mode::Automatic);
        assert_eq!(
            apply("ghbdtn: vbh", &d),
            "привет: мир",
            "ghbdtn: vbh should convert, got {d:?}"
        );

        // "Note: ghbdtn" — value is wrong-layout, should convert the value.
        let d = auto("Note: ghbdtn", Mode::Automatic);
        assert_eq!(
            apply("Note: ghbdtn", &d),
            "Note: привет",
            "Note: ghbdtn should convert value, got {d:?}"
        );

        // Real YAML must stay protected.
        let d = auto("name: John", Mode::Automatic);
        assert!(
            matches!(d.action, Action::KeepUnchanged),
            "real YAML key: value should stay protected, got {d:?}"
        );
        let d = auto("host: localhost", Mode::Automatic);
        assert!(
            matches!(d.action, Action::KeepUnchanged),
            "real YAML host: localhost should stay protected, got {d:?}"
        );
    }

    #[test]
    fn task4_file_extension_converts_fully() {
        // "ашду.ече" is "file.txt" in wrong layout; must convert fully or stay unchanged.
        let d = auto("ашду.ече", Mode::Automatic);
        let result = apply("ашду.ече", &d);
        assert!(
            result == "file.txt" || result == "ашду.ече",
            "ашду.ече should become file.txt or stay unchanged, got '{result}' ({d:?})"
        );
    }

    #[test]
    fn task4_single_letter_vars_in_context_unchanged() {
        let d = auto("A vs B test", Mode::Automatic);
        assert!(
            matches!(d.action, Action::KeepUnchanged),
            "A vs B test should stay unchanged, got {d:?}"
        );
        let dm = manual_all("A vs B test");
        assert!(
            matches!(dm.action, Action::KeepUnchanged),
            "manual A vs B test should stay unchanged, got {dm:?}"
        );
    }
}
