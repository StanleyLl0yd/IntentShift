#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HklLang {
    UsEnglish,
    RuRussian,
    Other,
}

impl HklLang {
    pub fn from_langid(langid: u16) -> Self {
        match langid {
            0x0409 | 0x0809 | 0x1009 | 0x1409 => Self::UsEnglish,
            0x0419 => Self::RuRussian,
            _ => Self::Other,
        }
    }
}

pub fn parse_klid_primary_lang(klid: &str) -> Option<u16> {
    let hex = klid.get(4..8)?;
    if klid.len() != 8 || !klid.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(hex, 16).ok()
}
