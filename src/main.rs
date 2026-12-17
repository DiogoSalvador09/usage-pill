#![windows_subsystem = "windows"]
//! Usage pill: a small always-on-top glass pill with the Claude logo and how much
//! of the 5-hour limit you've used. Hidden while it's at 0%.

mod data;
mod install;
mod menu;
mod render;
mod tray;
mod update;

use render::{Bubble, Segment};
use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_DATA: u32 = WM_APP + 1;
/// Posted when an update finished: wParam 1 = installed, quit now.
const WM_UPDATED: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ANIM: usize = 1;
const TIMER_TICK: usize = 2;
/// Puts the pill back above the taskbar (also always-on-top: clicking it, Start
/// or a taskbar hover brings it in front of the pill).
const TIMER_TOP: usize = 3;
const TOP_MS: u32 = 500;
const POLL: Duration = Duration::from_secs(120);
/// A reading older than this is shown dimmed (it is no longer live).
const OLD: Duration = Duration::from_secs(6 * 60);

/// A reading is kept until its 5-hour window has reset (it can't be right after that).
fn expired(seg: &Segment, at: Instant) -> bool {
    let left = seg.resets_in.unwrap_or(5 * 3600);
    at.elapsed().as_secs() as i64 >= left
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "UsagePill";

/// Latest numbers from the poller, per model, with when they were fetched.
static LATEST: Mutex<Vec<(Segment, Instant)>> = Mutex::new(Vec::new());
static PILL_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Back to the top of the always-on-top windows, without taking focus.
fn keep_on_top(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

unsafe extern "system" fn on_foreground(
    _hook: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, _event: u32, _hwnd: HWND, _obj: i32, _child: i32, _thread: u32, _time: u32,
) {
    keep_on_top(PILL_HWND.load(std::sync::atomic::Ordering::Relaxed) as HWND);
}

struct App {
    hwnd: HWND,
    segs: Vec<Segment>,
    opacity: f32,
    target: f32,
    last: Instant,
    hover: bool,
    hidden_until: Option<Instant>,
    /// The pill's own bottom-right corner on screen (bubbles open around it).
    anchor: Option<(i32, i32)>,
    /// Where the pill sat inside the last canvas (pill right, pill bottom).
    pill_in_canvas: (i32, i32),
    /// Turned off from the tray icon (remembered across restarts).
    off: bool,
}

fn size_file() -> std::path::PathBuf {
    data::data_dir().join("size")
}

fn off_file() -> std::path::PathBuf {
    data::data_dir().join("off")
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    update::wait_for_previous();
    std::panic::set_hook(Box::new(|info| data::log(&format!("panic: {info}"))));
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--check") {
        data::log(&format!("check claude: {:?}", data::claude()));
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        install::uninstall(args.iter().any(|a| a == "--purge"));
        return;
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Some(i) = args.iter().position(|a| a == "--shots") {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| "shots".into());
        shots(std::path::Path::new(&dir));
        return;
    }
    if install::relaunch_installed() {
        return;
    }
    unsafe {
        let name = wide("Local\\usage-pill-single");
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }
    update::cleanup_old();
    // First run: start with Windows by default.
    let marker = data::data_dir().join("first-run-done");
    if !marker.exists() {
        set_autostart(true);
        let _ = std::fs::write(&marker, b"1");
    }
    run();
}

/// Renders the pill, the bubble on each side, and the menu to PNGs.
fn shots(dir: &std::path::Path) {
    use render::Model::Claude;
    let _ = std::fs::create_dir_all(dir);
    let seg = |pct: f32| Segment { model: Claude, pct, resets_in: Some(2 * 3600 + 14 * 60), week: Some(65.0), age_mins: None };
    let up_right = Bubble { left_align: false, below: false };
    let up_left = Bubble { left_align: true, below: false };
    let down_left = Bubble { left_align: true, below: true };
    let cases: Vec<(&str, Vec<Segment>, bool, Bubble)> = vec![
        ("claude-42", vec![seg(42.0)], false, up_right),
        ("claude-85", vec![seg(85.0)], false, up_right),
        ("claude-97", vec![seg(97.0)], false, up_right),
        ("hover-right-edge", vec![seg(42.0)], true, up_right),
        ("hover-left-edge", vec![seg(42.0)], true, up_left),
        ("hover-top-left", vec![seg(42.0)], true, down_left),
        ("zero", data::visible(&[seg(0.0)]), false, up_right),
        ("old-hover", vec![Segment { age_mins: Some(23), ..seg(42.0) }], true, up_right),
    ];
    for &scale in &[1.0f32, 2.0, 4.0] {
        for (name, segs, hover, side) in &cases {
            if segs.is_empty() {
                let _ = std::fs::write(dir.join(format!("{name}@{scale}x.txt")), "hidden: under 1%\n");
                continue;
            }
            let l = render::draw(segs, scale, *hover, *side);
            let _ = render::save_png(&l.canvas, &dir.join(format!("{name}@{scale}x.png")));
        }
    }
    for (i, (name, _)) in render::SIZES.iter().enumerate() {
        render::set_size(i);
        for &hover in &[false, true] {
            let l = render::draw(&[seg(42.0)], 1.0, hover, up_right);
            let tag = if hover { "-hover" } else { "" };
            let _ = render::save_png(&l.canvas, &dir.join(format!("size-{}{tag}@1x.png", name.to_lowercase().replace(' ', "-"))));
        }
    }
    render::set_size(0);
    menu::shots(dir);
}

fn run() {
    if let Some(i) = std::fs::read_to_string(size_file()).ok().and_then(|t| t.trim().parse().ok()) {
        render::set_size(i);
    }
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide("usage_pill");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(proc_),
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
        RegisterClassExW(&wc);
        let title = wide("Usage pill");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(), title.as_ptr(), WS_POPUP,
            0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
        );
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                segs: Vec::new(),
                opacity: 0.0,
                target: 0.0,
                last: Instant::now(),
                hover: false,
                hidden_until: None,
                anchor: load_anchor(),
                pill_in_canvas: (0, 0),
                off: off_file().exists(),
            })
        });
        start_poller(hwnd as isize);
        SetTimer(hwnd, TIMER_TICK, 15_000, None);
        SetTimer(hwnd, TIMER_TOP, TOP_MS, None);
        // And at once whenever another window (the taskbar included) comes to the front.
        PILL_HWND.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT,
        );
        tray::add(hwnd, "Usage Pill");
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn start_poller(hwnd: isize) {
    std::thread::spawn(move || {
        let post = || unsafe {
            PostMessageW(hwnd as HWND, WM_DATA, 0, 0);
        };
        // Show the last reading straight away; skip the first request if it is fresh.
        let mut wait = Duration::ZERO;
        if data::fake().is_none() {
            if let Some((seg, age)) = data::load_last() {
                // load_last already drops a reading whose window has reset; resets_in is from now
                let age = Duration::from_secs(age);
                let at = Instant::now().checked_sub(age).unwrap_or_else(Instant::now);
                let mut seg = seg;
                seg.resets_in = seg.resets_in.map(|r| r + age.as_secs() as i64);
                LATEST.lock().unwrap().push((seg, at));
                post();
                wait = POLL.saturating_sub(age);
            }
        }
        let mut backoff = POLL;
        loop {
            std::thread::sleep(wait);
            let r = match data::fake() {
                Some(f) => Ok(f.into_iter().next()),
                None => data::claude(),
            };
            wait = POLL;
            {
                let mut l = LATEST.lock().unwrap();
                match r {
                    Ok(Some(s)) => {
                        data::save_last(&s);
                        l.clear();
                        l.push((s, Instant::now()));
                        backoff = POLL;
                    }
                    // Login expired (Claude Code renews it next time you use it): keep the
                    // last reading, dimmed, until its window resets. Never just vanish.
                    Ok(None) => l.retain(|(s, t)| !expired(s, *t)),
                    Err(e) => {
                        data::log(&e.msg);
                        if e.rate_limited {
                            // Slow down: twice as long each time (2, 4, 8, 16 min), or longer if the
                            // server asks for it. A "retry after 0" never makes us ask sooner.
                            backoff = (backoff * 2).min(Duration::from_secs(16 * 60));
                            let asked = Duration::from_secs(e.retry_after.unwrap_or(0).min(3600));
                            wait = backoff.max(asked);
                        }
                        // keep the old number (dimmed) until its window resets
                        l.retain(|(s, t)| !expired(s, *t));
                    }
                }
            }
            post();
            update::check_if_due();
        }
    });
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut g) = a.try_borrow_mut() {
            if let Some(app) = g.as_mut() {
                f(app);
            }
        }
    });
}

/// The work area of the monitor holding this point.
fn work_area_at(x: i32, y: i32) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        mi.rcWork
    }
}

impl App {
    fn refresh(&mut self) {
        let all: Vec<Segment> = {
            let l = LATEST.lock().unwrap();
            l.iter()
                .map(|(s, t)| {
                    let mut s = s.clone();
                    let el = t.elapsed();
                    if expired(&s, *t) {
                        // Its 5-hour window has reset since: usage is 0% now.
                        s.pct = 0.0;
                        s.resets_in = None;
                        s.age_mins = None;
                        return s;
                    }
                    s.resets_in = s.resets_in.map(|r| r - el.as_secs() as i64);
                    s.age_mins = (el > OLD).then(|| (el.as_secs() / 60) as i64);
                    s
                })
                .collect()
        };
        let vis = data::visible(&all);
        if !vis.is_empty() {
            self.segs = vis.clone();
        }
        if let Some(t) = self.hidden_until {
            if Instant::now() >= t {
                self.hidden_until = None;
            }
        }
        self.target = if vis.is_empty() || self.hidden_until.is_some() || self.off { 0.0 } else { 1.0 };
        let tip = match (all.first(), self.off) {
            (_, true) => "Usage Pill: off (click to turn on)".to_string(),
            (Some(g), false) => match g.age_mins {
                Some(a) => format!("Usage Pill: Claude {}% of 5 h (as of {a} min ago)", g.pct.round() as i32),
                None => format!("Usage Pill: Claude {}% of 5 h", g.pct.round() as i32),
            },
            (None, false) => "Usage Pill".to_string(),
        };
        tray::set_tip(self.hwnd, &tip);
        if (self.opacity - self.target).abs() > 0.001 {
            self.last = Instant::now();
            unsafe {
                SetTimer(self.hwnd, TIMER_ANIM, 15, None);
            }
        }
        self.paint();
    }

    /// Tray click / "Show pill": turns the pill off or back on.
    fn toggle_off(&mut self) {
        self.off = !self.off;
        if self.off {
            let _ = std::fs::write(off_file(), b"1");
        } else {
            let _ = std::fs::remove_file(off_file());
            self.hidden_until = None;
        }
        self.refresh();
    }

    fn animate(&mut self) {
        let dt = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        let step = dt / 0.15;
        if self.opacity < self.target {
            self.opacity = (self.opacity + step).min(self.target);
        } else {
            self.opacity = (self.opacity - step).max(self.target);
        }
        if (self.opacity - self.target).abs() < 0.001 {
            unsafe {
                KillTimer(self.hwnd, TIMER_ANIM);
            }
        }
        self.paint();
    }

    fn paint(&mut self) {
        unsafe {
            if self.opacity <= 0.001 {
                ShowWindow(self.hwnd, SW_HIDE);
                return;
            }
            if self.segs.is_empty() {
                return;
            }
            let scale = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0;
            let (ar, ab) = self.anchor.unwrap_or_else(|| default_anchor(scale));
            let work = work_area_at(ar - 1, ab - 1);
            // Bubble above and right-aligned by default; flip it to whichever side fits.
            let mut side = Bubble::default();
            let mut l = render::draw(&self.segs, scale, self.hover, side);
            if self.hover {
                let x = ar - l.pill_right as i32;
                let y = ab - l.pill_bottom as i32;
                side.left_align = x < work.left;
                side.below = y < work.top;
                if side != Bubble::default() {
                    l = render::draw(&self.segs, scale, self.hover, side);
                }
            }
            let (w, h) = (l.canvas.w as i32, l.canvas.h as i32);
            self.pill_in_canvas = (l.pill_right as i32, l.pill_bottom as i32);
            let ease = 1.0 - (1.0 - self.opacity).powi(3);
            let slide = ((1.0 - ease) * 6.0 * scale) as i32;
            let (x, y) = (ar - l.pill_right as i32, ab - l.pill_bottom as i32 + slide);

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
            if !bmp.is_null() && !bits.is_null() {
                let src = l.canvas.to_bgra_premul();
                std::ptr::copy_nonoverlapping(src.as_ptr(), bits as *mut u8, src.len());
                let old = SelectObject(mem, bmp as HGDIOBJ);
                let pt_dst = POINT { x, y };
                let size = SIZE { cx: w, cy: h };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: (self.opacity.clamp(0.0, 1.0) * 255.0) as u8,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                if UpdateLayeredWindow(self.hwnd, screen, &pt_dst, &size, mem, &pt_src, 0, &blend, ULW_ALPHA) == 0 {
                    data::log(&format!("UpdateLayeredWindow failed: {} at {x},{y} {w}x{h}", GetLastError()));
                }
                SelectObject(mem, old);
                DeleteObject(bmp as HGDIOBJ);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            if IsWindowVisible(self.hwnd) == 0 {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }
}

/// Bottom-right of the primary work area: 16 px from the right, 22 px up (Sussurro's gap).
fn default_anchor(scale: f32) -> (i32, i32) {
    unsafe {
        let mut wa = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut _, 0);
        (wa.right - (16.0 * scale) as i32, wa.bottom - (22.0 * scale) as i32)
    }
}

fn anchor_file() -> std::path::PathBuf {
    data::data_dir().join("position.txt")
}

fn load_anchor() -> Option<(i32, i32)> {
    let s = std::fs::read_to_string(anchor_file()).ok()?;
    let mut it = s.split_whitespace().map(|v| v.parse::<i32>().ok());
    let (x, y) = (it.next()??, it.next()??);
    // Ignore a position that is no longer on any screen.
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if x < vx + 20 || y < vy + 20 || x > vx + vw || y > vy + vh {
            return None;
        }
    }
    Some((x, y))
}

fn autostart_on() -> bool {
    unsafe {
        let key = wide(RUN_KEY);
        let name = wide(RUN_NAME);
        let mut hk: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut hk) != 0 {
            return false;
        }
        let ok = RegQueryValueExW(hk, name.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0;
        RegCloseKey(hk);
        ok
    }
}

fn set_autostart(on: bool) {
    unsafe {
        let key = wide(RUN_KEY);
        let name = wide(RUN_NAME);
        let mut hk: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut hk) != 0 {
            return;
        }
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let val = wide(&format!("\"{exe}\""));
            RegSetValueExW(hk, name.as_ptr(), 0, REG_SZ, val.as_ptr() as *const u8, (val.len() * 2) as u32);
        } else {
            RegDeleteValueW(hk, name.as_ptr());
        }
        RegCloseKey(hk);
    }
}

fn open_menu(hwnd: HWND) {
    let mut shown = true;
    with_app(|a| shown = !a.off);
    menu::open(hwnd, autostart_on(), shown, render::size(), update::available());
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DATA => {
            with_app(|a| a.refresh());
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_ANIM => with_app(|a| a.animate()),
                TIMER_TICK => with_app(|a| a.refresh()),
                TIMER_TOP => keep_on_top(hwnd),
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE => {
            with_app(|a| {
                if !a.hover {
                    a.hover = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut t);
                    a.paint();
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            with_app(|a| {
                a.hover = false;
                a.paint();
            });
            0
        }
        WM_LBUTTONDOWN => {
            // Drag the pill anywhere.
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
            0
        }
        WM_EXITSIZEMOVE => {
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(hwnd, &mut r);
            with_app(|a| {
                let (pr, pb) = a.pill_in_canvas;
                let anchor = (r.left + pr, r.top + pb);
                a.anchor = Some(anchor);
                let _ = std::fs::write(anchor_file(), format!("{} {}", anchor.0, anchor.1));
                a.paint();
            });
            0
        }
        WM_RBUTTONUP => {
            open_menu(hwnd);
            0
        }
        tray::WM_TRAY => {
            match lp as u32 {
                WM_LBUTTONUP => with_app(|a| a.toggle_off()),
                WM_RBUTTONUP | WM_CONTEXTMENU => open_menu(hwnd),
                _ => {}
            }
            0
        }
        m if m == tray::taskbar_created() => {
            tray::add(hwnd, "Usage Pill");
            with_app(|a| a.refresh());
            0
        }
        menu::WM_MENU_ACTION => {
            match menu::item_from_code(wp) {
                Some(menu::Item::Hide) => with_app(|a| {
                    a.hidden_until = Some(Instant::now() + Duration::from_secs(3600));
                    a.refresh();
                }),
                Some(menu::Item::Autostart) => set_autostart(!autostart_on()),
                Some(menu::Item::Show) => with_app(|a| a.toggle_off()),
                Some(menu::Item::Size) => {
                    render::set_size(lp as usize);
                    let _ = std::fs::write(size_file(), render::size().to_string());
                    with_app(|a| a.paint());
                }
                Some(menu::Item::Quit) => {
                    DestroyWindow(hwnd);
                }
                Some(menu::Item::Update) => {
                    let h = hwnd as isize;
                    std::thread::spawn(move || {
                        let r = update::apply();
                        if let Err(e) = &r {
                            data::log(&format!("update: {e}"));
                        }
                        unsafe { PostMessageW(h as HWND, WM_UPDATED, r.is_ok() as usize, 0) };
                    });
                }
                None => {}
            }
            0
        }
        WM_UPDATED => {
            if wp == 1 {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            tray::remove(hwnd);
            PostQuitMessage(0);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DPICHANGED => {
            with_app(|a| a.paint());
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_until_its_window_resets() {
        let seg = |left| Segment { model: render::Model::Claude, pct: 40.0, resets_in: left, week: None, age_mins: None };
        let now = Instant::now();
        let hour_ago = now - Duration::from_secs(3600);
        assert!(!expired(&seg(Some(2 * 3600)), hour_ago)); // resets in another hour: keep
        assert!(expired(&seg(Some(1800)), hour_ago)); // reset 30 min ago: drop
        assert!(!expired(&seg(None), hour_ago)); // unknown reset: keep up to 5 h
        assert!(expired(&seg(None), now - Duration::from_secs(5 * 3600 + 1)));
    }
}
