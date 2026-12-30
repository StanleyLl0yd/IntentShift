pub mod hotkeys;
pub mod mock;
pub mod profiles;
pub mod stats;

use crate::hotkeys::AutoPause;
use crate::profiles::{ProfileSet, policy_for_context};
use intentshift_core::{
    Action, Decision, DenyReason, FieldContext, Intent, LayoutId, Mode, NextLayout, Permission,
    ReasonCode, Replacement, SafetySettings, TextSnapshot, TextVersion, evaluate_context,
    force_convert, layout, smart,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    FocusLost,
    PermissionDenied,
    FieldNotReadable,
    StaleSnapshot,
    SelectionMismatch,
    HungTarget,
    LayoutSwitchFailed,
    UnsupportedCapability(&'static str),
    Os(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub can_read_text: bool,
    pub can_replace_range: bool,
    pub can_switch_layout: bool,
    pub can_undo_own_edit: bool,
}

/// Identity of the focused window plus a monotonic focus-generation counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetIdentity {
    pub window_id: u64,
    pub focus_generation: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreContextSnapshot {
    pub target: TargetIdentity,
    pub context: FieldContext,
    pub exe_name: Option<String>,
}

impl PreContextSnapshot {
    pub fn permission(&self, settings: &SafetySettings) -> Permission {
        evaluate_context(&self.context, settings, self.exe_name.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedState {
    pub pre: PreContextSnapshot,
    pub snapshot: TextSnapshot,
    pub layout: LayoutId,
    pub caps: Capabilities,
}

/// Maximum fragment length (in bytes) adapters may pass into the core per operation.
pub const MAX_FRAGMENT_BYTES: usize = 32 * 1024;

/// Safe editing contract shared by native adapters and the mock adapter.
///
/// Implementations must never send blind Ctrl+Z, never use the system clipboard as a standard
/// transport and never touch a field after focus/permission/context changes.
pub trait TextAdapter {
    /// Must not read field text. Returns focused target identity and pre-read policy facts.
    fn inspect_before_read(&self) -> Result<PreContextSnapshot, PlatformError>;
    /// Reads a bounded fragment plus cursor/selection and text version.
    fn read_verified(&mut self) -> Result<VerifiedState, PlatformError>;
    /// Re-checks window, focus, field kind, permission, selection/cursor and exact original text.
    fn verify_still_current(
        &self,
        expected: &VerifiedState,
        range: intentshift_core::Range,
        expected_original: &str,
    ) -> Result<(), PlatformError>;
    fn replace_range_verified(
        &mut self,
        expected: &VerifiedState,
        replacement: &Replacement,
    ) -> Result<EditReceipt, PlatformError>;
    fn switch_layout(&mut self, layout: LayoutId) -> Result<(), PlatformError>;
    fn current_layout(&self) -> Result<LayoutId, PlatformError>;
    /// Undo ONLY our own last receipt when text at inserted_range still equals inserted_text
    /// and version has not been superseded. Never issues blind Ctrl+Z.
    fn undo_receipt(&mut self, receipt: &EditReceipt) -> Result<(), PlatformError>;
    fn clear_context(&mut self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditReceipt {
    pub target: TargetIdentity,
    pub before_version: TextVersion,
    pub after_version: TextVersion,
    pub inserted_range_utf16: (usize, usize),
    pub inserted_text: String,
    pub replaced_text: String,
    pub layout_before: LayoutId,
    pub layout_switched: bool,
    pub undone: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunOutcome {
    Denied {
        reason: DenyReason,
    },
    Kept {
        reason: ReasonCode,
        next_layout_applied: bool,
    },
    Applied {
        receipt: EditReceipt,
        reason: ReasonCode,
        next_layout_applied: bool,
        layout_switch_error: Option<PlatformError>,
    },
    AbortedStale {
        error: PlatformError,
    },
    Failed {
        error: PlatformError,
    },
}

/// Session controller for manual/automatic commands.
/// Holds at most one undoable receipt in memory; never persists text.
#[derive(Debug)]
pub struct SessionController {
    last_edit: Option<EditReceipt>,
    mode: Mode,
    profiles: ProfileSet,
    pause: AutoPause,
}

impl Default for SessionController {
    fn default() -> Self {
        Self::new(Mode::Manual)
    }
}

impl SessionController {
    pub fn new(mode: Mode) -> Self {
        Self {
            last_edit: None,
            mode,
            profiles: ProfileSet::new(),
            pause: AutoPause::new(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if matches!(mode, Mode::Manual) {
            self.last_edit = None;
        }
    }

    pub fn set_profiles(&mut self, profiles: ProfileSet) {
        self.profiles = profiles;
    }

    pub fn set_pause(&mut self, pause: AutoPause) {
        self.clear_context();
        self.pause = pause;
    }

    pub fn clear_context(&mut self) {
        self.last_edit = None;
    }

    pub fn has_undoable_edit(&self) -> bool {
        self.last_edit.as_ref().is_some_and(|r| !r.undone)
    }

    pub fn execute(
        &mut self,
        adapter: &mut dyn TextAdapter,
        settings: &SafetySettings,
        intent: Intent,
        target_range: Option<intentshift_core::Range>,
        now_ms: u64,
    ) -> RunOutcome {
        if matches!(intent, Intent::AutomaticTrigger) && matches!(self.mode, Mode::Manual) {
            return RunOutcome::Denied {
                reason: DenyReason::ModeDisallowsAutomatic,
            };
        }
        let mut settings = settings.clone();
        settings.mode = self.mode;

        // Phase 0: profile + auto-pause gate BEFORE reading text.
        let pre = match adapter.inspect_before_read() {
            Ok(p) => p,
            Err(e) => return RunOutcome::Failed { error: e },
        };
        let policy = policy_for_context(
            &pre.context,
            &settings,
            pre.exe_name.as_deref(),
            &self.profiles,
            now_ms,
            &self.pause,
        );
        if self
            .last_edit
            .as_ref()
            .is_some_and(|r| r.target != pre.target)
            || !policy.allow_read
        {
            self.clear_context();
        }
        if !policy.allows(intent) {
            return RunOutcome::Denied {
                reason: policy
                    .deny_reason
                    .unwrap_or(DenyReason::PasswordOrProtectedField),
            };
        }

        // Phase 1: pre-read permission gate. No text is read if permission is denied.
        let pre_perm = pre.permission(&settings);
        if !pre_perm.allows(intent) {
            return RunOutcome::Denied {
                reason: pre_perm
                    .deny_reason
                    .unwrap_or(DenyReason::PasswordOrProtectedField),
            };
        }

        let state = match adapter.read_verified() {
            Ok(s) => s,
            Err(e) => return RunOutcome::Failed { error: e },
        };
        if state.pre.target != pre.target
            || state.pre.context != pre.context
            || state.pre.exe_name != pre.exe_name
        {
            return RunOutcome::AbortedStale {
                error: PlatformError::StaleSnapshot,
            };
        }
        if state.snapshot.text.len() > MAX_FRAGMENT_BYTES {
            return RunOutcome::Failed {
                error: PlatformError::UnsupportedCapability("fragment exceeds MAX_FRAGMENT_BYTES"),
            };
        }

        let perm = state.pre.permission(&settings);
        if !perm.allows(intent) {
            return RunOutcome::Denied {
                reason: perm.deny_reason.unwrap_or(DenyReason::FocusLost),
            };
        }

        // Phase 2: pure core decision over the bounded in-memory fragment.
        let decision = match intent {
            Intent::ForceConvert => force_decision(&state, target_range),
            Intent::ManualSmart => smart::decide_manual(&smart::ManualInput {
                fragment: &state.snapshot.text,
                target_range,
                cursor_utf16: state.snapshot.cursor_utf16,
                selection_utf16: state.snapshot.selection_utf16,
                current_layout: state.layout,
            }),
            Intent::AutomaticTrigger => {
                let effective = self
                    .profiles
                    .effective_safety_settings(pre.exe_name.as_deref(), &settings);
                automatic_decision(&state, target_range, effective.mode)
            }
        };

        self.apply_decision(adapter, &state, &decision)
    }

    pub fn undo(
        &mut self,
        adapter: &mut dyn TextAdapter,
        settings: &SafetySettings,
        now_ms: u64,
    ) -> Result<(), PlatformError> {
        let Some(receipt) = self.last_edit.clone() else {
            return Err(PlatformError::UnsupportedCapability("no own edit to undo"));
        };
        if receipt.undone {
            return Err(PlatformError::UnsupportedCapability("already undone"));
        }
        // Context/permission must still be valid before reverting.
        let pre = adapter.inspect_before_read()?;
        if pre.target != receipt.target {
            return Err(PlatformError::StaleSnapshot);
        }
        // Profile + auto-pause gate for undo.
        let mut settings = settings.clone();
        settings.mode = self.mode;
        let policy = policy_for_context(
            &pre.context,
            &settings,
            pre.exe_name.as_deref(),
            &self.profiles,
            now_ms,
            &self.pause,
        );
        if !policy.allows(Intent::ManualSmart) {
            return Err(PlatformError::PermissionDenied);
        }
        adapter.undo_receipt(&receipt)?;
        if let Some(last) = self.last_edit.as_mut() {
            last.undone = true;
        }
        Ok(())
    }

    pub fn apply_decision(
        &mut self,
        adapter: &mut dyn TextAdapter,
        state: &VerifiedState,
        decision: &Decision,
    ) -> RunOutcome {
        match &decision.action {
            Action::KeepUnchanged => {
                let mut next_applied = false;
                if let NextLayout::Switch(l) = decision.next_layout
                    && adapter.current_layout().ok() != Some(l)
                    && state.caps.can_switch_layout
                    && matches!(adapter.inspect_before_read(), Ok(pre) if pre == state.pre)
                {
                    next_applied = adapter.switch_layout(l).is_ok();
                }
                RunOutcome::Kept {
                    reason: decision.reason,
                    next_layout_applied: next_applied,
                }
            }
            Action::Replace(rep) => {
                if rep.range.slice(&state.snapshot.text) != Some(rep.expected_original.as_str()) {
                    return RunOutcome::AbortedStale {
                        error: PlatformError::StaleSnapshot,
                    };
                }
                let retained = state.snapshot.text.len() - rep.range.len();
                if retained > MAX_FRAGMENT_BYTES
                    || rep.replacement.len() > MAX_FRAGMENT_BYTES - retained
                {
                    return RunOutcome::Failed {
                        error: PlatformError::UnsupportedCapability("result too large"),
                    };
                }
                let current_perm = match adapter.inspect_before_read() {
                    Ok(pre) if pre.target == state.pre.target => pre,
                    Ok(_) => {
                        return RunOutcome::AbortedStale {
                            error: PlatformError::StaleSnapshot,
                        };
                    }
                    Err(e) => return RunOutcome::Failed { error: e },
                };
                if !current_perm.context.has_focus || !state.caps.can_replace_range {
                    return RunOutcome::AbortedStale {
                        error: PlatformError::FocusLost,
                    };
                }
                if adapter
                    .verify_still_current(state, rep.range, &rep.expected_original)
                    .is_err()
                {
                    return RunOutcome::AbortedStale {
                        error: PlatformError::StaleSnapshot,
                    };
                }
                let mut receipt = match adapter.replace_range_verified(state, rep) {
                    Ok(r) => r,
                    Err(e) => return RunOutcome::Failed { error: e },
                };
                if !matches!(adapter.inspect_before_read(), Ok(pre) if pre == state.pre) {
                    self.clear_context();
                    return RunOutcome::Applied {
                        receipt,
                        reason: decision.reason,
                        next_layout_applied: false,
                        layout_switch_error: match decision.next_layout {
                            NextLayout::Switch(_) => Some(PlatformError::StaleSnapshot),
                            NextLayout::Keep => None,
                        },
                    };
                }
                let mut layout_switch_error = None;
                if let NextLayout::Switch(l) = decision.next_layout
                    && adapter.current_layout().ok() != Some(l)
                {
                    if state.caps.can_switch_layout {
                        match adapter.switch_layout(l) {
                            Ok(()) => receipt.layout_switched = true,
                            Err(e) => layout_switch_error = Some(e),
                        }
                    } else {
                        layout_switch_error =
                            Some(PlatformError::UnsupportedCapability("switch_layout"));
                    }
                }
                let layout_switched = receipt.layout_switched;
                self.last_edit = Some(receipt.clone());
                RunOutcome::Applied {
                    receipt,
                    reason: decision.reason,
                    next_layout_applied: layout_switched,
                    layout_switch_error,
                }
            }
        }
    }
}

pub fn utf16_selection_to_range(snap: &TextSnapshot) -> Option<intentshift_core::Range> {
    let u = snap.selection_utf16?;
    if u.start == u.end {
        return None;
    }
    intentshift_core::Range::from_utf16(&snap.text, u)
}

fn automatic_decision(
    state: &VerifiedState,
    target: Option<intentshift_core::Range>,
    mode: Mode,
) -> Decision {
    let snap = &state.snapshot;
    let keep = || Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    if snap.selection_utf16.is_some() {
        return keep();
    }
    let Some(end) = intentshift_core::utf16_to_utf8_index(&snap.text, snap.cursor_utf16) else {
        return keep();
    };
    let prefix = &snap.text[..end];
    let word_end = prefix.trim_end().len();
    let mut decision = smart::decide_online_prefix(prefix, state.layout, mode);
    if let Action::Replace(rep) = &mut decision.action {
        if rep.range.end != word_end {
            return keep();
        }
        if let Some(r) = target
            && (!r.is_valid_for(prefix) || rep.range.start < r.start || rep.range.end > r.end)
        {
            return keep();
        }
        let tail = &prefix[word_end..];
        if !tail.is_empty() {
            if target.is_some_and(|r| r.end < end) || tail != " " {
                return keep();
            }
            rep.expected_original.push(' ');
            rep.replacement.push(' ');
            rep.range.end = end;
        }
    }
    decision
}

fn force_scope(snap: &TextSnapshot) -> Option<intentshift_core::Range> {
    if snap.selection_utf16.is_some() {
        return utf16_selection_to_range(snap);
    }
    let cursor = intentshift_core::utf16_to_utf8_index(&snap.text, snap.cursor_utf16)?;
    let prefix = snap.text[..cursor].trim_end();
    let word = prefix.split_whitespace().next_back()?;
    intentshift_core::Range::new(&snap.text, prefix.len() - word.len(), prefix.len())
}

fn force_decision(
    state: &VerifiedState,
    target_range: Option<intentshift_core::Range>,
) -> Decision {
    let text = &state.snapshot.text;
    let Some(range) = target_range.or_else(|| force_scope(&state.snapshot)) else {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    };
    let Some(slice) = range.slice(text) else {
        return Decision::keep(ReasonCode::NoEvidenceAbstain, 0.0);
    };
    // Direction from current input layout when non-letter symbols alone are present; otherwise by script.
    let direction = match layout::detect_dominant_script(slice) {
        Some(LayoutId::RuJcuken) => layout::Direction::RuToEn,
        Some(LayoutId::UsQwerty) => layout::Direction::UsToRu,
        None => match state.layout {
            LayoutId::UsQwerty => layout::Direction::UsToRu,
            LayoutId::RuJcuken => layout::Direction::RuToEn,
        },
    };
    let converted = force_convert(slice, direction);
    if converted == slice {
        return Decision::keep(ReasonCode::ManualForced, 1.0);
    }
    Decision::replace(
        range,
        slice.to_owned(),
        converted,
        NextLayout::Switch(match direction {
            layout::Direction::UsToRu => LayoutId::RuJcuken,
            layout::Direction::RuToEn => LayoutId::UsQwerty,
        }),
        1.0,
        ReasonCode::ManualForced,
    )
}
