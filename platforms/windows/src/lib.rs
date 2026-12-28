pub mod context;
pub mod layout_handle;

#[cfg(windows)]
pub mod adapter;
#[cfg(windows)]
pub use adapter::Win32Adapter;

#[cfg(test)]
mod tests {
    use super::layout_handle::{HklLang, parse_klid_primary_lang};

    #[test]
    fn parses_klid_primary_lang() {
        assert_eq!(parse_klid_primary_lang("00000409"), Some(0x0409));
        assert_eq!(parse_klid_primary_lang("00000419"), Some(0x0419));
        assert_eq!(parse_klid_primary_lang("d0010419"), Some(0x0419));
        assert_eq!(parse_klid_primary_lang("bad"), None);
    }

    #[test]
    fn hkl_lang_classification() {
        assert_eq!(HklLang::from_langid(0x0409), HklLang::UsEnglish);
        assert_eq!(HklLang::from_langid(0x0419), HklLang::RuRussian);
        assert_eq!(HklLang::from_langid(0x040c), HklLang::Other);
    }
}
