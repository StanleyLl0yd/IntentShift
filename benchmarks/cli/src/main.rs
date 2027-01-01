mod corpus;

use std::collections::HashSet;
use std::time::Instant;

use serde::Serialize;

use intentshift_core::layout::{self, Direction};
use intentshift_core::protect;
use intentshift_core::smart::{self, ManualInput, SmartInput};
use intentshift_core::types::{Action, Decision, LayoutId, Mode, Range, Utf16Range};
use intentshift_core::{
    AppCategory, FieldContext, Intent, Replacement, SafetySettings, TextSnapshot, TextVersion,
    force_convert, utf8_to_utf16_index,
};
use intentshift_platform::{
    Capabilities, EditReceipt, PlatformError, PreContextSnapshot, RunOutcome, SessionController,
    TargetIdentity, TextAdapter, VerifiedState,
};

const DATA_VERSION: &str = "m0-dict-2";
const EN_SRC: &str = include_str!("../../../dictionaries/en_common.txt");
const RU_SRC: &str = include_str!("../../../dictionaries/ru_common.txt");
const TECH_SRC: &str = include_str!("../../../dictionaries/tech_terms.txt");

const PROTECTED_SNIPPETS: &[&str] = &[
    "https://example.com/docs/42",
    "https://github.com/intentshift/demo",
    "report.docx",
    "config.yaml",
    "v1.2.3",
    "192.168.1.10/24",
    "--verbose",
    "C:\\Users\\demo\\notes.txt",
];

const RU_TEMPLATES: &[&str] = &[
    "{w} {w} {w}",
    "нужно {w} {w}",
    "проверь {w} и {w}",
    "сегодня {w} {w}",
    "он {w} {w} вчера",
    "мы {w} {w} сейчас",
    "если {w} то {w}",
    "после {w} {w} работает",
];

const EN_TEMPLATES: &[&str] = &[
    "{w} {w} {w}",
    "please {w} the {w}",
    "we should {w} this {w} today",
    "check the {w} and {w}",
    "if the {w} {w} then {w}",
    "he will {w} {w} tomorrow",
    "they {w} {w} now",
    "after the {w} {w} please",
];

struct CuratedCase {
    name: &'static str,
    interface: &'static str,
    input: &'static str,
    expected: &'static str,
    keep: bool,
    kind: &'static str,
    direction: &'static str,
}

const CURATED: &[CuratedCase] = &[
    CuratedCase {
        name: "manual-bang",
        interface: "caret",
        input: "ghbdtn!",
        expected: "привет!",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-period",
        interface: "caret",
        input: "ghbdtn.",
        expected: "привет.",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-question",
        interface: "caret",
        input: "rfr ltkf?",
        expected: "как дела?",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-english",
        interface: "caret",
        input: "руддщ!",
        expected: "hello!",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "manual-newline",
        interface: "caret",
        input: "ghbdtn\n",
        expected: "привет\n",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-letter-dot",
        interface: "caret",
        input: "pyf.",
        expected: "знаю",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "ghbdtn",
        interface: "auto",
        input: "ghbdtn",
        expected: "привет",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "Ghbdtn",
        interface: "auto",
        input: "Ghbdtn",
        expected: "Привет",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "GHBDTN",
        interface: "auto",
        input: "GHBDTN",
        expected: "ПРИВЕТ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "ru-hello",
        interface: "auto",
        input: "руддщ",
        expected: "hello",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "two-words",
        interface: "auto",
        input: "ghjdthm ljcneg",
        expected: "проверь доступ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "mixed-firewall",
        interface: "auto",
        input: "проверь настройки firewall yf cthdtht",
        expected: "проверь настройки firewall на сервере",
        keep: false,
        kind: "technical",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "mixed-github-vpn",
        interface: "auto",
        input: "ghjdthm доступ к GitHub через VPN",
        expected: "проверь доступ к GitHub через VPN",
        keep: false,
        kind: "technical",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "keep-windows-update",
        interface: "auto",
        input: "Проверь status службы Windows Update",
        expected: "Проверь status службы Windows Update",
        keep: true,
        kind: "technical",
        direction: "keep_ru",
    },
    CuratedCase {
        name: "vs-context",
        interface: "auto",
        input: "сегодня vs работаем",
        expected: "сегодня мы работаем",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "windows-vs-linux",
        interface: "auto",
        input: "Windows vs Linux",
        expected: "Windows vs Linux",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "vs-code",
        interface: "auto",
        input: "vs code",
        expected: "vs code",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "vs-alone",
        interface: "auto",
        input: "vs",
        expected: "vs",
        keep: true,
        kind: "prose",
        direction: "keep_en",
    },
    CuratedCase {
        name: "short-ok-auto",
        interface: "auto",
        input: "щл",
        expected: "щл",
        keep: true,
        kind: "prose",
        direction: "keep_ru",
    },
    CuratedCase {
        name: "protected-powershell",
        interface: "auto",
        input: "Get-ADUser -Filter * -Properties LastLogonDate",
        expected: "Get-ADUser -Filter * -Properties LastLogonDate",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "mixed-url",
        interface: "auto",
        input: "ghjdthm https://example.com b jnrhjq afqk",
        expected: "проверь https://example.com и открой файл",
        keep: false,
        kind: "technical",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "bash-command",
        interface: "auto",
        input: "sudo systemctl restart nginx",
        expected: "sudo systemctl restart nginx",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "correct-ru-prose",
        interface: "auto",
        input: "Проверь настройки и перезапусти службу после обновления.",
        expected: "Проверь настройки и перезапусти службу после обновления.",
        keep: true,
        kind: "prose",
        direction: "keep_ru",
    },
    CuratedCase {
        name: "correct-en-prose",
        interface: "auto",
        input: "Check the settings and restart the service.",
        expected: "Check the settings and restart the service.",
        keep: true,
        kind: "prose",
        direction: "keep_en",
    },
    CuratedCase {
        name: "url-only",
        interface: "auto",
        input: "https://github.com/example/repo?x=1",
        expected: "https://github.com/example/repo?x=1",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "powershell-path",
        interface: "auto",
        input: "Get-ChildItem -Path C:\\Users\\demo -Recurse",
        expected: "Get-ChildItem -Path C:\\Users\\demo -Recurse",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "powershell-quoted",
        interface: "auto",
        input: "powershell -NoProfile -Command \"Get-Service\"",
        expected: "powershell -NoProfile -Command \"Get-Service\"",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "manual-ok",
        interface: "manual",
        input: "щл",
        expected: "ok",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "manual-two-words",
        interface: "manual",
        input: "ghjdthm ljcneg",
        expected: "проверь доступ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-mixed",
        interface: "manual",
        input: "Проверь настройки firewall yf cthdtht",
        expected: "Проверь настройки firewall на сервере",
        keep: false,
        kind: "technical",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "manual-protected",
        interface: "manual",
        input: "Get-ADUser -Filter * -Properties LastLogonDate",
        expected: "Get-ADUser -Filter * -Properties LastLogonDate",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "online-space",
        interface: "online",
        input: "ghbdtn ",
        expected: "привет ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "online-word",
        interface: "online",
        input: "ghbdtn",
        expected: "привет",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "online-ru",
        interface: "online",
        input: "руддщ",
        expected: "hello",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "online-short",
        interface: "online",
        input: "щл",
        expected: "щл",
        keep: true,
        kind: "prose",
        direction: "keep_ru",
    },
    CuratedCase {
        name: "mapped-comma",
        interface: "auto",
        input: "hf,jnftn",
        expected: "работает",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "mapped-semicolon",
        interface: "online",
        input: "ye;yj",
        expected: "нужно",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "mapped-bracket",
        interface: "manual",
        input: "[jhjij",
        expected: "хорошо",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "mixed-keys",
        interface: "atomic_auto",
        input: "j,ce;lfkb",
        expected: "обсуждали",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "bracket-comma",
        interface: "atomic_manual",
        input: "[kt,",
        expected: "хлеб",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "unknown-comma",
        interface: "atomic_online",
        input: "z,kjrb",
        expected: "яблоки",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "arithmetic",
        interface: "auto",
        input: "x = b + c",
        expected: "x = b + c",
        keep: true,
        kind: "technical",
        direction: "keep_en",
    },
    CuratedCase {
        name: "force-Ghbdtn",
        interface: "force_us_to_ru",
        input: "Ghbdtn",
        expected: "Привет",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "force-GHBDTN",
        interface: "force_us_to_ru",
        input: "GHBDTN",
        expected: "ПРИВЕТ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "force-hello",
        interface: "force_ru_to_en",
        input: "руддщ",
        expected: "hello",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "force-ok",
        interface: "force_ru_to_en",
        input: "щл",
        expected: "ok",
        keep: false,
        kind: "prose",
        direction: "ru_to_en",
    },
    CuratedCase {
        name: "force-words",
        interface: "force_us_to_ru",
        input: "ghjdthm ljcneg",
        expected: "проверь доступ",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
    CuratedCase {
        name: "force-server",
        interface: "force_us_to_ru",
        input: "yf cthdtht",
        expected: "на сервере",
        keep: false,
        kind: "prose",
        direction: "en_to_ru",
    },
];

#[derive(Serialize)]
struct Metadata {
    version: String,
    os: String,
    arch: String,
    git_sha: String,
    data_version: String,
    samples: usize,
    seed: u64,
}

#[derive(Serialize, Clone)]
struct FixBucket {
    total: usize,
    correct: usize,
    missed: usize,
    abstained: usize,
    protected_violations: usize,
    success_rate: Option<f64>,
    ci_low: Option<f64>,
    ci_high: Option<f64>,
}

#[derive(Serialize, Clone)]
struct KeepBucket {
    total: usize,
    kept_correct: usize,
    false_positives: usize,
    protected_violations: usize,
    false_positive_rate: Option<f64>,
    ci_low: Option<f64>,
    ci_high: Option<f64>,
}

#[derive(Serialize)]
struct InterfaceReport {
    words: [WordCounts; 2],
    interface: String,
    fix_overall: FixBucket,
    fix_en_to_ru: FixBucket,
    fix_ru_to_en: FixBucket,
    fix_prose: FixBucket,
    fix_technical: FixBucket,
    keep_overall: KeepBucket,
    keep_ru_prose: KeepBucket,
    keep_ru_technical: KeepBucket,
    keep_en_prose: KeepBucket,
    keep_en_technical: KeepBucket,
}

#[derive(Serialize)]
struct CuratedReport {
    total: usize,
    passed: usize,
    failed: usize,
    keep_cases: usize,
    keep_false_positives: usize,
    protected_violations: usize,
    failures: Vec<FailureExample>,
}

#[derive(Serialize)]
struct SessionSmokeReport {
    cases: usize,
    passed: usize,
    failed: usize,
    details: Vec<String>,
}

#[derive(Serialize)]
struct LatencyReport {
    decisions: usize,
    mean_us: f64,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    max_us: f64,
    total_wall_ms: f64,
}

#[derive(Serialize, Clone)]
struct FailureExample {
    set: String,
    interface: String,
    category: String,
    direction: String,
    kind: String,
    input: String,
    expected: String,
    actual: String,
    reason: String,
}

#[derive(Serialize)]
struct Report {
    metadata: Metadata,
    curated: CuratedReport,
    session_controller: SessionSmokeReport,
    interfaces: Vec<InterfaceReport>,
    synthetic_cases: usize,
    latency: LatencyReport,
    failure_examples: Vec<FailureExample>,
}

#[derive(Default, Clone)]
struct FixAcc {
    total: usize,
    correct: usize,
    missed: usize,
    abstained: usize,
    protected_violations: usize,
}

#[derive(Default, Clone)]
struct KeepAcc {
    total: usize,
    kept_correct: usize,
    false_positives: usize,
    protected_violations: usize,
}

#[derive(Default, Clone)]
struct InterfaceAcc {
    words: [WordCounts; 2],
    fix_overall: FixAcc,
    fix_en_to_ru: FixAcc,
    fix_ru_to_en: FixAcc,
    fix_prose: FixAcc,
    fix_technical: FixAcc,
    keep_overall: KeepAcc,
    keep_ru_prose: KeepAcc,
    keep_ru_technical: KeepAcc,
    keep_en_prose: KeepAcc,
    keep_en_technical: KeepAcc,
}

impl FixAcc {
    fn finish(&self) -> FixBucket {
        let (rate, lo, hi) = wilson(self.correct, self.total);
        FixBucket {
            total: self.total,
            correct: self.correct,
            missed: self.missed,
            abstained: self.abstained,
            protected_violations: self.protected_violations,
            success_rate: rate,
            ci_low: lo,
            ci_high: hi,
        }
    }
}

impl KeepAcc {
    fn finish(&self) -> KeepBucket {
        let (rate, lo, hi) = wilson(self.false_positives, self.total);
        KeepBucket {
            total: self.total,
            kept_correct: self.kept_correct,
            false_positives: self.false_positives,
            protected_violations: self.protected_violations,
            false_positive_rate: rate,
            ci_low: lo,
            ci_high: hi,
        }
    }
}

fn wilson(num: usize, den: usize) -> (Option<f64>, Option<f64>, Option<f64>) {
    if den == 0 {
        return (None, None, None);
    }
    let n = den as f64;
    let p = num as f64 / n;
    let z = 1.959963984540054_f64;
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = z * ((p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt()) / denom;
    (
        Some(p),
        Some((center - half).max(0.0)),
        Some((center + half).min(1.0)),
    )
}

struct Pools {
    ru: Vec<&'static str>,
    en: Vec<&'static str>,
    tech_single: Vec<&'static str>,
    tech_lower: HashSet<String>,
}

struct Lcg {
    state: u64,
}

impl Lcg {
    fn new(seed: u64) -> Self {
        Self {
            state: seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407),
        }
    }

    fn next(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state >> 33
    }

    fn range(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() as usize) % n
        }
    }
}

struct SampleCase {
    input: String,
    expected: String,
    keep: bool,
    direction: &'static str,
    kind: &'static str,
    layout: LayoutId,
}

fn build_pools() -> Pools {
    let tech_lower: HashSet<String> = TECH_SRC
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.to_lowercase())
        .collect();
    let tech_single: Vec<&'static str> = TECH_SRC
        .lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && l.len() >= 3
                && !l.contains(' ')
                && l.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '#'))
        })
        .collect();
    let ru: Vec<&'static str> = RU_SRC
        .lines()
        .map(str::trim)
        .filter(|w| {
            let n = w.chars().count();
            (4..=10).contains(&n)
                && w.chars().all(|c| c.is_alphabetic())
                && !tech_lower.contains(&w.to_lowercase())
        })
        .collect();
    let en: Vec<&'static str> = EN_SRC
        .lines()
        .map(str::trim)
        .filter(|w| {
            let n = w.chars().count();
            (4..=10).contains(&n)
                && w.bytes().all(|b| b.is_ascii_alphabetic())
                && !tech_lower.contains(&w.to_lowercase())
        })
        .collect();
    Pools {
        ru,
        en,
        tech_single,
        tech_lower,
    }
}

fn sample_word<'a>(rng: &mut Lcg, pool: &[&'a str]) -> Option<&'a str> {
    if pool.is_empty() {
        None
    } else {
        let idx = rng.range(pool.len());
        pool.get(idx).copied()
    }
}

fn fill_template(template: &str, rng: &mut Lcg, pool: &[&'static str]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(pos) = rest.find("{w}") {
        out.push_str(&rest[..pos]);
        if let Some(w) = sample_word(rng, pool) {
            out.push_str(w);
        }
        rest = &rest[pos + 3..];
    }
    out.push_str(rest);
    out
}

fn add_technical(rng: &mut Lcg, prose: String, pools: &Pools) -> String {
    let snippet = if rng.range(100) < 60 {
        pools
            .tech_single
            .get(rng.range(pools.tech_single.len()))
            .copied()
            .unwrap_or("GitHub")
    } else {
        PROTECTED_SNIPPETS
            .get(rng.range(PROTECTED_SNIPPETS.len()))
            .copied()
            .unwrap_or("https://example.com/docs/42")
    };
    if rng.range(2) == 0 {
        format!("{snippet} {prose}")
    } else {
        format!("{prose} {snippet}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroundScript {
    Ru,
    En,
}

fn garble(text: &str, ground: GroundScript, tech_lower: &HashSet<String>) -> String {
    let spans = protect::detect_protected(text);
    let direction = match ground {
        GroundScript::Ru => Direction::RuToEn,
        GroundScript::En => Direction::UsToRu,
    };
    let gap = |from: usize, to: usize| {
        text[from..to]
            .char_indices()
            .map(|(i, c)| {
                let pos = from + i;
                if spans
                    .iter()
                    .any(|s| s.range.start <= pos && pos < s.range.end)
                {
                    c
                } else {
                    layout::map_char(c, direction).unwrap_or(c)
                }
            })
            .collect::<String>()
    };
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].1.is_alphabetic() {
            let start = chars[i].0;
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_alphabetic() {
                j += 1;
            }
            let end = if j < chars.len() {
                chars[j].0
            } else {
                text.len()
            };
            out.push_str(&gap(last, start));
            let tok = &text[start..end];
            let protected = spans
                .iter()
                .any(|s| start < s.range.end && s.range.start < end);
            if protected {
                out.push_str(tok);
            } else {
                match ground {
                    GroundScript::Ru => {
                        let has_cyr = tok.chars().any(|c| matches!(c, '\u{0400}'..='\u{04FF}'));
                        if has_cyr {
                            out.push_str(&layout::convert(tok, Direction::RuToEn));
                        } else {
                            out.push_str(tok);
                        }
                    }
                    GroundScript::En => {
                        if tok.is_ascii() && !tech_lower.contains(&tok.to_lowercase()) {
                            out.push_str(&layout::convert(tok, Direction::UsToRu));
                        } else {
                            out.push_str(tok);
                        }
                    }
                }
            }
            last = end;
            i = j;
        } else {
            i += 1;
        }
    }
    out.push_str(&gap(last, text.len()));
    out
}

fn generate_cases(count: usize, seed: u64, pools: &Pools) -> Vec<SampleCase> {
    let mut rng = Lcg::new(seed);
    let mut cases = Vec::with_capacity(count);
    for _ in 0..count {
        let roll = rng.range(100);
        if roll < 32 {
            let technical = rng.range(10) < 5;
            let tpl = RU_TEMPLATES
                .get(rng.range(RU_TEMPLATES.len()))
                .copied()
                .unwrap_or("{w} {w}");
            let prose = fill_template(tpl, &mut rng, &pools.ru);
            let ground = if technical {
                add_technical(&mut rng, prose, pools)
            } else {
                prose
            };
            let input = garble(&ground, GroundScript::Ru, &pools.tech_lower);
            cases.push(SampleCase {
                input,
                expected: ground,
                keep: false,
                direction: "en_to_ru",
                kind: if technical { "technical" } else { "prose" },
                layout: LayoutId::UsQwerty,
            });
        } else if roll < 52 {
            let technical = rng.range(10) < 5;
            let tpl = EN_TEMPLATES
                .get(rng.range(EN_TEMPLATES.len()))
                .copied()
                .unwrap_or("{w} {w}");
            let prose = fill_template(tpl, &mut rng, &pools.en);
            let ground = if technical {
                add_technical(&mut rng, prose, pools)
            } else {
                prose
            };
            let input = garble(&ground, GroundScript::En, &pools.tech_lower);
            cases.push(SampleCase {
                input,
                expected: ground,
                keep: false,
                direction: "ru_to_en",
                kind: if technical { "technical" } else { "prose" },
                layout: LayoutId::RuJcuken,
            });
        } else if roll < 76 {
            let technical = rng.range(10) < 5;
            let tpl = RU_TEMPLATES
                .get(rng.range(RU_TEMPLATES.len()))
                .copied()
                .unwrap_or("{w} {w}");
            let prose = fill_template(tpl, &mut rng, &pools.ru);
            let ground = if technical {
                add_technical(&mut rng, prose, pools)
            } else {
                prose
            };
            cases.push(SampleCase {
                input: ground.clone(),
                expected: ground,
                keep: true,
                direction: "keep_ru",
                kind: if technical { "technical" } else { "prose" },
                layout: LayoutId::RuJcuken,
            });
        } else {
            let technical = rng.range(10) < 5;
            let tpl = EN_TEMPLATES
                .get(rng.range(EN_TEMPLATES.len()))
                .copied()
                .unwrap_or("{w} {w}");
            let prose = fill_template(tpl, &mut rng, &pools.en);
            let ground = if technical {
                add_technical(&mut rng, prose, pools)
            } else {
                prose
            };
            cases.push(SampleCase {
                input: ground.clone(),
                expected: ground,
                keep: true,
                direction: "keep_en",
                kind: if technical { "technical" } else { "prose" },
                layout: LayoutId::UsQwerty,
            });
        }
    }
    cases
}

fn apply_decision(input: &str, decision: &Decision) -> Result<String, String> {
    match &decision.action {
        Action::KeepUnchanged => Ok(input.to_owned()),
        Action::Replace(rep) => {
            let Some(slice) = rep.range.slice(input) else {
                return Err("invalid range".to_owned());
            };
            if slice != rep.expected_original {
                return Err("expected_original mismatch".to_owned());
            }
            let mut out = String::with_capacity(input.len() + rep.replacement.len());
            out.push_str(&input[..rep.range.start]);
            out.push_str(&rep.replacement);
            out.push_str(&input[rep.range.end..]);
            Ok(out)
        }
    }
}

fn protected_changes(input: &str, decision: &Decision) -> usize {
    let Action::Replace(_) = &decision.action else {
        return 0;
    };
    let spans = protect::detect_protected(input);
    let Ok(result) = apply_decision(input, decision) else {
        return spans.len();
    };
    // Layout conversion maps one Unicode scalar to one scalar, not one byte.
    let mut output = result.chars();
    let mut cursor = 0;
    let mut changed = 0;
    for span in spans {
        let gap = input[cursor..span.range.start].chars().count();
        let original = &input[span.range.start..span.range.end];
        let count = original.chars().count();
        let actual: String = output.by_ref().skip(gap).take(count).collect();
        if actual != original {
            changed += 1;
        }
        cursor = span.range.end;
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn push_failure(
    failures: &mut Vec<FailureExample>,
    set: &str,
    interface: &str,
    category: &str,
    direction: &str,
    kind: &str,
    input: &str,
    expected: &str,
    actual: &str,
    reason: &str,
) {
    if failures.len() < 120 {
        failures.push(FailureExample {
            set: set.to_owned(),
            interface: interface.to_owned(),
            category: category.to_owned(),
            direction: direction.to_owned(),
            kind: kind.to_owned(),
            input: input.to_owned(),
            expected: expected.to_owned(),
            actual: actual.to_owned(),
            reason: reason.to_owned(),
        });
    }
}

fn record_fix(acc: &mut FixAcc, correct: bool, abstained: bool, violations: usize) {
    acc.total += 1;
    if correct {
        acc.correct += 1;
    } else {
        acc.missed += 1;
    }
    if abstained {
        acc.abstained += 1;
    }
    acc.protected_violations += violations;
}

fn record_keep(acc: &mut KeepAcc, correct: bool, violations: usize) {
    acc.total += 1;
    if correct {
        acc.kept_correct += 1;
    } else {
        acc.false_positives += 1;
    }
    acc.protected_violations += violations;
}

#[derive(Debug, Default, Clone, Copy, Serialize)]
struct WordCounts {
    total: usize,
    corrected: usize,
    clean: usize,
    false_positives: usize,
}

impl WordCounts {
    fn score(&mut self, case: &SampleCase, actual: &str) {
        let expected: Vec<_> = case.expected.chars().collect();
        let input: Vec<_> = case.input.chars().collect();
        let output: Vec<_> = actual.chars().collect();
        assert_eq!(expected.len(), input.len());
        assert_eq!(expected.len(), output.len());
        let mut i = 0;
        while i < expected.len() {
            if !expected[i].is_alphabetic() {
                i += 1;
                continue;
            }
            let start = i;
            while i < expected.len() && expected[i].is_alphabetic() {
                i += 1;
            }
            let correct = output[start..i] == expected[start..i];
            if case.keep {
                self.clean += 1;
                self.false_positives += usize::from(!correct);
            } else if input[start..i] != expected[start..i] {
                self.total += 1;
                self.corrected += usize::from(correct);
            }
        }
    }
}

fn evaluate_case(
    interface: &str,
    case: &SampleCase,
    decision: &Decision,
    acc: &mut InterfaceAcc,
    failures: &mut Vec<FailureExample>,
) {
    let violations = protected_changes(&case.input, decision);
    match apply_decision(&case.input, decision) {
        Ok(actual) => {
            let en = matches!(case.direction, "ru_to_en" | "keep_en");
            acc.words[usize::from(en)].score(case, &actual);
            let correct = actual == case.expected;
            let abstained = matches!(decision.action, Action::KeepUnchanged);
            let reason = format!("{:?}", decision.reason);
            if case.keep {
                record_keep(&mut acc.keep_overall, correct, violations);
                match (case.direction, case.kind) {
                    ("keep_ru", "prose") => {
                        record_keep(&mut acc.keep_ru_prose, correct, violations)
                    }
                    ("keep_ru", "technical") => {
                        record_keep(&mut acc.keep_ru_technical, correct, violations)
                    }
                    ("keep_en", "prose") => {
                        record_keep(&mut acc.keep_en_prose, correct, violations)
                    }
                    ("keep_en", "technical") => {
                        record_keep(&mut acc.keep_en_technical, correct, violations)
                    }
                    _ => {}
                }
                if !correct {
                    push_failure(
                        failures,
                        "synthetic",
                        interface,
                        "false_positive",
                        case.direction,
                        case.kind,
                        &case.input,
                        &case.expected,
                        &actual,
                        &reason,
                    );
                }
            } else {
                record_fix(&mut acc.fix_overall, correct, abstained, violations);
                match case.direction {
                    "en_to_ru" => record_fix(&mut acc.fix_en_to_ru, correct, abstained, violations),
                    "ru_to_en" => record_fix(&mut acc.fix_ru_to_en, correct, abstained, violations),
                    _ => {}
                }
                match case.kind {
                    "prose" => record_fix(&mut acc.fix_prose, correct, abstained, violations),
                    "technical" => {
                        record_fix(&mut acc.fix_technical, correct, abstained, violations)
                    }
                    _ => {}
                }
                if !correct {
                    push_failure(
                        failures,
                        "synthetic",
                        interface,
                        if abstained {
                            "miss_abstain"
                        } else {
                            "miss_wrong"
                        },
                        case.direction,
                        case.kind,
                        &case.input,
                        &case.expected,
                        &actual,
                        &reason,
                    );
                }
            }
        }
        Err(err) => {
            if case.keep {
                record_keep(&mut acc.keep_overall, false, violations);
                record_keep(
                    match (case.direction, case.kind) {
                        ("keep_ru", "prose") => &mut acc.keep_ru_prose,
                        ("keep_ru", "technical") => &mut acc.keep_ru_technical,
                        ("keep_en", "prose") => &mut acc.keep_en_prose,
                        _ => &mut acc.keep_en_technical,
                    },
                    false,
                    violations,
                );
            } else {
                record_fix(&mut acc.fix_overall, false, false, violations);
                match case.direction {
                    "en_to_ru" => record_fix(&mut acc.fix_en_to_ru, false, false, violations),
                    "ru_to_en" => record_fix(&mut acc.fix_ru_to_en, false, false, violations),
                    _ => {}
                }
                match case.kind {
                    "prose" => record_fix(&mut acc.fix_prose, false, false, violations),
                    "technical" => record_fix(&mut acc.fix_technical, false, false, violations),
                    _ => {}
                }
            }
            push_failure(
                failures,
                "synthetic",
                interface,
                "invalid_decision",
                case.direction,
                case.kind,
                &case.input,
                &case.expected,
                &format!("<error: {err}>"),
                "invalid",
            );
        }
    }
}

fn curated_layout(direction: &str) -> LayoutId {
    match direction {
        "en_to_ru" => LayoutId::UsQwerty,
        "ru_to_en" => LayoutId::RuJcuken,
        "keep_ru" => LayoutId::RuJcuken,
        _ => LayoutId::UsQwerty,
    }
}

fn run_curated(failures: &mut Vec<FailureExample>) -> CuratedReport {
    let mut total = 0usize;
    let mut passed = 0usize;
    let mut keep_cases = 0usize;
    let mut keep_fp = 0usize;
    let mut protected_violations = 0usize;
    let mut curated_failures: Vec<FailureExample> = Vec::new();

    for case in CURATED {
        let layout_id = curated_layout(case.direction);
        let atomic = case.interface.strip_prefix("atomic_");
        let interface = atomic.unwrap_or(case.interface);
        let (result, decision): (Result<String, String>, Option<Decision>) = match interface {
            "auto" => {
                let d = smart::decide(&SmartInput {
                    fragment: case.input,
                    active_range: None,
                    current_layout: layout_id,
                    mode: Mode::Automatic,
                });
                let r = apply_decision(case.input, &d);
                (r, Some(d))
            }
            "manual" | "caret" => {
                let d = smart::decide_manual(&ManualInput {
                    fragment: case.input,
                    target_range: (interface == "manual").then_some(Range {
                        start: 0,
                        end: case.input.len(),
                    }),
                    cursor_utf16: case.input.encode_utf16().count(),
                    selection_utf16: None,
                    current_layout: layout_id,
                });
                let r = apply_decision(case.input, &d);
                (r, Some(d))
            }
            "online" => {
                let d = smart::decide_online_prefix(case.input, layout_id, Mode::Automatic);
                let r = apply_decision(case.input, &d);
                (r, Some(d))
            }
            "force_us_to_ru" => (Ok(force_convert(case.input, Direction::UsToRu)), None),
            "force_ru_to_en" => (Ok(force_convert(case.input, Direction::RuToEn)), None),
            _ => (Err("unknown interface".to_owned()), None),
        };
        total += 1;
        if case.keep {
            keep_cases += 1;
        }
        if let Some(d) = &decision {
            protected_violations += protected_changes(case.input, d);
        }
        let actual = match &result {
            Ok(s) => s.clone(),
            Err(e) => format!("<error: {e}>"),
        };
        if actual == case.expected || (atomic.is_some() && actual == case.input) {
            passed += 1;
        } else {
            if case.keep {
                keep_fp += 1;
            }
            let reason = decision
                .as_ref()
                .map(|d| format!("{:?}", d.reason))
                .unwrap_or_else(|| "force".to_owned());
            curated_failures.push(FailureExample {
                set: format!("curated:{}", case.name),
                interface: case.interface.to_owned(),
                category: if case.keep { "false_positive" } else { "miss" }.to_owned(),
                direction: case.direction.to_owned(),
                kind: case.kind.to_owned(),
                input: case.input.to_owned(),
                expected: case.expected.to_owned(),
                actual,
                reason,
            });
        }
    }
    for f in curated_failures.iter().take(10) {
        failures.push(f.clone());
    }
    CuratedReport {
        total,
        passed,
        failed: total.saturating_sub(passed),
        keep_cases,
        keep_false_positives: keep_fp,
        protected_violations,
        failures: curated_failures,
    }
}

struct BenchAdapter {
    text: String,
    layout: LayoutId,
    cursor_utf16: usize,
    version: u64,
    context: FieldContext,
}

impl BenchAdapter {
    fn new(text: &str, layout: LayoutId) -> Self {
        Self {
            text: text.to_owned(),
            layout,
            cursor_utf16: text.encode_utf16().count(),
            version: 1,
            context: FieldContext::safe_plain(AppCategory::TextEditor),
        }
    }

    fn pre(&self) -> PreContextSnapshot {
        PreContextSnapshot {
            target: TargetIdentity {
                window_id: 7,
                focus_generation: 1,
            },
            context: self.context.clone(),
            exe_name: Some("bench.exe".to_owned()),
        }
    }
}

impl TextAdapter for BenchAdapter {
    fn inspect_before_read(&self) -> Result<PreContextSnapshot, PlatformError> {
        Ok(self.pre())
    }

    fn read_verified(&mut self) -> Result<VerifiedState, PlatformError> {
        Ok(VerifiedState {
            pre: self.pre(),
            snapshot: TextSnapshot {
                text: self.text.clone(),
                version: TextVersion(self.version),
                cursor_utf16: self.cursor_utf16,
                selection_utf16: None,
            },
            layout: self.layout,
            caps: Capabilities {
                can_read_text: true,
                can_replace_range: true,
                can_switch_layout: true,
                can_undo_own_edit: true,
            },
        })
    }

    fn verify_still_current(
        &self,
        expected: &VerifiedState,
        range: Range,
        expected_original: &str,
    ) -> Result<(), PlatformError> {
        if expected.snapshot.text != self.text {
            return Err(PlatformError::StaleSnapshot);
        }
        let Some(slice) = range.slice(&self.text) else {
            return Err(PlatformError::StaleSnapshot);
        };
        if slice != expected_original {
            return Err(PlatformError::SelectionMismatch);
        }
        Ok(())
    }

    fn replace_range_verified(
        &mut self,
        expected: &VerifiedState,
        replacement: &Replacement,
    ) -> Result<EditReceipt, PlatformError> {
        let Some(slice) = replacement.range.slice(&self.text) else {
            return Err(PlatformError::StaleSnapshot);
        };
        if slice != replacement.expected_original {
            return Err(PlatformError::SelectionMismatch);
        }
        let before_version = TextVersion(self.version);
        let mut new_text = String::new();
        new_text.push_str(&self.text[..replacement.range.start]);
        new_text.push_str(&replacement.replacement);
        new_text.push_str(&self.text[replacement.range.end..]);
        let replaced_text = slice.to_owned();
        self.text = new_text;
        self.version += 1;
        let after_version = TextVersion(self.version);
        let start_utf16 = utf8_to_utf16_index(&self.text, replacement.range.start).unwrap_or(0);
        let end_utf16 = start_utf16 + replacement.replacement.encode_utf16().count();
        Ok(EditReceipt {
            target: expected.pre.target,
            before_version,
            after_version,
            inserted_range_utf16: (start_utf16, end_utf16),
            inserted_text: replacement.replacement.clone(),
            replaced_text,
            layout_before: expected.layout,
            layout_switched: false,
            undone: false,
        })
    }

    fn switch_layout(&mut self, layout: LayoutId) -> Result<(), PlatformError> {
        self.layout = layout;
        Ok(())
    }

    fn current_layout(&self) -> Result<LayoutId, PlatformError> {
        Ok(self.layout)
    }

    fn undo_receipt(&mut self, receipt: &EditReceipt) -> Result<(), PlatformError> {
        let (s, e) = receipt.inserted_range_utf16;
        let Some(byte_range) = Range::from_utf16(&self.text, Utf16Range { start: s, end: e })
        else {
            return Err(PlatformError::SelectionMismatch);
        };
        let Some(slice) = byte_range.slice(&self.text) else {
            return Err(PlatformError::SelectionMismatch);
        };
        if slice != receipt.inserted_text {
            return Err(PlatformError::SelectionMismatch);
        }
        let mut new_text = String::new();
        new_text.push_str(&self.text[..byte_range.start]);
        new_text.push_str(&receipt.replaced_text);
        new_text.push_str(&self.text[byte_range.end..]);
        self.text = new_text;
        self.version += 1;
        Ok(())
    }

    fn clear_context(&mut self) {}
}

fn run_session_smoke() -> SessionSmokeReport {
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut details = Vec::new();
    let mut total = 0usize;

    let cases: &[(&str, Mode, Intent, &str, LayoutId)] = &[
        (
            "ghbdtn",
            Mode::Automatic,
            Intent::AutomaticTrigger,
            "привет",
            LayoutId::UsQwerty,
        ),
        (
            "проверь настройки firewall yf cthdtht",
            Mode::Automatic,
            Intent::AutomaticTrigger,
            "проверь настройки firewall на сервере",
            LayoutId::UsQwerty,
        ),
        (
            "Get-ADUser -Filter * -Properties LastLogonDate",
            Mode::Automatic,
            Intent::AutomaticTrigger,
            "Get-ADUser -Filter * -Properties LastLogonDate",
            LayoutId::UsQwerty,
        ),
        (
            "ghbdtn",
            Mode::Manual,
            Intent::ManualSmart,
            "привет",
            LayoutId::UsQwerty,
        ),
    ];

    for (input, mode, intent, expected, layout) in cases {
        total += 1;
        let mut adapter = BenchAdapter::new(input, *layout);
        let mut controller = SessionController::new(*mode);
        let settings = SafetySettings {
            excluded_executables: Vec::new(),
            mode: *mode,
        };
        let outcome = controller.execute(&mut adapter, &settings, *intent, None, 0);
        let ok = adapter.text == *expected
            && matches!(
                outcome,
                RunOutcome::Applied { .. } | RunOutcome::Kept { .. }
            );
        if ok {
            passed += 1;
        } else {
            failed += 1;
            details.push(format!(
                "input={input:?} expected={expected:?} actual={:?} outcome={outcome:?}",
                adapter.text
            ));
        }
    }

    // Manual mode must deny an automatic trigger and leave text untouched.
    total += 1;
    let mut adapter = BenchAdapter::new("ghbdtn", LayoutId::UsQwerty);
    let mut controller = SessionController::new(Mode::Manual);
    let settings = SafetySettings {
        excluded_executables: Vec::new(),
        mode: Mode::Manual,
    };
    let outcome = controller.execute(&mut adapter, &settings, Intent::AutomaticTrigger, None, 0);
    let ok = matches!(
        outcome,
        RunOutcome::Denied {
            reason: intentshift_core::DenyReason::ModeDisallowsAutomatic
        }
    ) && adapter.text == "ghbdtn";
    if ok {
        passed += 1;
    } else {
        failed += 1;
        details.push(format!(
            "manual-denied outcome={outcome:?} text={:?}",
            adapter.text
        ));
    }

    // Undo restores the exact original text.
    total += 1;
    let mut adapter = BenchAdapter::new("ghbdtn", LayoutId::UsQwerty);
    let mut controller = SessionController::new(Mode::Automatic);
    let settings = SafetySettings {
        excluded_executables: Vec::new(),
        mode: Mode::Automatic,
    };
    let outcome = controller.execute(&mut adapter, &settings, Intent::AutomaticTrigger, None, 0);
    let undo_ok = controller.undo(&mut adapter, &settings, 0).is_ok();
    let ok = undo_ok && adapter.text == "ghbdtn" && matches!(outcome, RunOutcome::Applied { .. });
    if ok {
        passed += 1;
    } else {
        failed += 1;
        details.push(format!("undo outcome={outcome:?} text={:?}", adapter.text));
    }

    SessionSmokeReport {
        cases: total,
        passed,
        failed,
        details,
    }
}

fn warmup() {
    let inputs = [
        "ghbdtn",
        "проверь настройки firewall yf cthdtht",
        "Check the settings and restart the service.",
        "Get-ADUser -Filter * -Properties LastLogonDate",
    ];
    for _ in 0..50 {
        for input in inputs {
            let _ = smart::decide(&SmartInput {
                fragment: input,
                active_range: None,
                current_layout: LayoutId::UsQwerty,
                mode: Mode::Automatic,
            });
            let _ = smart::decide_manual(&ManualInput {
                fragment: input,
                target_range: Some(Range {
                    start: 0,
                    end: input.len(),
                }),
                cursor_utf16: input.encode_utf16().count(),
                selection_utf16: None,
                current_layout: LayoutId::UsQwerty,
            });
            let _ = smart::decide_online_prefix(input, LayoutId::UsQwerty, Mode::Automatic);
        }
    }
}

fn git_sha() -> String {
    if let Some(sha) = option_env!("GIT_SHA") {
        return sha.to_owned();
    }
    if let Ok(output) = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        && output.status.success()
        && let Ok(text) = String::from_utf8(output.stdout)
    {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    "unknown".to_owned()
}

fn percentile(sorted: &[u64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    let idx = idx.min(sorted.len() - 1);
    sorted.get(idx).copied().unwrap_or(0) as f64 / 1000.0
}

fn fix_acc_to_interface(acc: &InterfaceAcc, name: &str) -> InterfaceReport {
    InterfaceReport {
        words: acc.words,
        interface: name.to_owned(),
        fix_overall: acc.fix_overall.finish(),
        fix_en_to_ru: acc.fix_en_to_ru.finish(),
        fix_ru_to_en: acc.fix_ru_to_en.finish(),
        fix_prose: acc.fix_prose.finish(),
        fix_technical: acc.fix_technical.finish(),
        keep_overall: acc.keep_overall.finish(),
        keep_ru_prose: acc.keep_ru_prose.finish(),
        keep_ru_technical: acc.keep_ru_technical.finish(),
        keep_en_prose: acc.keep_en_prose.finish(),
        keep_en_technical: acc.keep_en_technical.finish(),
    }
}

fn fmt_opt_pct(v: Option<f64>) -> String {
    match v {
        Some(x) => format!("{:.2}%", x * 100.0),
        None => "n/a".to_owned(),
    }
}

fn print_report(report: &Report) {
    println!(
        "IntentShift M0 benchmark: intentshift-bench {} (data {}, git {})",
        report.metadata.version, report.metadata.data_version, report.metadata.git_sha
    );
    println!(
        "platform: {}/{}  samples: {}  seed: {}",
        report.metadata.os, report.metadata.arch, report.metadata.samples, report.metadata.seed
    );
    println!(
        "\nCurated: {}/{} passed, keep false positives: {}, protected violations: {}",
        report.curated.passed,
        report.curated.total,
        report.curated.keep_false_positives,
        report.curated.protected_violations
    );
    if !report.curated.failures.is_empty() {
        for f in &report.curated.failures {
            println!(
                "  CURATED FAIL [{} {} {}] input={:?} expected={:?} actual={:?} reason={}",
                f.interface, f.direction, f.kind, f.input, f.expected, f.actual, f.reason
            );
        }
    }
    println!(
        "SessionController smoke: {}/{} passed (failed {})",
        report.session_controller.passed,
        report.session_controller.cases,
        report.session_controller.failed
    );
    for d in &report.session_controller.details {
        println!("  {d}");
    }
    for iface in &report.interfaces {
        println!("\nInterface: {}", iface.interface);
        println!(
            "  fix overall: {}/{} correct ({}), missed {}, abstained {}, protected violations {}, rate {} CI [{}, {}]",
            iface.fix_overall.correct,
            iface.fix_overall.total,
            fmt_opt_pct(iface.fix_overall.success_rate),
            iface.fix_overall.missed,
            iface.fix_overall.abstained,
            iface.fix_overall.protected_violations,
            fmt_opt_pct(iface.fix_overall.success_rate),
            fmt_opt_pct(iface.fix_overall.ci_low),
            fmt_opt_pct(iface.fix_overall.ci_high)
        );
        println!(
            "  EN->RU (fix to Russian): {}/{} correct ({}), missed {}, abstained {}, protected violations {}",
            iface.fix_en_to_ru.correct,
            iface.fix_en_to_ru.total,
            fmt_opt_pct(iface.fix_en_to_ru.success_rate),
            iface.fix_en_to_ru.missed,
            iface.fix_en_to_ru.abstained,
            iface.fix_en_to_ru.protected_violations
        );
        println!(
            "  RU->EN (fix to English): {}/{} correct ({}), missed {}, abstained {}, protected violations {}",
            iface.fix_ru_to_en.correct,
            iface.fix_ru_to_en.total,
            fmt_opt_pct(iface.fix_ru_to_en.success_rate),
            iface.fix_ru_to_en.missed,
            iface.fix_ru_to_en.abstained,
            iface.fix_ru_to_en.protected_violations
        );
        println!(
            "  fix prose: {}/{} correct ({}), missed {}, abstained {}",
            iface.fix_prose.correct,
            iface.fix_prose.total,
            fmt_opt_pct(iface.fix_prose.success_rate),
            iface.fix_prose.missed,
            iface.fix_prose.abstained
        );
        println!(
            "  fix technical: {}/{} correct ({}), missed {}, abstained {}",
            iface.fix_technical.correct,
            iface.fix_technical.total,
            fmt_opt_pct(iface.fix_technical.success_rate),
            iface.fix_technical.missed,
            iface.fix_technical.abstained
        );
        println!(
            "  keep overall: {}/{} kept ({}), false positives {}, protected violations {}",
            iface.keep_overall.kept_correct,
            iface.keep_overall.total,
            fmt_opt_pct(iface.keep_overall.false_positive_rate),
            iface.keep_overall.false_positives,
            iface.keep_overall.protected_violations
        );
        for (label, b) in [
            ("keep RU prose", &iface.keep_ru_prose),
            ("keep RU technical", &iface.keep_ru_technical),
            ("keep EN prose", &iface.keep_en_prose),
            ("keep EN technical", &iface.keep_en_technical),
        ] {
            println!(
                "  {label}: {}/{} kept, false positives {} ({})",
                b.kept_correct,
                b.total,
                b.false_positives,
                fmt_opt_pct(b.false_positive_rate)
            );
        }
    }
    println!(
        "\nLatency ({} decisions): mean {:.2} us, p50 {:.2} us, p95 {:.2} us, p99 {:.2} us, max {:.2} us; total wall {:.1} ms",
        report.latency.decisions,
        report.latency.mean_us,
        report.latency.p50_us,
        report.latency.p95_us,
        report.latency.p99_us,
        report.latency.max_us,
        report.latency.total_wall_ms
    );
    println!("\nFailure examples ({}):", report.failure_examples.len());
    for f in &report.failure_examples {
        println!(
            "  [{} {} {} {} {}] input={:?} expected={:?} actual={:?} reason={}",
            f.set,
            f.interface,
            f.category,
            f.direction,
            f.kind,
            f.input,
            f.expected,
            f.actual,
            f.reason
        );
    }
}

struct Args {
    samples: usize,
    seed: u64,
    json: Option<String>,
}

enum CliAction {
    Corpus,
    Run(Args),
    Version,
    Help,
}

fn parse_args(raw: &[String]) -> Result<CliAction, String> {
    let mut samples = 4000usize;
    let mut seed = 42u64;
    let mut json = None;
    let mut i = 0usize;
    while i < raw.len() {
        let arg = &raw[i];
        match arg.as_str() {
            "--version" | "-V" => return Ok(CliAction::Version),
            "--help" | "-h" => return Ok(CliAction::Help),
            "--corpus" if raw.len() == 1 => return Ok(CliAction::Corpus),
            "--json" => {
                let Some(path) = raw.get(i + 1) else {
                    return Err("--json requires a path".to_owned());
                };
                json = Some(path.clone());
                i += 2;
            }
            "--samples" => {
                let Some(val) = raw.get(i + 1) else {
                    return Err("--samples requires a number".to_owned());
                };
                let parsed = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --samples value: {val}"))?;
                if parsed == 0 {
                    return Err("--samples must be greater than zero".to_owned());
                }
                samples = parsed;
                i += 2;
            }
            "--seed" => {
                let Some(val) = raw.get(i + 1) else {
                    return Err("--seed requires a number".to_owned());
                };
                seed = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --seed value: {val}"))?;
                i += 2;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(CliAction::Run(Args {
        samples,
        seed,
        json,
    }))
}

fn replay_words(
    input: &str,
    mut layout: LayoutId,
    latencies: &mut Vec<u64>,
) -> Result<Decision, String> {
    let mut prefix = String::new();
    let mut last_edit = None;
    let terminated = format!("{input} ");
    for chunk in terminated.split_inclusive(char::is_whitespace) {
        prefix.push_str(chunk);
        let start = Instant::now();
        let decision = smart::decide_online_prefix(&prefix, layout, Mode::Automatic);
        latencies.push(start.elapsed().as_nanos() as u64);
        if let intentshift_core::NextLayout::Switch(next) = decision.next_layout {
            layout = next;
        }
        if matches!(decision.action, Action::Replace(_)) {
            prefix = apply_decision(&prefix, &decision)?;
            last_edit = Some(decision);
        }
    }
    if prefix.pop() != Some(' ') {
        return Err("lost online delimiter".into());
    }
    // Score the final text against the original sample, never feed it back into the engine.
    let Some(mut summary) = last_edit else {
        return Ok(Decision::keep(
            intentshift_core::ReasonCode::NoEvidenceAbstain,
            0.0,
        ));
    };
    summary.action = Action::Replace(Replacement {
        range: Range {
            start: 0,
            end: input.len(),
        },
        expected_original: input.to_owned(),
        replacement: prefix,
    });
    Ok(summary)
}

fn run(args: Args) -> Result<(), String> {
    warmup();
    let pools = build_pools();
    let cases = generate_cases(args.samples, args.seed, &pools);
    let mut failures: Vec<FailureExample> = Vec::new();

    let bench_start = Instant::now();
    let curated = run_curated(&mut failures);
    let session_controller = run_session_smoke();

    let mut acc_phrase = InterfaceAcc::default();
    let mut acc_manual = InterfaceAcc::default();
    let mut acc_online = InterfaceAcc::default();
    let mut latencies: Vec<u64> = Vec::with_capacity(cases.len() * 3);

    for case in &cases {
        let t0 = Instant::now();
        let d_phrase = smart::decide(&SmartInput {
            fragment: &case.input,
            active_range: None,
            current_layout: case.layout,
            mode: Mode::Automatic,
        });
        latencies.push(t0.elapsed().as_nanos() as u64);
        evaluate_case(
            "phrase_auto",
            case,
            &d_phrase,
            &mut acc_phrase,
            &mut failures,
        );

        let t1 = Instant::now();
        let d_manual = smart::decide_manual(&ManualInput {
            fragment: &case.input,
            target_range: Some(Range {
                start: 0,
                end: case.input.len(),
            }),
            cursor_utf16: case.input.encode_utf16().count(),
            selection_utf16: None,
            current_layout: case.layout,
        });
        latencies.push(t1.elapsed().as_nanos() as u64);
        evaluate_case("manual", case, &d_manual, &mut acc_manual, &mut failures);

        let d_online = replay_words(&case.input, case.layout, &mut latencies)?;
        evaluate_case(
            "online_prefix",
            case,
            &d_online,
            &mut acc_online,
            &mut failures,
        );
    }
    let total_wall_ms = bench_start.elapsed().as_secs_f64() * 1000.0;

    latencies.sort_unstable();
    let decisions = latencies.len();
    let mean_us = if decisions == 0 {
        0.0
    } else {
        let sum: u128 = latencies.iter().map(|&v| v as u128).sum();
        (sum as f64 / decisions as f64) / 1000.0
    };
    let latency = LatencyReport {
        decisions,
        mean_us,
        p50_us: percentile(&latencies, 0.50),
        p95_us: percentile(&latencies, 0.95),
        p99_us: percentile(&latencies, 0.99),
        max_us: latencies.last().copied().unwrap_or(0) as f64 / 1000.0,
        total_wall_ms,
    };

    let interfaces = vec![
        fix_acc_to_interface(&acc_phrase, "phrase_auto"),
        fix_acc_to_interface(&acc_manual, "manual"),
        fix_acc_to_interface(&acc_online, "online_prefix"),
    ];

    let metadata = Metadata {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        git_sha: git_sha(),
        data_version: DATA_VERSION.to_owned(),
        samples: args.samples,
        seed: args.seed,
    };

    let failure_examples: Vec<FailureExample> = failures.into_iter().take(30).collect();

    let report = Report {
        metadata,
        curated,
        session_controller,
        interfaces,
        synthetic_cases: args.samples,
        latency,
        failure_examples,
    };

    print_report(&report);

    if let Some(path) = args.json {
        let json = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize report: {e}"))?;
        std::fs::write(&path, json).map_err(|e| format!("failed to write {path}: {e}"))?;
        println!("\nJSON report written to {path}");
    }
    Ok(())
}

fn print_help() {
    println!(
        "intentshift-bench {}\nOffline synthetic layout-conversion benchmark and CLI harness.\n\nUsage: intentshift-bench [OPTIONS]\n\nOptions:\n  --corpus           Print independent word report as JSON (standalone)\n  --version          Print version\n  --help             Print this help\n  --samples <N>      Total synthetic cases (default 4000)\n  --seed <u64>       PRNG seed (default 42)\n  --json <path>      Also write the full JSON report to <path>\n\nWith no options, runs the benchmark and prints a human-readable report.\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&raw) {
        Ok(CliAction::Corpus) => {
            if let Err(err) = corpus::run() {
                eprintln!("error: {err}");
                std::process::exit(1);
            }
        }
        Ok(CliAction::Version) => {
            println!("intentshift-bench {}", env!("CARGO_PKG_VERSION"));
        }
        Ok(CliAction::Help) => print_help(),
        Ok(CliAction::Run(args)) => {
            if let Err(err) = run(args) {
                eprintln!("error: {err}");
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("error: {err}\n");
            print_help();
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intentshift_core::{NextLayout, ReasonCode};

    #[test]
    fn replay_applies_each_prefix_before_the_next_word() -> Result<(), String> {
        let input = "ghbdtn ghbdtn";
        let mut times = Vec::new();
        let decision = replay_words(input, LayoutId::UsQwerty, &mut times)?;
        assert_eq!(times.len(), 2);
        assert_eq!(apply_decision(input, &decision)?, "привет привет");
        Ok(())
    }

    #[test]
    fn session_regressions() {
        let report = run_session_smoke();
        assert_eq!(report.failed, 0, "{:?}", report.details);
    }

    #[test]
    fn protected_spans_follow_scalar_offsets_and_detect_partial_damage() {
        let input = "ghbdtn https://example.com vbh https://example.com";
        let score = |replacement: &str| {
            let decision = Decision::replace(
                Range {
                    start: 0,
                    end: input.len(),
                },
                input.to_owned(),
                replacement.to_owned(),
                NextLayout::Keep,
                1.0,
                ReasonCode::ManualSmartSelection,
            );
            protected_changes(input, &decision)
        };
        assert_eq!(
            score("привет https://example.com мир https://example.com"),
            0
        );
        assert_eq!(
            score("привет https://example.net мир https://example.com"),
            1
        );
    }
}
