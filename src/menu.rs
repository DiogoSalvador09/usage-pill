//! Right-click menu, ported from Sussurro's compact pill menu (traymenu.rs
//! `render_compact`): a card with a border and soft shadow, 13 px rows, a hover
//! highlight, one divider. Light or dark like Windows' app theme.

use crate::render::{text_mask, Canvas};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Posted to the pill window with the chosen item in wParam.
pub const WM_MENU_ACTION: u32 = WM_APP + 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Item {
    Update,
    Show,
    Size,
    Hide,
    Autostart,
    Quit,
}

const ALL: [Item; 6] = [Item::Update, Item::Show, Item::Size, Item::Hide, Item::Autostart, Item::Quit];

pub fn code(i: Item) -> usize {
    match i {
        Item::Hide => 1,
        Item::Autostart => 2,
        Item::Quit => 3,
        Item::Update => 4,
        Item::Show => 5,
        Item::Size => 6,
    }
}

pub fn item_from_code(c: usize) -> Option<Item> {
    ALL.iter().copied().find(|&i| code(i) == c)
}

fn label(i: Item, update: Option<&str>) -> String {
    let s = match i {
        Item::Update => return format!("Update to v{}", update.unwrap_or("?")),
        Item::Hide => "Hide for 1 hour",
        Item::Autostart => "Start with Windows",
        Item::Show => "Show pill",
        Item::Size => "Size",
        Item::Quit => "Quit",
    };
    s.to_string()
}

fn items(update: Option<&str>) -> Vec<Item> {
    ALL.iter().copied().filter(|&i| i != Item::Update || update.is_some()).collect()
}

// ---------------------------------------------------------------- theme ----

#[derive(Clone, Copy)]
struct Theme {
    card: [f32; 3],
    line: [f32; 3],
    border: [f32; 3],
    ink: [f32; 3],
    muted: [f32; 3],
    hover: [f32; 3],
    shadow: f32,
}

const fn hex(v: u32) -> [f32; 3] {
    [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}

// Same colours as Sussurro's DARK / LIGHT.
const DARK: Theme = Theme { card: hex(0x1A1A1A), line: hex(0x272727), border: hex(0x333333), ink: hex(0xF2F2F2), muted: hex(0xA3A3A3), hover: hex(0x222222), shadow: 0.42 };
const LIGHT: Theme = Theme { card: hex(0xFFFFFF), line: hex(0xE4E4E2), border: hex(0xDADAD8), ink: hex(0x111111), muted: hex(0x5F5F5C), hover: hex(0xE6E6E5), shadow: 0.20 };

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Windows' app theme (Settings > Personalisation > Colours).
fn light_theme() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = 4;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size);
    }
    data != 0
}

// -------------------------------------------------------------- drawing ----

const MARGIN: f32 = 28.0;
const LH: f32 = 1.33;
const FACE: &str = "Segoe UI Variable Display";

struct Layout {
    card: [f32; 4],
    hits: Vec<(Item, [f32; 4])>,
}

impl Layout {
    fn hit(&self, x: f32, y: f32) -> Option<Item> {
        self.hits.iter().find(|(_, r)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]).map(|(i, _)| *i)
    }
    fn in_card(&self, x: f32, y: f32) -> bool {
        let r = self.card;
        x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
    }
}

fn sd_round_rect(px: f32, py: f32, r: [f32; 4], rad: f32) -> f32 {
    let (hw, hh) = (r[2] / 2.0, r[3] / 2.0);
    let rad = rad.min(hw).min(hh);
    let qx = (px - r[0] - hw).abs() - (hw - rad);
    let qy = (py - r[1] - hh).abs() - (hh - rad);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad
}

fn fill(c: &mut Canvas, b: [f32; 4], col: [f32; 3], f: impl Fn(f32, f32) -> f32) {
    let xa = (b[0] - 1.0).floor().max(0.0) as usize;
    let ya = (b[1] - 1.0).floor().max(0.0) as usize;
    let xb = ((b[2] + 1.0).ceil().max(0.0) as usize).min(c.w);
    let yb = ((b[3] + 1.0).ceil().max(0.0) as usize).min(c.h);
    for y in ya..yb {
        for x in xa..xb {
            let cov = (0.5 - f(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
            if cov > 0.0 {
                c.blend(x, y, col, cov);
            }
        }
    }
}

fn rect(c: &mut Canvas, r: [f32; 4], rad: f32, col: [f32; 3]) {
    fill(c, [r[0], r[1], r[0] + r[2], r[1] + r[3]], col, |x, y| sd_round_rect(x, y, r, rad));
}

/// A stroke of width `sw` from a to b, round caps.
fn segment(c: &mut Canvas, a: (f32, f32), b: (f32, f32), sw: f32, col: [f32; 3]) {
    let bx = [a.0.min(b.0) - sw, a.1.min(b.1) - sw, a.0.max(b.0) + sw, a.1.max(b.1) + sw];
    fill(c, bx, col, |px, py| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
        ((px - a.0 - dx * t).powi(2) + (py - a.1 - dy * t).powi(2)).sqrt() - sw / 2.0
    });
}

fn shadow(c: &mut Canvas, r: [f32; 4], rad: f32, sigma: f32, alpha: f32) {
    for y in 0..c.h {
        for x in 0..c.w {
            let d = sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, r, rad);
            let a = alpha / (1.0 + (1.702 * d / sigma).exp());
            if a > 0.002 {
                c.blend(x, y, [0.0, 0.0, 0.0], a);
            }
        }
    }
}

fn render(hot: Option<Item>, keyboard: bool, autostart: bool, shown: bool, size: usize, update: Option<&str>, th: &Theme, s: f32) -> (Canvas, Layout) {
    let list = items(update);
    let p = |v: f32| (v * s).round();
    let fs = (13.0 * s).round() as i32;
    let lh13 = (13.0 * LH * s).round();
    let m = p(MARGIN);
    let bw = p(1.0).max(1.0);
    let pad = p(5.0);
    let row_h = p(12.0) + lh13;
    let rule_gap = p(5.0);
    let rule = p(1.0).max(1.0);
    let masks: Vec<_> = list.iter().map(|&i| text_mask(&label(i, update), FACE, fs, 400)).collect();
    let check_w = p(22.0);
    // the size row shows its value on the right; room for the widest one so the card never jumps
    let size_masks: Vec<_> = crate::render::SIZES.iter().map(|(n, _)| text_mask(n, FACE, fs, 400)).collect();
    let size_w = size_masks.iter().map(|k| k.w as f32).fold(0.0f32, f32::max);
    let text_w = masks
        .iter()
        .zip(&list)
        .map(|(k, &i)| k.w as f32 + if i == Item::Size { size_w + p(12.0) } else { 0.0 })
        .fold(0.0f32, f32::max);
    let cw = (text_w + check_w + p(24.0) + 2.0 * (bw + pad)).max(p(190.0)).round();
    let ch = 2.0 * (bw + pad) + list.len() as f32 * row_h + 2.0 * rule_gap + rule;
    let w = (cw + 2.0 * m) as usize;
    let h = (ch + 2.0 * m) as usize;
    let mut c = Canvas::new(w, h);
    let card = [m, m, cw, ch];
    let radius = p(10.0);
    shadow(&mut c, [m, m + p(6.0), cw, ch], radius, p(8.0), th.shadow);
    shadow(&mut c, [m, m + p(1.0), cw, ch], radius, p(1.5).max(1.0), th.shadow * 0.5);
    rect(&mut c, card, radius, th.border);
    rect(&mut c, [m + bw, m + bw, cw - 2.0 * bw, ch - 2.0 * bw], radius - bw, th.card);
    let ix = m + bw + pad;
    let iw = cw - 2.0 * (bw + pad);
    let mut hits = Vec::new();
    let mut y = m + bw + pad;
    for (i, item) in list.iter().enumerate() {
        if *item == Item::Quit {
            y += rule_gap;
            rect(&mut c, [ix + p(6.0), y, iw - p(12.0), rule], 0.0, th.line);
            y += rule + rule_gap;
        }
        let r = [ix, y, iw, row_h];
        if hot == Some(*item) {
            rect(&mut c, r, p(6.0), th.hover);
            if keyboard {
                // focus ring, like Sussurro's keyboard highlight
                let sw = 1.0;
                let rr = [r[0] + 0.5, r[1] + 0.5, r[2] - 1.0, r[3] - 1.0];
                fill(&mut c, [rr[0] - sw, rr[1] - sw, rr[0] + rr[2] + sw, rr[1] + rr[3] + sw], th.muted, |x, yy| sd_round_rect(x, yy, rr, p(6.0) - 0.5).abs() - sw / 2.0);
            }
        }
        let mk = &masks[i];
        let ty = y + ((row_h - mk.h as f32) / 2.0).round();
        c.text(mk, ix + p(12.0) - 1.0, ty, th.ink, 1.0);
        if *item == Item::Size {
            let v = &size_masks[size.min(size_masks.len() - 1)];
            c.text(v, ix + iw - p(10.0) - v.w as f32, y + ((row_h - v.h as f32) / 2.0).round(), th.muted, 1.0);
        }
        if (*item == Item::Autostart && autostart) || (*item == Item::Show && shown) {
            // a small check mark on the right
            let cx = ix + iw - p(16.0);
            let cy = y + row_h / 2.0;
            let sw = (1.6 * s).max(1.2);
            segment(&mut c, (cx - p(4.5), cy + p(0.2)), (cx - p(1.5), cy + p(3.2)), sw, th.ink);
            segment(&mut c, (cx - p(1.5), cy + p(3.2)), (cx + p(4.5), cy - p(3.3)), sw, th.ink);
        }
        hits.push((*item, r));
        y += row_h;
    }
    (c, Layout { card, hits })
}

// --------------------------------------------------------------- window ----

const TIMER_POLL: usize = 1;
const TIMER_INTRO: usize = 3;
const MOUSE_LEAVE: u32 = 0x02A3;
const INTRO_SECS: f32 = 0.16;
const REOPEN_GUARD: Duration = Duration::from_millis(350);

struct Menu {
    hwnd: HWND,
    main: HWND,
    theme: Theme,
    scale: f32,
    layout: Layout,
    pos: POINT,
    hot: Option<Item>,
    keyboard: bool,
    autostart: bool,
    shown: bool,
    size: usize,
    update: Option<String>,
    down: Option<Item>,
    buttons_down: bool,
    tracking: bool,
    canvas: Option<Canvas>,
    opened: Instant,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn is_open() -> bool {
    MENU.with(|m| m.try_borrow().map(|g| g.is_some()).unwrap_or(true))
}

fn register_class() -> bool {
    use std::sync::OnceLock;
    static DONE: OnceLock<bool> = OnceLock::new();
    *DONE.get_or_init(|| unsafe {
        let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = wide("usage_pill_menu");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(menu_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc) != 0
    })
}

/// The card's corner at the cursor, opening up and to the right, flipped to stay
/// inside the work area. Returns the window's top-left.
fn place(anchor: POINT, work: RECT, card_w: i32, card_h: i32, margin: i32, gap: i32) -> POINT {
    let mut x = if anchor.x + card_w <= work.right { anchor.x } else { anchor.x - card_w };
    x = x.min(work.right - card_w).max(work.left);
    let bottom = anchor.y.min(work.bottom - gap);
    let mut y = if bottom - card_h >= work.top { bottom - card_h } else { anchor.y.max(work.top + gap) };
    y = y.min(work.bottom - card_h).max(work.top);
    POINT { x: x - margin, y: y - margin }
}

/// Opens the menu at the cursor. Returns false if it couldn't (caller can fall back).
pub fn open(main: HWND, autostart: bool, shown: bool, size: usize, update: Option<String>) -> bool {
    if is_open() {
        close();
        return true;
    }
    if CLOSED_AT.with(|c| c.get()).is_some_and(|t| t.elapsed() < REOPEN_GUARD) {
        return true;
    }
    if !register_class() {
        return false;
    }
    unsafe {
        let mut anchor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut anchor);
        let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = dx.max(96) as f32 / 96.0;
        let theme = if light_theme() { LIGHT } else { DARK };
        let (canvas, layout) = render(None, false, autostart, shown, size, update.as_deref(), &theme, scale);
        let margin = (MARGIN * scale).round() as i32;
        let pos = place(anchor, mi.rcWork, layout.card[2] as i32, layout.card[3] as i32, margin, (6.0 * scale).round() as i32);
        let class = wide("usage_pill_menu");
        let title = wide("Usage pill menu");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(), title.as_ptr(), WS_POPUP,
            pos.x, pos.y, canvas.w as i32, canvas.h as i32,
            std::ptr::null_mut(), std::ptr::null_mut(),
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
        if hwnd.is_null() {
            return false;
        }
        let lift = (6.0 * scale).round() as i32;
        if !present(hwnd, &canvas, POINT { x: pos.x, y: pos.y + lift }, 0) {
            DestroyWindow(hwnd);
            return false;
        }
        let buttons_down = mouse_buttons_down();
        MENU.with(|m| {
            *m.borrow_mut() = Some(Menu {
                hwnd, main, theme, scale, layout, pos, hot: None, keyboard: false, autostart, shown, size, update,
                down: None, buttons_down, tracking: false, canvas: Some(canvas), opened: Instant::now(),
            })
        });
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        SetTimer(hwnd, TIMER_POLL, 30, None);
        SetTimer(hwnd, TIMER_INTRO, 8, None);
    }
    true
}

fn intro_tick() {
    let job = MENU.with(|m| {
        let mut g = m.try_borrow_mut().ok()?;
        let menu = g.as_mut()?;
        let t = (menu.opened.elapsed().as_secs_f32() / INTRO_SECS).min(1.0);
        let e = 1.0 - (1.0 - t).powi(3);
        let lift = ((1.0 - e) * 6.0 * menu.scale).round() as i32;
        let done = t >= 1.0;
        let canvas = if done { menu.canvas.take()? } else { clone_canvas(menu.canvas.as_ref()?) };
        Some((menu.hwnd, canvas, POINT { x: menu.pos.x, y: menu.pos.y + lift }, (e * 255.0).round() as u8, done))
    });
    if let Some((hwnd, canvas, pos, alpha, done)) = job {
        present(hwnd, &canvas, pos, alpha);
        if done {
            unsafe { KillTimer(hwnd, TIMER_INTRO) };
        }
    }
}

fn clone_canvas(c: &Canvas) -> Canvas {
    Canvas { w: c.w, h: c.h, px: c.px.clone() }
}

pub fn close() {
    let h = MENU.with(|m| m.try_borrow_mut().ok().and_then(|mut g| g.take()).map(|x| x.hwnd));
    if let Some(h) = h {
        CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        unsafe { DestroyWindow(h) };
    }
}

fn redraw() {
    let job = MENU.with(|m| {
        let mut g = m.try_borrow_mut().ok()?;
        let menu = g.as_mut()?;
        let (canvas, layout) = render(menu.hot, menu.keyboard, menu.autostart, menu.shown, menu.size, menu.update.as_deref(), &menu.theme, menu.scale);
        menu.layout = layout;
        menu.canvas = None;
        unsafe { KillTimer(menu.hwnd, TIMER_INTRO) };
        Some((menu.hwnd, canvas, menu.pos))
    });
    if let Some((hwnd, canvas, pos)) = job {
        present(hwnd, &canvas, pos, 255);
    }
}

fn present(hwnd: HWND, c: &Canvas, pos: POINT, alpha: u8) -> bool {
    unsafe {
        let (w, h) = (c.w as i32, c.h as i32);
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut ok = false;
        if !bmp.is_null() && !bits.is_null() {
            let src = c.to_bgra_premul();
            std::ptr::copy_nonoverlapping(src.as_ptr(), bits as *mut u8, src.len());
            let old = SelectObject(mem, bmp as HGDIOBJ);
            let size = SIZE { cx: w, cy: h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            ok = UpdateLayeredWindow(hwnd, screen, &pos, &size, mem, &pt_src, 0, &blend, ULW_ALPHA) != 0;
            SelectObject(mem, old);
            DeleteObject(bmp as HGDIOBJ);
        }
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok
    }
}

fn mouse_buttons_down() -> bool {
    unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0) }
}

fn set_hot(hot: Option<Item>, keyboard: bool) {
    let changed = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return false };
        let Some(menu) = g.as_mut() else { return false };
        if menu.hot == hot && menu.keyboard == keyboard {
            return false;
        }
        menu.hot = hot;
        menu.keyboard = keyboard;
        true
    });
    if changed {
        redraw();
    }
}

fn activate(item: Item) {
    if item == Item::Size {
        // steps to the next size and stays open, so it can be clicked again while watching the pill
        let main = MENU.with(|m| {
            let mut g = m.try_borrow_mut().ok()?;
            let menu = g.as_mut()?;
            menu.size = (menu.size + 1) % crate::render::SIZES.len();
            Some((menu.main, menu.size))
        });
        if let Some((main, size)) = main {
            redraw();
            unsafe { PostMessageW(main, WM_MENU_ACTION, code(item), size as LPARAM) };
        }
        return;
    }
    let main = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|x| x.main)));
    close();
    if let Some(main) = main {
        unsafe { PostMessageW(main, WM_MENU_ACTION, code(item), 0) };
    }
}

fn lparam_xy(lp: LPARAM) -> (f32, f32) {
    ((lp & 0xFFFF) as u16 as i16 as f32, ((lp >> 16) & 0xFFFF) as u16 as i16 as f32)
}

fn step(list: &[Item], from: Option<Item>, dir: i32) -> Item {
    let n = list.len() as i32;
    let i = match from.and_then(|f| list.iter().position(|&x| x == f)) {
        Some(i) => (i as i32 + dir).rem_euclid(n),
        None => if dir > 0 { 0 } else { n - 1 },
    };
    list[i as usize]
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = lparam_xy(lp);
            let start = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else { return false };
                let Some(menu) = g.as_mut() else { return false };
                !std::mem::replace(&mut menu.tracking, true)
            });
            if start {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
            }
            let hot = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().and_then(|menu| menu.layout.hit(x, y))));
            set_hot(hot, false);
            0
        }
        MOUSE_LEAVE => {
            let keyboard = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else { return true };
                let Some(menu) = g.as_mut() else { return true };
                menu.tracking = false;
                menu.keyboard
            });
            if !keyboard {
                set_hot(None, false);
            }
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let (x, y) = lparam_xy(lp);
            let r = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|menu| (menu.layout.in_card(x, y), menu.layout.hit(x, y)))));
            match r {
                Some((false, _)) => close(),
                Some((true, hit)) => MENU.with(|m| {
                    if let Ok(mut g) = m.try_borrow_mut() {
                        if let Some(menu) = g.as_mut() {
                            menu.down = hit;
                        }
                    }
                }),
                None => {}
            }
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = lparam_xy(lp);
            let item = MENU.with(|m| {
                let mut g = m.try_borrow_mut().ok()?;
                let menu = g.as_mut()?;
                let down = menu.down.take();
                let hit = menu.layout.hit(x, y);
                if down.is_some() && down == hit { hit } else { None }
            });
            if let Some(item) = item {
                activate(item);
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp as u16;
            match vk {
                VK_ESCAPE | VK_MENU | VK_F10 => close(),
                VK_UP | VK_DOWN | VK_TAB => {
                    let back = vk == VK_UP || (vk == VK_TAB && GetKeyState(VK_SHIFT as i32) < 0);
                    let st = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|x| (items(x.update.as_deref()), x.hot))));
                    if let Some((list, cur)) = st {
                        set_hot(Some(step(&list, cur, if back { -1 } else { 1 })), true);
                    }
                }
                VK_RETURN | VK_SPACE => {
                    if let Some(item) = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().and_then(|x| x.hot))) {
                        activate(item);
                    }
                }
                _ => {}
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) as u32 == WA_INACTIVE {
                close();
            }
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_POLL => {
                    // Backup for clicks elsewhere if activation was refused.
                    let now = mouse_buttons_down();
                    let was = MENU.with(|m| {
                        let mut g = m.try_borrow_mut().ok()?;
                        let menu = g.as_mut()?;
                        let was = menu.buttons_down;
                        menu.buttons_down = now;
                        let c = menu.layout.card;
                        Some((was, [menu.pos.x as f32 + c[0], menu.pos.y as f32 + c[1], c[2], c[3]]))
                    });
                    if let Some((false, card)) = was {
                        if now {
                            let mut pt = POINT { x: 0, y: 0 };
                            GetCursorPos(&mut pt);
                            let (x, y) = (pt.x as f32, pt.y as f32);
                            if !(x >= card[0] && x < card[0] + card[2] && y >= card[1] && y < card[1] + card[3]) {
                                close();
                            }
                        }
                    }
                }
                TIMER_INTRO => intro_tick(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            close();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// `--shots`: the menu drawn into PNGs (dark and light, one with a hovered row).
pub fn shots(dir: &std::path::Path) {
    for (name, th) in [("dark", DARK), ("light", LIGHT)] {
        for &(scale, hot) in &[(1.0f32, None), (2.0, Some(Item::Autostart))] {
            let (c, _) = render(hot, false, true, true, 0, None, &th, scale);
            let _ = crate::render::save_png(&c, &dir.join(format!("menu-{name}@{scale}x.png")));
        }
        let (c, _) = render(Some(Item::Size), false, true, true, 2, Some("1.0.1"), &th, 2.0);
        let _ = crate::render::save_png(&c, &dir.join(format!("menu-update-{name}@2x.png")));
    }
}
