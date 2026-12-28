use intentshift_core::{
    AppCategory, DenyReason, FieldContext, FieldKind, Intent, Language, LayoutId, Mode,
    SafetySettings,
};
use intentshift_platform::hotkeys::{
    AutoPause, Binding, HotkeyAction, HotkeyConfig, HotkeyEngine, KeyDisposition, KeyEvent,
    KeyKind, Modifiers, SmartScope, VirtualKey, apply_pause_action,
};
use intentshift_platform::profiles::{
    AppProfile, ProfileSet, SessionSettings, layout_on_focus_decision, policy_for_context,
};

fn ev(key: VirtualKey, kind: KeyKind, modifiers: Modifiers, is_repeat: bool) -> KeyEvent {
    KeyEvent {
        key,
        kind,
        modifiers,
        is_repeat,
    }
}

fn plain(key: VirtualKey, kind: KeyKind) -> KeyEvent {
    ev(key, kind, Modifiers::default(), false)
}

fn ctrl(key: VirtualKey) -> KeyEvent {
    ev(
        key,
        KeyKind::Down,
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
        false,
    )
}

fn alt(key: VirtualKey) -> KeyEvent {
    ev(
        key,
        KeyKind::Down,
        Modifiers {
            alt: true,
            ..Default::default()
        },
        false,
    )
}

fn ctrl_alt(key: VirtualKey) -> KeyEvent {
    ev(
        key,
        KeyKind::Down,
        Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        },
        false,
    )
}

fn shift_tap(engine: &mut HotkeyEngine, down_at: u64, up_at: u64) -> KeyDisposition {
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Down), down_at);
    assert!(!d.swallow_os_event);
    assert!(d.emit_actions.is_empty());
    let u = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Up), up_at);
    assert!(!u.swallow_os_event);
    u
}

#[test]
fn ordinary_typing_never_triggers_or_swallows() {
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let shift_down = plain(VirtualKey::ShiftLeft, KeyKind::Down);
    let d = engine.handle_event(shift_down, 0);
    assert!(d.emit_actions.is_empty());
    assert!(!d.swallow_os_event);

    let letter_down = ev(
        VirtualKey::Other,
        KeyKind::Down,
        Modifiers {
            shift: true,
            ..Default::default()
        },
        false,
    );
    let d = engine.handle_event(letter_down, 40);
    assert!(d.emit_actions.is_empty());
    assert!(!d.swallow_os_event);
    let letter_up = ev(
        VirtualKey::Other,
        KeyKind::Up,
        Modifiers {
            shift: true,
            ..Default::default()
        },
        false,
    );
    let d = engine.handle_event(letter_up, 60);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Up), 90);
    assert!(d.emit_actions.is_empty());
    assert!(!d.swallow_os_event);

    // A following clean shift tap must not pair with the modifier-used shift.
    let d = shift_tap(&mut engine, 150, 200);
    assert!(d.emit_actions.is_empty());
    assert!(!d.swallow_os_event);

    // Arrow selection with shift held also produces nothing.
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Down), 300);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::Other, KeyKind::Down), 320);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::Other, KeyKind::Up), 330);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Up), 360);
    assert!(d.emit_actions.is_empty());
}

#[test]
fn two_clean_shift_taps_emit_word_scope() {
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let first = shift_tap(&mut engine, 0, 80);
    assert!(first.emit_actions.is_empty());
    assert!(!first.swallow_os_event);
    let second = shift_tap(&mut engine, 150, 220);
    assert_eq!(
        second.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Word
        }]
    );
    assert!(!second.swallow_os_event);
}

#[test]
fn third_shift_tap_does_not_spam_and_fourth_advances_scope() {
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let _ = shift_tap(&mut engine, 0, 80);
    let second = shift_tap(&mut engine, 100, 160);
    assert_eq!(
        second.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Word
        }]
    );
    // Third tap starts a new pair: no action.
    let third = shift_tap(&mut engine, 200, 260);
    assert!(third.emit_actions.is_empty());
    // Fourth tap completes the second double-shift within repeat_window_ms -> Phrase.
    let fourth = shift_tap(&mut engine, 300, 360);
    assert_eq!(
        fourth.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Phrase
        }]
    );
    // Another pair -> Selection, further pairs stay at Selection (no spam).
    let _ = shift_tap(&mut engine, 400, 450);
    let sixth = shift_tap(&mut engine, 500, 550);
    assert_eq!(
        sixth.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Selection
        }]
    );
    let _ = shift_tap(&mut engine, 600, 650);
    let eighth = shift_tap(&mut engine, 700, 750);
    assert_eq!(
        eighth.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Selection
        }]
    );
}

#[test]
fn manual_edit_breaks_repeat_chain() {
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let _ = shift_tap(&mut engine, 0, 80);
    let second = shift_tap(&mut engine, 100, 160);
    assert_eq!(
        second.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Word
        }]
    );
    let _ = engine.handle_event(plain(VirtualKey::Other, KeyKind::Down), 200);
    let _ = engine.handle_event(plain(VirtualKey::Other, KeyKind::Up), 210);
    let _ = shift_tap(&mut engine, 300, 360);
    let fourth = shift_tap(&mut engine, 400, 460);
    assert_eq!(
        fourth.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Word
        }]
    );
}

#[test]
fn long_hold_gap_and_intervening_key_do_not_count() {
    // Long hold > 250 ms.
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let _ = shift_tap(&mut engine, 0, 300);
    let d = shift_tap(&mut engine, 350, 400);
    assert!(d.emit_actions.is_empty());

    // Gap > 400 ms between taps.
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let _ = shift_tap(&mut engine, 0, 80);
    let d = shift_tap(&mut engine, 500, 560);
    assert!(d.emit_actions.is_empty());

    // Intervening key press breaks the pair.
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let _ = shift_tap(&mut engine, 0, 80);
    let _ = engine.handle_event(plain(VirtualKey::Other, KeyKind::Down), 100);
    let _ = engine.handle_event(plain(VirtualKey::Other, KeyKind::Up), 110);
    let d = shift_tap(&mut engine, 150, 200);
    assert!(d.emit_actions.is_empty());
}

#[test]
fn auto_repeat_is_ignored_for_pause_and_shift() {
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let d = engine.handle_event(plain(VirtualKey::Pause, KeyKind::Down), 0);
    assert_eq!(d.emit_actions, vec![HotkeyAction::ForceConvert]);
    for _ in 0..5 {
        let repeat = ev(VirtualKey::Pause, KeyKind::Down, Modifiers::default(), true);
        let d = engine.handle_event(repeat, 50);
        assert!(d.emit_actions.is_empty());
        assert!(!d.swallow_os_event);
    }

    // Shift hold with repeat downs still yields a single clean tap.
    let _ = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Down), 100);
    let rep = ev(
        VirtualKey::ShiftLeft,
        KeyKind::Down,
        Modifiers::default(),
        true,
    );
    let d = engine.handle_event(rep, 120);
    assert!(d.emit_actions.is_empty());
    let _ = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Up), 160);
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Down), 200);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::ShiftLeft, KeyKind::Up), 240);
    assert_eq!(
        d.emit_actions,
        vec![HotkeyAction::Smart {
            scope: SmartScope::Word
        }]
    );
}

#[test]
fn pause_bindings_and_alternatives_emit_expected_actions() {
    let cases: Vec<(KeyEvent, HotkeyAction)> = vec![
        (
            plain(VirtualKey::Pause, KeyKind::Down),
            HotkeyAction::ForceConvert,
        ),
        (ctrl(VirtualKey::Pause), HotkeyAction::ToggleCase),
        (alt(VirtualKey::Pause), HotkeyAction::TogglePause10Min),
        (ctrl_alt(VirtualKey::P), HotkeyAction::ForceConvert),
        (ctrl_alt(VirtualKey::C), HotkeyAction::ToggleCase),
        (ctrl_alt(VirtualKey::T), HotkeyAction::TogglePause10Min),
        (ctrl_alt(VirtualKey::Z), HotkeyAction::UndoLastOwnEdit),
    ];
    for (event, expected) in cases {
        let mut engine = HotkeyEngine::new(HotkeyConfig::default());
        let d = engine.handle_event(event, 100);
        assert_eq!(d.emit_actions, vec![expected], "event {event:?}");
        assert!(!d.swallow_os_event);
        let up = KeyEvent {
            kind: KeyKind::Up,
            ..event
        };
        let d = engine.handle_event(up, 120);
        assert!(d.emit_actions.is_empty());
    }

    // Plain P is ordinary typing and does nothing.
    let mut engine = HotkeyEngine::new(HotkeyConfig::default());
    let d = engine.handle_event(plain(VirtualKey::P, KeyKind::Down), 0);
    assert!(d.emit_actions.is_empty());
    assert!(!d.swallow_os_event);
}

#[test]
fn custom_binding_config_replaces_defaults() {
    let config = HotkeyConfig {
        force_binding: Binding::new(VirtualKey::F9, false, false, false, false),
        force_alt_binding: None,
        ..Default::default()
    };
    let mut engine = HotkeyEngine::new(config);
    let d = engine.handle_event(plain(VirtualKey::Pause, KeyKind::Down), 0);
    assert!(d.emit_actions.is_empty());
    let d = engine.handle_event(plain(VirtualKey::F9, KeyKind::Down), 10);
    assert_eq!(d.emit_actions, vec![HotkeyAction::ForceConvert]);
}

#[test]
fn auto_pause_virtual_time_and_resume() {
    let mut pause = AutoPause::new();
    assert!(!pause.is_active(0));
    pause.pause_default(1_000);
    assert_eq!(pause.until_ms(), Some(601_000));
    assert!(pause.is_active(1_000));
    assert!(pause.is_active(600_999));
    assert!(!pause.is_active(601_000));
    assert!(!pause.is_paused(601_000));

    pause.pause_for(2_000, 5_000);
    assert!(pause.is_paused(2_001));
    pause.resume();
    assert!(!pause.is_active(2_001));

    // Hotkey action integration.
    let mut pause = AutoPause::new();
    let config = HotkeyConfig::default();
    apply_pause_action(&mut pause, HotkeyAction::TogglePause10Min, 10_000, &config);
    assert_eq!(pause.until_ms(), Some(610_000));
    apply_pause_action(&mut pause, HotkeyAction::ForceConvert, 20_000, &config);
    assert_eq!(pause.until_ms(), Some(610_000));
}

#[test]
fn profiles_default_focus_layout_switch_off_and_case_insensitive_lookup() {
    let profile = AppProfile::new("C:\\Windows\\NOTEPAD.EXE");
    assert_eq!(profile.exe_name, "notepad.exe");
    assert!(!profile.focus_layout_switch);
    assert!(!profile.excluded);

    let mut set = ProfileSet::new();
    set.set(profile);
    assert!(set.get("notepad.exe").is_some());
    assert!(set.get("C:\\Other\\NotePad.EXE").is_some());
    assert!(set.get("other.exe").is_none());
    assert!(!set.is_excluded("notepad.exe"));

    let mut excluded = AppProfile::new("secret.exe");
    excluded.excluded = true;
    set.set(excluded);
    assert!(set.is_excluded("C:\\Tools\\SECRET.EXE"));
    assert!(set.remove("SECRET.EXE").is_some());
    assert!(set.get("secret.exe").is_none());
}

#[test]
fn profile_can_only_restrict_settings() {
    let global = SafetySettings {
        mode: Mode::Advanced,
        excluded_executables: vec![],
    };

    let mut excluded = AppProfile::new("blocked.exe");
    excluded.excluded = true;
    let mut set = ProfileSet::new();
    set.set(excluded);
    let effective = set.effective_safety_settings(Some("C:\\Apps\\Blocked.exe"), &global);
    assert_eq!(effective.mode, Mode::Advanced);
    assert!(
        effective
            .excluded_executables
            .iter()
            .any(|e| e == "blocked.exe")
    );
    let ctx = FieldContext::safe_plain(AppCategory::TextEditor);
    let perm = policy_for_context(
        &ctx,
        &global,
        Some("blocked.exe"),
        &set,
        0,
        &AutoPause::new(),
    );
    assert!(!perm.allow_read && !perm.allow_manual_edit && !perm.allow_automatic_edit);
    assert_eq!(perm.deny_reason, Some(DenyReason::AppExcludedByProfile));

    let mut manual_only = AppProfile::new("manual.exe");
    manual_only.manual_only_override = true;
    let mut set = ProfileSet::new();
    set.set(manual_only);
    let effective = set.effective_safety_settings(Some("manual.exe"), &global);
    assert_eq!(effective.mode, Mode::Manual);
    let perm = policy_for_context(
        &ctx,
        &global,
        Some("manual.exe"),
        &set,
        0,
        &AutoPause::new(),
    );
    assert!(perm.allow_read && perm.allow_manual_edit);
    assert!(!perm.allow_automatic_edit);
    assert_eq!(perm.deny_reason, Some(DenyReason::ModeDisallowsAutomatic));

    // mode_override cannot loosen a stricter global mode.
    let mut advance = AppProfile::new("adv.exe");
    advance.mode_override = Some(Mode::Advanced);
    let mut set = ProfileSet::new();
    set.set(advance);
    let manual_global = SafetySettings {
        mode: Mode::Manual,
        excluded_executables: vec![],
    };
    let effective = set.effective_safety_settings(Some("adv.exe"), &manual_global);
    assert_eq!(effective.mode, Mode::Manual);

    // Profile with preferred language never removes global executable exclusion.
    let mut set = ProfileSet::new();
    let mut notepad = AppProfile::new("notepad.exe");
    notepad.preferred_language = Some(Language::En);
    notepad.focus_layout_switch = true;
    set.set(notepad);
    let excluded_global = SafetySettings {
        mode: Mode::Automatic,
        excluded_executables: vec!["NOTEPAD.EXE".to_owned()],
    };
    let perm = policy_for_context(
        &ctx,
        &excluded_global,
        Some("notepad.exe"),
        &set,
        0,
        &AutoPause::new(),
    );
    assert!(!perm.allow_read);
    assert_eq!(perm.deny_reason, Some(DenyReason::AppExcludedByProfile));

    // RDP is always denied regardless of profile.
    let rdp_ctx = FieldContext::safe_plain(AppCategory::Rdp);
    let perm = policy_for_context(
        &rdp_ctx,
        &global,
        Some("notepad.exe"),
        &set,
        0,
        &AutoPause::new(),
    );
    assert!(!perm.allow_read);
    assert_eq!(perm.deny_reason, Some(DenyReason::ExcludedAppCategory));
}

fn focus_profile_set() -> ProfileSet {
    let mut set = ProfileSet::new();
    let mut profile = AppProfile::new("notepad.exe");
    profile.preferred_language = Some(Language::En);
    profile.focus_layout_switch = true;
    set.set(profile);
    set
}

#[test]
fn focus_layout_switch_requires_opt_in_and_safe_context() {
    let set = focus_profile_set();
    let pause = AutoPause::new();
    let safe = FieldContext::safe_plain(AppCategory::TextEditor);
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &set,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        Some(LayoutId::UsQwerty)
    );
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &set,
            LayoutId::UsQwerty,
            0,
            &pause
        ),
        None
    );

    // Default profile (focus_layout_switch = false) never switches.
    let mut default_set = ProfileSet::new();
    default_set.set(AppProfile::new("notepad.exe"));
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &default_set,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        None
    );
    // Unknown exe / missing exe.
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("other.exe"),
            &set,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        None
    );
    assert_eq!(
        layout_on_focus_decision(&safe, None, &set, LayoutId::RuJcuken, 0, &pause),
        None
    );

    let mut blocked_contexts = vec![];
    for kind in [
        FieldKind::PasswordField,
        FieldKind::SecureInput,
        FieldKind::ProtectedForm,
        FieldKind::Unknown,
        FieldKind::Terminal,
        FieldKind::CodeEditor,
    ] {
        let mut ctx = FieldContext::safe_plain(AppCategory::TextEditor);
        ctx.field_kind = kind;
        blocked_contexts.push(ctx);
    }
    for cat in [
        AppCategory::Rdp,
        AppCategory::VirtualMachine,
        AppCategory::Game,
        AppCategory::PasswordManager,
        AppCategory::Banking,
        AppCategory::SystemSecurity,
        AppCategory::Terminal,
        AppCategory::Console,
        AppCategory::Ide,
    ] {
        blocked_contexts.push(FieldContext::safe_plain(cat));
    }
    blocked_contexts.push(FieldContext {
        secure_desktop: true,
        ..FieldContext::safe_plain(AppCategory::TextEditor)
    });
    blocked_contexts.push(FieldContext {
        session_locked: true,
        ..FieldContext::safe_plain(AppCategory::TextEditor)
    });
    blocked_contexts.push(FieldContext {
        ime_composing: true,
        ..FieldContext::safe_plain(AppCategory::TextEditor)
    });
    blocked_contexts.push(FieldContext {
        has_focus: false,
        ..FieldContext::safe_plain(AppCategory::TextEditor)
    });
    for ctx in blocked_contexts {
        assert_eq!(
            layout_on_focus_decision(
                &ctx,
                Some("notepad.exe"),
                &set,
                LayoutId::RuJcuken,
                0,
                &pause
            ),
            None,
            "context {ctx:?} must be blocked"
        );
    }

    // Pause blocks focus layout switching.
    let mut paused = AutoPause::new();
    paused.pause_default(1_000);
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &set,
            LayoutId::RuJcuken,
            1_000,
            &paused
        ),
        None
    );
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &set,
            LayoutId::RuJcuken,
            601_000,
            &paused
        ),
        Some(LayoutId::UsQwerty)
    );

    // Excluded / manual-only / no preferred language profiles don't switch.
    let mut excluded_set = focus_profile_set();
    if let Some(p) = excluded_set.get("notepad.exe") {
        let mut p = p.clone();
        p.excluded = true;
        excluded_set.set(p);
    }
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &excluded_set,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        None
    );
    let mut manual_only_set = focus_profile_set();
    if let Some(p) = manual_only_set.get("notepad.exe") {
        let mut p = p.clone();
        p.manual_only_override = true;
        manual_only_set.set(p);
    }
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &manual_only_set,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        None
    );
    let mut no_lang = ProfileSet::new();
    let mut p = AppProfile::new("notepad.exe");
    p.focus_layout_switch = true;
    no_lang.set(p);
    assert_eq!(
        layout_on_focus_decision(
            &safe,
            Some("notepad.exe"),
            &no_lang,
            LayoutId::RuJcuken,
            0,
            &pause
        ),
        None
    );
}

#[test]
fn session_settings_pause_suppresses_auto_only() {
    let mut session = SessionSettings {
        safety: SafetySettings {
            mode: Mode::Automatic,
            excluded_executables: vec![],
        },
        pause: AutoPause::new(),
    };
    let profiles = ProfileSet::new();
    let ctx = FieldContext::safe_plain(AppCategory::TextEditor);
    assert!(session.allows_auto(&ctx, Some("notepad.exe"), &profiles, 0));

    session.pause.pause_default(1_000);
    assert!(!session.allows_auto(&ctx, Some("notepad.exe"), &profiles, 1_000));
    let perm = session.policy_for(&ctx, Some("notepad.exe"), &profiles, 1_000);
    assert!(perm.allow_read);
    assert!(perm.allows(Intent::ForceConvert));
    assert!(!perm.allows(Intent::AutomaticTrigger));
    assert!(!session.allows_auto(&ctx, Some("notepad.exe"), &profiles, 600_999));
    assert!(session.allows_auto(&ctx, Some("notepad.exe"), &profiles, 601_000));
}
