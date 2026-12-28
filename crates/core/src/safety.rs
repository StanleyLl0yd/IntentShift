use serde::{Deserialize, Serialize};

use crate::types::{Intent, Mode};

/// Semantic classification of the focused field, provided by the platform adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind {
    PlainText,
    MultiLineText,
    RichText,
    WebTextInput,
    CodeEditor,
    Terminal,
    PasswordField,
    SecureInput,
    ProtectedForm,
    Unknown,
}

/// Coarse application category; process name alone never grants automatic permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppCategory {
    TextEditor,
    Office,
    Browser,
    Messenger,
    Ide,
    Terminal,
    Console,
    Rdp,
    VirtualMachine,
    Game,
    PasswordManager,
    Banking,
    SystemSecurity,
    Unknown,
}

/// Minimum context checked BEFORE any text is read from an application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldContext {
    pub field_kind: FieldKind,
    pub app_category: AppCategory,
    pub secure_desktop: bool,
    pub session_locked: bool,
    pub ime_composing: bool,
    pub has_focus: bool,
}

impl FieldContext {
    pub fn safe_plain(app: AppCategory) -> Self {
        Self {
            field_kind: FieldKind::PlainText,
            app_category: app,
            secure_desktop: false,
            session_locked: false,
            ime_composing: false,
            has_focus: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenyReason {
    SecureDesktopOrLocked,
    FocusLost,
    ImeComposing,
    PasswordOrProtectedField,
    UnknownFieldKind,
    ExcludedAppCategory,
    AppExcludedByProfile,
    ManualOnlyAppCategory,
    ModeDisallowsAutomatic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permission {
    pub allow_read: bool,
    pub allow_manual_edit: bool,
    pub allow_automatic_edit: bool,
    pub deny_reason: Option<DenyReason>,
}

impl Permission {
    pub fn allows(self, intent: Intent) -> bool {
        self.allow_read
            && match intent {
                Intent::ForceConvert | Intent::ManualSmart => self.allow_manual_edit,
                Intent::AutomaticTrigger => self.allow_automatic_edit,
            }
    }
}

/// User-configured exclusions; app name is used ONLY to forbid behavior, never to enable automation.
#[derive(Debug, Clone, Default)]
pub struct SafetySettings {
    pub excluded_executables: Vec<String>,
    pub mode: Mode,
}

pub fn evaluate_context(
    ctx: &FieldContext,
    settings: &SafetySettings,
    current_exe_name: Option<&str>,
) -> Permission {
    let hard_deny = if ctx.secure_desktop || ctx.session_locked {
        Some(DenyReason::SecureDesktopOrLocked)
    } else if !ctx.has_focus {
        Some(DenyReason::FocusLost)
    } else if ctx.ime_composing {
        Some(DenyReason::ImeComposing)
    } else if matches!(
        ctx.field_kind,
        FieldKind::PasswordField | FieldKind::SecureInput | FieldKind::ProtectedForm
    ) || matches!(
        ctx.app_category,
        AppCategory::PasswordManager | AppCategory::Banking | AppCategory::SystemSecurity
    ) {
        Some(DenyReason::PasswordOrProtectedField)
    } else if ctx.field_kind == FieldKind::Unknown {
        Some(DenyReason::UnknownFieldKind)
    } else if matches!(
        ctx.app_category,
        AppCategory::Rdp | AppCategory::VirtualMachine | AppCategory::Game
    ) {
        Some(DenyReason::ExcludedAppCategory)
    } else if is_exe_excluded(current_exe_name, &settings.excluded_executables) {
        Some(DenyReason::AppExcludedByProfile)
    } else {
        None
    };

    if let Some(reason) = hard_deny {
        return Permission {
            allow_read: false,
            allow_manual_edit: false,
            allow_automatic_edit: false,
            deny_reason: Some(reason),
        };
    }

    let manual_only_category =
        matches!(
            ctx.app_category,
            AppCategory::Terminal | AppCategory::Console | AppCategory::Ide
        ) || matches!(ctx.field_kind, FieldKind::Terminal | FieldKind::CodeEditor);

    let mode_allows_auto = matches!(
        settings.mode,
        Mode::Cautious | Mode::Automatic | Mode::Advanced
    );

    Permission {
        allow_read: true,
        allow_manual_edit: true,
        allow_automatic_edit: mode_allows_auto && !manual_only_category,
        deny_reason: if !mode_allows_auto {
            Some(DenyReason::ModeDisallowsAutomatic)
        } else if manual_only_category {
            Some(DenyReason::ManualOnlyAppCategory)
        } else {
            None
        },
    }
}

fn is_exe_excluded(current: Option<&str>, excluded: &[String]) -> bool {
    let Some(cur) = current else {
        return false;
    };
    let base = cur
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(cur)
        .to_ascii_lowercase();
    excluded.iter().any(|e| {
        let eb = e
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(e)
            .to_ascii_lowercase();
        eb == base
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_and_unknown_fields_never_read() {
        let settings = SafetySettings {
            mode: Mode::Advanced,
            ..Default::default()
        };
        for kind in [
            FieldKind::PasswordField,
            FieldKind::SecureInput,
            FieldKind::ProtectedForm,
            FieldKind::Unknown,
        ] {
            let mut ctx = FieldContext::safe_plain(AppCategory::TextEditor);
            ctx.field_kind = kind;
            assert!(!evaluate_context(&ctx, &settings, None).allow_read);
        }
    }

    #[test]
    fn excluded_categories_and_secure_desktop_block_everything() {
        let settings = SafetySettings {
            mode: Mode::Automatic,
            ..Default::default()
        };
        for cat in [
            AppCategory::Rdp,
            AppCategory::VirtualMachine,
            AppCategory::Game,
            AppCategory::PasswordManager,
            AppCategory::Banking,
        ] {
            let ctx = FieldContext::safe_plain(cat);
            let p = evaluate_context(&ctx, &settings, None);
            assert!(!p.allow_read && !p.allow_manual_edit && !p.allow_automatic_edit);
        }
        let mut ctx = FieldContext::safe_plain(AppCategory::TextEditor);
        ctx.secure_desktop = true;
        assert!(!evaluate_context(&ctx, &settings, None).allow_read);
    }

    #[test]
    fn terminal_is_manual_only_and_never_granted_auto_by_name() {
        let settings = SafetySettings {
            mode: Mode::Automatic,
            ..Default::default()
        };
        let ctx = FieldContext {
            field_kind: FieldKind::Terminal,
            app_category: AppCategory::Terminal,
            secure_desktop: false,
            session_locked: false,
            ime_composing: false,
            has_focus: true,
        };
        let p = evaluate_context(&ctx, &settings, Some("WindowsTerminal.exe"));
        assert!(p.allow_manual_edit);
        assert!(!p.allow_automatic_edit);
        assert_eq!(p.deny_reason, Some(DenyReason::ManualOnlyAppCategory));
    }

    #[test]
    fn manual_mode_blocks_automatic_trigger() {
        let settings = SafetySettings::default();
        let ctx = FieldContext::safe_plain(AppCategory::TextEditor);
        let p = evaluate_context(&ctx, &settings, Some("notepad.exe"));
        assert!(p.allows(Intent::ManualSmart));
        assert!(p.allows(Intent::ForceConvert));
        assert!(!p.allows(Intent::AutomaticTrigger));
    }
}
