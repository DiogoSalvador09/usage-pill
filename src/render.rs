//! Software renderer for the pill: premultiplied RGBA float canvas, logos via
//! resvg, text via GDI. Same approach as the Sussurro pill.

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// Premultiplied RGBA.
    pub px: Vec<[f32; 4]>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; w * h] }
    }

    /// Source-over with a straight colour and coverage.
    #[inline]
    pub fn blend(&mut self, x: usize, y: usize, rgb: [f32; 3], a: f32) {
        let a = a.clamp(0.0, 1.0);
        if a <= 0.0 || x >= self.w || y >= self.h {
            return;
        }
        let d = &mut self.px[y * self.w + x];
        let k = 1.0 - a;
        d[0] = rgb[0] * a + d[0] * k;
        d[1] = rgb[1] * a + d[1] * k;
        d[2] = rgb[2] * a + d[2] * k;
        d[3] = a + d[3] * k;
    }

    /// Source-over with a premultiplied pixel.
    #[inline]
    fn over(&mut self, x: usize, y: usize, s: [f32; 4]) {
        if s[3] <= 0.0 || x >= self.w || y >= self.h {
            return;
        }
        let d = &mut self.px[y * self.w + x];
        let k = 1.0 - s[3];
        for i in 0..4 {
            d[i] = s[i] + d[i] * k;
        }
    }

    pub fn text(&mut self, t: &TextMask, x: f32, y: f32, rgb: [f32; 3], alpha: f32) {
        let (ox, oy) = (x.round() as isize, y.round() as isize);
        for ty in 0..t.h {
            for tx in 0..t.w {
                let cov = t.cov[ty * t.w + tx];
                let (px, py) = (ox + tx as isize, oy + ty as isize);
                if cov > 0.0 && px >= 0 && py >= 0 {
                    self.blend(px as usize, py as usize, rgb, cov * alpha);
                }
            }
        }
    }

    /// Straight-alpha RGBA for PNG files.
    pub fn to_rgba_straight(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            let u = |v: f32| if a > 0.0 { q(v / a) } else { 0 };
            out.extend_from_slice(&[u(p[0]), u(p[1]), u(p[2]), q(a)]);
        }
        out
    }

    /// Premultiplied BGRA for UpdateLayeredWindow.
    pub fn to_bgra_premul(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            out.extend_from_slice(&[q(p[2]), q(p[1]), q(p[0]), q(p[3])]);
        }
        out
    }
}

fn q(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[allow(dead_code)]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed distance to a capsule-ish rounded rect (negative inside).
fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

// ---------- text ----------

pub struct TextMask {
    pub w: usize,
    pub h: usize,
    pub cov: Vec<f32>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Rasterises one line of text with GDI (grayscale AA) into a coverage mask.
pub fn text_mask(text: &str, face: &str, px_size: i32, weight: i32) -> TextMask {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(std::ptr::null_mut(), screen);
        let face = wide(face);
        let font = CreateFontW(
            -px_size, 0, 0, 0, weight, 0, 0, 0,
            DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );
        let old_font = SelectObject(dc, font as HGDIOBJ);
        let w16: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        DrawTextW(dc, w16.as_ptr(), w16.len() as i32, &mut rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let w = (rc.right - rc.left).max(1) as usize + 2;
        let h = (rc.bottom - rc.top).max(1) as usize;
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w as i32;
        bmi.bmiHeader.biHeight = -(h as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
        std::ptr::write_bytes(bits as *mut u8, 0, w * h * 4);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        let mut rc2 = RECT { left: 1, top: 0, right: w as i32, bottom: h as i32 };
        DrawTextW(dc, w16.as_ptr(), w16.len() as i32, &mut rc2, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | DT_TOP);
        GdiFlush();
        let data = std::slice::from_raw_parts(bits as *const u8, w * h * 4);
        let cov = data.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        SelectObject(dc, old_bmp);
        SelectObject(dc, old_font);
        DeleteObject(bmp as HGDIOBJ);
        DeleteObject(font as HGDIOBJ);
        DeleteDC(dc);
        TextMask { w, h, cov }
    }
}

/// Rows of the mask that hold ink (top, bottom), so digits can be centred optically.
fn ink_rows(t: &TextMask) -> (usize, usize) {
    let row = |y: usize| t.cov[y * t.w..(y + 1) * t.w].iter().any(|&c| c > 0.25);
    let top = (0..t.h).find(|&y| row(y)).unwrap_or(0);
    let bot = (0..t.h).rev().find(|&y| row(y)).unwrap_or(t.h.saturating_sub(1));
    (top, bot)
}

// ---------- logos ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Model {
    Claude,
}

impl Model {
    #[allow(dead_code)]
    pub fn name(self) -> &'static str {
        match self {
            Model::Claude => "Claude",
        }
    }
    fn svg(self) -> &'static str {
        match self {
            Model::Claude => include_str!("../assets/claude.svg"),
        }
    }
    /// Glow colour and strength.
    fn glow(self) -> ([f32; 3], f32) {
        match self {
            Model::Claude => ([1.0, 104.0 / 255.0, 64.0 / 255.0], 1.0),
        }
    }
}

/// The logo rasterised at `size` px: premultiplied RGBA.
/// The Claude logo as straight-alpha RGBA bytes (for the tray icon).
pub fn logo_rgba(size: usize) -> Vec<u8> {
    logo(Model::Claude, size)
        .iter()
        .flat_map(|p| {
            let a = p[3];
            let un = |v: f32| if a > 0.0 { (v / a * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
            [un(p[0]), un(p[1]), un(p[2]), (a * 255.0).round() as u8]
        })
        .collect()
}

fn logo(model: Model, size: usize) -> Vec<[f32; 4]> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(model.svg(), &opt).expect("logo svg");
    let mut pm = resvg::tiny_skia::Pixmap::new(size as u32, size as u32).expect("pixmap");
    let k = size as f32 / 24.0;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    pm.data()
        .chunks_exact(4)
        .map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0])
        .collect()
}

/// Three box blurs ~ a gaussian of the given radius, on a w*h alpha map.
fn blur(a: &mut [f32], w: usize, h: usize, radius: f32) {
    let r = ((radius / 1.7).round() as usize).max(1);
    let mut tmp = vec![0.0f32; a.len()];
    for _ in 0..3 {
        for y in 0..h {
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(r), (x + r).min(w - 1));
                let s: f32 = a[y * w + x0..=y * w + x1].iter().sum();
                tmp[y * w + x] = s / (2 * r + 1) as f32;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
                let mut s = 0.0;
                for yy in y0..=y1 {
                    s += tmp[yy * w + x];
                }
                a[y * w + x] = s / (2 * r + 1) as f32;
            }
        }
    }
}

// ---------- the pill ----------
// Same build as the Sussurro pill: 28 px capsule of smoky glass (50% see-through,
// grey tint, a faint light rim inside the edge), no shadow, 13 px Bahnschrift.

#[derive(Clone, Debug)]
pub struct Segment {
    pub model: Model,
    /// 5-hour window, percent used.
    pub pct: f32,
    /// Seconds until that window resets, when known.
    pub resets_in: Option<i64>,
    /// Weekly window, percent used, when known.
    pub week: Option<f32>,
    /// Minutes since this reading, when it is no longer live (shown dimmed).
    pub age_mins: Option<i64>,
}

/// Where the pill sits inside the canvas (for anchoring).
pub struct Layout {
    pub canvas: Canvas,
    /// The pill's bottom-right corner inside the canvas, in px.
    pub pill_right: usize,
    pub pill_bottom: usize,
}

/// Which way the hover bubble opens from the pill, so it stays on screen.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Bubble {
    /// Bubble's left edge on the pill's left edge (it grows to the right).
    pub left_align: bool,
    /// Bubble under the pill instead of above it.
    pub below: bool,
}

/// Pill sizes from the menu, as a share of the Sussurro pill (28 px tall at 100%).
/// Small is the original 85%.
pub const SIZES: [(&str, f32); 4] = [("Small", 0.85), ("Medium", 1.1), ("Large", 1.4), ("Extra large", 1.8)];
static SIZE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_size(i: usize) {
    SIZE.store(i.min(SIZES.len() - 1), std::sync::atomic::Ordering::Relaxed);
}

pub fn size() -> usize {
    SIZE.load(std::sync::atomic::Ordering::Relaxed)
}
const FACE: &str = "Bahnschrift";

fn number_colour(pct: f32) -> [f32; 3] {
    if pct >= 95.0 {
        [1.0, 106.0 / 255.0, 95.0 / 255.0]
    } else if pct >= 80.0 {
        [1.0, 179.0 / 255.0, 64.0 / 255.0]
    } else {
        [1.0, 1.0, 1.0]
    }
}

fn fmt_left(secs: i64) -> String {
    let m = (secs.max(0) + 59) / 60;
    if m >= 24 * 60 {
        format!("{}d {}h", m / (24 * 60), (m / 60) % 24)
    } else if m >= 60 {
        format!("{}h {}m", m / 60, m % 60)
    } else {
        format!("{}m", m)
    }
}

/// Draws the pill for these segments at DPI scale `s`. `hover` adds the detail bubble above.
pub fn draw(segs: &[Segment], s: f32, hover: bool, side: Bubble) -> Layout {
    let ps = SIZES[size()].1;
    // the hover bubble grows with the bigger sizes too (Small keeps it at full Sussurro size)
    let s_bub = s * (ps / SIZES[0].1).max(1.0);
    let px = |v: f32| v * s_bub;
    let pp = |v: f32| v * s * ps;
    let pill_h = pp(28.0).round();
    let icon = pp(16.0).round() as usize;
    let (pad_l, pad_r, gap_in, sep_gap) = (pp(8.0), pp(12.0), pp(7.0), pp(9.0));
    let margin = px(2.0).ceil() as usize; // room for anti-aliased edges, like Sussurro

    let nums: Vec<TextMask> = segs
        .iter()
        .map(|g| text_mask(&format!("{}%", g.pct.round() as i32), FACE, pp(13.0).round() as i32, 400))
        .collect();
    let seg_w: Vec<f32> = nums.iter().map(|m| icon as f32 + gap_in + m.w as f32).collect();
    let n = segs.len();
    let pill_w = (pad_l + seg_w.iter().sum::<f32>() + n.saturating_sub(1) as f32 * (2.0 * sep_gap + pp(1.0)) + pad_r).round();

    let lines: Vec<String> = if hover {
        segs.iter()
            .map(|g| {
                let mut t = format!("{}% of 5 h", g.pct.round() as i32);
                if let Some(r) = g.resets_in {
                    t += &format!(" · resets in {}", fmt_left(r));
                }
                if let Some(w) = g.week {
                    t += &format!(" · week {}%", w.round() as i32);
                }
                if let Some(a) = g.age_mins {
                    t += &format!(" · updated {} ago", fmt_left(a * 60));
                }
                t
            })
            .collect()
    } else {
        Vec::new()
    };
    let line_masks: Vec<TextMask> = lines.iter().map(|l| text_mask(l, FACE, px(12.0).round() as i32, 400)).collect();
    let line_h = px(17.0);
    let (bub_px, bub_py) = (px(12.0), px(7.0));
    let bub_w = (line_masks.iter().map(|m| m.w as f32).fold(0.0, f32::max) + 2.0 * bub_px).round();
    let bub_h = if hover { (line_masks.len() as f32 * line_h + 2.0 * bub_py).round() } else { 0.0 };
    let bub_gap = px(6.0);
    let above = if hover { bub_h + bub_gap } else { 0.0 };

    let cw = (pill_w.max(bub_w) + 2.0 * margin as f32).ceil() as usize;
    let ch = (pill_h + above + 2.0 * margin as f32).ceil() as usize;
    let mut c = Canvas::new(cw, ch);

    let m = margin as f32;
    let (x0, x1) = if side.left_align { (m, m + pill_w) } else { (cw as f32 - m - pill_w, cw as f32 - m) };
    let (y0, y1) = if side.below { (m, m + pill_h) } else { (ch as f32 - m - pill_h, ch as f32 - m) };
    let cy = (y0 + y1) / 2.0;
    glass(&mut c, x0, y0, x1, y1, pill_h / 2.0, s * ps);

    let mut x = x0 + pad_l;
    for (i, g) in segs.iter().enumerate() {
        if i > 0 {
            let lx = (x + sep_gap).round() as usize;
            let lh = pp(14.0);
            for yy in (cy - lh / 2.0).round() as usize..(cy + lh / 2.0).round() as usize {
                c.blend(lx, yy, [1.0, 1.0, 1.0], 0.18);
            }
            x += 2.0 * sep_gap + pp(1.0);
        }
        let iy = (cy - icon as f32 / 2.0).round();
        logo_with_glow(&mut c, g.model, x.round(), iy, icon, s * ps, (x0, y0, x1, y1));
        let m = &nums[i];
        // centre on the digits' ink, like the label in Sussurro sits on the middle line
        let (it, ib) = ink_rows(m);
        let ty = cy - (it + ib + 1) as f32 / 2.0;
        // an old reading (no fresh number from the server) is shown dimmed
        let alpha = if g.age_mins.is_some() { 0.45 } else { 0.94 };
        c.text(m, x + icon as f32 + gap_in, ty, number_colour(g.pct), alpha);
        x += seg_w[i];
    }

    if hover && !line_masks.is_empty() {
        let (bx0, bx1) = if side.left_align { (x0, x0 + bub_w) } else { (x1 - bub_w, x1) };
        let (by0, by1) = if side.below { (y1 + bub_gap, y1 + bub_gap + bub_h) } else { (y0 - bub_gap - bub_h, y0 - bub_gap) };
        glass(&mut c, bx0, by0, bx1, by1, px(10.0), s_bub);
        for (i, m) in line_masks.iter().enumerate() {
            let (it, ib) = ink_rows(m);
            let mid = by0 + bub_py + line_h * (i as f32 + 0.5);
            c.text(m, bx0 + bub_px, mid - (it + ib + 1) as f32 / 2.0, [1.0, 1.0, 1.0], 0.82);
        }
    }

    Layout { canvas: c, pill_right: x1.round() as usize, pill_bottom: y1.round() as usize }
}

/// Sussurro's glass, same numbers: grey tint 0.22 at 50%, light rim 0.26 inside the edge.
fn glass(c: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, s: f32) {
    let (cx, cy, hw, hh) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let r = r.min(hh);
    const GLASS: f32 = 0.50;
    const TINT: f32 = 0.22;
    let (xa, xb) = ((x0 - 1.0).max(0.0) as usize, ((x1 + 1.0) as usize).min(c.w));
    let (ya, yb) = ((y0 - 1.0).max(0.0) as usize, ((y1 + 1.0) as usize).min(c.h));
    for py in ya..yb {
        for px in xa..xb {
            let d = sd_round_rect(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, r);
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let edge = (1.0 - (d + s).abs() / s).clamp(0.0, 1.0) * 0.26;
            let (rgb, a) = (TINT * GLASS * (1.0 - edge) + edge, GLASS * (1.0 - edge) + edge);
            // premultiplied straight write, like Sussurro (nothing is under the glass)
            let p = &mut c.px[py * c.w + px];
            *p = [rgb * cov, rgb * cov, rgb * cov, a * cov];
        }
    }
}

fn logo_with_glow(c: &mut Canvas, model: Model, ix: f32, iy: f32, size: usize, s: f32, pill: (f32, f32, f32, f32)) {
    let (x0, y0, x1, y1) = pill;
    let (pcx, pcy, phw, phh) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let inside = |fx: f32, fy: f32| (0.5 - sd_round_rect(fx, fy, pcx, pcy, phw, phh, phh)).clamp(0.0, 1.0);
    let (glow_rgb, strength) = model.glow();

    // Logo + a soft glow kept inside the glass.
    let pad = (8.0 * s).ceil() as usize;
    let tw = size + 2 * pad;
    let img = logo(model, size);
    let mut alpha = vec![0.0f32; tw * tw];
    for y in 0..size {
        for x in 0..size {
            alpha[(y + pad) * tw + x + pad] = img[y * size + x][3];
        }
    }
    let ox = ix as isize - pad as isize;
    let oy = iy as isize - pad as isize;
    for &(rad, k) in &[(1.0f32, 0.45f32), (3.0, 0.25)] {
        let mut a = alpha.clone();
        blur(&mut a, tw, tw, rad * s);
        for y in 0..tw {
            for x in 0..tw {
                let (px, py) = (ox + x as isize, oy + y as isize);
                if px < 0 || py < 0 {
                    continue;
                }
                let v = a[y * tw + x] * k * strength * inside(px as f32 + 0.5, py as f32 + 0.5);
                if v > 0.002 {
                    c.blend(px as usize, py as usize, glow_rgb, v);
                }
            }
        }
    }
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (ix as isize + x as isize, iy as isize + y as isize);
            if px >= 0 && py >= 0 {
                c.over(px as usize, py as usize, img[y * size + x]);
            }
        }
    }
}

/// Writes a straight-alpha PNG.
pub fn save_png(c: &Canvas, path: &std::path::Path) -> std::io::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), c.w as u32, c.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(std::io::Error::other)?;
    wr.write_image_data(&c.to_rgba_straight()).map_err(std::io::Error::other)?;
    Ok(())
}

/// The pill composited over a navy backdrop like the reference picture (for checking shots).
#[allow(dead_code)]
pub fn on_backdrop(src: &Canvas) -> Canvas {
    let mut c = Canvas::new(src.w, src.h);
    for y in 0..c.h {
        for x in 0..c.w {
            let t = (x as f32 / c.w as f32 * 0.6 + y as f32 / c.h as f32 * 0.4).clamp(0.0, 1.0);
            let bg = [0.02 + 0.08 * (1.0 - t), 0.05 + 0.15 * (1.0 - t), 0.12 + 0.35 * (1.0 - t)];
            c.px[y * c.w + x] = [bg[0], bg[1], bg[2], 1.0];
        }
    }
    for i in 0..c.px.len() {
        let s = src.px[i];
        let d = &mut c.px[i];
        let k = 1.0 - s[3];
        for j in 0..3 {
            d[j] = s[j] + d[j] * k;
        }
    }
    c
}
