use std::collections::HashMap;
use std::sync::OnceLock;

use crate::dict;
use crate::types::Language;

const NGRAM_SIZES: [usize; 4] = [2, 3, 4, 5];
const SMOOTHING: f64 = 0.1;

struct Model {
    counts: [HashMap<u64, u64>; 4],
    totals: [u64; 4],
    vocab: [usize; 4],
}

impl Model {
    fn build(words: &[&str]) -> Self {
        let mut counts: [HashMap<u64, u64>; 4] = std::array::from_fn(|_| HashMap::new());
        let mut totals = [0u64; 4];
        let total_words = words.len().max(1);
        for (idx, word) in words.iter().enumerate() {
            // Rank weight: earlier (frequency-tier) words weigh more.
            let weight: u64 = if idx < 150 {
                6
            } else if idx < 600 {
                3
            } else if idx < 2500 {
                2
            } else {
                1
            };
            let _ = total_words;
            let mut padded: Vec<char> = Vec::with_capacity(word.chars().count() + 2);
            padded.push('^');
            padded.extend(word.chars().map(|c| c.to_ascii_lowercase()));
            padded.push('$');
            for (ni, &n) in NGRAM_SIZES.iter().enumerate() {
                if padded.len() < n {
                    continue;
                }
                for start in 0..=padded.len() - n {
                    let h = fnv(&padded[start..start + n], n);
                    *counts[ni].entry(h).or_insert(0) += weight;
                    totals[ni] += weight;
                }
            }
        }
        let vocab = std::array::from_fn(|i| counts[i].len().max(1));
        Self {
            counts,
            totals,
            vocab,
        }
    }

    fn score(&self, word: &str) -> f64 {
        if word.is_empty() {
            return -10.0;
        }
        let mut padded: Vec<char> = Vec::with_capacity(word.chars().count() + 2);
        padded.push('^');
        padded.extend(word.chars().map(|c| c.to_ascii_lowercase()));
        padded.push('$');
        let mut sum = 0.0f64;
        let mut positions = 0usize;
        for (ni, &n) in NGRAM_SIZES.iter().enumerate() {
            if padded.len() < n {
                continue;
            }
            let total = self.totals[ni].max(1) as f64;
            let denom = total + SMOOTHING * self.vocab[ni] as f64;
            for start in 0..=padded.len() - n {
                let h = fnv(&padded[start..start + n], n);
                let count = self.counts[ni].get(&h).copied().unwrap_or(0) as f64;
                sum += ((count + SMOOTHING) / denom).ln();
                positions += 1;
            }
        }
        if positions == 0 {
            -10.0
        } else {
            sum / positions as f64
        }
    }
}

fn fnv(chars: &[char], n: usize) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ (n as u64);
    for &c in chars {
        h ^= c as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

struct Models {
    en: Model,
    ru: Model,
}

fn models() -> &'static Models {
    static MODELS: OnceLock<Models> = OnceLock::new();
    MODELS.get_or_init(|| Models {
        en: Model::build(dict::en_words()),
        ru: Model::build(dict::ru_words()),
    })
}

/// Average log-probability per character n-gram under the selected language model.
pub fn score(lang: Language, word_lower: &str) -> f64 {
    match lang {
        Language::En => models().en.score(word_lower),
        Language::Ru => models().ru.score(word_lower),
    }
}

pub fn unseen_english_pair(word: &str) -> bool {
    let counts = &models().en.counts[0];
    word.as_bytes()
        .windows(2)
        .any(|w| !counts.contains_key(&fnv(&[char::from(w[0]), char::from(w[1])], 2)))
}
