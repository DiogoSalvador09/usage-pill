//! Installs the exe into `%LOCALAPPDATA%\Programs\UsagePill` on first run, and
//! removes it again with `--uninstall`. No admin rights, no installer.

use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const EXE_NAME: &str = "usage-pill.exe";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("Programs").join("UsagePill")
}

/// A cargo build (`...\target\release\usage-pill.exe`) runs in place.
pub fn is_dev_build(exe: &Path) -> bool {
    exe.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target"))
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    n(a) == n(b)
}

/// Waits until process `pid` has exited (or `timeout` passes).
pub fn wait_for_pid(pid: u32, timeout: Duration) {
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return;
        }
        WaitForSingleObject(h, timeout.as_millis() as u32);
        CloseHandle(h);
    }
}

/// Asks a running pill to quit and waits for it.
pub fn close_running() {
    unsafe {
        let class = wide("usage_pill");
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if hwnd.is_null() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        if pid != 0 {
            wait_for_pid(pid, Duration::from_secs(5));
        }
    }
}

/// Run from anywhere else (Downloads): copy into the install folder, start that
/// copy and return true (the caller exits). Returns false to keep running here.
pub fn relaunch_installed() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    if is_dev_build(&exe) {
        return false;
    }
    let dir = install_dir();
    let target = dir.join(EXE_NAME);
    if same_path(&exe, &target) {
        return false;
    }
    close_running();
    if std::fs::create_dir_all(&dir).is_err() || std::fs::copy(&exe, &target).is_err() {
        crate::data::log("install: couldn't copy into the install folder, running in place");
        return false;
    }
    std::process::Command::new(&target).current_dir(&dir).spawn().is_ok()
}

/// `--uninstall [--purge]`: stop the pill, remove it from startup and delete
/// the install folder (and with --purge, its settings and log).
pub fn uninstall(purge: bool) {
    close_running();
    crate::set_autostart(false);
    let mut dirs = vec![install_dir()];
    if purge {
        dirs.push(crate::data::data_dir());
    }
    // This exe may be the one being deleted: let cmd finish the job after we exit.
    let mut cmd = String::from("ping -n 3 127.0.0.1 >nul");
    for d in &dirs {
        cmd.push_str(&format!(" & rmdir /s /q \"{}\"", d.display()));
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("cmd").arg("/c").raw_arg(&cmd).creation_flags(CREATE_NO_WINDOW).current_dir(std::env::temp_dir()).spawn();
}
