use crate::types::LayoutId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    UsToRu,
    RuToEn,
}

/// Convert text positionally between US QWERTY and RU JCUKEN.
/// Characters outside the layout map are preserved unchanged.
pub fn convert(text: &str, direction: Direction) -> String {
    let _ = (text, direction);
    text.to_owned()
}

pub fn map_char(ch: char, direction: Direction) -> Option<char> {
    let _ = (ch, direction);
    None
}

pub fn detect_dominant_script(text: &str) -> Option<LayoutId> {
    let mut ru = 0usize;
    let mut en = 0usize;
    for c in text.chars() {
        if matches!(c, '\u{0400}'..='\u{052F}' | '\u{2DE0}'..='\u{2DFF}' | '\u{A640}'..='\u{A69F}')
        {
            ru += 1;
        } else if c.is_ascii_alphabetic() {
            en += 1;
        }
    }
    if ru == 0 && en == 0 {
        None
    } else if ru >= en {
        Some(LayoutId::RuJcuken)
    } else {
        Some(LayoutId::UsQwerty)
    }
}
