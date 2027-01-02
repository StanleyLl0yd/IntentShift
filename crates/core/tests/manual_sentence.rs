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
        ("dc`", "всё"),
        ("tot", "еще"),
        ("DC~", "ВСЁ"),
        ("pyf.", "знаю"),
        ("dytiy..", "внешнюю"),
        ("dytiy...!", "внешнюю.!"),
        ("dyenhtyy..", "внутреннюю"),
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

#[test]
fn every_russian_dictionary_word_is_atomic_at_the_caret() {
    use intentshift_core::layout::{Direction, convert};

    let words = include_str!("../../../dictionaries/ru_common.txt");
    let mut failures = Vec::new();
    for word in words.split_whitespace() {
        let input = convert(word, Direction::RuToEn);
        let actual = correct(&input, &input);
        if actual != word && actual != input {
            failures.push((word, input, actual));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn manual_english_phrases_are_complete() {
    use intentshift_core::layout::{Direction, convert};

    let mut failures = Vec::new();
    for phrase in [
        "I don't know",
        "I have a book",
        "Tom is here",
        "I have a telescope",
        "Tom and I saw a hummingbird",
        "I can’t see a thing",
        "I’m here",
        "Tom's here",
        "Alice is a friend",
    ] {
        let typed = convert(phrase, Direction::UsToRu);
        for input in [typed.clone(), typed.replace('э', "'")] {
            let actual = correct(&input, &input);
            if actual != phrase {
                failures.push((input, actual));
            }
        }
        assert_eq!(correct(phrase, phrase), phrase);
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn manual_short_letters_do_not_supply_their_own_context() {
    for input in ["Ш", "ф", "Ш ф", "Я здесь", "x = b + c", "I am Tom"] {
        assert_eq!(correct(input, input), input);
    }
}

#[test]
fn manual_period_examples() {
    use intentshift_core::layout::{Direction, convert};

    let mut failures = Vec::new();
    for phrase in ["We can't go.", "I like it.", "I saw Tom."] {
        let typed = convert(phrase, Direction::UsToRu);
        let actual = correct(&typed, &typed);
        if actual != phrase {
            failures.push((typed, actual));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

proptest::proptest! {
    #[test]
    fn short_manual_sentences_are_atomic(
        words in proptest::collection::vec(proptest::sample::select(vec![
            "I", "a", "We", "can't", "go", "like", "it", "saw", "Tom", "he",
            "will", "not", "know", "the", "answer", "speak", "quietly", "Alice",
        ]), 2..=5),
    ) {
        use intentshift_core::layout::{Direction, convert};

        let body = words.join(" ");
        let expected = format!("{body}.");
        let typed = convert(&body, Direction::UsToRu);
        for end in ['ю', '.'] {
            let input = format!("{typed}{end}");
            let actual = correct(&input, &input);
            proptest::prop_assert!(actual == expected || actual == input, "{input} -> {actual}");
        }
    }
}

#[test]
fn yo_key_with_an_english_stem() {
    for (input, expected) in [
        ("to`", "ещё"),
        ("To`", "Ещё"),
        ("TO~", "ЕЩЁ"),
        ("to` hfp", "ещё раз"),
        ("to` hfp.", "ещё раз."),
    ] {
        assert_eq!(correct(input, input), expected);
    }
    for text in [
        "to",
        "go to`",
        "to` the store",
        "go to `code`",
        "use `to` here",
        "go to`code` now",
    ] {
        assert_eq!(correct(text, text), text);
    }
}

#[test]
fn russian_letter_keys_in_context() {
    use intentshift_core::layout::{Direction, convert};

    let mut failures = Vec::new();
    for phrase in [
        "это мне",
        "он это сделал.",
        "я жду",
        "он был",
        "это хлеб.",
        "это объект",
        "я люблю это.",
        "это ещё раз",
        "это их",
        "это юг",
        "это нож",
    ] {
        let typed = convert(phrase, Direction::RuToEn);
        let actual = correct(&typed, &typed);
        if actual != phrase {
            failures.push((typed, actual));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn preserve_quotes_and_code() {
    for input in [
        "say 'hello' now",
        "use 'to' here",
        "I don't know.",
        "let x = 'nj';",
        "run `'nj vyt` now",
        "print(\"hello\")",
    ] {
        assert_eq!(correct(input, input), input);
    }
}

proptest::proptest! {
    #[test]
    fn short_russian_sentences_are_atomic(
        words in proptest::collection::vec(proptest::sample::select(vec![
            "это", "мне", "он", "сделал", "я", "жду", "был", "хлеб", "объект",
            "люблю", "ещё", "их", "юг", "нож", "ёж", "эхо", "съезд", "хочу",
        ]), 2..=5),
    ) {
        use intentshift_core::layout::{Direction, convert};

        let body = words.join(" ");
        let expected = format!("{body}.");
        let typed = convert(&body, Direction::RuToEn);
        for end in ["/", "."] {
            let input = format!("{typed}{end}");
            let actual = correct(&input, &input);
            proptest::prop_assert!(actual == expected || actual == input, "{input} -> {actual}");
        }
    }
}

#[test]
fn every_letter_key_can_start_or_end_a_word() {
    use intentshift_core::layout::{Direction, convert};

    for letter in "эжбюхъё".chars() {
        for word in [format!("{letter}мир"), format!("мир{letter}")] {
            let sentence = format!("это мне {word}.");
            let typed = convert(&sentence, Direction::RuToEn);
            assert_eq!(correct(&typed, &typed), sentence);
        }
    }
}

#[test]
fn manual_uses_layout_evidence_for_unknown_words() {
    use intentshift_core::layout::{Direction, convert};

    for expected in [
        "мы купили хлеб.",
        "я хочу домой.",
        "привет фырканье бормотун.",
        "привет мне фырканье бормотун тарабарщина",
    ] {
        let typed = convert(expected, Direction::RuToEn);
        assert_eq!(correct(&typed, &typed), expected);
    }
    for input in ["abc def/", "I want bread."] {
        assert_eq!(correct(input, input), input);
    }
}

#[test]
fn physical_commas_join_clauses_without_crossing_real_questions() {
    use intentshift_core::layout::{Direction, convert};

    for sentence in [
        "Привет, я сегодня работаю дома.",
        "Привет, я дома, я работаю.",
        "Привет, ты дома?",
    ] {
        let typed = convert(sentence, Direction::RuToEn);
        let prefix = format!("Ready? {typed}");
        let text = format!("{prefix} later");
        assert_eq!(correct(&text, &prefix), format!("Ready? {sentence} later"));
    }
    for text in [
        "Ready? Yes.",
        "Is this code? x = y",
        "https://example.org?q=x",
    ] {
        assert_eq!(correct(text, text), text);
    }
}

#[test]
fn ambiguous_trailing_letter_stays_atomic() {
    let input = "ghbdtn ,s,";
    let output = correct(input, input);
    assert!(output == input || output == "привет быб");
}

#[test]
fn online_revisits_only_a_completed_prefix() {
    use intentshift_core::Mode;
    use intentshift_core::smart::decide_online_prefix;

    let replay = |text: &str| {
        let mut prefix = String::new();
        let mut layout = LayoutId::UsQwerty;
        for chunk in text.split_inclusive(char::is_whitespace) {
            prefix.push_str(chunk);
            let d = decide_online_prefix(&prefix, layout, Mode::Automatic);
            if let intentshift_core::NextLayout::Switch(next) = d.next_layout {
                layout = next;
            }
            if let Action::Replace(edit) = d.action {
                assert_eq!(
                    edit.range.slice(&prefix),
                    Some(edit.expected_original.as_str())
                );
                prefix.replace_range(edit.range.start..edit.range.end, &edit.replacement);
            }
        }
        prefix
    };
    assert_eq!(replay("ghbdtn vbh/ "), "привет мир. ");
    let text = "Ты дома? привет vbh/ ";
    let decision = decide_online_prefix(text, LayoutId::RuJcuken, Mode::Automatic);
    let Action::Replace(edit) = decision.action else {
        panic!("missing completed prefix edit");
    };
    assert_eq!(edit.range.slice(text), Some("привет vbh/"));
    assert_eq!(edit.replacement, "привет мир.");
    assert_eq!(replay("z [jxe ljvjq/ "), "я хочу домой. ");
    assert_eq!(replay("ghbdtn? ns ljvf& "), "привет, ты дома? ");
    for expected in ["привет, ты – дома.", "я знаю, ты — дома."] {
        use intentshift_core::layout::{Direction, convert};
        let typed = convert(expected, Direction::RuToEn);
        assert_eq!(replay(&format!("{typed} ")), format!("{expected} "));
    }
    assert_eq!(
        replay("Ready! ghbdtn? ns ljvf! "),
        "Ready! привет, ты дома! "
    );
    assert_eq!(replay("hello world! "), "hello world! ");
    assert_eq!(replay("crjhj ,ele "), "скоро буду ");
    assert_eq!(replay("of ,ele "), "ща буду ");
    assert_eq!(replay("ofc ukzye "), "щас гляну ");
    assert_eq!(replay("ща иду "), "ща иду ");
    assert_eq!(replay("пще ше "), "got it ");
    for text in ["hello world/ ", "see https://example.com/ ", "x = b + c/ "] {
        assert_eq!(replay(text), text);
    }
}

#[test]
fn english_physical_marks() {
    use intentshift_core::layout::{Direction, convert};

    for expected in [
        "Yes, I can.",
        "No, thank you.",
        "Why not?",
        "Do you know him?",
        "Yes, I can, thank you.",
    ] {
        let typed = convert(expected, Direction::UsToRu);
        assert_eq!(correct(&typed, &typed), expected);
    }
    for text in ["Да, я могу.", "Нет, спасибо.", "Ты его знаешь?", "Why not?"]
    {
        assert_eq!(correct(text, text), text);
    }
}

#[test]
fn protected_bytes_survive_manual_conversion() {
    for protected in [
        "https://example.org",
        "C:\\tmp\\file.txt",
        "report.docx",
        "--verbose",
        "API",
        "Windows Update",
        "`let x = 1`",
    ] {
        for (typed, expected) in [
            (
                format!("{protected} ghbdtn vbh"),
                format!("{protected} привет мир"),
            ),
            (
                format!("ghbdtn  {protected}\t[kt,/"),
                format!("привет  {protected}\tхлеб."),
            ),
            (
                format!("ghbdtn vbh {protected}"),
                format!("привет мир {protected}"),
            ),
        ] {
            assert_eq!(correct(&typed, &typed), expected);
            assert_eq!(correct(&expected, &expected), expected);
        }
    }
}

#[test]
fn embedded_command_name_does_not_split_a_layout_word() {
    use intentshift_core::layout::{Direction, convert};

    let sentence = "Что важнее: хлеб или вода?";
    let typed = convert(sentence, Direction::RuToEn);
    let output = correct(&typed, &typed);
    assert!(output == sentence || output == typed);
}

fn automatic(text: &str) -> String {
    use intentshift_core::Mode;
    use intentshift_core::smart::{SmartInput, decide};

    let decision = decide(&SmartInput {
        fragment: text,
        active_range: None,
        current_layout: LayoutId::UsQwerty,
        mode: Mode::Automatic,
    });
    let mut output = text.to_owned();
    if let Action::Replace(edit) = decision.action {
        output.replace_range(edit.range.start..edit.range.end, &edit.replacement);
    }
    output
}

#[test]
fn automatic_complete_russian_phrases() {
    use intentshift_core::layout::{Direction, convert};

    for expected in [
        "мы купили хлеб.",
        "я хочу домой.",
        "Привет, ты дома?",
        "привет.",
    ] {
        let typed = convert(expected, Direction::RuToEn);
        assert_eq!(automatic(&typed), expected);
    }
    for text in ["Yes, I can!", "Why not?", "see https://example.com/"] {
        assert_eq!(automatic(text), text);
    }
}

proptest::proptest! {
    #[test]
    fn completed_russian_phrases_are_atomic(
        words in proptest::collection::vec(proptest::sample::select(vec![
            "я", "мы", "это", "ёж", "хочу", "хлеб", "домой", "купили", "люблю", "ещё",
        ]), 1..=6),
        mark in proptest::sample::select(vec!['.', '?', '!']),
    ) {
        use intentshift_core::layout::{Direction, convert};

        let expected = format!("{}{mark}", words.join(" "));
        let typed = convert(&expected, Direction::RuToEn);
        let actual = automatic(&typed);
        proptest::prop_assert!(actual == expected || actual == typed, "{typed} -> {actual}");
    }
}

#[test]
fn weak_neighbors_do_not_confirm_each_other() {
    for text in [
        "gg wp",
        "thx bro lgtm",
        "brb afk imo",
        "vim zsh fzf rg",
        "if (a > b) return;",
        "smth w/o ctx",
    ] {
        assert_eq!(automatic(text), text);
    }
}

#[test]
fn unfinished_russian_is_atomic() {
    use intentshift_core::layout::{Direction, convert};

    for expected in [
        "мы купили хлеб",
        "я хочу домой",
        "привет фырканье бормотун",
        "сегодня мы купили хлеб",
        "хочу хлеб и молоко",
    ] {
        let typed = convert(expected, Direction::RuToEn);
        let result = automatic(&typed);
        assert!(result == expected || result == typed, "{typed} -> {result}");
    }
}

#[test]
fn short_chat_with_strong_ngram_evidence() {
    assert_eq!(automatic("ofc ghble"), "щас приду");
    assert_eq!(correct("ofc ghble", "ofc ghble"), "щас приду");
}

#[test]
fn ambiguous_chat_stays_clean_at_every_boundary() {
    use intentshift_core::Mode;
    use intentshift_core::smart::decide_online_prefix;

    for text in ["k8s svc ns pod", "ок ща гляну", "aka vs", "ща ага"] {
        assert_eq!(automatic(text), text);
        assert_eq!(correct(text, text), text);
        let mut prefix = String::new();
        for word in text.split_whitespace() {
            prefix.push_str(word);
            prefix.push(' ');
            let layout = if text.is_ascii() {
                LayoutId::UsQwerty
            } else {
                LayoutId::RuJcuken
            };
            let decision = decide_online_prefix(&prefix, layout, Mode::Automatic);
            assert!(matches!(decision.action, Action::KeepUnchanged), "{prefix}");
        }
    }
}

#[test]
fn online_letter_and_comma_boundaries() {
    use intentshift_core::Mode;
    use intentshift_core::layout::{Direction, convert};
    use intentshift_core::smart::decide_online_prefix;

    for expected in [
        "я знаю ответ.",
        "Я люблю тебя.",
        "Привет, я дома.",
        "привет, мир прекрасен.",
        "я подбираю ответ.",
        "я знаю, что-то дома.",
    ] {
        let typed = convert(expected, Direction::RuToEn);
        let text = format!("Ready? {typed} ");
        let decision = decide_online_prefix(&text, LayoutId::UsQwerty, Mode::Automatic);
        let Action::Replace(edit) = decision.action else {
            panic!("missing edit for {typed}");
        };
        assert_eq!(edit.range.slice(&text), Some(typed.as_str()));
        assert_eq!(edit.replacement, expected);
    }
}

#[test]
fn short_pairs_with_letter_keys() {
    for (typed, expected) in [("vyt vyt.", "мне мне."), ("jy cltkfk.", "он сделал.")]
    {
        let period = correct(typed, typed);
        assert!(period == typed || period == expected);
    }
    for (typed, expected) in [
        ("ofc ukzye", "щас гляну"),
        ("of ,ele", "ща буду"),
        ("crjhj ,ele", "скоро буду"),
        ("of ghble", "ща приду"),
        ("ofc ghjdth.", "щас проверю"),
        ("of gjcvjnh.", "ща посмотрю"),
        ("of value", "of value"),
        ("of ,the", "of ,the"),
    ] {
        assert_eq!(automatic(typed), expected);
        assert_eq!(correct(typed, typed), expected);
    }
}
