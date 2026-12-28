use serde::{Deserialize, Serialize};

/// Supported target language of a converted token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Language {
    Ru,
    En,
}

/// Physical keyboard layout profile supported in version 1.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutId {
    UsQwerty,
    RuJcuken,
}

impl LayoutId {
    pub fn language(self) -> Language {
        match self {
            Self::UsQwerty => Language::En,
            Self::RuJcuken => Language::Ru,
        }
    }

    pub fn for_language(lang: Language) -> Self {
        match lang {
            Language::Ru => Self::RuJcuken,
            Language::En => Self::UsQwerty,
        }
    }
}

/// User-selected operating mode. Manual is the startup default until safety trials pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Manual,
    Cautious,
    Automatic,
    Advanced,
}

/// Privacy mode controls what personalization is permitted to persist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrivacyMode {
    Maximum,
    #[default]
    Standard,
    Extended,
}

/// Half-open UTF-8 byte range inside the fragment passed to the engine.
/// Invariants: `start <= end <= text.len()` and both offsets lie on `char` boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Range {
    pub start: usize,
    pub end: usize,
}

impl Range {
    pub fn new(text: &str, start: usize, end: usize) -> Option<Self> {
        let r = Self { start, end };
        r.is_valid_for(text).then_some(r)
    }

    pub fn len(self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn is_valid_for(self, text: &str) -> bool {
        self.start <= self.end
            && self.end <= text.len()
            && text.is_char_boundary(self.start)
            && text.is_char_boundary(self.end)
    }

    pub fn slice(self, text: &str) -> Option<&str> {
        if self.is_valid_for(text) {
            text.get(self.start..self.end)
        } else {
            None
        }
    }
}

/// Convert a UTF-8 byte offset to a UTF-16 code-unit index. Never splits a surrogate pair.
pub fn utf8_to_utf16_index(text: &str, byte_offset: usize) -> Option<usize> {
    if byte_offset > text.len() || !text.is_char_boundary(byte_offset) {
        return None;
    }
    Some(text[..byte_offset].encode_utf16().count())
}

/// Convert a UTF-16 code-unit index to a UTF-8 byte offset. Rejects positions inside a surrogate pair.
pub fn utf16_to_utf8_index(text: &str, utf16_offset: usize) -> Option<usize> {
    let mut units = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if units == utf16_offset {
            return Some(byte_idx);
        }
        units += ch.len_utf16();
        if units > utf16_offset {
            return None;
        }
    }
    (units == utf16_offset).then_some(text.len())
}

/// Exact UTF-16 code-unit range used by native Windows edit controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Utf16Range {
    pub start: usize,
    pub end: usize,
}

impl Range {
    pub fn to_utf16(self, text: &str) -> Option<Utf16Range> {
        Some(Utf16Range {
            start: utf8_to_utf16_index(text, self.start)?,
            end: utf8_to_utf16_index(text, self.end)?,
        })
    }

    pub fn from_utf16(text: &str, u: Utf16Range) -> Option<Self> {
        let start = utf16_to_utf8_index(text, u.start)?;
        let end = utf16_to_utf8_index(text, u.end)?;
        Self::new(text, start, end)
    }
}

/// How the adapter was invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intent {
    /// Explicit user command: force key-map conversion without linguistic arbitration.
    ForceConvert,
    /// Explicit user command: smart conversion of last word, N words, sentence or selection.
    ManualSmart,
    /// Background suggestion or automatic trigger; only acts if mode permits.
    AutomaticTrigger,
}

/// Monotonic text/edit revision for optimistic concurrency checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextVersion(pub u64);

/// Snapshot of the currently allowed text fragment and its caret/selection position.
/// Coordinates in `cursor` and `selection` are UTF-16 code units relative to `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSnapshot {
    pub text: String,
    pub version: TextVersion,
    pub cursor_utf16: usize,
    pub selection_utf16: Option<Utf16Range>,
}

/// Structured engine decision. `Debug` is safe for structured diagnostics of codes only;
/// never log `expected_original` or `replacement` contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub action: Action,
    pub next_layout: NextLayout,
    pub confidence: f32,
    pub reason: ReasonCode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    KeepUnchanged,
    Replace(Replacement),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replacement {
    pub range: Range,
    pub expected_original: String,
    pub replacement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NextLayout {
    Keep,
    Switch(LayoutId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    SafetyContextBlocked,
    ProtectedFragment,
    ProtectedFragmentMixed,
    UnknownOrForeignScript,
    ManualForced,
    ManualSmartSelection,
    UnambiguousDictionary,
    StrongMorphology,
    NgramContextAgreement,
    NeighborContextSupport,
    ShortAmbiguousToken,
    LowMarginAbstain,
    LayoutMismatchEvidence,
    NoEvidenceAbstain,
    SuggestCandidateOnly,
}

impl Decision {
    pub fn keep(reason: ReasonCode, confidence: f32) -> Self {
        Self {
            action: Action::KeepUnchanged,
            next_layout: NextLayout::Keep,
            confidence: confidence.clamp(0.0, 1.0),
            reason,
        }
    }

    pub fn keep_with_layout(reason: ReasonCode, confidence: f32, next_layout: NextLayout) -> Self {
        Self {
            action: Action::KeepUnchanged,
            next_layout,
            confidence: confidence.clamp(0.0, 1.0),
            reason,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn replace(
        range: Range,
        expected_original: String,
        replacement: String,
        next_layout: NextLayout,
        confidence: f32,
        reason: ReasonCode,
    ) -> Self {
        Self {
            action: Action::Replace(Replacement {
                range,
                expected_original,
                replacement,
            }),
            next_layout,
            confidence: confidence.clamp(0.0, 1.0),
            reason,
        }
    }

    pub fn action_kind(&self) -> &'static str {
        match self.action {
            Action::KeepUnchanged => "keep",
            Action::Replace(_) => "replace",
        }
    }
}
