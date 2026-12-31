use intentshift_core::smart::{ManualInput, decide_manual};
use intentshift_core::{Action, LayoutId};

fn correct(text: &str, prefix: &str) -> String {
    let decision = decide_manual(&ManualInput {
        fragment: text,
        target_range: None,
        cursor_utf16: prefix.encode_utf16().count(),
        selection_utf16: None,
        current_layout: LayoutId::UsQwerty,
    });
    let mut result = text.to_owned();
    if let Action::Replace(edit) = decision.action {
        assert!(edit.range.end <= prefix.len());
        let original = edit.range.slice(text);
        assert_eq!(original, Some(edit.expected_original.as_str()));
        result.replace_range(edit.range.start..edit.range.end, &edit.replacement);
    }
    result
}

#[test]
fn manual_sentence_end() {
    let mut failures = Vec::new();
    for (input, expected) in [
        ("ghbdtn!", "привет!"),
        ("ghbdtn.", "привет."),
        ("rfr ltkf?", "как дела?"),
        ("руддщ!", "hello!"),
        ("ghbdtn\n", "привет\n"),
        ("ghbdtn...  ", "привет...  "),
        ("ghbdtn?!\r\n", "привет?!\r\n"),
        ("pyf.", "знаю"),
    ] {
        let actual = correct(input, input);
        if actual != expected {
            failures.push((input, actual));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn previous_sentence_and_suffix_are_untouched() {
    for sep in [". ", "! ", "? ", "\n", "\r\n"] {
        let before = format!("😀 ghbdtn{sep}");
        let prefix = format!("{before}ghbdtn!");
        let text = format!("{prefix} ghbdtn");
        let expected = format!("{before}привет! ghbdtn");
        assert_eq!(correct(&text, &prefix), expected);
    }
    let text = "ghbdtn. hello!";
    assert_eq!(correct(text, text), text);
    assert_eq!(correct("ghbdtn", ""), "ghbdtn");
}
