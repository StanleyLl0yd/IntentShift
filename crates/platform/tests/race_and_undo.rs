use intentshift_core::{
    AppCategory, Decision, DenyReason, FieldKind, Intent, LayoutId, Mode, NextLayout, Range,
    ReasonCode, SafetySettings, TextVersion, Utf16Range, utf16_to_utf8_index,
};
use intentshift_platform::hotkeys::AutoPause;
use intentshift_platform::mock::{MockAdapter, SimEvent, WindowState};
use intentshift_platform::profiles::{AppProfile, ProfileSet};
use intentshift_platform::{
    Capabilities, MAX_FRAGMENT_BYTES, PlatformError, RunOutcome, SessionController, TextAdapter,
    VerifiedState,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;
type FieldCase = (fn(&mut WindowState), FieldKind);
type Schedule = Box<dyn FnOnce(&mut MockAdapter)>;

fn read_state(adapter: &mut MockAdapter) -> Result<VerifiedState, String> {
    adapter.read_verified().map_err(|e| format!("{e:?}"))
}

fn decision_for(
    state: &VerifiedState,
    start: usize,
    end: usize,
    replacement: &str,
    next_layout: NextLayout,
) -> Result<Decision, String> {
    let text = &state.snapshot.text;
    let range = Range::new(text, start, end).ok_or_else(|| "invalid range".to_owned())?;
    let original = range
        .slice(text)
        .ok_or_else(|| "missing slice".to_owned())?
        .to_owned();
    Ok(Decision::replace(
        range,
        original,
        replacement.to_owned(),
        next_layout,
        1.0,
        ReasonCode::ManualForced,
    ))
}

fn apply_replace(
    controller: &mut SessionController,
    adapter: &mut MockAdapter,
    state: &VerifiedState,
    start: usize,
    end: usize,
    replacement: &str,
    next_layout: NextLayout,
) -> Result<RunOutcome, String> {
    let decision = decision_for(state, start, end, replacement, next_layout)?;
    Ok(controller.apply_decision(adapter, state, &decision))
}

// ---------------------------------------------------------------------------
// Privacy gates: zero reads/replaces on denied contexts.
// ---------------------------------------------------------------------------

fn assert_blocked_no_reads(
    adapter: &mut MockAdapter,
    settings: &SafetySettings,
    intent: Intent,
) -> Result<RunOutcome, String> {
    let mut controller = SessionController::new(settings.mode);
    adapter.read_calls = 0;
    adapter.replace_calls = 0;
    let outcome = controller.execute(adapter, settings, intent, None, 0);
    if matches!(outcome, RunOutcome::Applied { .. }) {
        return Err(format!("expected blocked, got applied: {outcome:?}"));
    }
    if adapter.read_calls != 0 || adapter.replace_calls != 0 {
        return Err(format!(
            "privacy leak: reads={} replaces={}",
            adapter.read_calls, adapter.replace_calls
        ));
    }
    Ok(outcome)
}

#[test]
fn password_and_protected_fields_never_read() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Advanced,
        ..Default::default()
    };
    let cases: [FieldCase; 4] = [
        (|w| w.password_style = true, FieldKind::PasswordField),
        (
            |w| w.field_kind_override = Some(FieldKind::SecureInput),
            FieldKind::SecureInput,
        ),
        (
            |w| w.field_kind_override = Some(FieldKind::ProtectedForm),
            FieldKind::ProtectedForm,
        ),
        (
            |w| w.field_kind_override = Some(FieldKind::Unknown),
            FieldKind::Unknown,
        ),
    ];
    for (mutate, kind) in cases {
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.text = "secret".to_owned();
            w.cursor_utf16 = 6;
            w.field_kind_override = Some(FieldKind::PlainText);
            mutate(w);
        }
        if let Some(w) = adapter.active_window_mut() {
            assert_eq!(w.field_kind(), kind);
        }
        for intent in [Intent::ForceConvert, Intent::AutomaticTrigger] {
            let outcome = assert_blocked_no_reads(&mut adapter, &settings, intent)?;
            assert!(matches!(outcome, RunOutcome::Denied { .. }), "{outcome:?}");
        }
    }
    Ok(())
}

#[test]
fn secure_desktop_lock_ime_and_focus_are_blocked_before_read() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mutators: [fn(&mut MockAdapter); 4] = [
        |a| {
            a.apply_event_now(SimEvent::ToggleSecureDesktop { enabled: true });
        },
        |a| {
            a.apply_event_now(SimEvent::LockSession { locked: true });
        },
        |a| {
            a.apply_event_now(SimEvent::StartImeComposition { composing: true });
        },
        |a| {
            if let Some(w) = a.active_window_mut() {
                w.focused = false;
            }
        },
    ];
    for m in mutators {
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.text = "hello".to_owned();
        }
        m(&mut adapter);
        for intent in [Intent::ForceConvert, Intent::AutomaticTrigger] {
            let outcome = assert_blocked_no_reads(&mut adapter, &settings, intent)?;
            assert!(matches!(outcome, RunOutcome::Denied { .. }), "{outcome:?}");
        }
    }
    Ok(())
}

#[test]
fn privileged_and_remote_app_categories_never_read() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Advanced,
        ..Default::default()
    };
    for cat in [
        AppCategory::PasswordManager,
        AppCategory::Banking,
        AppCategory::SystemSecurity,
        AppCategory::Rdp,
        AppCategory::VirtualMachine,
        AppCategory::Game,
    ] {
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.app_category = cat;
            w.text = "hello".to_owned();
        }
        let outcome = assert_blocked_no_reads(&mut adapter, &settings, Intent::ForceConvert)?;
        assert!(
            matches!(outcome, RunOutcome::Denied { .. }),
            "{cat:?}: {outcome:?}"
        );
    }
    Ok(())
}

#[test]
fn excluded_executable_matches_case_insensitively_and_by_path() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Advanced,
        excluded_executables: vec!["sensitive.exe".to_owned()],
    };
    for exe in ["sensitive.exe", "SENSITIVE.EXE", "C:\\Tools\\SENSITIVE.EXE"] {
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.exe_name = Some(exe.to_owned());
            w.text = "hello".to_owned();
        }
        let outcome = assert_blocked_no_reads(&mut adapter, &settings, Intent::ForceConvert)?;
        match outcome {
            RunOutcome::Denied { reason } => {
                assert_eq!(reason, DenyReason::AppExcludedByProfile);
            }
            other => return Err(format!("unexpected outcome {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn terminal_and_ide_are_manual_only_for_automatic_trigger() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.app_category = AppCategory::Terminal;
        w.field_kind_override = Some(FieldKind::Terminal);
        w.text = "echo hello".to_owned();
        w.cursor_utf16 = 10;
    }
    let outcome = assert_blocked_no_reads(&mut adapter, &settings, Intent::AutomaticTrigger)?;
    match outcome {
        RunOutcome::Denied { reason } => {
            assert_eq!(reason, DenyReason::ManualOnlyAppCategory);
        }
        other => return Err(format!("unexpected {other:?}").into()),
    }

    // Manual command in terminal IS allowed.
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    assert!(!matches!(outcome, RunOutcome::Denied { .. }), "{outcome:?}");
    assert_eq!(adapter.read_calls, 1);

    // Explicit manual replacement through apply_decision works in terminal.
    if let Some(w) = adapter.active_window_mut() {
        w.text = "echo hello".to_owned();
    }
    adapter.read_calls = 0;
    let state = read_state(&mut adapter)?;
    assert_eq!(adapter.read_calls, 1);
    let out = apply_replace(
        &mut controller,
        &mut adapter,
        &state,
        0,
        4,
        "ECHO",
        NextLayout::Keep,
    )?;
    match out {
        RunOutcome::Applied { receipt, .. } => {
            assert_eq!(adapter.active_text(), Some("ECHO hello"));
            assert_eq!(receipt.inserted_text, "ECHO");
        }
        other => return Err(format!("expected applied, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn manual_mode_blocks_automatic_trigger_without_reading() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Manual,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello".to_owned();
    }
    let outcome = assert_blocked_no_reads(&mut adapter, &settings, Intent::AutomaticTrigger)?;
    match outcome {
        RunOutcome::Denied { reason } => {
            assert_eq!(reason, DenyReason::ModeDisallowsAutomatic);
        }
        other => return Err(format!("unexpected {other:?}").into()),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// TOCTOU / race scenarios.
// ---------------------------------------------------------------------------

fn race_setup(text: &str) -> Result<(SessionController, MockAdapter, VerifiedState), String> {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = text.to_owned();
        w.cursor_utf16 = text.encode_utf16().count();
    }
    let mut other = WindowState::new(2);
    other.focused = false;
    other.text = "other".to_owned();
    adapter.add_window(other);
    if let Some(w) = adapter.window_mut(1) {
        w.focused = true;
    }
    adapter.focus_window(1);
    let controller = SessionController::new(Mode::Automatic);
    let state = read_state(&mut adapter)?;
    Ok((controller, adapter, state))
}

fn assert_race_aborted(
    mut adapter: MockAdapter,
    mut controller: SessionController,
    state: &VerifiedState,
    schedule: impl FnOnce(&mut MockAdapter),
    expected_text: &str,
) -> TestResult {
    schedule(&mut adapter);
    let outcome = apply_replace(
        &mut controller,
        &mut adapter,
        state,
        0,
        5,
        "HELLO",
        NextLayout::Keep,
    )?;
    if matches!(outcome, RunOutcome::Applied { .. }) {
        return Err(format!("race was not detected: {outcome:?}").into());
    }
    if adapter.window(1).is_some() {
        assert_eq!(adapter.text(1), Some(expected_text));
    }
    assert_eq!(adapter.replace_calls, 0);
    Ok(())
}

#[test]
fn user_typing_before_verify_aborts_without_overwrite() -> TestResult {
    let (controller, adapter, state) = race_setup("hello world")?;
    assert_race_aborted(
        adapter,
        controller,
        &state,
        |a| {
            a.schedule_before_verify(SimEvent::InjectUserText {
                at_utf16: 11,
                text: "!".to_owned(),
            })
        },
        "hello world!",
    )
}

#[test]
fn user_typing_between_verify_and_replace_is_caught_by_double_verify() -> TestResult {
    let (controller, adapter, state) = race_setup("hello world")?;
    assert_race_aborted(
        adapter,
        controller,
        &state,
        |a| {
            a.schedule_between_verify_and_replace(SimEvent::InjectUserText {
                at_utf16: 0,
                text: "X".to_owned(),
            })
        },
        "Xhello world",
    )
}

#[test]
fn selection_and_cursor_change_races_abort() -> TestResult {
    let (controller, adapter, state) = race_setup("hello world")?;
    assert_race_aborted(
        adapter,
        controller,
        &state,
        |a| {
            a.schedule_before_verify(SimEvent::SetSelection {
                start_utf16: 0,
                end_utf16: 5,
            })
        },
        "hello world",
    )?;
    let (controller, adapter, state) = race_setup("hello world")?;
    assert_race_aborted(
        adapter,
        controller,
        &state,
        |a| {
            a.schedule_between_verify_and_replace(SimEvent::MoveCursor { cursor_utf16: 2 });
        },
        "hello world",
    )
}

#[test]
fn focus_change_window_close_and_security_toggle_races_abort() -> TestResult {
    let cases: Vec<Schedule> = vec![
        Box::new(|a| a.schedule_before_verify(SimEvent::FocusOtherWindow { window_id: 2 })),
        Box::new(|a| {
            a.schedule_between_verify_and_replace(SimEvent::FocusOtherWindow { window_id: 2 })
        }),
        Box::new(|a| a.schedule_before_verify(SimEvent::WindowClosed { window_id: 1 })),
        Box::new(|a| {
            a.schedule_between_verify_and_replace(SimEvent::ToggleSecureDesktop { enabled: true })
        }),
        Box::new(|a| {
            a.schedule_between_verify_and_replace(SimEvent::SetPasswordField { enabled: true })
        }),
        Box::new(|a| a.schedule_before_verify(SimEvent::LockSession { locked: true })),
        Box::new(|a| {
            a.schedule_between_verify_and_replace(SimEvent::StartImeComposition { composing: true })
        }),
        Box::new(|a| {
            a.schedule_between_verify_and_replace(SimEvent::SetFieldKind {
                field_kind: FieldKind::Unknown,
            })
        }),
    ];
    for schedule in cases {
        let (controller, adapter, state) = race_setup("hello world")?;
        assert_race_aborted(adapter, controller, &state, schedule, "hello world")?;
    }
    Ok(())
}

#[test]
fn window_closed_leaves_no_active_window() -> TestResult {
    let (controller, adapter, state) = race_setup("hello world")?;
    // close active window with no pre-scheduled queue; call manually then apply_decision
    let mut adapter = adapter;
    adapter.apply_event_now(SimEvent::WindowClosed { window_id: 1 });
    let mut controller = controller;
    let decision = decision_for(&state, 0, 5, "HELLO", NextLayout::Keep)?;
    let outcome = controller.apply_decision(&mut adapter, &state, &decision);
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.replace_calls, 0);
    Ok(())
}

#[test]
fn clear_context_bumps_focus_generation_and_invalidates_snapshots() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello".to_owned();
    }
    let state = read_state(&mut adapter)?;
    let gen_before = adapter.focus_generation();
    adapter.clear_context();
    assert_eq!(adapter.focus_generation(), gen_before + 1);
    assert!(matches!(
        adapter.verify_still_current(&state, Range::new("hello", 0, 5).ok_or("range")?, "hello"),
        Err(PlatformError::StaleSnapshot)
    ));
    let mut controller = SessionController::new(Mode::Automatic);
    let decision = decision_for(&state, 0, 5, "HELLO", NextLayout::Keep)?;
    let outcome = controller.apply_decision(&mut adapter, &state, &decision);
    assert!(
        matches!(outcome, RunOutcome::AbortedStale { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.active_text(), Some("hello"));
    Ok(())
}

#[test]
fn hung_window_never_loops_and_returns_error() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello".to_owned();
        w.hung = true;
    }
    assert!(matches!(
        adapter.inspect_before_read(),
        Err(PlatformError::HungTarget)
    ));
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = controller.execute(
        &mut adapter,
        &SafetySettings {
            mode: Mode::Automatic,
            ..Default::default()
        },
        Intent::ForceConvert,
        None,
        0,
    );
    assert!(
        matches!(
            outcome,
            RunOutcome::Failed {
                error: PlatformError::HungTarget
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(adapter.read_calls, 0);
    Ok(())
}

// ---------------------------------------------------------------------------
// Undo safety.
// ---------------------------------------------------------------------------

fn apply_hello(
    controller: &mut SessionController,
    adapter: &mut MockAdapter,
) -> Result<RunOutcome, String> {
    let state = read_state(adapter)?;
    apply_replace(controller, adapter, &state, 0, 5, "HELLO", NextLayout::Keep)
}

#[test]
fn immediate_undo_restores_exact_text_and_receipt_is_single_use() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = apply_hello(&mut controller, &mut adapter)?;
    let receipt = match outcome {
        RunOutcome::Applied {
            receipt,
            next_layout_applied,
            layout_switch_error,
            ..
        } => {
            assert!(!next_layout_applied);
            assert!(layout_switch_error.is_none());
            receipt
        }
        other => return Err(format!("expected applied: {other:?}").into()),
    };
    assert_eq!(adapter.active_text(), Some("HELLO world"));
    assert_eq!(receipt.after_version, TextVersion(1));
    assert!(controller.has_undoable_edit());

    controller
        .undo(&mut adapter, &SafetySettings::default(), 0)
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(adapter.active_text(), Some("hello world"));
    assert_eq!(adapter.undo_calls, 1);
    assert_eq!(adapter.replace_calls, 1);
    assert!(!controller.has_undoable_edit());
    assert!(
        controller
            .undo(&mut adapter, &SafetySettings::default(), 0)
            .is_err()
    );

    // Receipt marked undone is refused directly too.
    let mut undone = receipt.clone();
    undone.undone = true;
    assert!(matches!(
        adapter.undo_receipt(&undone),
        Err(PlatformError::UnsupportedCapability(_))
    ));
    // Second direct undo with original receipt also refused (version changed).
    assert!(adapter.undo_receipt(&receipt).is_err());
    Ok(())
}

#[test]
fn user_typing_after_edit_blocks_undo_and_preserves_text() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    adapter.schedule_after_replace(SimEvent::InjectUserText {
        at_utf16: 5,
        text: "!".to_owned(),
    });
    let outcome = apply_hello(&mut controller, &mut adapter)?;
    assert!(matches!(outcome, RunOutcome::Applied { .. }), "{outcome:?}");
    assert_eq!(adapter.active_text(), Some("HELLO! world"));
    let before = adapter.active_text().map(str::to_owned);
    assert!(
        controller
            .undo(&mut adapter, &SafetySettings::default(), 0)
            .is_err()
    );
    assert_eq!(adapter.active_text(), before.as_deref());
    assert!(controller.has_undoable_edit());
    Ok(())
}

#[test]
fn user_edit_inside_inserted_text_blocks_undo() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = apply_hello(&mut controller, &mut adapter)?;
    assert!(matches!(outcome, RunOutcome::Applied { .. }));
    // User moves inside inserted "HELLO" and types.
    adapter.apply_event_now(SimEvent::MoveCursor { cursor_utf16: 2 });
    adapter.apply_event_now(SimEvent::InjectUserText {
        at_utf16: 2,
        text: "z".to_owned(),
    });
    assert_eq!(adapter.active_text(), Some("HEzLLO world"));
    let before = adapter.active_text().map(str::to_owned);
    assert!(
        controller
            .undo(&mut adapter, &SafetySettings::default(), 0)
            .is_err()
    );
    assert_eq!(adapter.active_text(), before.as_deref());
    Ok(())
}

#[test]
fn focus_change_and_return_blocks_undo() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    let mut other = WindowState::new(2);
    other.text = "other".to_owned();
    adapter.add_window(other);
    adapter.focus_window(1);
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = apply_hello(&mut controller, &mut adapter)?;
    assert!(matches!(outcome, RunOutcome::Applied { .. }));
    adapter.focus_window(2);
    adapter.focus_window(1);
    let before = adapter.active_text().map(str::to_owned);
    assert!(
        controller
            .undo(&mut adapter, &SafetySettings::default(), 0)
            .is_err()
    );
    assert_eq!(adapter.active_text(), before.as_deref());
    assert_eq!(
        adapter.window(1).map(|w| w.text.as_str()),
        Some("HELLO world")
    );
    assert_eq!(adapter.window(2).map(|w| w.text.as_str()), Some("other"));
    Ok(())
}

#[test]
fn clear_context_and_mode_change_disable_undo() -> TestResult {
    for action in ["clear", "mode"] {
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.text = "hello world".to_owned();
            w.cursor_utf16 = 11;
        }
        let mut controller = SessionController::new(Mode::Automatic);
        let outcome = apply_hello(&mut controller, &mut adapter)?;
        assert!(matches!(outcome, RunOutcome::Applied { .. }));
        if action == "clear" {
            controller.clear_context();
            adapter.clear_context();
        } else {
            controller.set_mode(Mode::Manual);
        }
        assert!(!controller.has_undoable_edit());
        assert!(
            controller
                .undo(&mut adapter, &SafetySettings::default(), 0)
                .is_err()
        );
        assert_eq!(adapter.active_text(), Some("HELLO world"));
    }
    Ok(())
}

#[test]
fn partial_layout_switch_failure_keeps_text_and_reports_error() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    adapter.apply_event_now(SimEvent::FailNextLayoutSwitch);
    let state = read_state(&mut adapter)?;
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = apply_replace(
        &mut controller,
        &mut adapter,
        &state,
        0,
        5,
        "HELLO",
        NextLayout::Switch(LayoutId::RuJcuken),
    )?;
    match outcome {
        RunOutcome::Applied {
            receipt,
            next_layout_applied,
            layout_switch_error,
            ..
        } => {
            assert!(!next_layout_applied);
            assert_eq!(layout_switch_error, Some(PlatformError::LayoutSwitchFailed));
            assert!(!receipt.layout_switched);
            assert_eq!(adapter.active_text(), Some("HELLO world"));
            assert_eq!(
                adapter.window(1).map(|w| w.layout),
                Some(LayoutId::UsQwerty)
            );
        }
        other => return Err(format!("expected applied: {other:?}").into()),
    }
    Ok(())
}

#[test]
fn missing_capabilities_prevent_replace_and_layout_switch() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    adapter.set_caps(Capabilities {
        can_read_text: true,
        can_replace_range: false,
        can_switch_layout: true,
        can_undo_own_edit: true,
    });
    let state = read_state(&mut adapter)?;
    let mut controller = SessionController::new(Mode::Automatic);
    let decision = decision_for(&state, 0, 5, "HELLO", NextLayout::Keep)?;
    let outcome = controller.apply_decision(&mut adapter, &state, &decision);
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.active_text(), Some("hello world"));
    assert_eq!(adapter.replace_calls, 0);

    // can_switch_layout = false: text still replaced, layout not switched.
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    adapter.set_caps(Capabilities {
        can_read_text: true,
        can_replace_range: true,
        can_switch_layout: false,
        can_undo_own_edit: true,
    });
    let state = read_state(&mut adapter)?;
    let outcome = apply_replace(
        &mut controller,
        &mut adapter,
        &state,
        0,
        5,
        "HELLO",
        NextLayout::Switch(LayoutId::RuJcuken),
    )?;
    match outcome {
        RunOutcome::Applied {
            next_layout_applied,
            layout_switch_error,
            ..
        } => {
            assert!(!next_layout_applied);
            assert!(layout_switch_error.is_some());
        }
        other => return Err(format!("expected applied: {other:?}").into()),
    }
    assert_eq!(adapter.active_text(), Some("HELLO world"));
    Ok(())
}

#[test]
fn oversized_fragment_is_rejected_without_panic_or_replace() -> TestResult {
    let mut adapter = MockAdapter::new();
    let text = "a".repeat(MAX_FRAGMENT_BYTES + 1);
    if let Some(w) = adapter.active_window_mut() {
        w.text = text.clone();
        w.cursor_utf16 = text.encode_utf16().count();
    }
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = controller.execute(
        &mut adapter,
        &SafetySettings {
            mode: Mode::Automatic,
            ..Default::default()
        },
        Intent::ForceConvert,
        None,
        0,
    );
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.replace_calls, 0);
    assert_eq!(adapter.active_text().map(str::len), Some(text.len()));
    Ok(())
}

#[test]
fn wrong_expected_original_and_stale_version_are_rejected() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 11;
    }
    let state = read_state(&mut adapter)?;
    let mut controller = SessionController::new(Mode::Automatic);
    let bad = Decision::replace(
        Range::new("hello world", 0, 5).ok_or("range")?,
        "HELLX".to_owned(),
        "HELLO".to_owned(),
        NextLayout::Keep,
        1.0,
        ReasonCode::ManualForced,
    );
    let outcome = controller.apply_decision(&mut adapter, &state, &bad);
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.active_text(), Some("hello world"));

    // Make state stale via a user edit, then try a matching decision.
    adapter.apply_event_now(SimEvent::InjectUserText {
        at_utf16: 11,
        text: "!".to_owned(),
    });
    let outcome = apply_replace(
        &mut controller,
        &mut adapter,
        &state,
        0,
        5,
        "HELLO",
        NextLayout::Keep,
    )?;
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.active_text(), Some("hello world!"));
    Ok(())
}

#[test]
fn unicode_boundaries_roundtrip_and_undo_exact_bytes() -> TestResult {
    let text = "a🙂b🚀 c日本語 Ω\r\né e\u{301}\tend";
    // Explicit surrogate safety checks around the first emoji "🙂" (UTF-16 1..3).
    assert_eq!(utf16_to_utf8_index(text, 1), Some(1));
    assert_eq!(utf16_to_utf8_index(text, 2), None);
    assert_eq!(utf16_to_utf8_index(text, 3), Some(5));
    assert!(Range::from_utf16(text, Utf16Range { start: 0, end: 2 }).is_none());

    // Replace each char-aligned slice independently and verify surrounding bytes + undo.
    let mut boundaries = vec![0usize];
    for (idx, ch) in text.char_indices() {
        boundaries.push(idx + ch.len_utf8());
    }
    for pair in boundaries.windows(2) {
        let start = pair[0];
        let end = pair[1];
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.text = text.to_owned();
            w.cursor_utf16 = text.encode_utf16().count();
        }
        let state = read_state(&mut adapter)?;
        let mut controller = SessionController::new(Mode::Automatic);
        let replacement = "Ж";
        let outcome = apply_replace(
            &mut controller,
            &mut adapter,
            &state,
            start,
            end,
            replacement,
            NextLayout::Keep,
        )?;
        let applied = matches!(outcome, RunOutcome::Applied { .. });
        if !applied {
            // Some offsets may be empty? Every window pair is non-empty.
            return Err(format!("failed to apply at {start}..{end}: {outcome:?}").into());
        }
        let expected = format!("{}{}{}", &text[..start], replacement, &text[end..]);
        assert_eq!(adapter.active_text(), Some(expected.as_str()));
        // Undo restores exact original bytes.
        controller
            .undo(&mut adapter, &SafetySettings::default(), 0)
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(adapter.active_text(), Some(text));
    }
    Ok(())
}

#[test]
fn selection_replacement_collapses_caret_and_restores_selection_region() -> TestResult {
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "hello world".to_owned();
        w.cursor_utf16 = 8;
        w.selection_anchor_utf16 = Some(3);
    }
    let state = read_state(&mut adapter)?;
    assert_eq!(
        state.snapshot.selection_utf16,
        Some(Utf16Range { start: 3, end: 8 })
    );
    let mut controller = SessionController::new(Mode::Automatic);
    let outcome = apply_replace(
        &mut controller,
        &mut adapter,
        &state,
        3,
        8,
        "ЛО ",
        NextLayout::Keep,
    )?;
    assert!(matches!(outcome, RunOutcome::Applied { .. }), "{outcome:?}");
    assert_eq!(adapter.active_text(), Some("helЛО rld"));
    let w = adapter.window(1).ok_or("window")?;
    assert_eq!(w.cursor_utf16, 6);
    assert!(w.selection_utf16().is_none());
    controller
        .undo(&mut adapter, &SafetySettings::default(), 0)
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(adapter.active_text(), Some("hello world"));
    Ok(())
}

#[test]
fn replace_respects_surrogate_pair_split_rejection() -> TestResult {
    let mut adapter = MockAdapter::new();
    let text = "a🙂b";
    if let Some(w) = adapter.active_window_mut() {
        w.text = text.to_owned();
        w.cursor_utf16 = 4;
    }
    let state = read_state(&mut adapter)?;
    let mut controller = SessionController::new(Mode::Automatic);
    // Byte range that splits the emoji is not a char boundary -> invalid.
    let bad = Decision::replace(
        Range { start: 0, end: 2 },
        "a".to_owned(),
        "X".to_owned(),
        NextLayout::Keep,
        1.0,
        ReasonCode::ManualForced,
    );
    let outcome = controller.apply_decision(&mut adapter, &state, &bad);
    assert!(
        !matches!(outcome, RunOutcome::Applied { .. }),
        "{outcome:?}"
    );
    assert_eq!(adapter.active_text(), Some(text));
    Ok(())
}

// ---------------------------------------------------------------------------
// Randomized property tests with deterministic LCG.
// ---------------------------------------------------------------------------

struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() >> 11) as usize % n
        }
    }
}

fn utf16_boundaries(text: &str) -> Vec<usize> {
    let mut out = vec![0usize];
    let mut units = 0usize;
    for ch in text.chars() {
        units += ch.len_utf16();
        out.push(units);
    }
    out
}

fn utf16_to_byte(text: &str, u16_pos: usize) -> Option<usize> {
    utf16_to_utf8_index(text, u16_pos)
}

#[test]
fn randomized_edit_undo_and_race_invariants() -> TestResult {
    let snippets = ["x", "Ж", "🙂", "ab", "\r\n", " ", "ё", "→", "漢字"];
    let initial = "Hello мир 🙂\r\nsecond line\tend";
    for seed in 1..=500u64 {
        let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut adapter = MockAdapter::new();
        if let Some(w) = adapter.active_window_mut() {
            w.text = initial.to_owned();
            w.cursor_utf16 = 5;
        }
        let mut controller = SessionController::new(Mode::Automatic);
        let mut expected_version = adapter.window(1).map(|w| w.version.0).unwrap_or(0);
        let mut pending: Option<(String, u64)> = None; // (before text, before_version) expected undo
        let mut user_edited_since_apply = false;
        let mut focus_stable_since_apply = true;

        for step in 0..25 {
            let text = adapter
                .window(1)
                .map(|w| w.text.clone())
                .ok_or("missing window")?;
            match rng.below(10) {
                0..=2 => {
                    // Random user edit at valid boundary.
                    let bounds = utf16_boundaries(&text);
                    let pos = bounds[rng.below(bounds.len())];
                    if utf16_to_byte(&text, pos).is_none() {
                        return Err("bad boundary selected".into());
                    }
                    let snippet = snippets[rng.below(snippets.len())];
                    let wi = adapter.active_window_mut().ok_or("no active")?;
                    wi.cursor_utf16 = pos;
                    wi.selection_anchor_utf16 = None;
                    let old_ver = wi.version;
                    adapter.apply_event_now(SimEvent::InjectUserText {
                        at_utf16: pos,
                        text: snippet.to_owned(),
                    });
                    let new_ver = adapter.window(1).map(|w| w.version.0).unwrap_or(0);
                    assert!(new_ver > old_ver.0, "version must increase on edit");
                    expected_version = new_ver;
                    user_edited_since_apply = true;
                }
                3 => {
                    // Move cursor or selection.
                    let bounds = utf16_boundaries(&text);
                    let a = bounds[rng.below(bounds.len())];
                    let b = bounds[rng.below(bounds.len())];
                    adapter.apply_event_now(SimEvent::SetSelection {
                        start_utf16: a.min(b),
                        end_utf16: a.max(b),
                    });
                }
                4 => {
                    // Focus toggle via generation bump using clear_context.
                    adapter.clear_context();
                    focus_stable_since_apply = false;
                }
                5 => {
                    // Try undo.
                    let before = adapter.window(1).map(|w| w.text.clone());
                    let can_undo =
                        pending.is_some() && !user_edited_since_apply && focus_stable_since_apply;
                    let res = controller.undo(&mut adapter, &SafetySettings::default(), 0);
                    let after = adapter.window(1).map(|w| w.text.clone());
                    if can_undo {
                        res.map_err(|e| format!("seed {seed} step {step}: undo failed: {e:?}"))?;
                        let (before_text, before_version) = pending.take().ok_or("pending")?;
                        assert_eq!(
                            adapter.window(1).map(|w| w.text.clone()),
                            Some(before_text),
                            "undo must restore exact prior text"
                        );
                        let cur_ver = adapter.window(1).map(|w| w.version.0).unwrap_or(0);
                        assert!(cur_ver > before_version, "undo bumps version");
                        expected_version = cur_ver;
                        assert!(!controller.has_undoable_edit());
                    } else {
                        assert!(res.is_err(), "undo must be refused when unsafe");
                        assert_eq!(before, after, "failed undo must not mutate text");
                    }
                }
                _ => {
                    // Attempt a replacement via apply_decision.
                    let fresh = read_state(&mut adapter)?;
                    let current_text = fresh.snapshot.text.clone();
                    let bounds = utf16_boundaries(&current_text);
                    let mut a = bounds[rng.below(bounds.len())];
                    let mut b = bounds[rng.below(bounds.len())];
                    if a > b {
                        std::mem::swap(&mut a, &mut b);
                    }
                    let start_byte = utf16_to_byte(&current_text, a).ok_or("byte a")?;
                    let end_byte = utf16_to_byte(&current_text, b).ok_or("byte b")?;
                    let Some(range) = Range::new(&current_text, start_byte, end_byte) else {
                        return Err("range invalid".into());
                    };
                    let Some(original) = range.slice(&current_text) else {
                        return Err("slice".into());
                    };
                    // Sometimes corrupt expected_original or use stale state.
                    let use_stale = rng.below(4) == 0 && pending.is_some();
                    let corrupt_expected = rng.below(5) == 0;
                    let original_for_decision = if corrupt_expected {
                        format!("{original}X")
                    } else {
                        original.to_owned()
                    };
                    let replacement = snippets[rng.below(snippets.len())].to_owned();
                    let decision = Decision::replace(
                        range,
                        original_for_decision,
                        replacement.clone(),
                        NextLayout::Keep,
                        1.0,
                        ReasonCode::ManualForced,
                    );
                    let before_text = current_text.clone();
                    let before_version = fresh.snapshot.version.0;
                    let outcome = if use_stale {
                        // Deliberately use an old state from a prior read when possible.
                        let old = stale_state_cache(&mut adapter, &mut rng, &fresh)?;
                        controller.apply_decision(&mut adapter, &old, &decision)
                    } else {
                        controller.apply_decision(&mut adapter, &fresh, &decision)
                    };
                    match outcome {
                        RunOutcome::Applied { receipt, .. } => {
                            let expected = format!(
                                "{}{}{}",
                                &before_text[..start_byte],
                                replacement,
                                &before_text[end_byte..]
                            );
                            assert_eq!(
                                adapter.window(1).map(|w| w.text.as_str()),
                                Some(expected.as_str()),
                                "seed {seed} step {step}: only requested range may change"
                            );
                            assert_eq!(receipt.replaced_text, original);
                            assert_eq!(receipt.inserted_text, replacement);
                            assert!(receipt.after_version.0 > before_version);
                            expected_version = receipt.after_version.0;
                            pending = Some((before_text, before_version));
                            user_edited_since_apply = false;
                            focus_stable_since_apply = true;
                        }
                        _ => {
                            assert_eq!(
                                adapter.window(1).map(|w| w.text.as_str()),
                                Some(before_text.as_str()),
                                "non-applied decision must not change text"
                            );
                        }
                    }
                }
            }
            // Invariants after every step.
            let w = adapter.window(1).ok_or("window vanished")?;
            assert!(
                utf16_to_utf8_index(&w.text, w.cursor_utf16).is_some(),
                "seed {seed} step {step}: cursor not on valid boundary"
            );
            if let Some(sel) = w.selection_utf16() {
                assert!(utf16_to_utf8_index(&w.text, sel.start).is_some());
                assert!(utf16_to_utf8_index(&w.text, sel.end).is_some());
            }
            assert!(
                w.version.0 >= expected_version,
                "seed {seed}: version must be monotonic"
            );
            assert_eq!(adapter.sent_ctrl_z_count, 0);
            assert_eq!(adapter.backspace_sent_count, 0);
            assert_eq!(adapter.clipboard_access_count, 0);
        }
    }
    Ok(())
}

fn stale_state_cache(
    adapter: &mut MockAdapter,
    rng: &mut Lcg,
    fresh: &VerifiedState,
) -> Result<VerifiedState, String> {
    // Half the time reuse the fresh state (so corruption/other checks apply), half the time
    // shift the selection/cursor to guarantee staleness.
    if rng.below(2) == 0 {
        let mut stale = fresh.clone();
        stale.snapshot.cursor_utf16 = stale.snapshot.cursor_utf16.wrapping_add(1);
        Ok(stale)
    } else {
        let text = adapter
            .active_window()
            .map(|w| w.text.clone())
            .ok_or("no window")?;
        let bounds = utf16_boundaries(&text);
        let pos = bounds[rng.below(bounds.len())];
        adapter.apply_event_now(SimEvent::MoveCursor { cursor_utf16: pos });
        read_state(adapter)
    }
}

// ---------------------------------------------------------------------------
// Task 3: profile + auto-pause integration in SessionController.
// ---------------------------------------------------------------------------

#[test]
fn excluded_app_by_profile_is_not_read_before_any_text_access() -> TestResult {
    let mut profiles = ProfileSet::new();
    let mut profile = AppProfile::new("secret.exe");
    profile.excluded = true;
    profiles.set(profile);

    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.exe_name = Some("secret.exe".to_owned());
        w.text = "hello".to_owned();
    }
    let mut controller = SessionController::new(Mode::Automatic);
    controller.set_profiles(profiles);

    adapter.read_calls = 0;
    adapter.replace_calls = 0;
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    match outcome {
        RunOutcome::Denied { reason } => {
            assert_eq!(reason, DenyReason::AppExcludedByProfile);
        }
        other => return Err(format!("unexpected {other:?}").into()),
    }
    assert_eq!(adapter.read_calls, 0, "excluded app must not be read");
    assert_eq!(adapter.replace_calls, 0, "excluded app must not be written");
    Ok(())
}

#[test]
fn auto_pause_blocks_automatic_trigger_without_reading() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "ghbdtn".to_owned();
    }
    let mut controller = SessionController::new(Mode::Automatic);
    controller.set_pause({
        let mut p = AutoPause::new();
        p.pause_for(0, 10_000);
        p
    });

    adapter.read_calls = 0;
    adapter.replace_calls = 0;
    let outcome = controller.execute(
        &mut adapter,
        &settings,
        Intent::AutomaticTrigger,
        None,
        5_000,
    );
    match outcome {
        RunOutcome::Denied { reason } => {
            assert_eq!(reason, DenyReason::ModeDisallowsAutomatic);
        }
        other => return Err(format!("unexpected {other:?}").into()),
    }
    assert_eq!(
        adapter.read_calls, 0,
        "paused app must not be read for automatic trigger"
    );
    assert_eq!(adapter.replace_calls, 0, "paused app must not be written");
    Ok(())
}

#[test]
fn auto_pause_does_not_block_manual_trigger() -> TestResult {
    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.text = "ghbdtn".to_owned();
        w.cursor_utf16 = 6;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    controller.set_pause({
        let mut p = AutoPause::new();
        p.pause_for(0, 10_000);
        p
    });

    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 5_000);
    assert!(
        !matches!(outcome, RunOutcome::Denied { .. }),
        "manual trigger must work during pause: {outcome:?}"
    );
    assert_eq!(adapter.read_calls, 1);
    Ok(())
}

#[test]
fn undo_is_blocked_for_excluded_app_by_profile() -> TestResult {
    let mut profiles = ProfileSet::new();
    let mut profile = AppProfile::new("secret.exe");
    profile.excluded = true;
    profiles.set(profile);

    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.exe_name = Some("secret.exe".to_owned());
        w.text = "hello".to_owned();
        w.cursor_utf16 = 5;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    controller.set_profiles(profiles);

    // Apply an edit first (should be denied since app is excluded).
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    assert!(matches!(outcome, RunOutcome::Denied { .. }));
    assert!(!controller.has_undoable_edit());

    // Undo with no edit should fail.
    let res = controller.undo(&mut adapter, &settings, 0);
    assert!(res.is_err());
    Ok(())
}

#[test]
fn undo_is_blocked_during_auto_pause_for_excluded_app() -> TestResult {
    let mut profiles = ProfileSet::new();
    let mut profile = AppProfile::new("secret.exe");
    profile.excluded = true;
    profiles.set(profile);

    let settings = SafetySettings {
        mode: Mode::Automatic,
        ..Default::default()
    };
    let mut adapter = MockAdapter::new();
    if let Some(w) = adapter.active_window_mut() {
        w.exe_name = Some("secret.exe".to_owned());
        w.text = "hello".to_owned();
        w.cursor_utf16 = 5;
    }
    let mut controller = SessionController::new(Mode::Automatic);
    controller.set_profiles(profiles);
    controller.set_pause({
        let mut p = AutoPause::new();
        p.pause_for(0, 10_000);
        p
    });

    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 5_000);
    assert!(matches!(outcome, RunOutcome::Denied { .. }));
    assert!(!controller.has_undoable_edit());

    let res = controller.undo(&mut adapter, &settings, 5_000);
    assert!(res.is_err());
    Ok(())
}

#[test]
fn force_is_bounded_by_the_caret_and_pause_clears_undo() {
    let mut adapter = MockAdapter::new();
    let window = adapter.add_safe_window(2, "😀 hello ghbdtn tail");
    window.cursor_utf16 = 15;
    let mut controller = SessionController::default();
    let settings = SafetySettings::default();
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    assert!(matches!(outcome, RunOutcome::Applied { .. }));
    assert_eq!(adapter.active_text(), Some("😀 hello привет tail"));
    assert!(controller.has_undoable_edit());
    let mut pause = AutoPause::new();
    pause.pause_for(0, 100);
    controller.set_pause(pause);
    assert!(!controller.has_undoable_edit());
}

#[test]
fn automatic_trigger_preserves_both_sides_and_space() -> TestResult {
    let mut adapter = MockAdapter::new();
    let window = adapter.add_safe_window(2, "ghbdtn hello ghbdtn ghbdtn");
    window.cursor_utf16 = 20;
    let mut controller = SessionController::new(Mode::Automatic);
    let settings = SafetySettings::default();
    let intent = Intent::AutomaticTrigger;
    let outcome = controller.execute(&mut adapter, &settings, intent, None, 0);
    assert!(matches!(outcome, RunOutcome::Applied { .. }));
    assert_eq!(adapter.active_text(), Some("ghbdtn hello привет ghbdtn"));
    assert_eq!(adapter.window(2).ok_or("window")?.cursor_utf16, 20);
    controller
        .undo(&mut adapter, &settings, 1)
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(adapter.active_text(), Some("ghbdtn hello ghbdtn ghbdtn"));
    Ok(())
}

#[test]
fn invalid_scopes_never_expand_to_the_whole_field() {
    let settings = SafetySettings::default();
    let mut controller = SessionController::new(Mode::Automatic);
    let invalid = Range { start: 1, end: 99 };
    for intent in [
        Intent::AutomaticTrigger,
        Intent::ManualSmart,
        Intent::ForceConvert,
    ] {
        let mut adapter = MockAdapter::new();
        adapter.add_safe_window(2, "ghbdtn").cursor_utf16 = 0;
        controller.execute(&mut adapter, &settings, intent, None, 0);
        adapter.add_safe_window(3, "ghbdtn");
        controller.execute(&mut adapter, &settings, intent, Some(invalid), 0);
        assert_eq!(adapter.replace_calls, 0);
    }
}

#[test]
fn growth_limit_is_checked_before_writing() {
    let mut controller = SessionController::default();
    let settings = SafetySettings::default();
    for extra in [0, 1] {
        let mut adapter = MockAdapter::new();
        let padding = " ".repeat(MAX_FRAGMENT_BYTES - "привет".len() + extra);
        let input = format!("{padding}ghbdtn");
        adapter.add_safe_window(2, &input);
        let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
        if extra == 0 {
            assert!(matches!(outcome, RunOutcome::Applied { .. }));
            assert_eq!(
                adapter.active_text().map(str::len),
                Some(MAX_FRAGMENT_BYTES)
            );
        } else {
            assert!(matches!(outcome, RunOutcome::Failed { .. }));
            assert_eq!(adapter.replace_calls, 0);
            assert_eq!(adapter.active_text(), Some(input.as_str()));
        }
    }
}

#[test]
fn focus_change_after_write_never_switches_the_new_window() {
    let mut adapter = MockAdapter::new();
    adapter.add_safe_window(2, "ghbdtn");
    adapter.schedule_after_replace(SimEvent::FocusOtherWindow { window_id: 1 });
    let settings = SafetySettings::default();
    let mut controller = SessionController::default();
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    assert!(matches!(
        outcome,
        RunOutcome::Applied {
            next_layout_applied: false,
            layout_switch_error: Some(PlatformError::StaleSnapshot),
            ..
        }
    ));
    assert_eq!(adapter.text(2), Some("привет"));
    assert_eq!(adapter.switch_layout_calls, 0);
    assert!(!controller.has_undoable_edit());
}
