//! The notification-area (tray) icon: the Claude logo. Left-click turns the pill
//! on or off, right-click opens the menu, hover shows the current number.

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Sent to the pill window for clicks on the tray icon (lParam = mouse message).
pub const WM_TRAY: u32 = WM_APP + 4;
const ID: u32 = 1;

fn icon() -> HICON {
    unsafe {
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).max(16);
        let rgba = crate::render::logo_rgba(size as usize);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let screen = GetDC(std::ptr::null_mut());
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), screen);
        if color.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        // BGRA, straight alpha
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, rgba.len());
        for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
        let mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let h = CreateIconIndirect(&info);
        DeleteObject(color as HGDIOBJ);
        DeleteObject(mask as HGDIOBJ);
        h
    }
}

fn data(hwnd: HWND, tip: &str) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ID;
    nid.uFlags = NIF_TIP | NIF_SHOWTIP;
    for (d, s) in nid.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *d = s;
    }
    nid
}

/// Adds the icon (again, after Explorer restarts).
pub fn add(hwnd: HWND, tip: &str) {
    let mut nid = data(hwnd, tip);
    nid.uFlags |= NIF_ICON | NIF_MESSAGE;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon();
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            crate::data::log("tray: couldn't add the icon");
        }
        if !nid.hIcon.is_null() {
            DestroyIcon(nid.hIcon);
        }
    }
}

pub fn set_tip(hwnd: HWND, tip: &str) {
    let nid = data(hwnd, tip);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

pub fn remove(hwnd: HWND) {
    let nid = data(hwnd, "");
    unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

/// The message Explorer broadcasts when the taskbar is (re)created.
pub fn taskbar_created() -> u32 {
    let name: Vec<u16> = "TaskbarCreated".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterWindowMessageW(name.as_ptr()) }
}
