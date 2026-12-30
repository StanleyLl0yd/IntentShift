use std::cell::RefCell;
use std::ffi::c_void;
use std::time::Duration;

use intentshift_core::{
    AppCategory, DenyReason, FieldContext, FieldKind, LayoutId, Range, Replacement, SafetySettings,
    TextSnapshot, TextVersion, Utf16Range, evaluate_context,
};
use intentshift_platform::{
    Capabilities, EditReceipt, MAX_FRAGMENT_BYTES, PlatformError, PreContextSnapshot,
    TargetIdentity, TextAdapter, VerifiedState,
};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_TIMEOUT, GENERIC_READ, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_READOBJECTS, GetThreadDesktop, GetUserObjectInformationW, HDESK,
    OpenInputDesktop, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows_sys::Win32::UI::Input::Ime::{
    GCS_COMPSTR, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, GetKeyboardLayout, HKL, IsWindowEnabled, KLF_ACTIVATE,
    KLF_SUBSTITUTE_OK, LoadKeyboardLayoutW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ES_MULTILINE, ES_PASSWORD, GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowThreadProcessId, IsChild,
    IsWindow, IsWindowVisible, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETTEXT,
    WM_GETTEXTLENGTH, WM_INPUTLANGCHANGEREQUEST,
};

use crate::context::classify_executable;
use crate::layout_handle::HklLang;

struct AdapterState {
    last_focus: Option<(isize, isize)>,
    focus_generation: u64,
}

struct InspectDetail {
    pre: PreContextSnapshot,
    control: HWND,
    root: HWND,
}

/// Native Win32 adapter for a single target window/control.
///
/// The adapter never reads field text inside `inspect_before_read`; text access happens only
/// after focus, desktop, field-kind and policy checks have passed.
pub struct Win32Adapter {
    target: isize,
    trust_own_exe_as_text_editor: bool,
    state: RefCell<AdapterState>,
}

impl Win32Adapter {
    /// Bind to an explicit window or edit control. Unknown executables keep `AppCategory::Unknown`.
    pub fn for_window(hwnd: HWND) -> Self {
        Self::new(hwnd, false)
    }

    /// Test-only binding used by the interactive fixture. Maps the test process' own executable to
    /// `AppCategory::TextEditor`; arbitrary executables still map through `classify_executable`.
    pub fn for_test_window(hwnd: HWND) -> Self {
        Self::new(hwnd, true)
    }

    /// Bind to the currently focused control of the foreground window, if any.
    pub fn for_foreground_window() -> Result<Self, PlatformError> {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_null() {
            return Err(PlatformError::FocusLost);
        }
        let mut pid = 0u32;
        let thread_id = unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
        if thread_id == 0 {
            return Err(PlatformError::Os(
                "GetWindowThreadProcessId failed for foreground window".into(),
            ));
        }
        let focused = gui_thread_focus(thread_id);
        let target = if !focused.is_null()
            && (focused == foreground || unsafe { IsChild(foreground, focused) } != 0)
        {
            focused
        } else {
            foreground
        };
        Ok(Self::new(target, false))
    }

    /// Raw target handle value (useful for diagnostics).
    pub fn target_window(&self) -> isize {
        self.target
    }

    fn new(hwnd: HWND, trust_own_exe_as_text_editor: bool) -> Self {
        Self {
            target: hwnd as isize,
            trust_own_exe_as_text_editor,
            state: RefCell::new(AdapterState {
                last_focus: None,
                focus_generation: 0,
            }),
        }
    }

    fn inspect_detail(&self) -> Result<InspectDetail, PlatformError> {
        let target = self.target as HWND;
        if unsafe { IsWindow(target) } == 0 {
            return Err(PlatformError::FocusLost);
        }
        let target_visible = unsafe { IsWindowVisible(target) } != 0;
        let target_enabled = unsafe { IsWindowEnabled(target) } != 0;
        let root = {
            let ancestor = unsafe { GetAncestor(target, GA_ROOT) };
            if ancestor.is_null() { target } else { ancestor }
        };
        let (secure_desktop, session_locked) = desktop_security();

        let target_class = window_class_name(target);
        let target_is_edit = is_edit_class(&target_class);

        let mut root_pid = 0u32;
        let root_thread = unsafe { GetWindowThreadProcessId(root, &mut root_pid) };
        let foreground = unsafe { GetForegroundWindow() };
        let same_thread_focus = unsafe { GetFocus() };
        let gui_focus = if root_thread != 0 {
            gui_thread_focus(root_thread)
        } else {
            std::ptr::null_mut()
        };

        let focus_candidate = if !same_thread_focus.is_null()
            && (same_thread_focus == root || unsafe { IsChild(root, same_thread_focus) } != 0)
        {
            same_thread_focus
        } else if !gui_focus.is_null()
            && (gui_focus == root || unsafe { IsChild(root, gui_focus) } != 0)
        {
            gui_focus
        } else {
            std::ptr::null_mut()
        };

        // A non-interactive runner can activate its own fixture without a desktop foreground.
        let local_fixture = self.trust_own_exe_as_text_editor
            && root_pid == unsafe { GetCurrentProcessId() }
            && root_thread == unsafe { GetCurrentThreadId() }
            && unsafe { GetActiveWindow() } == root;
        let foreground_ok = !foreground.is_null()
            && (foreground == root
                || foreground == target
                || unsafe { GetAncestor(foreground, GA_ROOT) } == root);

        let (control, focus_matches) = if target_is_edit {
            (target, focus_candidate == target)
        } else if !focus_candidate.is_null() {
            let matches = focus_candidate == target
                || unsafe { IsChild(root, focus_candidate) } != 0
                || unsafe { IsChild(target, focus_candidate) } != 0;
            (focus_candidate, matches)
        } else {
            (root, false)
        };

        let control_visible = unsafe { IsWindowVisible(control) } != 0;
        let control_enabled = unsafe { IsWindowEnabled(control) } != 0;
        let has_focus = target_visible
            && target_enabled
            && (foreground_ok || local_fixture)
            && focus_matches
            && control_visible
            && control_enabled;

        let focus_generation = {
            let mut state = self.state.borrow_mut();
            let observed = (root as isize, focus_candidate as isize);
            if state.last_focus != Some(observed) {
                state.focus_generation = state.focus_generation.wrapping_add(1);
                state.last_focus = Some(observed);
            }
            state.focus_generation
        };

        let control_class = if control == target {
            target_class
        } else {
            window_class_name(control)
        };
        let field_kind = classify_field(control, &control_class);

        let mut control_pid = 0u32;
        let _ = unsafe { GetWindowThreadProcessId(control, &mut control_pid) };
        if control_pid == 0 {
            let _ = unsafe { GetWindowThreadProcessId(target, &mut control_pid) };
        }
        let exe_name = process_basename(control_pid);
        let mut app_category = exe_name
            .as_deref()
            .and_then(classify_executable)
            .unwrap_or(AppCategory::Unknown);
        if self.trust_own_exe_as_text_editor
            && let (Some(base), Some(own)) =
                (exe_name.as_deref(), own_process_basename().as_deref())
            && base.eq_ignore_ascii_case(own)
        {
            app_category = AppCategory::TextEditor;
        }

        let ime_composing = if control.is_null() {
            false
        } else {
            is_ime_composing(control)
        };

        let context = FieldContext {
            field_kind,
            app_category,
            secure_desktop,
            session_locked,
            ime_composing,
            has_focus,
        };
        let target_identity = TargetIdentity {
            window_id: self.target as usize as u64,
            focus_generation,
        };
        Ok(InspectDetail {
            pre: PreContextSnapshot {
                target: target_identity,
                context,
                exe_name,
            },
            control,
            root,
        })
    }
}

impl TextAdapter for Win32Adapter {
    fn inspect_before_read(&self) -> Result<PreContextSnapshot, PlatformError> {
        Ok(self.inspect_detail()?.pre)
    }

    fn read_verified(&mut self) -> Result<VerifiedState, PlatformError> {
        let detail = self.inspect_detail()?;
        ensure_readable(&detail.pre)?;
        let (snapshot, layout) = read_snapshot(&detail)?;
        Ok(VerifiedState {
            pre: detail.pre,
            snapshot,
            layout,
            caps: Capabilities {
                can_read_text: true,
                can_replace_range: true,
                can_switch_layout: true,
                can_undo_own_edit: true,
            },
        })
    }

    fn verify_still_current(
        &self,
        expected: &VerifiedState,
        range: Range,
        expected_original: &str,
    ) -> Result<(), PlatformError> {
        let detail = self.inspect_detail()?;
        ensure_readable(&detail.pre)?;
        if detail.pre.target != expected.pre.target {
            return Err(if detail.pre.context.has_focus {
                PlatformError::StaleSnapshot
            } else {
                PlatformError::FocusLost
            });
        }
        if detail.pre.context != expected.pre.context
            || detail.pre.exe_name != expected.pre.exe_name
        {
            return Err(PlatformError::StaleSnapshot);
        }
        let (snapshot, layout) = read_snapshot(&detail)?;
        if layout != expected.layout {
            return Err(PlatformError::StaleSnapshot);
        }
        if snapshot.text != expected.snapshot.text || snapshot.version != expected.snapshot.version
        {
            return Err(PlatformError::StaleSnapshot);
        }
        if snapshot.cursor_utf16 != expected.snapshot.cursor_utf16
            || snapshot.selection_utf16 != expected.snapshot.selection_utf16
        {
            return Err(PlatformError::SelectionMismatch);
        }
        let Some(utf16_range) = range.to_utf16(&snapshot.text) else {
            return Err(PlatformError::SelectionMismatch);
        };
        let units: Vec<u16> = snapshot.text.encode_utf16().collect();
        let original_units: Vec<u16> = expected_original.encode_utf16().collect();
        if utf16_range.end > units.len()
            || units[utf16_range.start..utf16_range.end] != original_units
        {
            return Err(PlatformError::StaleSnapshot);
        }
        if range.slice(&snapshot.text) != Some(expected_original) {
            return Err(PlatformError::StaleSnapshot);
        }
        Ok(())
    }

    fn replace_range_verified(
        &mut self,
        expected: &VerifiedState,
        replacement: &Replacement,
    ) -> Result<EditReceipt, PlatformError> {
        self.verify_still_current(expected, replacement.range, &replacement.expected_original)?;
        let detail = self.inspect_detail()?;
        ensure_readable(&detail.pre)?;
        if detail.pre != expected.pre {
            return Err(PlatformError::StaleSnapshot);
        }
        let control = detail.control;
        let current_text = read_control_text(control)?;
        if current_text != expected.snapshot.text {
            return Err(PlatformError::StaleSnapshot);
        }
        let Some(u_range) = replacement.range.to_utf16(&current_text) else {
            return Err(PlatformError::SelectionMismatch);
        };
        let before_units: Vec<u16> = current_text.encode_utf16().collect();
        let original_units: Vec<u16> = replacement.expected_original.encode_utf16().collect();
        if u_range.end > before_units.len()
            || before_units[u_range.start..u_range.end] != original_units
        {
            return Err(PlatformError::StaleSnapshot);
        }
        let retained = current_text.len() - replacement.expected_original.len();
        if replacement.replacement.len() > MAX_FRAGMENT_BYTES - retained {
            return Err(PlatformError::UnsupportedCapability("result too large"));
        }
        select_range(control, &current_text, u_range.start, u_range.end)?;
        if read_control_text(control)? != current_text {
            return Err(PlatformError::StaleSnapshot);
        }
        replace_selection(control, &replacement.replacement)?;

        let after_text = read_control_text(control)?;
        let Some(prefix) = current_text.get(..replacement.range.start) else {
            return Err(PlatformError::StaleSnapshot);
        };
        let Some(suffix) = current_text.get(replacement.range.end..) else {
            return Err(PlatformError::StaleSnapshot);
        };
        let expected_after = format!("{prefix}{}{suffix}", replacement.replacement);
        if after_text != expected_after {
            return Err(PlatformError::Os("post-replace text mismatch".into()));
        }
        let replacement_units: Vec<u16> = replacement.replacement.encode_utf16().collect();
        let after_units: Vec<u16> = after_text.encode_utf16().collect();
        let inserted_start = u_range.start;
        let inserted_end = inserted_start + replacement_units.len();
        if inserted_end > after_units.len()
            || after_units[inserted_start..inserted_end] != replacement_units
        {
            return Err(PlatformError::Os(
                "inserted text verification failed".into(),
            ));
        }
        Ok(EditReceipt {
            target: expected.pre.target,
            before_version: expected.snapshot.version,
            after_version: content_version(&after_text),
            inserted_range_utf16: (inserted_start, inserted_end),
            inserted_text: replacement.replacement.clone(),
            replaced_text: replacement.expected_original.clone(),
            layout_before: expected.layout,
            layout_switched: false,
            undone: false,
        })
    }

    fn switch_layout(&mut self, layout: LayoutId) -> Result<(), PlatformError> {
        let detail = self.inspect_detail()?;
        ensure_readable(&detail.pre)?;
        let control = detail.control;
        let root = detail.root;
        let (klid, expected_lang) = match layout {
            LayoutId::UsQwerty => ("00000409", HklLang::UsEnglish),
            LayoutId::RuJcuken => ("00000419", HklLang::RuRussian),
        };
        let wide_klid = to_wide(klid);
        let hkl =
            unsafe { LoadKeyboardLayoutW(wide_klid.as_ptr(), KLF_ACTIVATE | KLF_SUBSTITUTE_OK) };
        if hkl.is_null() {
            return Err(PlatformError::LayoutSwitchFailed);
        }
        if !lang_matches(HklLang::from_langid(hkl_lang(hkl)), expected_lang) {
            return Err(PlatformError::LayoutSwitchFailed);
        }
        let mut pid = 0u32;
        let target_thread = unsafe { GetWindowThreadProcessId(control, &mut pid) };
        if target_thread != 0 && target_thread != unsafe { GetCurrentThreadId() } {
            let _ = unsafe { PostMessageW(control, WM_INPUTLANGCHANGEREQUEST, 0, hkl as LPARAM) };
            if root != control {
                let _ = unsafe { PostMessageW(root, WM_INPUTLANGCHANGEREQUEST, 0, hkl as LPARAM) };
            }
        }
        for _ in 0..25 {
            if let Ok(language) = thread_layout(control)
                && lang_matches(language, expected_lang)
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(PlatformError::LayoutSwitchFailed)
    }

    fn current_layout(&self) -> Result<LayoutId, PlatformError> {
        let target = self.target as HWND;
        if unsafe { IsWindow(target) } == 0 {
            return Err(PlatformError::FocusLost);
        }
        layout_from_hkl_lang(thread_layout(target)?)
    }

    fn undo_receipt(&mut self, receipt: &EditReceipt) -> Result<(), PlatformError> {
        if receipt.undone {
            return Err(PlatformError::UnsupportedCapability(
                "receipt already undone",
            ));
        }
        let detail = self.inspect_detail()?;
        ensure_readable(&detail.pre)?;
        if detail.pre.target != receipt.target {
            return Err(PlatformError::StaleSnapshot);
        }
        let control = detail.control;
        let current_text = read_control_text(control)?;
        if content_version(&current_text) != receipt.after_version {
            return Err(PlatformError::StaleSnapshot);
        }
        let current_units: Vec<u16> = current_text.encode_utf16().collect();
        let (start, end) = receipt.inserted_range_utf16;
        if start > end || end > current_units.len() {
            return Err(PlatformError::StaleSnapshot);
        }
        let inserted_units: Vec<u16> = receipt.inserted_text.encode_utf16().collect();
        if current_units[start..end] != inserted_units {
            return Err(PlatformError::StaleSnapshot);
        }
        let Some(byte_range) = Range::from_utf16(&current_text, Utf16Range { start, end }) else {
            return Err(PlatformError::StaleSnapshot);
        };
        if byte_range.slice(&current_text) != Some(receipt.inserted_text.as_str()) {
            return Err(PlatformError::StaleSnapshot);
        }
        let Some(prefix) = current_text.get(..byte_range.start) else {
            return Err(PlatformError::StaleSnapshot);
        };
        let Some(suffix) = current_text.get(byte_range.end..) else {
            return Err(PlatformError::StaleSnapshot);
        };
        let expected_reverted = format!("{prefix}{}{suffix}", receipt.replaced_text);

        select_range(control, &current_text, start, end)?;
        if read_control_text(control)? != current_text {
            return Err(PlatformError::StaleSnapshot);
        }
        replace_selection(control, &receipt.replaced_text)?;
        let reverted_text = read_control_text(control)?;
        if reverted_text != expected_reverted {
            return Err(PlatformError::Os("undo verification failed".into()));
        }
        Ok(())
    }

    fn clear_context(&mut self) {
        let mut state = self.state.borrow_mut();
        state.last_focus = None;
        state.focus_generation = state.focus_generation.wrapping_add(1);
    }
}

fn ensure_readable(pre: &PreContextSnapshot) -> Result<(), PlatformError> {
    if pre.context.secure_desktop || pre.context.session_locked {
        return Err(PlatformError::PermissionDenied);
    }
    if !pre.context.has_focus {
        return Err(PlatformError::FocusLost);
    }
    let permission = evaluate_context(
        &pre.context,
        &SafetySettings::default(),
        pre.exe_name.as_deref(),
    );
    if !permission.allow_read {
        return Err(match permission.deny_reason {
            Some(DenyReason::FocusLost) => PlatformError::FocusLost,
            Some(DenyReason::UnknownFieldKind) => PlatformError::FieldNotReadable,
            _ => PlatformError::PermissionDenied,
        });
    }
    Ok(())
}

fn read_snapshot(detail: &InspectDetail) -> Result<(TextSnapshot, LayoutId), PlatformError> {
    let control = detail.control;
    let text = read_control_text(control)?;
    let utf16_len = text.encode_utf16().count();
    let (sel_start, sel_end) = get_selection(control)?;
    let (start, end) = if uses_crlf_offsets(control)? {
        (sel_start, sel_end)
    } else {
        let start = em_sel_to_utf16(&text, sel_start);
        let end = em_sel_to_utf16(&text, sel_end);
        if utf16_to_em_sel(&text, start) != sel_start || utf16_to_em_sel(&text, end) != sel_end {
            return Err(PlatformError::SelectionMismatch);
        }
        (start, end)
    };
    if start > end || end > utf16_len {
        return Err(PlatformError::SelectionMismatch);
    }
    let language = thread_layout(control)?;
    let layout = layout_from_hkl_lang(language)?;
    let snapshot = TextSnapshot {
        version: content_version(&text),
        text,
        cursor_utf16: end,
        selection_utf16: (start != end).then_some(Utf16Range { start, end }),
    };
    Ok((snapshot, layout))
}

fn read_control_text(control: HWND) -> Result<String, PlatformError> {
    let length = send_timeout(control, WM_GETTEXTLENGTH, 0, 0, 100)?;
    if length > MAX_FRAGMENT_BYTES {
        return Err(PlatformError::UnsupportedCapability(
            "fragment exceeds MAX_FRAGMENT_BYTES",
        ));
    }
    let capacity = length + 1;
    let mut buffer = vec![0u16; capacity];
    let copied = send_timeout(
        control,
        WM_GETTEXT,
        capacity,
        buffer.as_mut_ptr() as LPARAM,
        100,
    )?;
    if copied > length {
        return Err(PlatformError::Os(
            "WM_GETTEXT returned oversized length".into(),
        ));
    }
    let text =
        String::from_utf16(&buffer[..copied]).map_err(|_| PlatformError::FieldNotReadable)?;
    if text.len() > MAX_FRAGMENT_BYTES {
        return Err(PlatformError::UnsupportedCapability(
            "fragment exceeds MAX_FRAGMENT_BYTES",
        ));
    }
    Ok(text)
}

fn get_selection(control: HWND) -> Result<(usize, usize), PlatformError> {
    let mut pid = 0u32;
    let _ = unsafe { GetWindowThreadProcessId(control, &mut pid) };
    if pid == unsafe { GetCurrentProcessId() } {
        let mut start = 0u32;
        let mut end = 0u32;
        let result = send_timeout(
            control,
            EM_GETSEL,
            (&mut start as *mut u32) as WPARAM,
            (&mut end as *mut u32) as LPARAM,
            100,
        );
        if result.is_ok() && start <= 65536 && end <= 65536 && start <= end {
            return Ok((start as usize, end as usize));
        }
    }
    let packed = send_timeout(control, EM_GETSEL, 0, 0, 100)?;
    let start = packed & 0xffff;
    let end = (packed >> 16) & 0xffff;
    if start > end {
        return Err(PlatformError::SelectionMismatch);
    }
    Ok((start, end))
}

fn set_selection(control: HWND, start: usize, end: usize) -> Result<(), PlatformError> {
    send_timeout(control, EM_SETSEL, start, end as LPARAM, 200)?;
    let (got_start, got_end) = get_selection(control)?;
    if got_start != start || got_end != end {
        return Err(PlatformError::SelectionMismatch);
    }
    Ok(())
}

fn uses_crlf_offsets(control: HWND) -> Result<bool, PlatformError> {
    match window_class_name(control).to_ascii_lowercase().as_str() {
        "edit" => Ok(true),
        "richedit20w" | "richedit50w" => Ok(false),
        _ => Err(PlatformError::FieldNotReadable),
    }
}

fn select_range(control: HWND, text: &str, start: usize, end: usize) -> Result<(), PlatformError> {
    if uses_crlf_offsets(control)? {
        return set_selection(control, start, end);
    }
    let a = utf16_to_em_sel(text, start);
    let b = utf16_to_em_sel(text, end);
    if em_sel_to_utf16(text, a) != start || em_sel_to_utf16(text, b) != end {
        return Err(PlatformError::SelectionMismatch);
    }
    set_selection(control, a, b)
}

/// Convert a UTF-16 position in text (where CRLF counts as 2 units) to an
/// EM_GETSEL/EM_SETSEL position (where CRLF counts as 1 unit).
fn utf16_to_em_sel(text: &str, utf16_pos: usize) -> usize {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut em_pos = 0usize;
    let mut i = 0usize;
    while i < utf16_pos && i < units.len() {
        if units[i] == '\r' as u16 && i + 1 < units.len() && units[i + 1] == '\n' as u16 {
            em_pos += 1;
            i += 2;
        } else {
            em_pos += 1;
            i += 1;
        }
    }
    em_pos
}

/// Convert an EM_GETSEL position (where CRLF counts as 1 unit) to a UTF-16
/// position in text (where CRLF counts as 2 units).
fn em_sel_to_utf16(text: &str, em_pos: usize) -> usize {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut em_count = 0usize;
    let mut utf16_count = 0usize;
    let mut i = 0usize;
    while em_count < em_pos && i < units.len() {
        if units[i] == '\r' as u16 && i + 1 < units.len() && units[i + 1] == '\n' as u16 {
            em_count += 1;
            utf16_count += 2;
            i += 2;
        } else {
            em_count += 1;
            utf16_count += 1;
            i += 1;
        }
    }
    utf16_count
}

fn replace_selection(control: HWND, text: &str) -> Result<(), PlatformError> {
    let wide = to_wide(text);
    send_timeout(control, EM_REPLACESEL, 1, wide.as_ptr() as LPARAM, 200)?;
    Ok(())
}

fn send_timeout(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    timeout_ms: u32,
) -> Result<usize, PlatformError> {
    let mut result = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            timeout_ms,
            &mut result,
        )
    };
    if ok == 0 {
        let error = unsafe { GetLastError() };
        if error == ERROR_TIMEOUT {
            Err(PlatformError::HungTarget)
        } else {
            Err(PlatformError::Os(format!(
                "SendMessageTimeoutW msg={msg:#x} failed: {error}"
            )))
        }
    } else {
        Ok(result)
    }
}

fn desktop_security() -> (bool, bool) {
    let mut secure = false;
    let mut locked = false;
    let mut hdesk = unsafe { OpenInputDesktop(0, 0, GENERIC_READ | DESKTOP_READOBJECTS) };
    if hdesk.is_null() {
        // Retry with read-objects only; any failure remains fail-closed.
        hdesk = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    }
    if hdesk.is_null() {
        secure = true;
    } else {
        match desktop_name(hdesk) {
            Some(name) => {
                if !name.eq_ignore_ascii_case("Default") {
                    secure = true;
                    if name.to_ascii_lowercase().contains("winlogon") {
                        locked = true;
                    }
                }
            }
            None => secure = true,
        }
        unsafe {
            CloseDesktop(hdesk);
        }
    }
    let thread_desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if !thread_desktop.is_null()
        && let Some(name) = desktop_name(thread_desktop)
        && !name.eq_ignore_ascii_case("Default")
    {
        secure = true;
        if name.to_ascii_lowercase().contains("winlogon") {
            locked = true;
        }
    }
    (secure, locked)
}

fn desktop_name(hdesk: HDESK) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut needed = 0u32;
    let ok = unsafe {
        GetUserObjectInformationW(
            hdesk as HANDLE,
            UOI_NAME,
            buffer.as_mut_ptr() as *mut c_void,
            (buffer.len() * std::mem::size_of::<u16>()) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

fn process_basename(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || size == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buffer[..size as usize]);
    let base = full
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(full.as_str())
        .to_string();
    if base.is_empty() { None } else { Some(base) }
}

fn own_process_basename() -> Option<String> {
    process_basename(unsafe { GetCurrentProcessId() })
}

fn gui_thread_focus(thread_id: u32) -> HWND {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GetGUIThreadInfo(thread_id, &mut info) };
    if ok == 0 {
        std::ptr::null_mut()
    } else {
        info.hwndFocus
    }
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn is_edit_class(class_name: &str) -> bool {
    matches!(
        class_name.to_ascii_lowercase().as_str(),
        "edit" | "richedit20w" | "richedit50w"
    )
}

fn classify_field(hwnd: HWND, class_name: &str) -> FieldKind {
    if !is_edit_class(class_name) {
        return FieldKind::Unknown;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
    if style & ES_PASSWORD != 0 {
        FieldKind::PasswordField
    } else if style & ES_MULTILINE != 0 {
        FieldKind::MultiLineText
    } else {
        FieldKind::PlainText
    }
}

fn is_ime_composing(hwnd: HWND) -> bool {
    let himc = unsafe { ImmGetContext(hwnd) };
    if himc.is_null() {
        return false;
    }
    let length = unsafe { ImmGetCompositionStringW(himc, GCS_COMPSTR, std::ptr::null_mut(), 0) };
    unsafe {
        ImmReleaseContext(hwnd, himc);
    }
    length > 0
}

fn thread_layout(hwnd: HWND) -> Result<HklLang, PlatformError> {
    let mut pid = 0u32;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if thread_id == 0 {
        return Err(PlatformError::Os(
            "GetWindowThreadProcessId failed for layout query".into(),
        ));
    }
    let hkl = unsafe { GetKeyboardLayout(thread_id) };
    if hkl.is_null() {
        return Err(PlatformError::Os("GetKeyboardLayout returned null".into()));
    }
    Ok(HklLang::from_langid(hkl_lang(hkl)))
}

fn hkl_lang(hkl: HKL) -> u16 {
    (hkl as usize & 0xffff) as u16
}

fn lang_matches(actual: HklLang, expected: HklLang) -> bool {
    matches!(
        (actual, expected),
        (HklLang::UsEnglish, HklLang::UsEnglish) | (HklLang::RuRussian, HklLang::RuRussian)
    )
}

fn layout_from_hkl_lang(language: HklLang) -> Result<LayoutId, PlatformError> {
    match language {
        HklLang::UsEnglish => Ok(LayoutId::UsQwerty),
        HklLang::RuRussian => Ok(LayoutId::RuJcuken),
        HklLang::Other => Err(PlatformError::UnsupportedCapability(
            "unsupported keyboard layout",
        )),
    }
}

fn content_version(text: &str) -> TextVersion {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for unit in text.encode_utf16() {
        for byte in unit.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    TextVersion(hash)
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_to_em_sel_counts_crlf_as_one_unit() {
        // "ab\r\ncd" — CRLF at UTF-16 positions 2-3, counts as 1 EM unit.
        let text = "ab\r\ncd";
        // UTF-16 pos 2 = after "ab" → EM pos 2
        assert_eq!(utf16_to_em_sel(text, 2), 2);
        // UTF-16 pos 4 = after "ab\r\n" → EM pos 3 (a, b, CRLF)
        assert_eq!(utf16_to_em_sel(text, 4), 3);
        // UTF-16 pos 6 = end → EM pos 5 (a, b, CRLF, c, d)
        assert_eq!(utf16_to_em_sel(text, 6), 5);
    }

    #[test]
    fn em_sel_to_utf16_counts_crlf_as_two_units() {
        // "ab\r\ncd" — EM pos 3 = after CRLF → UTF-16 pos 4 ('c')
        let text = "ab\r\ncd";
        assert_eq!(em_sel_to_utf16(text, 3), 4);
        // EM pos 2 = after "ab" → UTF-16 pos 2 ('\r')
        assert_eq!(em_sel_to_utf16(text, 2), 2);
        // EM pos 5 = end → UTF-16 pos 6
        assert_eq!(em_sel_to_utf16(text, 5), 6);
    }

    #[test]
    fn em_sel_and_utf16_are_inverses_without_crlf() {
        let text = "hello world";
        for i in 0..=text.len() {
            let em = utf16_to_em_sel(text, i);
            assert_eq!(em_sel_to_utf16(text, em), i);
        }
    }

    #[test]
    fn em_sel_round_trip_through_utf16_with_crlf() {
        // Every EM position should round-trip through UTF-16 and back to the same EM position.
        let text = "line one\r\nline two\r\nline three";
        let max_em = utf16_to_em_sel(text, text.len());
        for e in 0..=max_em {
            assert_eq!(
                utf16_to_em_sel(text, em_sel_to_utf16(text, e)),
                e,
                "EM position {e} should round-trip"
            );
        }
    }

    #[test]
    fn utf16_positions_outside_crlf_round_trip() {
        // UTF-16 positions outside CRLF pairs should round-trip.
        // Positions inside CRLF (\n after \r) map to the same EM as \r, so they
        // round-trip to the \r position — that is expected, not a bug.
        let text = "line one\r\nline two\r\nline three";
        let units: Vec<u16> = text.encode_utf16().collect();
        for i in 0..=units.len() {
            if i < units.len() && units[i] == '\n' as u16 && i > 0 && units[i - 1] == '\r' as u16 {
                continue;
            }
            assert_eq!(
                em_sel_to_utf16(text, utf16_to_em_sel(text, i)),
                i,
                "UTF-16 position {i} should round-trip"
            );
        }
    }
}
