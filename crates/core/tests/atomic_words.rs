use intentshift_core::layout::{Direction, convert};
use intentshift_core::smart::{
    ManualInput, SmartInput, decide, decide_manual, decide_online_prefix,
};
use intentshift_core::{Action, Decision, LayoutId, Mode};
use proptest::prelude::*;

fn results(input: &str) -> [String; 3] {
    let current_layout = LayoutId::UsQwerty;
    let mode = Mode::Automatic;
    let decisions = [
        decide(&SmartInput {
            fragment: input,
            active_range: None,
            current_layout,
            mode,
        }),
        decide_manual(&ManualInput {
            fragment: input,
            target_range: None,
            cursor_utf16: input.encode_utf16().count(),
            selection_utf16: None,
            current_layout,
        }),
        decide_online_prefix(input, current_layout, mode),
    ];
    decisions.map(|decision: Decision| {
        let mut output = input.to_owned();
        if let Action::Replace(edit) = decision.action {
            let original = edit.range.slice(input);
            assert_eq!(original, Some(edit.expected_original.as_str()));
            output.replace_range(edit.range.start..edit.range.end, &edit.replacement);
        }
        output
    })
}

#[test]
fn punctuation_keys_never_split_a_word() {
    let mut failures = Vec::new();
    for input in ["j,ce;lfkb", "[kt,", "z,kjrb"] {
        let whole = convert(input, Direction::UsToRu);
        for actual in results(input) {
            if actual != input && actual != whole {
                failures.push((input, actual));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn arithmetic_is_never_transliterated() {
    for input in ["x = b + c", "x=b+c"] {
        for actual in results(input) {
            assert_eq!(actual, input);
        }
    }
}

proptest! {
    #[test]
    fn word_is_unchanged_or_fully_converted(
        left in "[a-z]{0,6}",
        key in prop::sample::select(vec![',', ';', '[', ']', '\'', '`', '.']),
        right in "[a-z]{1,6}",
        tail in "[,;]{0,2}",
    ) {
        let input = format!("{left}{key}{right}{tail}");
        let whole = convert(&input, Direction::UsToRu);
        for prefix in ["", "ghbdtn "] {
            let phrase = format!("{prefix}{input}");
            for output in results(&phrase) {
                let actual = output.split_whitespace().next_back().unwrap_or_default();
                prop_assert!(actual == input || actual == whole, "{} -> {}", phrase, output);
            }
        }
    }
}
