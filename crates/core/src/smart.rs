use crate::types::{LayoutId, Range};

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

pub fn decide(input: &SmartInput<'_>) -> crate::types::Decision {
    let _ = input;
    crate::types::Decision::keep(crate::types::ReasonCode::NoEvidenceAbstain, 0.0)
}

pub fn decide_manual(input: &ManualInput<'_>) -> crate::types::Decision {
    let _ = input;
    crate::types::Decision::keep(crate::types::ReasonCode::NoEvidenceAbstain, 0.0)
}

pub fn decide_online_prefix(
    prefix: &str,
    current_layout: LayoutId,
    mode: crate::types::Mode,
) -> crate::types::Decision {
    decide(&SmartInput {
        fragment: prefix,
        active_range: None,
        current_layout,
        mode,
    })
}
