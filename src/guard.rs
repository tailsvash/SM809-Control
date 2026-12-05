//! Looks for running games / anti-cheat so the app can refuse to write
//! settings while one is open. Read-only: it only reads process names.

/// Process names (lower case) that mean "a protected game is open".
/// Riot Vanguard's always-on service (vgc.exe) is not on this list because
/// it runs even when no game is open; League itself is.
pub const GAME_PROCESSES: &[(&str, &str)] = &[
    ("easyanticheat.exe", "Easy Anti-Cheat"),
    ("easyanticheat_eos.exe", "Easy Anti-Cheat"),
    ("eac_launcher.exe", "Easy Anti-Cheat"),
    ("beservice.exe", "BattlEye"),
    ("beservice_x64.exe", "BattlEye"),
    ("league of legends.exe", "League of Legends (Vanguard)"),
    ("valorant-win64-shipping.exe", "VALORANT (Vanguard)"),
];

/// Names of protected games/anti-cheat currently running.
pub fn running_games() -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in process_names() {
        let l = name.to_lowercase();
        if let Some((_, label)) = GAME_PROCESSES.iter().find(|(p, _)| *p == l) {
            if !found.iter().any(|f| f == label) {
                found.push(label.to_string());
            }
        }
    }
    found
}

#[cfg(windows)]
fn process_names() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
fn process_names() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            if let Ok(s) = std::fs::read_to_string(e.path().join("comm")) {
                out.push(s.trim().to_string());
            }
        }
    }
    out
}

/// True if Riot Vanguard is installed/running (scripts will stay off later).
pub fn vanguard_running() -> bool {
    process_names().iter().any(|n| n.eq_ignore_ascii_case("vgc.exe") || n.eq_ignore_ascii_case("vgtray.exe"))
}
