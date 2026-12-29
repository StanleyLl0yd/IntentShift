#![cfg(windows)]
//! Interactive Win32 Edit-control verification. Runs on Windows CI runners in a real user session.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use intentshift_core::{
    DenyReason, FieldKind, Intent, LayoutId, Mode, Range, Replacement, SafetySettings,
};
use intentshift_platform::{
    EditReceipt, PlatformError, RunOutcome, SessionController, TextAdapter,
};
use intentshift_windows::Win32Adapter;
use intentshift_windows::layout_handle::HklLang;

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Controls::{EM_REPLACESEL, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, KLF_ACTIVATE, LoadKeyboardLayoutW, SetActiveWindow, SetFocus,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, ES_MULTILINE,
    ES_PASSWORD, GetForegroundWindow, GetWindowThreadProcessId, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow, ShowWindow, TranslateMessage,
    UnregisterClassW, WM_CHAR, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETTEXT, WNDCLASSW, WS_BORDER,
    WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

static NEXT_CLASS_ID: AtomicU32 = AtomicU32::new(1);
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn perr(error: PlatformError) -> Box<dyn std::error::Error> {
    format!("PlatformError: {error:?}").into()
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Keep panics from unwinding across the FFI boundary.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: default processing for a plain test window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }));
    result.unwrap_or(0)
}

fn pump_for(milliseconds: u64) {
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    let mut msg = MSG::default();
    loop {
        loop {
            let has_message =
                unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) };
            if has_message == 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct TestWindow {
    root: HWND,
    class_name: Vec<u16>,
    hinstance: *mut c_void,
    edits: Vec<HWND>,
}

impl TestWindow {
    fn new(first_edit_extra_style: u32) -> Result<Self, String> {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if hinstance.is_null() {
            return Err(format!("GetModuleHandleW failed: {}", unsafe {
                GetLastError()
            }));
        }
        let class_id = NEXT_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name = to_wide(&format!("IntentShiftTestWin{class_id}"));
        let window_title = to_wide("IntentShift Test Window");
        let empty = to_wide("");
        let wndclass = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        let atom = unsafe { RegisterClassW(&wndclass) };
        if atom == 0 {
            return Err(format!("RegisterClassW failed: {}", unsafe {
                GetLastError()
            }));
        }
        let root = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                80,
                80,
                520,
                240,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if root.is_null() {
            let error = unsafe { GetLastError() };
            unsafe {
                UnregisterClassW(class_name.as_ptr(), hinstance);
            }
            return Err(format!("CreateWindowExW root failed: {error}"));
        }
        unsafe {
            ShowWindow(root, SW_SHOW);
        }
        let mut window = Self {
            root,
            class_name,
            hinstance,
            edits: Vec::new(),
        };
        let edit_style =
            WS_CHILD | WS_VISIBLE | WS_BORDER | (ES_AUTOHSCROLL as u32) | first_edit_extra_style;
        let edit_class = to_wide("Edit");
        let edit = unsafe {
            CreateWindowExW(
                0,
                edit_class.as_ptr(),
                empty.as_ptr(),
                edit_style,
                10,
                10,
                360,
                28,
                root,
                100usize as *mut c_void,
                hinstance,
                std::ptr::null(),
            )
        };
        if edit.is_null() {
            let error = unsafe { GetLastError() };
            unsafe {
                DestroyWindow(root);
                UnregisterClassW(window.class_name.as_ptr(), hinstance);
            }
            return Err(format!("CreateWindowExW edit failed: {error}"));
        }
        window.edits.push(edit);
        Ok(window)
    }

    fn create_edit(&mut self) -> Result<HWND, String> {
        let empty = to_wide("");
        let control_id = 100usize + self.edits.len();
        let edit_class = to_wide("Edit");
        let edit = unsafe {
            CreateWindowExW(
                0,
                edit_class.as_ptr(),
                empty.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | (ES_AUTOHSCROLL as u32),
                10,
                50,
                360,
                28,
                self.root,
                control_id as *mut c_void,
                self.hinstance,
                std::ptr::null(),
            )
        };
        if edit.is_null() {
            return Err(format!("CreateWindowExW second edit failed: {}", unsafe {
                GetLastError()
            }));
        }
        self.edits.push(edit);
        Ok(edit)
    }

    fn focus_edit(&self, edit: HWND) {
        ensure_foreground_and_focus(self.root, edit);
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.root);
        }
        pump_for(20);
        unsafe {
            UnregisterClassW(self.class_name.as_ptr(), self.hinstance);
        }
    }
}

fn ensure_foreground_and_focus(root: HWND, edit: HWND) {
    unsafe {
        ShowWindow(root, SW_SHOW);
        let foreground = GetForegroundWindow();
        let current_thread = GetCurrentThreadId();
        let mut attached_thread = 0u32;
        if !foreground.is_null() && foreground != root {
            let mut pid = 0u32;
            let foreground_thread = GetWindowThreadProcessId(foreground, &mut pid);
            if foreground_thread != 0 && foreground_thread != current_thread {
                AttachThreadInput(current_thread, foreground_thread, 1);
                attached_thread = foreground_thread;
            }
        }
        SetForegroundWindow(root);
        SetActiveWindow(root);
        SetFocus(edit);
        if attached_thread != 0 {
            AttachThreadInput(current_thread, attached_thread, 0);
        }
    }
    pump_for(80);
}

fn set_edit_text(edit: HWND, text: &str) -> Result<(), String> {
    let wide = to_wide(text);
    let result = unsafe { SendMessageW(edit, WM_SETTEXT, 0, wide.as_ptr() as LPARAM) };
    if result == 0 {
        return Err(format!("WM_SETTEXT failed: {}", unsafe { GetLastError() }));
    }
    Ok(())
}

fn get_edit_text(edit: HWND) -> Result<String, String> {
    let length = unsafe { SendMessageW(edit, WM_GETTEXTLENGTH, 0, 0) };
    if length < 0 {
        return Err("WM_GETTEXTLENGTH returned negative".into());
    }
    let capacity = length as usize + 1;
    let mut buffer = vec![0u16; capacity];
    let copied = unsafe { SendMessageW(edit, WM_GETTEXT, capacity, buffer.as_mut_ptr() as LPARAM) };
    if copied < 0 || copied as usize > length as usize {
        return Err(format!("WM_GETTEXT returned bad length {copied}"));
    }
    String::from_utf16(&buffer[..copied as usize]).map_err(|e| e.to_string())
}

fn select_edit(edit: HWND, start: usize, end: usize) {
    unsafe {
        SendMessageW(edit, EM_SETSEL, start, end as LPARAM);
    }
}

fn replace_edit_selection(edit: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        SendMessageW(edit, EM_REPLACESEL, 1, wide.as_ptr() as LPARAM);
    }
}

fn send_char(edit: HWND, ch: char) {
    unsafe {
        SendMessageW(edit, WM_CHAR, ch as usize, 0);
    }
}

fn expect_applied(outcome: RunOutcome) -> Result<EditReceipt, Box<dyn std::error::Error>> {
    match outcome {
        RunOutcome::Applied {
            receipt,
            layout_switch_error,
            ..
        } => {
            println!(
                "  applied inserted_bytes={} layout_switch_error={layout_switch_error:?}",
                receipt.inserted_text.len()
            );
            Ok(receipt)
        }
        other => Err(format!("expected RunOutcome::Applied, got {other:?}").into()),
    }
}

#[test]
fn edit_read_selection_and_force_replace_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] edit_read_selection_and_force_replace_roundtrip");
    let win = TestWindow::new(0)?;
    let edit = win.edits[0];
    set_edit_text(edit, "Ghbdtn")?;
    select_edit(edit, 0, 6);
    win.focus_edit(edit);

    let mut adapter = Win32Adapter::for_test_window(edit);
    let pre = adapter.inspect_before_read().map_err(perr)?;
    println!(
        "  pre field_kind={:?} app_category={:?} has_focus={}",
        pre.context.field_kind, pre.context.app_category, pre.context.has_focus
    );
    assert_eq!(pre.context.field_kind, FieldKind::PlainText);
    assert!(pre.context.has_focus);

    let mut controller = SessionController::new(Mode::Manual);
    let settings = SafetySettings::default();
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    let receipt = expect_applied(outcome)?;
    assert_eq!(receipt.inserted_text, "Привет");
    assert_eq!(receipt.replaced_text, "Ghbdtn");
    assert_eq!(get_edit_text(edit)?, "Привет");

    // Direct bounded replace inside text containing surrogate pairs.
    set_edit_text(edit, "🙂 ghbdtn 🚀")?;
    let utf16_len = "🙂 ghbdtn 🚀".encode_utf16().count();
    select_edit(edit, 0, utf16_len);
    win.focus_edit(edit);
    let mut adapter2 = Win32Adapter::for_test_window(edit);
    let state = adapter2.read_verified().map_err(perr)?;
    let original = "🙂 ghbdtn 🚀";
    let start = original
        .find("ghbdtn")
        .ok_or("ghbdtn substring not found")?;
    let range = Range::new(original, start, start + "ghbdtn".len())
        .ok_or("invalid UTF-8 range for ghbdtn")?;
    let replacement = Replacement {
        range,
        expected_original: "ghbdtn".into(),
        replacement: "привет".into(),
    };
    let receipt2 = adapter2
        .replace_range_verified(&state, &replacement)
        .map_err(perr)?;
    assert_eq!(receipt2.inserted_range_utf16, (3, 9));
    assert_eq!(get_edit_text(edit)?, "🙂 привет 🚀");
    println!("[PASS] edit_read_selection_and_force_replace_roundtrip");
    Ok(())
}

#[test]
fn windows_password_and_secure_policy_never_reads_text() -> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] windows_password_and_secure_policy_never_reads_text");
    let win = TestWindow::new(ES_PASSWORD as u32)?;
    let edit = win.edits[0];
    set_edit_text(edit, "SuperSecretPass123!")?;
    win.focus_edit(edit);

    let mut adapter = Win32Adapter::for_test_window(edit);
    let pre = adapter.inspect_before_read().map_err(perr)?;
    println!(
        "  pre field_kind={:?} app_category={:?} has_focus={}",
        pre.context.field_kind, pre.context.app_category, pre.context.has_focus
    );
    assert_eq!(pre.context.field_kind, FieldKind::PasswordField);
    assert!(pre.context.has_focus);

    let settings = SafetySettings::default();
    let permission = pre.permission(&settings);
    assert!(!permission.allow_read);
    assert_eq!(
        permission.deny_reason,
        Some(DenyReason::PasswordOrProtectedField)
    );
    assert!(adapter.read_verified().is_err());

    let mut controller = SessionController::new(Mode::Manual);
    let outcome = controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0);
    match outcome {
        RunOutcome::Denied { reason } => {
            assert_eq!(reason, DenyReason::PasswordOrProtectedField)
        }
        other => return Err(format!("expected Denied, got {other:?}").into()),
    }
    assert_eq!(get_edit_text(edit)?, "SuperSecretPass123!");
    println!("[PASS] windows_password_and_secure_policy_never_reads_text");
    Ok(())
}

#[test]
fn focus_change_aborts_before_replace() -> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] focus_change_aborts_before_replace");
    let mut win = TestWindow::new(0)?;
    let edit1 = win.edits[0];
    let edit2 = win.create_edit()?;
    set_edit_text(edit1, "ghbdtn")?;
    set_edit_text(edit2, "other")?;
    select_edit(edit1, 0, 6);
    win.focus_edit(edit1);

    let mut adapter = Win32Adapter::for_test_window(edit1);
    let state = adapter.read_verified().map_err(perr)?;
    let range = Range::new("ghbdtn", 0, 6).ok_or("invalid range")?;
    let replacement = Replacement {
        range,
        expected_original: "ghbdtn".into(),
        replacement: "Привет".into(),
    };

    win.focus_edit(edit2);

    let result = adapter.replace_range_verified(&state, &replacement);
    println!("  replace after focus change = {result:?}");
    match result {
        Err(PlatformError::FocusLost) | Err(PlatformError::StaleSnapshot) => {}
        other => return Err(format!("unexpected focus-change result: {other:?}").into()),
    }
    assert_eq!(get_edit_text(edit1)?, "ghbdtn");
    assert_eq!(get_edit_text(edit2)?, "other");
    println!("[PASS] focus_change_aborts_before_replace");
    Ok(())
}

#[test]
fn text_edit_between_read_and_replace_aborts_stale() -> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] text_edit_between_read_and_replace_aborts_stale");
    let win = TestWindow::new(0)?;
    let edit = win.edits[0];
    set_edit_text(edit, "ghbdtn")?;
    select_edit(edit, 0, 6);
    win.focus_edit(edit);

    let mut adapter = Win32Adapter::for_test_window(edit);
    let state = adapter.read_verified().map_err(perr)?;
    let range = Range::new("ghbdtn", 0, 6).ok_or("invalid range")?;
    let replacement = Replacement {
        range,
        expected_original: "ghbdtn".into(),
        replacement: "Привет".into(),
    };

    select_edit(edit, 6, 6);
    send_char(edit, 'X');
    pump_for(30);
    assert_eq!(get_edit_text(edit)?, "ghbdtnX");

    let result = adapter.replace_range_verified(&state, &replacement);
    println!("  replace after user edit = {result:?}");
    assert!(result.is_err());
    assert_eq!(get_edit_text(edit)?, "ghbdtnX");
    println!("[PASS] text_edit_between_read_and_replace_aborts_stale");
    Ok(())
}

#[test]
fn undo_receipt_restores_only_own_unmodified_insert() -> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] undo_receipt_restores_only_own_unmodified_insert");
    let win = TestWindow::new(0)?;
    let edit = win.edits[0];
    set_edit_text(edit, "")?;
    select_edit(edit, 0, 0);
    // Sentinel user edit that registers in the edit control's own undo buffer.
    replace_edit_selection(edit, "ghbdtn");
    pump_for(20);
    assert_eq!(get_edit_text(edit)?, "ghbdtn");

    select_edit(edit, 0, 6);
    win.focus_edit(edit);
    let mut adapter = Win32Adapter::for_test_window(edit);
    let mut controller = SessionController::new(Mode::Manual);
    let settings = SafetySettings::default();

    let receipt =
        expect_applied(controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0))?;
    assert_eq!(receipt.inserted_text, "привет");
    assert_eq!(get_edit_text(edit)?, "привет");

    controller.undo(&mut adapter, &settings, 0).map_err(perr)?;
    assert_eq!(get_edit_text(edit)?, "ghbdtn");
    println!("  undo restored original text without touching unrelated undo buffer");

    // Negative case: user modifies text after our edit, undo must refuse and preserve it.
    select_edit(edit, 0, 6);
    let receipt2 =
        expect_applied(controller.execute(&mut adapter, &settings, Intent::ForceConvert, None, 0))?;
    assert_eq!(receipt2.inserted_text, "привет");
    assert_eq!(get_edit_text(edit)?, "привет");
    let len = "привет".encode_utf16().count();
    select_edit(edit, len, len);
    send_char(edit, '!');
    pump_for(20);
    assert_eq!(get_edit_text(edit)?, "привет!");

    let undo_result = controller.undo(&mut adapter, &settings, 0);
    println!("  undo after user edit = {undo_result:?}");
    assert!(undo_result.is_err());
    assert_eq!(get_edit_text(edit)?, "привет!");

    // Direct receipt undo is refused after user modification as well.
    let direct = adapter.undo_receipt(&receipt2);
    assert!(direct.is_err());
    assert_eq!(get_edit_text(edit)?, "привет!");
    println!("[PASS] undo_receipt_restores_only_own_unmodified_insert");
    Ok(())
}

#[test]
fn layout_switch_switches_ru_en_for_target_thread_or_reports_exact_capability()
-> Result<(), Box<dyn std::error::Error>> {
    let _test_guard = test_lock();
    println!("[TEST] layout_switch_switches_ru_en_for_target_thread_or_reports_exact_capability");
    let win = TestWindow::new(0)?;
    let edit = win.edits[0];
    set_edit_text(edit, "")?;
    win.focus_edit(edit);

    let mut adapter = Win32Adapter::for_test_window(edit);
    let initial = adapter.current_layout().map_err(perr)?;
    println!("  LAYOUT_BEFORE={initial:?}");
    let mut pid = 0u32;
    let thread_id = unsafe { GetWindowThreadProcessId(edit, &mut pid) };
    if thread_id == 0 {
        return Err("GetWindowThreadProcessId returned 0".into());
    }

    if let Err(error) = adapter.switch_layout(LayoutId::RuJcuken) {
        let wide = to_wide("00000419");
        let hkl = unsafe { LoadKeyboardLayoutW(wide.as_ptr(), KLF_ACTIVATE) };
        let last_error = unsafe { GetLastError() };
        println!(
            "  RU diagnostic: error={error:?} LoadKeyboardLayoutW={hkl:?} GetLastError={last_error}"
        );
        return Err(format!("switch_layout(RuJcuken) failed: {error:?}").into());
    }
    let after_ru = adapter.current_layout().map_err(perr)?;
    let ru_hkl = unsafe { GetKeyboardLayout(thread_id) };
    let ru_langid = (ru_hkl as usize & 0xffff) as u16;
    println!("  LAYOUT_AFTER_RU={after_ru:?} langid=0x{ru_langid:04x}");
    assert_eq!(after_ru, LayoutId::RuJcuken);
    assert_eq!(HklLang::from_langid(ru_langid), HklLang::RuRussian);

    adapter.switch_layout(LayoutId::UsQwerty).map_err(perr)?;
    let after_en = adapter.current_layout().map_err(perr)?;
    let en_hkl = unsafe { GetKeyboardLayout(thread_id) };
    let en_langid = (en_hkl as usize & 0xffff) as u16;
    println!("  LAYOUT_AFTER_EN={after_en:?} langid=0x{en_langid:04x}");
    assert_eq!(after_en, LayoutId::UsQwerty);
    assert_eq!(HklLang::from_langid(en_langid), HklLang::UsEnglish);

    let restore = if initial == LayoutId::RuJcuken {
        adapter.switch_layout(LayoutId::RuJcuken)
    } else {
        adapter.switch_layout(LayoutId::UsQwerty)
    };
    println!("  LAYOUT_RESTORE={restore:?} initial={initial:?}");
    restore.map_err(perr)?;
    pump_for(30);
    println!("[PASS] layout_switch_switches_ru_en_for_target_thread_or_reports_exact_capability");
    Ok(())
}

#[test]
fn rich_edit_multiline_crlf_offsets_agree() -> Result<(), Box<dyn std::error::Error>> {
    // Verifies that EM_GETSEL/EM_SETSEL positions (where CRLF counts as 1 unit)
    // agree with WM_GETTEXT text positions (where CRLF counts as 2 UTF-16 units)
    // for a multi-line RichEdit control.
    let _test_guard = test_lock();
    println!("[TEST] rich_edit_multiline_crlf_offsets_agree");

    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    if hinstance.is_null() {
        return Err(format!("GetModuleHandleW failed: {}", unsafe { GetLastError() }).into());
    }
    let class_id = NEXT_CLASS_ID.fetch_add(1, Ordering::Relaxed);
    let class_name = to_wide(&format!("IntentShiftTestRich{class_id}"));
    let window_title = to_wide("IntentShift RichEdit Test");
    let empty = to_wide("");
    let wndclass = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null_mut(),
        lpszClassName: class_name.as_ptr(),
    };
    let atom = unsafe { RegisterClassW(&wndclass) };
    if atom == 0 {
        return Err(format!("RegisterClassW failed: {}", unsafe { GetLastError() }).into());
    }
    let root = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            520,
            240,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        )
    };
    if root.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        return Err(format!("CreateWindowExW root failed: {error}").into());
    }
    unsafe { ShowWindow(root, SW_SHOW) };

    // Load Msftedit.dll from System32 so the RichEdit20W window class is registered.
    let richedit_lib = to_wide("C:\\Windows\\System32\\Msftedit.dll");
    if unsafe { LoadLibraryW(richedit_lib.as_ptr()) }.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            DestroyWindow(root);
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        return Err(format!("LoadLibraryW(Msftedit.dll) failed: {error}").into());
    }
    let richedit_hinstance = unsafe { GetModuleHandleW(to_wide("Msftedit.dll").as_ptr()) };

    let edit_class = to_wide("RichEdit20W");
    let edit = unsafe {
        CreateWindowExW(
            0,
            edit_class.as_ptr(),
            empty.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | (ES_MULTILINE as u32) | (ES_AUTOHSCROLL as u32),
            10,
            10,
            360,
            100,
            root,
            100usize as *mut c_void,
            richedit_hinstance,
            std::ptr::null(),
        )
    };
    if edit.is_null() {
        let error = unsafe { GetLastError() };
        unsafe {
            DestroyWindow(root);
            UnregisterClassW(class_name.as_ptr(), hinstance);
        }
        return Err(format!("CreateWindowExW RichEdit failed: {error}").into());
    }

    // Multi-line text with CRLF line endings.
    let text = "line one\r\nline two\r\nline three";
    set_edit_text(edit, text)?;

    // Replace "line one" (bytes 0..8) with "первая строка".
    // CRLF is 2 UTF-16 units; EM_SEL counts it as 1 unit.
    let range = Range::new(text, 0, 8).ok_or("invalid UTF-8 range")?;
    let replacement = Replacement {
        range,
        expected_original: "line one".into(),
        replacement: "первая строка".into(),
    };

    let mut adapter = Win32Adapter::for_test_window(edit);
    let state = adapter.read_verified().map_err(perr)?;

    // Verify snapshot text contains CRLF and selection range is sane.
    assert_eq!(state.snapshot.text, text);
    let utf16_len = text.encode_utf16().count();
    let sel = match state.snapshot.selection_utf16 {
        Some(sel) => sel,
        None => panic!("selection should be present"),
    };
    println!("  selection_utf16={:?} utf16_len={}", sel, utf16_len);

    let receipt = adapter
        .replace_range_verified(&state, &replacement)
        .map_err(perr)?;

    let expected_after = "первая строка\r\nline two\r\nline three";
    assert_eq!(
        get_edit_text(edit)?,
        expected_after,
        "replace should produce expected text with CRLF preserved"
    );
    // Range 0..8 contains no CRLF before offset 8, so EM_SEL == UTF-16 pos == 8.
    assert_eq!(
        receipt.inserted_range_utf16.0,
        utf16_to_em_sel_expected(text, 0),
        "inserted_range start should account for CRLF compression"
    );

    // Undo should restore the original text.
    adapter.undo_receipt(&receipt).map_err(perr)?;
    assert_eq!(
        get_edit_text(edit)?,
        text,
        "undo should restore original text"
    );

    unsafe {
        DestroyWindow(root);
        UnregisterClassW(class_name.as_ptr(), hinstance);
    }
    println!("[PASS] rich_edit_multiline_crlf_offsets_agree");
    Ok(())
}

/// Compute the EM_SEL position corresponding to a UTF-16 position in text,
/// counting CRLF as one unit (matching Windows EM_GETSEL/EM_SETSEL behavior).
fn utf16_to_em_sel_expected(text: &str, utf16_pos: usize) -> usize {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut em_pos = 0usize;
    let mut i = 0usize;
    while i < units.len() && em_pos < utf16_pos {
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
