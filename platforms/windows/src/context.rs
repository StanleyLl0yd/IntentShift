use intentshift_core::AppCategory;

/// Map well-known executable basenames to broad categories.
/// Returns `None` for unknown executables so callers apply conservative default policy.
pub fn classify_executable(exe_name: &str) -> Option<AppCategory> {
    let base = exe_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe_name)
        .to_ascii_lowercase();
    match base.as_str() {
        "notepad.exe" | "notepad++.exe" | "wordpad.exe" => Some(AppCategory::TextEditor),
        "winword.exe" | "excel.exe" | "outlook.exe" | "powerpnt.exe" => Some(AppCategory::Office),
        "msedge.exe" | "chrome.exe" | "firefox.exe" => Some(AppCategory::Browser),
        "telegram.exe" => Some(AppCategory::Messenger),
        "code.exe" | "devenv.exe" => Some(AppCategory::Ide),
        "windowsterminal.exe" | "powershell.exe" | "pwsh.exe" | "cmd.exe" | "conhost.exe" => {
            Some(AppCategory::Terminal)
        }
        "mstsc.exe" | "putty.exe" => Some(AppCategory::Rdp),
        "vmware.exe" | "vmware-vmx.exe" | "virtualbox.exe" | "vmconnect.exe" => {
            Some(AppCategory::VirtualMachine)
        }
        "keepass.exe" | "keepassxc.exe" | "1password.exe" | "bitwarden.exe" => {
            Some(AppCategory::PasswordManager)
        }
        _ => None,
    }
}
