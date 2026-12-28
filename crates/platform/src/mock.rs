//! Deterministic in-memory text-editor mock with virtual clocks, fault injection and
//! boundary event queues for TOCTOU/race testing. No threads, sleeps or OS access.

use std::collections::VecDeque;

use intentshift_core::{
    AppCategory, FieldContext, FieldKind, LayoutId, Range, Replacement, TextVersion, Utf16Range,
    utf8_to_utf16_index,
};

use crate::{
    Capabilities, EditReceipt, MAX_FRAGMENT_BYTES, PlatformError, PreContextSnapshot,
    TargetIdentity, TextAdapter, VerifiedState,
};

/// State of one simulated top-level window / edit control.
#[derive(Debug, Clone)]
pub struct WindowState {
    pub window_id: u64,
    pub text: String,
    /// Caret position in UTF-16 code units.
    pub cursor_utf16: usize,
    /// Selection anchor in UTF-16 code units; together with `cursor_utf16` forms a selection.
    pub selection_anchor_utf16: Option<usize>,
    pub focused: bool,
    pub visible: bool,
    pub password_style: bool,
    pub field_kind_override: Option<FieldKind>,
    pub app_category: AppCategory,
    pub exe_name: Option<String>,
    pub secure_desktop: bool,
    pub session_locked: bool,
    pub ime_composing: bool,
    pub hung: bool,
    pub layout: LayoutId,
    pub can_switch_layout: bool,
    pub version: TextVersion,
}

impl WindowState {
    pub fn new(window_id: u64) -> Self {
        Self {
            window_id,
            text: String::new(),
            cursor_utf16: 0,
            selection_anchor_utf16: None,
            focused: false,
            visible: true,
            password_style: false,
            field_kind_override: None,
            app_category: AppCategory::TextEditor,
            exe_name: Some("notepad.exe".to_owned()),
            secure_desktop: false,
            session_locked: false,
            ime_composing: false,
            hung: false,
            layout: LayoutId::UsQwerty,
            can_switch_layout: true,
            version: TextVersion(0),
        }
    }

    pub fn field_kind(&self) -> FieldKind {
        if self.password_style {
            FieldKind::PasswordField
        } else {
            self.field_kind_override.unwrap_or(FieldKind::PlainText)
        }
    }

    /// Non-empty selection as a normalized UTF-16 range.
    pub fn selection_utf16(&self) -> Option<Utf16Range> {
        let anchor = self.selection_anchor_utf16?;
        if anchor == self.cursor_utf16 {
            None
        } else {
            Some(Utf16Range {
                start: anchor.min(self.cursor_utf16),
                end: anchor.max(self.cursor_utf16),
            })
        }
    }

    fn field_context(&self) -> FieldContext {
        FieldContext {
            field_kind: self.field_kind(),
            app_category: self.app_category,
            secure_desktop: self.secure_desktop,
            session_locked: self.session_locked,
            ime_composing: self.ime_composing,
            has_focus: self.focused,
        }
    }

    fn bump_version(&mut self) {
        self.version = TextVersion(self.version.0 + 1);
    }

    /// Replaces the current selection (or inserts at `insert_at`) with `text`.
    fn insert_text(&mut self, insert_at: Option<usize>, text: &str) {
        let current = self.text.clone();
        let (byte_start, byte_end) = if let Some(sel) = self.selection_utf16() {
            let Some(s) = intentshift_core::utf16_to_utf8_index(&current, sel.start) else {
                return;
            };
            let Some(e) = intentshift_core::utf16_to_utf8_index(&current, sel.end) else {
                return;
            };
            (s, e)
        } else {
            let pos = insert_at.unwrap_or(self.cursor_utf16);
            let Some(b) = intentshift_core::utf16_to_utf8_index(&current, pos) else {
                return;
            };
            (b, b)
        };
        let Some(start_u16) = utf8_to_utf16_index(&current, byte_start) else {
            return;
        };
        let added = text.encode_utf16().count();
        self.text.replace_range(byte_start..byte_end, text);
        self.cursor_utf16 = start_u16 + added;
        self.selection_anchor_utf16 = None;
        self.bump_version();
    }

    fn set_selection(&mut self, start_utf16: usize, end_utf16: usize) {
        if intentshift_core::utf16_to_utf8_index(&self.text, start_utf16).is_none()
            || intentshift_core::utf16_to_utf8_index(&self.text, end_utf16).is_none()
        {
            return;
        }
        self.selection_anchor_utf16 = Some(start_utf16);
        self.cursor_utf16 = end_utf16;
    }

    fn set_cursor(&mut self, cursor_utf16: usize) {
        if intentshift_core::utf16_to_utf8_index(&self.text, cursor_utf16).is_none() {
            return;
        }
        self.cursor_utf16 = cursor_utf16;
        self.selection_anchor_utf16 = None;
    }
}

/// Deterministic fault / event injected into the mock editor.
#[derive(Debug, Clone)]
pub enum SimEvent {
    /// User types at a UTF-16 offset (or replaces the current selection) in the active window.
    InjectUserText {
        at_utf16: usize,
        text: String,
    },
    MoveCursor {
        cursor_utf16: usize,
    },
    SetSelection {
        start_utf16: usize,
        end_utf16: usize,
    },
    FocusOtherWindow {
        window_id: u64,
    },
    WindowClosed {
        window_id: u64,
    },
    ToggleSecureDesktop {
        enabled: bool,
    },
    LockSession {
        locked: bool,
    },
    StartImeComposition {
        composing: bool,
    },
    SetPasswordField {
        enabled: bool,
    },
    SetLayout {
        layout: LayoutId,
    },
    SetFieldKind {
        field_kind: FieldKind,
    },
    SetHung {
        hung: bool,
    },
    FailNextReplace {
        error: PlatformError,
    },
    FailNextLayoutSwitch,
}

#[derive(Debug)]
pub struct MockAdapter {
    windows: Vec<WindowState>,
    active_window_id: u64,
    focus_generation: u64,
    caps: Capabilities,
    events_before_read: VecDeque<SimEvent>,
    events_before_verify: VecDeque<SimEvent>,
    events_between_verify_and_replace: VecDeque<SimEvent>,
    events_after_replace: VecDeque<SimEvent>,
    fail_next_replace: Option<PlatformError>,
    fail_next_layout_switch: bool,
    pub read_calls: usize,
    pub replace_calls: usize,
    pub undo_calls: usize,
    pub inspect_calls: usize,
    pub switch_layout_calls: usize,
    /// Always zero: the adapter never sends blind Ctrl+Z.
    pub sent_ctrl_z_count: usize,
    /// Always zero: the adapter never sends blind backspaces.
    pub backspace_sent_count: usize,
    /// Always zero: the adapter never touches the system clipboard.
    pub clipboard_access_count: usize,
}

impl Default for MockAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MockAdapter {
    /// Creates an adapter with one focused, safe plain-text editor window (id 1).
    pub fn new() -> Self {
        let mut w = WindowState::new(1);
        w.focused = true;
        Self {
            windows: vec![w],
            active_window_id: 1,
            focus_generation: 1,
            caps: Capabilities {
                can_read_text: true,
                can_replace_range: true,
                can_switch_layout: true,
                can_undo_own_edit: true,
            },
            events_before_read: VecDeque::new(),
            events_before_verify: VecDeque::new(),
            events_between_verify_and_replace: VecDeque::new(),
            events_after_replace: VecDeque::new(),
            fail_next_replace: None,
            fail_next_layout_switch: false,
            read_calls: 0,
            replace_calls: 0,
            undo_calls: 0,
            inspect_calls: 0,
            switch_layout_calls: 0,
            sent_ctrl_z_count: 0,
            backspace_sent_count: 0,
            clipboard_access_count: 0,
        }
    }

    pub fn caps(&self) -> Capabilities {
        self.caps
    }

    pub fn set_caps(&mut self, caps: Capabilities) {
        self.caps = caps;
    }

    pub fn active_window_id(&self) -> u64 {
        self.active_window_id
    }

    pub fn focus_generation(&self) -> u64 {
        self.focus_generation
    }

    pub fn windows(&self) -> &[WindowState] {
        &self.windows
    }

    pub fn window(&self, window_id: u64) -> Option<&WindowState> {
        self.windows.iter().find(|w| w.window_id == window_id)
    }

    pub fn window_mut(&mut self, window_id: u64) -> Option<&mut WindowState> {
        self.windows.iter_mut().find(|w| w.window_id == window_id)
    }

    pub fn active_window(&self) -> Option<&WindowState> {
        self.window(self.active_window_id)
    }

    pub fn active_window_mut(&mut self) -> Option<&mut WindowState> {
        let id = self.active_window_id;
        self.window_mut(id)
    }

    /// Adds a window. The first added window becomes active if none is active.
    pub fn add_window(&mut self, window: WindowState) {
        let was_empty = self.windows.is_empty();
        self.windows.push(window);
        if was_empty || self.active_window().is_none() {
            self.active_window_id = self.windows[0].window_id;
            if let Some(w) = self.window_mut(self.active_window_id) {
                w.focused = true;
            }
            self.focus_generation += 1;
        }
    }

    /// Convenience helper: creates a safe plain-text window with text and focuses it.
    pub fn add_safe_window(&mut self, window_id: u64, text: &str) -> &mut WindowState {
        let mut w = WindowState::new(window_id);
        w.text = text.to_owned();
        w.cursor_utf16 = text.encode_utf16().count();
        self.windows.push(w);
        self.focus_window(window_id);
        let Some(pos) = self.windows.iter().position(|w| w.window_id == window_id) else {
            return &mut self.windows[0];
        };
        &mut self.windows[pos]
    }

    pub fn text(&self, window_id: u64) -> Option<&str> {
        self.window(window_id).map(|w| w.text.as_str())
    }

    pub fn active_text(&self) -> Option<&str> {
        self.active_window().map(|w| w.text.as_str())
    }

    /// Direct focus switch (test convenience, same effect as `FocusOtherWindow`).
    pub fn focus_window(&mut self, window_id: u64) {
        if !self.windows.iter().any(|w| w.window_id == window_id) {
            return;
        }
        let changed = self.active_window_id != window_id || !self.is_focused(window_id);
        for w in &mut self.windows {
            w.focused = w.window_id == window_id;
        }
        self.active_window_id = window_id;
        if changed {
            self.focus_generation += 1;
        }
    }

    fn is_focused(&self, window_id: u64) -> bool {
        self.window(window_id).is_some_and(|w| w.focused)
    }

    /// Queues an event applied at the next operation boundary (any of read/verify/replace/undo).
    pub fn push_event(&mut self, event: SimEvent) {
        self.events_before_read.push_back(event);
    }

    pub fn schedule_before_read(&mut self, event: SimEvent) {
        self.events_before_read.push_back(event);
    }

    pub fn schedule_before_verify(&mut self, event: SimEvent) {
        self.events_before_verify.push_back(event);
    }

    pub fn schedule_between_verify_and_replace(&mut self, event: SimEvent) {
        self.events_between_verify_and_replace.push_back(event);
    }

    pub fn schedule_after_replace(&mut self, event: SimEvent) {
        self.events_after_replace.push_back(event);
    }

    pub fn drain_scheduled_events(&mut self) {
        self.drain_queue_before_read();
        self.drain_queue_before_verify();
        self.drain_queue_between_verify_and_replace();
        self.drain_queue_after_replace();
    }

    /// Applies an event immediately to current state.
    pub fn apply_event_now(&mut self, event: SimEvent) {
        match event {
            SimEvent::InjectUserText { at_utf16, text } => {
                if let Some(w) = self.active_window_mut() {
                    w.insert_text(Some(at_utf16), &text);
                }
            }
            SimEvent::MoveCursor { cursor_utf16 } => {
                if let Some(w) = self.active_window_mut() {
                    w.set_cursor(cursor_utf16);
                }
            }
            SimEvent::SetSelection {
                start_utf16,
                end_utf16,
            } => {
                if let Some(w) = self.active_window_mut() {
                    w.set_selection(start_utf16, end_utf16);
                }
            }
            SimEvent::FocusOtherWindow { window_id } => self.focus_window(window_id),
            SimEvent::WindowClosed { window_id } => {
                self.windows.retain(|w| w.window_id != window_id);
                self.focus_generation += 1;
                if self.active_window_id == window_id {
                    let next = self.windows.iter().find(|w| w.focused).map(|w| w.window_id);
                    self.active_window_id = next.unwrap_or(0);
                }
            }
            SimEvent::ToggleSecureDesktop { enabled } => {
                for w in &mut self.windows {
                    w.secure_desktop = enabled;
                }
            }
            SimEvent::LockSession { locked } => {
                for w in &mut self.windows {
                    w.session_locked = locked;
                }
            }
            SimEvent::StartImeComposition { composing } => {
                for w in &mut self.windows {
                    if w.window_id == self.active_window_id {
                        w.ime_composing = composing;
                    }
                }
            }
            SimEvent::SetPasswordField { enabled } => {
                for w in &mut self.windows {
                    if w.window_id == self.active_window_id {
                        w.password_style = enabled;
                    }
                }
            }
            SimEvent::SetLayout { layout } => {
                for w in &mut self.windows {
                    if w.window_id == self.active_window_id {
                        w.layout = layout;
                    }
                }
            }
            SimEvent::SetFieldKind { field_kind } => {
                for w in &mut self.windows {
                    if w.window_id == self.active_window_id {
                        w.field_kind_override = Some(field_kind);
                    }
                }
            }
            SimEvent::SetHung { hung } => {
                for w in &mut self.windows {
                    if w.window_id == self.active_window_id {
                        w.hung = hung;
                    }
                }
            }
            SimEvent::FailNextReplace { error } => self.fail_next_replace = Some(error),
            SimEvent::FailNextLayoutSwitch => self.fail_next_layout_switch = true,
        }
    }

    /// Simulated concurrent user typing in the active window (usually while our context is
    /// already stale).
    pub fn simulate_user_type(&mut self, text: &str) {
        if let Some(w) = self.active_window_mut() {
            let cursor = w.cursor_utf16;
            w.insert_text(Some(cursor), text);
        }
    }

    fn drain_queue_before_read(&mut self) {
        while let Some(ev) = self.events_before_read.pop_front() {
            self.apply_event_now(ev);
        }
    }

    fn drain_queue_before_verify(&mut self) {
        while let Some(ev) = self.events_before_verify.pop_front() {
            self.apply_event_now(ev);
        }
    }

    fn drain_queue_between_verify_and_replace(&mut self) {
        while let Some(ev) = self.events_between_verify_and_replace.pop_front() {
            self.apply_event_now(ev);
        }
    }

    fn drain_queue_after_replace(&mut self) {
        while let Some(ev) = self.events_after_replace.pop_front() {
            self.apply_event_now(ev);
        }
    }

    /// Returns error if the active window is unusable for reading/editing.
    fn active_for_operation(&self) -> Result<&WindowState, PlatformError> {
        let Some(w) = self.active_window() else {
            return Err(PlatformError::FocusLost);
        };
        if w.hung {
            return Err(PlatformError::HungTarget);
        }
        if !w.focused {
            return Err(PlatformError::FocusLost);
        }
        Ok(w)
    }

    fn context_permitted(ctx: &FieldContext) -> bool {
        if ctx.secure_desktop || ctx.session_locked || ctx.ime_composing || !ctx.has_focus {
            return false;
        }
        !matches!(
            ctx.field_kind,
            FieldKind::PasswordField
                | FieldKind::SecureInput
                | FieldKind::ProtectedForm
                | FieldKind::Unknown
        ) && !matches!(
            ctx.app_category,
            AppCategory::PasswordManager | AppCategory::Banking | AppCategory::SystemSecurity
        )
    }

    fn pre_snapshot(&self, w: &WindowState) -> PreContextSnapshot {
        PreContextSnapshot {
            target: TargetIdentity {
                window_id: w.window_id,
                focus_generation: self.focus_generation,
            },
            context: w.field_context(),
            exe_name: w.exe_name.clone(),
        }
    }
}

impl TextAdapter for MockAdapter {
    fn inspect_before_read(&self) -> Result<PreContextSnapshot, PlatformError> {
        let Some(w) = self.active_window() else {
            return Err(PlatformError::FocusLost);
        };
        if w.hung {
            return Err(PlatformError::HungTarget);
        }
        Ok(self.pre_snapshot(w))
    }

    fn read_verified(&mut self) -> Result<VerifiedState, PlatformError> {
        self.drain_queue_before_read();
        let (snapshot, layout, pre) = {
            let w = self.active_for_operation()?;
            let ctx = w.field_context();
            if !Self::context_permitted(&ctx) {
                return Err(PlatformError::FieldNotReadable);
            }
            if !self.caps.can_read_text {
                return Err(PlatformError::UnsupportedCapability("can_read_text"));
            }
            if w.text.len() > MAX_FRAGMENT_BYTES {
                return Err(PlatformError::UnsupportedCapability(
                    "fragment exceeds MAX_FRAGMENT_BYTES",
                ));
            }
            let snapshot = intentshift_core::TextSnapshot {
                text: w.text.clone(),
                version: w.version,
                cursor_utf16: w.cursor_utf16,
                selection_utf16: w.selection_utf16(),
            };
            (snapshot, w.layout, self.pre_snapshot(w))
        };
        self.read_calls += 1;
        Ok(VerifiedState {
            pre,
            snapshot,
            layout,
            caps: self.caps,
        })
    }

    fn verify_still_current(
        &self,
        expected: &VerifiedState,
        range: Range,
        expected_original: &str,
    ) -> Result<(), PlatformError> {
        let w = self.active_for_operation()?;
        if w.window_id != expected.pre.target.window_id
            || self.focus_generation != expected.pre.target.focus_generation
        {
            return Err(PlatformError::StaleSnapshot);
        }
        let pre = self.pre_snapshot(w);
        if pre.context != expected.pre.context || pre.exe_name != expected.pre.exe_name {
            return Err(PlatformError::StaleSnapshot);
        }
        if !Self::context_permitted(&pre.context) {
            return Err(PlatformError::PermissionDenied);
        }
        if w.version != expected.snapshot.version {
            return Err(PlatformError::StaleSnapshot);
        }
        if w.cursor_utf16 != expected.snapshot.cursor_utf16
            || w.selection_utf16() != expected.snapshot.selection_utf16
        {
            return Err(PlatformError::SelectionMismatch);
        }
        if w.layout != expected.layout {
            return Err(PlatformError::StaleSnapshot);
        }
        if !range.is_valid_for(&w.text) || range.slice(&w.text) != Some(expected_original) {
            return Err(PlatformError::SelectionMismatch);
        }
        if range.to_utf16(&w.text).is_none() {
            return Err(PlatformError::StaleSnapshot);
        }
        Ok(())
    }

    fn replace_range_verified(
        &mut self,
        expected: &VerifiedState,
        replacement: &Replacement,
    ) -> Result<EditReceipt, PlatformError> {
        // Apply user/focus/context events that happened after the previous successful step,
        // then re-verify before touching anything.
        self.drain_queue_before_verify();
        self.verify_still_current(expected, replacement.range, &replacement.expected_original)?;
        // Events injected specifically inside the verify -> replace window.
        self.drain_queue_between_verify_and_replace();
        self.verify_still_current(expected, replacement.range, &replacement.expected_original)?;

        if let Some(err) = self.fail_next_replace.take() {
            return Err(err);
        }
        if !self.caps.can_replace_range {
            return Err(PlatformError::UnsupportedCapability("can_replace_range"));
        }

        let receipt = {
            let w = self.active_for_operation()?;
            let ctx = w.field_context();
            if !Self::context_permitted(&ctx) {
                return Err(PlatformError::PermissionDenied);
            }
            let text = &w.text;
            let range = replacement.range;
            if !range.is_valid_for(text) {
                return Err(PlatformError::SelectionMismatch);
            }
            let Some(original) = range.slice(text) else {
                return Err(PlatformError::SelectionMismatch);
            };
            if original != replacement.expected_original {
                return Err(PlatformError::SelectionMismatch);
            }
            let Some(start_u16) = utf8_to_utf16_index(text, range.start) else {
                return Err(PlatformError::StaleSnapshot);
            };
            let inserted_len = replacement.replacement.encode_utf16().count();
            let before_version = w.version;
            let after_version = TextVersion(before_version.0 + 1);
            let layout_before = expected.layout;
            let target = expected.pre.target;
            let w = self.active_window_mut().ok_or(PlatformError::FocusLost)?;
            w.text
                .replace_range(range.start..range.end, &replacement.replacement);
            w.cursor_utf16 = start_u16 + inserted_len;
            w.selection_anchor_utf16 = None;
            w.version = after_version;
            EditReceipt {
                target,
                before_version,
                after_version,
                inserted_range_utf16: (start_u16, start_u16 + inserted_len),
                inserted_text: replacement.replacement.clone(),
                replaced_text: replacement.expected_original.clone(),
                layout_before,
                layout_switched: false,
                undone: false,
            }
        };
        self.replace_calls += 1;
        // Simulate concurrent user edits after our replacement (e.g. user keeps typing).
        self.drain_queue_after_replace();
        Ok(receipt)
    }

    fn switch_layout(&mut self, layout: LayoutId) -> Result<(), PlatformError> {
        let w = self.active_for_operation()?;
        let ctx = w.field_context();
        if !Self::context_permitted(&ctx) {
            return Err(PlatformError::PermissionDenied);
        }
        if !self.caps.can_switch_layout || !w.can_switch_layout {
            return Err(PlatformError::LayoutSwitchFailed);
        }
        if self.fail_next_layout_switch {
            self.fail_next_layout_switch = false;
            return Err(PlatformError::LayoutSwitchFailed);
        }
        let w = self.active_window_mut().ok_or(PlatformError::FocusLost)?;
        w.layout = layout;
        self.switch_layout_calls += 1;
        Ok(())
    }

    fn current_layout(&self) -> Result<LayoutId, PlatformError> {
        let w = self.active_for_operation()?;
        Ok(w.layout)
    }

    fn undo_receipt(&mut self, receipt: &EditReceipt) -> Result<(), PlatformError> {
        if receipt.undone {
            return Err(PlatformError::UnsupportedCapability(
                "receipt already undone",
            ));
        }
        self.drain_queue_before_verify();
        {
            let w = self.active_for_operation()?;
            let ctx = w.field_context();
            if !Self::context_permitted(&ctx) {
                return Err(PlatformError::PermissionDenied);
            }
            if w.window_id != receipt.target.window_id
                || self.focus_generation != receipt.target.focus_generation
            {
                return Err(PlatformError::StaleSnapshot);
            }
            // Conservative: any edit anywhere after our insert invalidates the receipt.
            if w.version != receipt.after_version {
                return Err(PlatformError::StaleSnapshot);
            }
            let range = Range::from_utf16(
                &w.text,
                Utf16Range {
                    start: receipt.inserted_range_utf16.0,
                    end: receipt.inserted_range_utf16.1,
                },
            )
            .ok_or(PlatformError::StaleSnapshot)?;
            if range.slice(&w.text) != Some(receipt.inserted_text.as_str()) {
                return Err(PlatformError::StaleSnapshot);
            }
        }
        let w = self.active_window_mut().ok_or(PlatformError::FocusLost)?;
        let text_snapshot = w.text.clone();
        let range = Range::from_utf16(
            &text_snapshot,
            Utf16Range {
                start: receipt.inserted_range_utf16.0,
                end: receipt.inserted_range_utf16.1,
            },
        )
        .ok_or(PlatformError::StaleSnapshot)?;
        let restored_len = receipt.replaced_text.encode_utf16().count();
        w.text
            .replace_range(range.start..range.end, &receipt.replaced_text);
        w.cursor_utf16 = receipt.inserted_range_utf16.0 + restored_len;
        w.selection_anchor_utf16 = None;
        w.bump_version();
        self.undo_calls += 1;
        Ok(())
    }

    fn clear_context(&mut self) {
        self.focus_generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_refuses_password_and_selects_normalized_range() -> Result<(), String> {
        let mut adapter = MockAdapter::new();
        {
            let w = adapter.active_window_mut().ok_or("no window")?;
            w.text = "hello".to_owned();
            w.cursor_utf16 = 2;
            w.selection_anchor_utf16 = Some(5);
        }
        let state = adapter.read_verified().map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            state.snapshot.selection_utf16,
            Some(Utf16Range { start: 2, end: 5 })
        );
        assert_eq!(adapter.read_calls, 1);

        if let Some(w) = adapter.active_window_mut() {
            w.password_style = true;
        }
        assert_eq!(
            adapter.read_verified(),
            Err(PlatformError::FieldNotReadable)
        );
        assert_eq!(adapter.read_calls, 1);
        Ok(())
    }

    #[test]
    fn insert_text_handles_emoji_offsets() -> Result<(), String> {
        let mut adapter = MockAdapter::new();
        let w = adapter.active_window_mut().ok_or("no window")?;
        w.text = "a🙂b".to_owned();
        w.cursor_utf16 = 3;
        adapter.apply_event_now(SimEvent::InjectUserText {
            at_utf16: 3,
            text: "Ж".to_owned(),
        });
        assert_eq!(adapter.active_text(), Some("a🙂Жb"));
        assert_eq!(adapter.active_window().map(|w| w.cursor_utf16), Some(4));
        Ok(())
    }
}
