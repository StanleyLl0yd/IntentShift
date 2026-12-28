//! Application profiles and context policy helpers.
//!
//! Profiles may only RESTRICT behavior relative to global safety settings. They never grant
//! read access and never bypass hard context denials.

use std::collections::BTreeMap;

use intentshift_core::{
    AppCategory, DenyReason, FieldContext, FieldKind, Intent, Language, LayoutId, Mode, Permission,
    SafetySettings, evaluate_context,
};

use crate::hotkeys::AutoPause;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProfile {
    /// Normalized lowercase basename, e.g. `code.exe`.
    pub exe_name: String,
    pub preferred_language: Option<Language>,
    pub mode_override: Option<Mode>,
    /// Layout switch on focus is opt-in and disabled by default.
    pub focus_layout_switch: bool,
    pub excluded: bool,
    pub manual_only_override: bool,
}

impl AppProfile {
    /// New profile for `exe_name` with safe defaults (`focus_layout_switch = false`).
    pub fn new(exe_name: &str) -> Self {
        Self {
            exe_name: normalize_exe_name(exe_name),
            preferred_language: None,
            mode_override: None,
            focus_layout_switch: false,
            excluded: false,
            manual_only_override: false,
        }
    }
}

fn normalize_exe_name(raw: &str) -> String {
    raw.rsplit(['\\', '/'])
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn mode_rank(mode: Mode) -> u8 {
    match mode {
        Mode::Manual => 0,
        Mode::Cautious => 1,
        Mode::Automatic => 2,
        Mode::Advanced => 3,
    }
}

fn more_restrictive(a: Mode, b: Mode) -> Mode {
    if mode_rank(a) <= mode_rank(b) { a } else { b }
}

#[derive(Debug, Clone, Default)]
pub struct ProfileSet {
    profiles: BTreeMap<String, AppProfile>,
}

impl ProfileSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, exe_name: &str) -> Option<&AppProfile> {
        self.profiles.get(&normalize_exe_name(exe_name))
    }

    pub fn set(&mut self, profile: AppProfile) {
        let key = normalize_exe_name(&profile.exe_name);
        self.profiles.insert(key, profile);
    }

    pub fn remove(&mut self, exe_name: &str) -> Option<AppProfile> {
        self.profiles.remove(&normalize_exe_name(exe_name))
    }

    pub fn is_excluded(&self, exe_name: &str) -> bool {
        self.get(exe_name).is_some_and(|p| p.excluded)
    }

    /// Applies only restrictive profile effects on top of global settings.
    pub fn effective_safety_settings(
        &self,
        exe_name: Option<&str>,
        global_settings: &SafetySettings,
    ) -> SafetySettings {
        let mut out = global_settings.clone();
        let Some(name) = exe_name else {
            return out;
        };
        let Some(profile) = self.get(name) else {
            return out;
        };
        if profile.excluded {
            let base = normalize_exe_name(name);
            if !out
                .excluded_executables
                .iter()
                .any(|e| normalize_exe_name(e) == base)
            {
                out.excluded_executables.push(base);
            }
        }
        if let Some(m) = profile.mode_override {
            out.mode = more_restrictive(out.mode, m);
        }
        if profile.manual_only_override {
            out.mode = Mode::Manual;
        }
        out
    }
}

/// Combined settings helper: global safety + auto-pause + profile restrictions.
#[derive(Debug, Clone, Default)]
pub struct SessionSettings {
    pub safety: SafetySettings,
    pub pause: AutoPause,
}

impl SessionSettings {
    pub fn policy_for(
        &self,
        ctx: &FieldContext,
        exe_name: Option<&str>,
        profiles: &ProfileSet,
        now_ms: u64,
    ) -> Permission {
        policy_for_context(ctx, &self.safety, exe_name, profiles, now_ms, &self.pause)
    }

    pub fn allows_auto(
        &self,
        ctx: &FieldContext,
        exe_name: Option<&str>,
        profiles: &ProfileSet,
        now_ms: u64,
    ) -> bool {
        self.policy_for(ctx, exe_name, profiles, now_ms)
            .allows(Intent::AutomaticTrigger)
    }
}

/// Evaluates context safety, profile restrictions, exclusions and auto-pause together.
/// Profiles and pause can only remove permissions, never add them.
pub fn policy_for_context(
    ctx: &FieldContext,
    settings: &SafetySettings,
    exe_name: Option<&str>,
    profiles: &ProfileSet,
    now_ms: u64,
    auto_pause: &AutoPause,
) -> Permission {
    let effective = profiles.effective_safety_settings(exe_name, settings);
    let mut perm = evaluate_context(ctx, &effective, exe_name);

    if let Some(profile) = exe_name.and_then(|e| profiles.get(e)) {
        if profile.excluded {
            return Permission {
                allow_read: false,
                allow_manual_edit: false,
                allow_automatic_edit: false,
                deny_reason: Some(DenyReason::AppExcludedByProfile),
            };
        }
        let manual_only =
            profile.manual_only_override || matches!(profile.mode_override, Some(Mode::Manual));
        if manual_only && perm.allow_automatic_edit {
            perm.allow_automatic_edit = false;
            if perm.deny_reason.is_none() {
                perm.deny_reason = Some(DenyReason::ModeDisallowsAutomatic);
            }
        }
    }

    if auto_pause.is_active(now_ms) && perm.allow_automatic_edit {
        perm.allow_automatic_edit = false;
        if perm.deny_reason.is_none() {
            perm.deny_reason = Some(DenyReason::ModeDisallowsAutomatic);
        }
    }
    perm
}

/// Returns the layout to switch to when a window receives focus, if an explicit opt-in profile
/// allows it in a safe, non-terminal, non-IDE context.
pub fn layout_on_focus_decision(
    ctx: &FieldContext,
    exe_name: Option<&str>,
    profiles: &ProfileSet,
    current_layout: LayoutId,
    now_ms: u64,
    auto_pause: &AutoPause,
) -> Option<LayoutId> {
    if auto_pause.is_active(now_ms) {
        return None;
    }
    let exe = exe_name?;
    let profile = profiles.get(exe)?;
    if !profile.focus_layout_switch || profile.excluded || profile.manual_only_override {
        return None;
    }
    if matches!(profile.mode_override, Some(Mode::Manual)) {
        return None;
    }
    let target_lang = profile.preferred_language?;

    // Hard safety gates, independent of the profile.
    if ctx.secure_desktop
        || ctx.session_locked
        || ctx.ime_composing
        || !ctx.has_focus
        || matches!(
            ctx.field_kind,
            FieldKind::PasswordField
                | FieldKind::SecureInput
                | FieldKind::ProtectedForm
                | FieldKind::Unknown
                | FieldKind::Terminal
                | FieldKind::CodeEditor
        )
        || matches!(
            ctx.app_category,
            AppCategory::Rdp
                | AppCategory::VirtualMachine
                | AppCategory::Game
                | AppCategory::PasswordManager
                | AppCategory::Banking
                | AppCategory::SystemSecurity
                | AppCategory::Terminal
                | AppCategory::Console
                | AppCategory::Ide
        )
    {
        return None;
    }

    let target = LayoutId::for_language(target_lang);
    (target != current_layout).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_path_and_lowercases() {
        assert_eq!(normalize_exe_name("C:\\Program Files\\App.EXE"), "app.exe");
        assert_eq!(normalize_exe_name("/usr/bin/App"), "app");
    }

    #[test]
    fn effective_settings_never_loosen_global_mode() {
        let mut set = ProfileSet::new();
        let mut profile = AppProfile::new("app.exe");
        profile.mode_override = Some(Mode::Automatic);
        set.set(profile);
        let global = SafetySettings {
            mode: Mode::Manual,
            excluded_executables: vec![],
        };
        let effective = set.effective_safety_settings(Some("app.exe"), &global);
        assert_eq!(effective.mode, Mode::Manual);
    }
}
