mod dict;
pub mod layout;
mod morph;
mod ngrams;
pub mod protect;
pub mod safety;
pub mod smart;
pub mod types;

pub use safety::{
    AppCategory, DenyReason, FieldContext, FieldKind, Permission, SafetySettings, evaluate_context,
};
pub use types::{
    Action, Decision, Intent, Language, LayoutId, Mode, NextLayout, PrivacyMode, Range, ReasonCode,
    Replacement, TextSnapshot, TextVersion, Utf16Range, utf8_to_utf16_index, utf16_to_utf8_index,
};

/// Forced layout conversion without linguistic arbitration.
pub fn force_convert(text: &str, direction: layout::Direction) -> String {
    layout::convert(text, direction)
}

/// Smart language decision over a fragment. Pure, deterministic, no OS or network access.
pub fn decide_smart(input: &smart::SmartInput<'_>) -> Decision {
    smart::decide(input)
}
