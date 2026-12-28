//! Pure virtual-time hotkey state machine and auto-pause timer.
//!
//! The engine never swallows OS input: `KeyDisposition::swallow_os_event` is always `false`.
//! All matching is deterministic on caller-supplied monotonic `now_ms`.

/// Virtual key identity used by the hotkey engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VirtualKey {
    ShiftLeft,
    ShiftRight,
    Pause,
    ControlLeft,
    AltLeft,
    WinLeft,
    P,
    C,
    T,
    Z,
    F9,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyKind {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: VirtualKey,
    pub kind: KeyKind,
    pub modifiers: Modifiers,
    pub is_repeat: bool,
}

/// Exact key chord binding. All listed modifiers must match the event modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub key: VirtualKey,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Binding {
    pub const fn new(key: VirtualKey, ctrl: bool, alt: bool, shift: bool, win: bool) -> Self {
        Self {
            key,
            ctrl,
            alt,
            shift,
            win,
        }
    }

    pub fn matches(&self, event: &KeyEvent) -> bool {
        event.key == self.key
            && event.modifiers.ctrl == self.ctrl
            && event.modifiers.alt == self.alt
            && event.modifiers.shift == self.shift
            && event.modifiers.win == self.win
    }
}

/// Smart conversion scope. First double-Shift targets the last word; repeated double-Shift
/// within `repeat_window_ms` without manual editing advances to Phrase, then Selection, and
/// stays at Selection for further repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartScope {
    Word,
    Phrase,
    Selection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Smart { scope: SmartScope },
    ForceConvert,
    ToggleCase,
    TogglePause10Min,
    UndoLastOwnEdit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDisposition {
    pub emit_actions: Vec<HotkeyAction>,
    /// Always `false`: the engine never swallows OS keys.
    pub swallow_os_event: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConfig {
    pub double_shift_max_interval_ms: u64,
    pub double_shift_max_hold_ms: u64,
    pub repeat_window_ms: u64,
    pub pause_duration_ms: u64,
    /// Primary and optional alternative bindings are both active by default (user-rebindable).
    pub force_binding: Binding,
    pub force_alt_binding: Option<Binding>,
    pub case_binding: Binding,
    pub case_alt_binding: Option<Binding>,
    pub pause_binding: Binding,
    pub pause_alt_binding: Option<Binding>,
    pub undo_binding: Option<Binding>,
    /// Reserved: combo bindings require absent extra modifiers (already enforced by exact match).
    pub pause_combo_requires_no_other_key: bool,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            double_shift_max_interval_ms: 400,
            double_shift_max_hold_ms: 250,
            repeat_window_ms: 1500,
            pause_duration_ms: 600_000,
            force_binding: Binding::new(VirtualKey::Pause, false, false, false, false),
            force_alt_binding: Some(Binding::new(VirtualKey::P, true, true, false, false)),
            case_binding: Binding::new(VirtualKey::Pause, true, false, false, false),
            case_alt_binding: Some(Binding::new(VirtualKey::C, true, true, false, false)),
            pause_binding: Binding::new(VirtualKey::Pause, false, true, false, false),
            pause_alt_binding: Some(Binding::new(VirtualKey::T, true, true, false, false)),
            undo_binding: Some(Binding::new(VirtualKey::Z, true, true, false, false)),
            pause_combo_requires_no_other_key: true,
        }
    }
}

/// Auto-pause state based on virtual time. Default pause duration is 10 minutes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoPause {
    until_ms: Option<u64>,
}

impl AutoPause {
    pub const DEFAULT_DURATION_MS: u64 = 600_000;

    pub fn new() -> Self {
        Self { until_ms: None }
    }

    pub fn pause_for(&mut self, now_ms: u64, duration_ms: u64) {
        self.until_ms = Some(now_ms.saturating_add(duration_ms));
    }

    pub fn pause_default(&mut self, now_ms: u64) {
        self.pause_for(now_ms, Self::DEFAULT_DURATION_MS);
    }

    pub fn resume(&mut self) {
        self.until_ms = None;
    }

    /// Pure check; pause expires automatically when `now_ms >= until_ms`.
    pub fn is_active(&self, now_ms: u64) -> bool {
        self.until_ms.is_some_and(|u| now_ms < u)
    }

    /// Mutable check that clears an expired pause.
    pub fn is_paused(&mut self, now_ms: u64) -> bool {
        if self.is_active(now_ms) {
            true
        } else {
            self.until_ms = None;
            false
        }
    }

    pub fn until_ms(&self) -> Option<u64> {
        self.until_ms
    }
}

#[derive(Debug, Clone, Copy)]
struct ShiftPress {
    key: VirtualKey,
    down_at: u64,
    used_as_modifier: bool,
}

#[derive(Debug, Clone, Copy)]
struct CleanShiftTap {
    up_at: u64,
    interrupted: bool,
}

#[derive(Debug)]
pub struct HotkeyEngine {
    config: HotkeyConfig,
    active_shift: Option<ShiftPress>,
    last_tap: Option<CleanShiftTap>,
    last_trigger_at: Option<u64>,
    repeat_index: u32,
}

impl HotkeyEngine {
    pub fn new(config: HotkeyConfig) -> Self {
        Self {
            config,
            active_shift: None,
            last_tap: None,
            last_trigger_at: None,
            repeat_index: 0,
        }
    }

    pub fn config(&self) -> &HotkeyConfig {
        &self.config
    }

    /// Called by the host when the user performed a manual edit, breaking the repeat chain.
    pub fn note_manual_edit(&mut self) {
        self.last_trigger_at = None;
        self.repeat_index = 0;
    }

    /// Pure helper: default 10-minute pause action, existing pause state untouched.
    pub fn handle_event(&mut self, event: KeyEvent, now_ms: u64) -> KeyDisposition {
        let mut actions = Vec::new();
        let matched_hotkey = self.match_hotkey(&event);

        let shift_key = matches!(event.key, VirtualKey::ShiftLeft | VirtualKey::ShiftRight);
        let modifier_key = matches!(
            event.key,
            VirtualKey::ControlLeft | VirtualKey::AltLeft | VirtualKey::WinLeft
        );

        if event.kind == KeyKind::Down
            && !event.is_repeat
            && let Some(action) = matched_hotkey
        {
            actions.push(action);
        }

        // Non-shift keys interrupt a potential double-shift tap sequence.
        if !shift_key && event.kind == KeyKind::Down {
            if let Some(press) = self.active_shift.as_mut() {
                press.used_as_modifier = true;
            }
            if let Some(tap) = self.last_tap.as_mut() {
                tap.interrupted = true;
            }
            if !modifier_key && matched_hotkey.is_none() {
                self.note_manual_edit();
            }
        }

        if shift_key {
            match event.kind {
                KeyKind::Down => {
                    if !event.is_repeat && self.active_shift.is_none() {
                        self.active_shift = Some(ShiftPress {
                            key: event.key,
                            down_at: now_ms,
                            used_as_modifier: event.modifiers.ctrl
                                || event.modifiers.alt
                                || event.modifiers.win,
                        });
                    }
                }
                KeyKind::Up => {
                    let Some(press) = self.active_shift.take() else {
                        return KeyDisposition {
                            emit_actions: actions,
                            swallow_os_event: false,
                        };
                    };
                    if press.key != event.key || press.used_as_modifier {
                        return KeyDisposition {
                            emit_actions: actions,
                            swallow_os_event: false,
                        };
                    }
                    let hold = now_ms.saturating_sub(press.down_at);
                    if hold > self.config.double_shift_max_hold_ms {
                        self.last_tap = None;
                        return KeyDisposition {
                            emit_actions: actions,
                            swallow_os_event: false,
                        };
                    }
                    let current_tap = CleanShiftTap {
                        up_at: now_ms,
                        interrupted: false,
                    };
                    if let Some(prev) = self.last_tap
                        && !prev.interrupted
                        && prev.up_at <= press.down_at
                        && press.down_at - prev.up_at <= self.config.double_shift_max_interval_ms
                    {
                        self.last_tap = None;
                        let scope = self.next_scope(now_ms);
                        actions.push(HotkeyAction::Smart { scope });
                        // Start a fresh repeat chain baseline.
                        self.last_trigger_at = Some(now_ms);
                    } else {
                        self.last_tap = Some(current_tap);
                    }
                }
            }
        }

        KeyDisposition {
            emit_actions: actions,
            swallow_os_event: false,
        }
    }

    fn next_scope(&mut self, now_ms: u64) -> SmartScope {
        let chained = self
            .last_trigger_at
            .is_some_and(|last| now_ms >= last && now_ms - last <= self.config.repeat_window_ms);
        let index = if chained { self.repeat_index + 1 } else { 1 };
        self.repeat_index = index;
        match index {
            1 => SmartScope::Word,
            2 => SmartScope::Phrase,
            _ => SmartScope::Selection,
        }
    }

    fn match_hotkey(&self, event: &KeyEvent) -> Option<HotkeyAction> {
        if event.kind != KeyKind::Down {
            return None;
        }
        let c = &self.config;
        if c.force_binding.matches(event) || c.force_alt_binding.is_some_and(|b| b.matches(event)) {
            return Some(HotkeyAction::ForceConvert);
        }
        if c.case_binding.matches(event) || c.case_alt_binding.is_some_and(|b| b.matches(event)) {
            return Some(HotkeyAction::ToggleCase);
        }
        if c.pause_binding.matches(event) || c.pause_alt_binding.is_some_and(|b| b.matches(event)) {
            return Some(HotkeyAction::TogglePause10Min);
        }
        if c.undo_binding.is_some_and(|b| b.matches(event)) {
            return Some(HotkeyAction::UndoLastOwnEdit);
        }
        None
    }
}

/// Convenience: apply a hotkey action's pause side effect to an `AutoPause`.
pub fn apply_pause_action(
    pause: &mut AutoPause,
    action: HotkeyAction,
    now_ms: u64,
    config: &HotkeyConfig,
) {
    if matches!(action, HotkeyAction::TogglePause10Min) {
        pause.pause_for(now_ms, config.pause_duration_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_requires_exact_modifiers() {
        let binding = Binding::new(VirtualKey::P, true, true, false, false);
        let event = KeyEvent {
            key: VirtualKey::P,
            kind: KeyKind::Down,
            modifiers: Modifiers {
                ctrl: true,
                alt: true,
                ..Default::default()
            },
            is_repeat: false,
        };
        assert!(binding.matches(&event));
        let no_ctrl = KeyEvent {
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            ..event
        };
        assert!(!binding.matches(&no_ctrl));
    }

    #[test]
    fn pause_expiry_clears_state() {
        let mut pause = AutoPause::new();
        pause.pause_for(100, 50);
        assert!(pause.is_paused(149));
        assert!(!pause.is_paused(150));
        assert_eq!(pause.until_ms(), None);
    }
}
