use crate::types::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedKind {
    Url,
    Email,
    Domain,
    IpOrCidr,
    MacAddress,
    FilePath,
    Version,
    Guid,
    HashOrKey,
    CommandOrFlag,
    SqlOrStructured,
    CodeBlock,
    Identifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedSpan {
    pub range: Range,
    pub kind: ProtectedKind,
}

/// Return protected technical spans sorted by `start` with non-overlapping ranges.
pub fn detect_protected(text: &str) -> Vec<ProtectedSpan> {
    let _ = text;
    Vec::new()
}

pub fn overlaps_protected(range: Range, spans: &[ProtectedSpan]) -> bool {
    spans
        .iter()
        .any(|s| range.start < s.range.end && s.range.start < range.end)
}
