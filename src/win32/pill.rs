//! Zero-Direct2D, zero-DirectWrite, zero-WARP software taskbar pill renderer.
//!
//! Draws directly into a 32-bit premultiplied BGRA `CreateDIBSection` (~45 KB for 316×36)
//! with analytical SDF anti-aliasing for rounded rects, sparklines, bars, and ring gauges,
//! plus GDI text, whose ClearType samples are averaged to gray and composited via Porter-Duff
//! source-over.

use crate::config::{
    find_preset, parse_hex_rgb, AppConfig, PillAnchor, PillMetricKind, PillMetricStyle, ThemeMode,
};
use crate::format::{format_net_compact, format_temp};
use crate::model::{MonitorInfo, TelemetrySample};
use crate::telemetry::system_state::query_theme_state;
use crate::win32::dwm::{taskbar_items, taskbar_rect_for_monitor, taskbar_window, TaskbarItems};
use std::collections::VecDeque;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    ExtTextOutW, GetGlyphIndicesW, GetTextExtentExPointI, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, ETO_CLIPPED, ETO_GLYPH_INDEX, FF_DONTCARE,
    FW_NORMAL, FW_SEMIBOLD, GGI_MARK_NONEXISTING_GLYPHS, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowExW, GetWindow, GetWindowRect, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, GWLP_HWNDPARENT, GW_HWNDPREV, GW_OWNER,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

#[derive(Clone, Copy)]
struct Rgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Rgba {
    fn from_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a.clamp(0.0, 1.0),
        }
    }

    fn from_hex(hex: &str, a: f32) -> Self {
        let (r, g, b) = parse_hex_rgb(hex);
        Self::from_u8(r, g, b, a)
    }
}

/// Premultiplied BGRA framebuffer helper wrapping a top-down `CreateDIBSection`.
struct Canvas<'a> {
    px: &'a mut [u8],
    w: i32,
    h: i32,
}

impl<'a> Canvas<'a> {
    #[inline]
    fn clear(&mut self) {
        self.px.fill(0);
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, c: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let sa = (c.a * coverage).clamp(0.0, 1.0);
        if sa <= 0.001 {
            return;
        }
        let idx = ((y * self.w + x) as usize) * 4;
        let db = self.px[idx] as f32 / 255.0;
        let dg = self.px[idx + 1] as f32 / 255.0;
        let dr = self.px[idx + 2] as f32 / 255.0;
        let da = self.px[idx + 3] as f32 / 255.0;

        let inv = 1.0 - sa;
        let out_b = c.b * sa + db * inv;
        let out_g = c.g * sa + dg * inv;
        let out_r = c.r * sa + dr * inv;
        let out_a = sa + da * inv;

        self.px[idx] = (out_b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.px[idx + 1] = (out_g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.px[idx + 2] = (out_r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.px[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }

    fn fill_and_stroke_rounded_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        fill: Rgba,
        border: Option<(Rgba, f32)>,
    ) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let r = radius.max(0.0).min((x1 - x0) * 0.5).min((y1 - y0) * 0.5);
        let hx = (x1 - x0) * 0.5 - r;
        let hy = (y1 - y0) * 0.5 - r;

        let min_x = (x0 - 2.0).floor().max(0.0) as i32;
        let max_x = (x1 + 2.0).ceil().min(self.w as f32 - 1.0) as i32;
        let min_y = (y0 - 2.0).floor().max(0.0) as i32;
        let max_y = (y1 + 2.0).ceil().min(self.h as f32 - 1.0) as i32;

        // Between the corners every pixel of a row has the same distance to the edge, so one pixel
        // is blended and copied across. The canvas is blank here (this is the first shape drawn).
        let half_border = border.map_or(0.0, |(_, bw)| bw * 0.5);
        let span_ok = r >= half_border + 0.5;
        let span_x0 = ((cx - hx - 0.5).ceil() as i32).max(min_x);
        let span_x1 = ((cx + hx - 0.5).floor() as i32).min(max_x);

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            let qy = (py - cy).abs() - hy;
            let mut x = min_x;
            while x <= max_x {
                if span_ok && x == span_x0 + 1 && x <= span_x1 {
                    let row = (y * self.w) as usize;
                    let (from, to) = ((row + span_x0 as usize) * 4, (row + span_x1 as usize + 1) * 4);
                    let px = [self.px[from], self.px[from + 1], self.px[from + 2], self.px[from + 3]];
                    for p in self.px[from + 4..to].chunks_exact_mut(4) {
                        p.copy_from_slice(&px);
                    }
                    x = span_x1 + 1;
                    continue;
                }
                let px = x as f32 + 0.5;
                let qx = (px - cx).abs() - hx;
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let fill_cov = (0.5 - d).clamp(0.0, 1.0);
                if fill_cov > 0.0 {
                    self.blend_pixel(x, y, fill, fill_cov);
                }
                if let Some((bc, bw)) = border {
                    let half = bw * 0.5;
                    let bd = d.abs() - half;
                    let bc_cov = (0.5 - bd).clamp(0.0, 1.0);
                    if bc_cov > 0.0 {
                        self.blend_pixel(x, y, bc, bc_cov);
                    }
                }
                x += 1;
            }
        }
    }

    fn fill_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgba) {
        let min_x = x0.floor().max(0.0) as i32;
        let max_x = x1.ceil().min(self.w as f32) as i32;
        let min_y = y0.floor().max(0.0) as i32;
        let max_y = y1.ceil().min(self.h as f32) as i32;
        for y in min_y..max_y {
            let py0 = y as f32;
            let cov_y = (y1.min(py0 + 1.0) - y0.max(py0)).clamp(0.0, 1.0);
            if cov_y <= 0.0 {
                continue;
            }
            for x in min_x..max_x {
                let px0 = x as f32;
                let cov_x = (x1.min(px0 + 1.0) - x0.max(px0)).clamp(0.0, 1.0);
                if cov_x > 0.0 {
                    self.blend_pixel(x, y, c, cov_x * cov_y);
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        let min_x = (cx - r - 1.5).floor().max(0.0) as i32;
        let max_x = (cx + r + 1.5).ceil().min(self.w as f32 - 1.0) as i32;
        let min_y = (cy - r - 1.5).floor().max(0.0) as i32;
        let max_y = (cy + r + 1.5).ceil().min(self.h as f32 - 1.0) as i32;
        for y in min_y..=max_y {
            let dy = (y as f32 + 0.5) - cy;
            for x in min_x..=max_x {
                let dx = (x as f32 + 0.5) - cx;
                let cov = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, c, cov);
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Rgba) {
        let pad = width * 0.5 + 1.5;
        let min_x = (x0.min(x1) - pad).floor().max(0.0) as i32;
        let max_x = (x0.max(x1) + pad).ceil().min(self.w as f32 - 1.0) as i32;
        let min_y = (y0.min(y1) - pad).floor().max(0.0) as i32;
        let max_y = (y0.max(y1) + pad).ceil().min(self.h as f32 - 1.0) as i32;
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = vx * vx + vy * vy;
        let half = width * 0.5;
        let reach2 = (half + 0.5) * (half + 0.5);
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let t = if len2 <= 0.0001 {
                    0.0
                } else {
                    (((px - x0) * vx + (py - y0) * vy) / len2).clamp(0.0, 1.0)
                };
                let (dx, dy) = (px - (x0 + t * vx), py - (y0 + t * vy));
                let d2 = dx * dx + dy * dy;
                // Most of the bounding box is out of reach, so settle that before the square root.
                if d2 >= reach2 {
                    continue;
                }
                let cov = (half + 0.5 - d2.sqrt()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, c, cov);
                }
            }
        }
    }

    fn draw_sparkline(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        vals: &VecDeque<f32>,
        stroke: Rgba,
        fill: Rgba,
        line_w: f32,
    ) {
        if vals.len() < 2 {
            return;
        }
        let n = vals.len();
        let step = w / (n - 1) as f32;
        let bottom = y + h;

        // Vertical column area fill under piecewise-linear curve
        let min_x = x.floor().max(0.0) as i32;
        let max_x = (x + w).ceil().min(self.w as f32 - 1.0) as i32;
        for ix in min_x..=max_x {
            let fx = (ix as f32 + 0.5 - x).clamp(0.0, w);
            let fi = fx / step;
            let i0 = (fi.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let t = fi - i0 as f32;
            let v = vals[i0] * (1.0 - t) + vals[i1] * t;
            let top = y + h * (1.0 - (v / 100.0).clamp(0.0, 1.0));
            let iy0 = top.floor().max(0.0) as i32;
            let iy1 = bottom.ceil().min(self.h as f32) as i32;
            for iy in iy0..iy1 {
                let cov = (bottom.min(iy as f32 + 1.0) - top.max(iy as f32)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(ix, iy, fill, cov);
                }
            }
        }

        // Anti-aliased top polyline
        let mut prev_x = x;
        let mut prev_y = y + h * (1.0 - (vals[0] / 100.0).clamp(0.0, 1.0));
        for i in 1..n {
            let nx = x + i as f32 * step;
            let ny = y + h * (1.0 - (vals[i] / 100.0).clamp(0.0, 1.0));
            self.draw_line(prev_x, prev_y, nx, ny, line_w, stroke);
            prev_x = nx;
            prev_y = ny;
        }
    }

    fn draw_bars(&mut self, x: f32, y: f32, w: f32, h: f32, vals: &[f32], gap: f32, color: Rgba) {
        let count = vals.len();
        if count == 0 {
            return;
        }
        let bw = ((w - gap * (count - 1) as f32) / count as f32).max(1.5);
        for (i, &raw) in vals.iter().enumerate() {
            let v = (raw / 100.0).clamp(0.08, 1.0);
            let bh = h * v;
            let bx = x + i as f32 * (bw + gap);
            self.fill_rect(bx, y + h - bh, bx + bw, y + h, color);
        }
    }

    fn draw_ring(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, pct: f32, color: Rgba, track: Rgba) {
        let half = thickness * 0.5;
        let min_x = (cx - r - half - 1.5).floor().max(0.0) as i32;
        let max_x = (cx + r + half + 1.5).ceil().min(self.w as f32 - 1.0) as i32;
        let min_y = (cy - r - half - 1.5).floor().max(0.0) as i32;
        let max_y = (cy + r + half + 1.5).ceil().min(self.h as f32 - 1.0) as i32;
        let sweep = (pct / 100.0).clamp(0.01, 1.0) * std::f32::consts::TAU;

        for y in min_y..=max_y {
            let dy = (y as f32 + 0.5) - cy;
            for x in min_x..=max_x {
                let dx = (x as f32 + 0.5) - cx;
                let dist = (dx * dx + dy * dy).sqrt();
                let ring_cov = (half + 0.5 - (dist - r).abs()).clamp(0.0, 1.0);
                if ring_cov <= 0.0 {
                    continue;
                }
                self.blend_pixel(x, y, track, ring_cov);

                // Angle clockwise from 12 o'clock (-PI/2)
                let mut angle = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
                if angle < 0.0 {
                    angle += std::f32::consts::TAU;
                }
                if angle <= sweep {
                    self.blend_pixel(x, y, color, ring_cov);
                }
            }
        }
    }
}

/// Room between the ends of the pill and its readings, at 100 % scaling.
const PAD_X: f32 = 8.0;

/// Moves the pill off the taskbar's own items. Takes its wanted left edge and returns the one to
/// use, with the number of readings that fit there.
///
/// `width` is the pill's width for a number of readings, `bar` the left and right end of the taskbar.
fn clear_of_items(
    wanted: i32,
    readings: usize,
    width: impl Fn(usize) -> i32,
    (left, right): (i32, i32),
    items: TaskbarItems,
    widgets_button: bool,
    scale: f32,
) -> (i32, usize) {
    let px = |v: f32| (v * scale).round() as i32;
    // The Widgets button has the same width whatever the weather. It has no window to ask.
    let (slot, gap) = (px(160.0), px(6.0));
    let widgets = if widgets_button { slot + gap } else { 0 };
    let right_end = items.tray.map_or(right, |tray| tray - gap);

    let left_aligned = items.start.is_some_and(|(start, _)| start - left < slot / 2);
    let rooms = match items.start {
        // Here the Widgets button is next to the tray. The app icons end at an unknown place.
        Some((_, end)) if left_aligned => [Some((end + gap, right_end - widgets)), None],
        // Centred items end as far from the right as they start from the left.
        Some((start, _)) => {
            [Some((left + widgets, start - gap)), Some((right - (start - left) + gap, right_end))]
        }
        None => [Some((left + widgets, right_end)), None],
    };

    let (w, middle) = (width(readings), wanted + width(readings) / 2);
    let rooms = rooms.into_iter().flatten();
    if rooms.clone().any(|(from, to)| wanted >= from && wanted + w <= to) {
        return (wanted, readings);
    }
    // The nearest room with space for at least one reading, or else the wanted place after all.
    rooms
        .filter_map(|(from, to)| {
            let n = (1..=readings).rev().find(|&n| width(n) <= to - from)?;
            let last = to - width(n);
            // The app icons of a left-aligned taskbar grow towards the pill, so it keeps away.
            let x = if left_aligned { last } else { wanted.clamp(from, last) };
            Some(((from - middle).max(middle - to).max(0), (x, n)))
        })
        .min_by_key(|&(distance, _)| distance)
        .map_or((wanted, readings), |(_, place)| place)
}

pub struct PillWindow {
    pub hwnd: HWND,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    text_dc: HDC,
    text_bmp: HBITMAP,
    text_old: HGDIOBJ,
    text_bits: *mut u8,
    dib_w: i32,
    dib_h: i32,
    font_value: HFONT,
    font_label: HFONT,
    font_dpi_scale_x100: i32,
    cpu_hist: VecDeque<f32>,
    gpu_hist: VecDeque<f32>,
    mem_hist: VecDeque<f32>,
    disk_hist: VecDeque<f32>,
    pub hovered: bool,
    pub visible: bool,
    pub last_rect: (i32, i32, i32, i32),
}

unsafe fn make_font(px_height: i32, semibold: bool) -> HFONT {
    let weight = if semibold { FW_SEMIBOLD.0 as i32 } else { FW_NORMAL.0 as i32 };
    CreateFontW(
        -px_height.max(8),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        FF_DONTCARE.0 as u32,
        w!("Segoe UI"),
    )
}

/// How much of a pixel the text covers, from the white-on-black text drawing.
///
/// ClearType samples every pixel at three places side by side. Their mean is a much finer gray than
/// GDI's own gray anti-aliasing, and has no colored fringes on OLED or rotated screens.
#[inline]
fn coverage(px: &[u8]) -> u8 {
    ((px[0] as u16 + px[1] as u16 + px[2] as u16 + 1) / 3) as u8
}

/// Draws one left-aligned, vertically centred line, ending in an ellipsis when it does not fit.
///
/// Passing glyph indices keeps GDI away from its shaping engine. `DrawTextW` loads TextShaping.dll
/// on first use, which costs ~320 KB of private memory and gives the same pixels for these strings.
/// Only text the font has no glyphs for still goes that way, because it needs font fallback.
unsafe fn draw_glyphs(dc: HDC, text: &str, mut rc: RECT) {
    let to_glyphs = |s: &str| -> Vec<u16> {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let mut glyphs = vec![0u16; wide.len()];
        GetGlyphIndicesW(
            dc,
            PCWSTR(wide.as_ptr()),
            wide.len() as i32,
            glyphs.as_mut_ptr(),
            GGI_MARK_NONEXISTING_GLYPHS,
        );
        glyphs
    };
    let measure = |g: &[u16], max_w: i32| -> (usize, SIZE) {
        let (mut fit, mut size) = (0i32, SIZE::default());
        let _ = GetTextExtentExPointI(dc, g.as_ptr(), g.len() as i32, max_w, Some(&mut fit), None, &mut size);
        (fit as usize, size)
    };

    let mut glyphs = to_glyphs(text);
    if glyphs.contains(&0xFFFF) {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        DrawTextW(dc, &mut wide, &mut rc, format);
        return;
    }
    let width = rc.right - rc.left;
    let (fit, size) = measure(&glyphs, width);
    if fit < glyphs.len() {
        // Same rule as DT_END_ELLIPSIS: at least one character, then three dots, clipped to the box.
        let dots = to_glyphs("...");
        let (keep, _) = measure(&glyphs, (width - measure(&dots, i32::MAX).1.cx).max(0));
        glyphs.truncate(keep.max(1));
        glyphs.extend(dots);
    }
    let y = rc.top + (rc.bottom - rc.top - size.cy) / 2;
    let _ = ExtTextOutW(
        dc,
        rc.left,
        y,
        ETO_GLYPH_INDEX | ETO_CLIPPED,
        Some(&rc),
        PCWSTR(glyphs.as_ptr()),
        glyphs.len() as u32,
        None,
    );
}

unsafe fn alloc_dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, HGDIOBJ, *mut u8)> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut ptr, None, 0).ok()?;
    let old = SelectObject(dc, hbmp);
    Some((hbmp, old, ptr as *mut u8))
}

impl PillWindow {
    pub fn new(class_name: *const u16) -> Option<Self> {
        unsafe {
            let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex_style,
                windows::core::PCWSTR(class_name),
                w!("Performance"),
                WS_POPUP,
                10,
                10,
                316,
                36,
                HWND::default(),
                None,
                None,
                None,
            )
            .ok()?;

            let mem_dc = CreateCompatibleDC(HDC::default());
            let text_dc = CreateCompatibleDC(HDC::default());
            SetBkMode(text_dc, TRANSPARENT);
            SetTextColor(text_dc, COLORREF(0x00FF_FFFF));

            let mut pill = Self {
                hwnd,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                text_dc,
                text_bmp: HBITMAP::default(),
                text_old: HGDIOBJ::default(),
                text_bits: std::ptr::null_mut(),
                dib_w: 0,
                dib_h: 0,
                font_value: HFONT::default(),
                font_label: HFONT::default(),
                font_dpi_scale_x100: 0,
                cpu_hist: VecDeque::with_capacity(24),
                gpu_hist: VecDeque::with_capacity(24),
                mem_hist: VecDeque::with_capacity(24),
                disk_hist: VecDeque::with_capacity(24),
                hovered: false,
                // Created hidden; the first set_visible(true) has to reach ShowWindow.
                visible: false,
                last_rect: (0, 0, 316, 36),
            };
            pill.ensure_dib(316, 36);
            pill.ensure_fonts(1.0);
            Some(pill)
        }
    }

    fn ensure_fonts(&mut self, scale: f32) {
        let key = (scale * 100.0).round() as i32;
        if self.font_dpi_scale_x100 == key && !self.font_value.0.is_null() {
            return;
        }
        unsafe {
            if !self.font_value.0.is_null() {
                let _ = DeleteObject(self.font_value);
            }
            if !self.font_label.0.is_null() {
                let _ = DeleteObject(self.font_label);
            }
            self.font_value = make_font((12.5 * scale).round() as i32, true);
            self.font_label = make_font((11.0 * scale).round() as i32, false);
            self.font_dpi_scale_x100 = key;
        }
    }

    fn ensure_dib(&mut self, w: i32, h: i32) {
        let w = w.max(60);
        let h = h.max(24);
        if self.dib_w == w && self.dib_h == h && !self.bitmap.0.is_null() && !self.text_bmp.0.is_null() {
            return;
        }
        unsafe {
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(self.bitmap);
                self.bitmap = HBITMAP::default();
                self.bits = std::ptr::null_mut();
            }
            if !self.text_old.0.is_null() {
                SelectObject(self.text_dc, self.text_old);
                self.text_old = HGDIOBJ::default();
            }
            if !self.text_bmp.0.is_null() {
                let _ = DeleteObject(self.text_bmp);
                self.text_bmp = HBITMAP::default();
                self.text_bits = std::ptr::null_mut();
            }

            if let Some((hbmp, old, ptr)) = alloc_dib(self.mem_dc, w, h) {
                self.bitmap = hbmp;
                self.old_obj = old;
                self.bits = ptr;
            }
            if let Some((hbmp, old, ptr)) = alloc_dib(self.text_dc, w, h) {
                self.text_bmp = hbmp;
                self.text_old = old;
                self.text_bits = ptr;
            }
            self.dib_w = w;
            self.dib_h = h;
        }
    }

    unsafe fn draw_text_composited(
        &self,
        canvas: &mut Canvas<'_>,
        text: &str,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        font: HFONT,
        color: Rgba,
    ) {
        if self.text_bits.is_null() || x1 <= x0 || y1 <= y0 || text.is_empty() {
            return;
        }
        let bx0 = x0.clamp(0, self.dib_w);
        let by0 = y0.clamp(0, self.dib_h);
        let bx1 = x1.clamp(0, self.dib_w);
        let by1 = y1.clamp(0, self.dib_h);
        if bx1 <= bx0 || by1 <= by0 {
            return;
        }

        // Zero only the bounding box inside the scratch DIB
        let mask_len = (self.dib_w * self.dib_h * 4) as usize;
        let mask = std::slice::from_raw_parts_mut(self.text_bits, mask_len);
        let row_bytes = ((bx1 - bx0) * 4) as usize;
        for y in by0..by1 {
            let start = ((y * self.dib_w + bx0) * 4) as usize;
            mask[start..start + row_bytes].fill(0);
        }

        let prev_font = SelectObject(self.text_dc, font);
        draw_glyphs(self.text_dc, text, RECT { left: bx0, top: by0, right: bx1, bottom: by1 });
        SelectObject(self.text_dc, prev_font);

        // Composite white-on-black mask coverage onto premultiplied ARGB canvas.
        // Uses branchless 128-bit SSE2 SIMD on x86_64 (4 pixels per iteration, zero floats).
        let mask_ro = std::slice::from_raw_parts(self.text_bits, mask_len);
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::*;
            let sr = (color.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
            let sg = (color.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
            let sb = (color.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u16;
            let sa_base = (color.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            let v_zero = _mm_setzero_si128();
            let v_128 = _mm_set1_epi16(128);

            // Exact unsigned round-to-nearest division by 255 for v in 0..=65025 (max 65407 <= 65535).
            let div255 = |v: __m128i| -> __m128i {
                let t = _mm_add_epi16(v, v_128);
                _mm_srli_epi16(_mm_add_epi16(t, _mm_srli_epi16(t, 8)), 8)
            };

            for y in by0..by1 {
                let row_off = (y * self.dib_w) as usize;
                let mut x = bx0;
                while x + 4 <= bx1 {
                    let idx = (row_off + x as usize) * 4;
                    let m0 = coverage(&mask_ro[idx..idx + 4]);
                    let m1 = coverage(&mask_ro[idx + 4..idx + 8]);
                    let m2 = coverage(&mask_ro[idx + 8..idx + 12]);
                    let m3 = coverage(&mask_ro[idx + 12..idx + 16]);
                    if (m0 | m1 | m2 | m3) == 0 {
                        x += 4;
                        continue;
                    }
                    let dst_ptr = canvas.px.as_mut_ptr().add(idx) as *mut __m128i;
                    let d = _mm_loadu_si128(dst_ptr);
                    let d_lo = _mm_unpacklo_epi8(d, v_zero);
                    let d_hi = _mm_unpackhi_epi8(d, v_zero);

                    let s0 = ((m0 as u32 * sa_base + 127) / 255) as u16;
                    let s1 = ((m1 as u32 * sa_base + 127) / 255) as u16;
                    let s2 = ((m2 as u32 * sa_base + 127) / 255) as u16;
                    let s3 = ((m3 as u32 * sa_base + 127) / 255) as u16;
                    let i0 = (255 - s0) as i16;
                    let i1 = (255 - s1) as i16;
                    let i2 = (255 - s2) as i16;
                    let i3 = (255 - s3) as i16;

                    let inv_lo = _mm_set_epi16(i1, i1, i1, i1, i0, i0, i0, i0);
                    let inv_hi = _mm_set_epi16(i3, i3, i3, i3, i2, i2, i2, i2);
                    let src_lo = _mm_set_epi16(
                        (s1 * 255) as i16, (s1 * sr) as i16, (s1 * sg) as i16, (s1 * sb) as i16,
                        (s0 * 255) as i16, (s0 * sr) as i16, (s0 * sg) as i16, (s0 * sb) as i16,
                    );
                    let src_hi = _mm_set_epi16(
                        (s3 * 255) as i16, (s3 * sr) as i16, (s3 * sg) as i16, (s3 * sb) as i16,
                        (s2 * 255) as i16, (s2 * sr) as i16, (s2 * sg) as i16, (s2 * sb) as i16,
                    );
                    let out_lo = div255(_mm_add_epi16(src_lo, _mm_mullo_epi16(d_lo, inv_lo)));
                    let out_hi = div255(_mm_add_epi16(src_hi, _mm_mullo_epi16(d_hi, inv_hi)));
                    _mm_storeu_si128(dst_ptr, _mm_packus_epi16(out_lo, out_hi));
                    x += 4;
                }
                for rx in x..bx1 {
                    let idx = (row_off + rx as usize) * 4;
                    let cov_u8 = coverage(&mask_ro[idx..idx + 4]);
                    if cov_u8 > 0 {
                        canvas.blend_pixel(rx, y, color, cov_u8 as f32 / 255.0);
                    }
                }
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        for y in by0..by1 {
            let row_off = (y * self.dib_w) as usize;
            for x in bx0..bx1 {
                let idx = (row_off + x as usize) * 4;
                let cov_u8 = coverage(&mask_ro[idx..idx + 4]);
                if cov_u8 > 0 {
                    canvas.blend_pixel(x, y, color, cov_u8 as f32 / 255.0);
                }
            }
        }
    }

    pub fn push_sample(&mut self, sample: &TelemetrySample) {
        let push = |q: &mut VecDeque<f32>, v: f32| {
            q.push_back(v.clamp(0.0, 100.0));
            while q.len() > 24 {
                q.pop_front();
            }
        };
        push(&mut self.cpu_hist, sample.cpu.total_pct);
        push(
            &mut self.gpu_hist,
            sample.gpus.first().map(|g| g.util_pct).unwrap_or(0.0),
        );
        push(&mut self.mem_hist, sample.memory.used_pct);
        let max_disk = sample
            .disks
            .iter()
            .map(|d| d.active_pct)
            .fold(0.0f32, f32::max);
        push(&mut self.disk_hist, max_disk);
    }

    /// Where the pill goes, and how many of its readings fit there.
    pub fn compute_rect(
        &self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        widgets_button: bool,
    ) -> ((i32, i32, i32, i32), usize) {
        let readings = cfg.pill.metrics.iter().filter(|m| m.enabled).count().max(1);
        let mon = monitors
            .get(cfg.pill.monitor_index)
            .or_else(|| monitors.first());
        let Some(mon) = mon else {
            return ((16, 1000, 16 + cfg.pill.width, 1000 + cfg.pill.height), readings);
        };
        let scale = mon.dpi as f32 / 96.0;
        let w = ((cfg.pill.width as f32) * scale).round() as i32;
        let h = ((cfg.pill.height as f32) * scale).round() as i32;
        let (tl, tt, tr, tb) = taskbar_rect_for_monitor(mon);
        let tb_h = tb - tt;

        if cfg.pill.anchor == PillAnchor::Floating {
            let x = cfg.pill.floating_x.clamp(mon.x, (mon.x + mon.width - w).max(mon.x));
            let y = cfg.pill.floating_y.clamp(mon.y, (mon.y + mon.height - h).max(mon.y));
            return ((x, y, x + w, y + h), readings);
        }

        let y = tt + (tb_h - h) / 2 + cfg.pill.offset_y;
        let x = match cfg.pill.anchor {
            PillAnchor::Left => tl + cfg.pill.offset_x,
            PillAnchor::CenterLeft => tl + ((tr - tl) / 4) - w / 2 + cfg.pill.offset_x,
            PillAnchor::Right => tr - w - (235.0 * scale) as i32 - cfg.pill.offset_x,
            PillAnchor::Floating => cfg.pill.floating_x,
        };
        let x = x.clamp(mon.x, (mon.x + mon.width - w).max(mon.x));
        let items = match taskbar_items(mon) {
            Some(items) if tr - tl > tb_h => items,
            // Explorer is restarting. The pill stays where it was.
            None if mon.primary => TaskbarItems::default(),
            // An upright taskbar, or a further screen without one.
            _ => return ((x, y, x + w, y + h), readings),
        };
        let edges = 2.0 * PAD_X * scale;
        let width = |n: usize| (edges + (w as f32 - edges) * n as f32 / readings as f32).round() as i32;
        let (x, readings) = clear_of_items(x, readings, width, (tl, tr), items, widgets_button, scale);
        ((x, y, x + width(readings), y + h), readings)
    }

    pub fn set_visible(&mut self, show: bool) {
        if self.visible == show {
            return;
        }
        self.visible = show;
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if show {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }

    /// Ties the pill to the taskbar it is on, so that Windows keeps it above that one at all times.
    /// Otherwise it is gone for a moment whenever the taskbar comes to the front, as it does when the
    /// Widgets board closes.
    ///
    /// The tie ends by itself when Explorer restarts, so this is called again and again. A child
    /// window of the taskbar would be destroyed at that point.
    pub fn tie_to_taskbar(&self, cfg: &AppConfig, monitors: &[MonitorInfo], fullscreen: bool) {
        let mon = monitors.get(cfg.pill.monitor_index).or_else(|| monitors.first());
        // The taskbar goes behind an app in full screen, where the pill may be wanted nevertheless.
        let on_bar = cfg.pill.anchor != PillAnchor::Floating && !fullscreen;
        let bar = mon.filter(|_| on_bar).and_then(taskbar_window).unwrap_or_default();
        unsafe {
            if GetWindow(self.hwnd, GW_OWNER).unwrap_or_default() != bar {
                SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, bar.0 as isize);
            }
        }
    }

    /// Raises the pill when a taskbar has moved above it. Re-asserting HWND_TOPMOST costs about
    /// as much as drawing the pill, so it is only done when the z-order actually changed.
    pub fn keep_on_top(&self) {
        if !self.visible || !self.taskbar_is_above() {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    fn taskbar_is_above(&self) -> bool {
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut bar = HWND::default();
            while let Ok(next) = unsafe { FindWindowExW(HWND::default(), bar, class, None) } {
                bar = next;
                if self.is_below(bar) {
                    return true;
                }
            }
        }
        false
    }

    /// Walks up from `other`; not meeting the pill on the way means the pill is underneath.
    fn is_below(&self, other: HWND) -> bool {
        let mut h = other;
        // Windows can be reordered during the walk, so it is bounded.
        for _ in 0..500 {
            match unsafe { GetWindow(h, GW_HWNDPREV) } {
                Ok(above) if above == self.hwnd => return false,
                Ok(above) if !above.0.is_null() => h = above,
                _ => break,
            }
        }
        true
    }

    pub fn current_rect(&self) -> (i32, i32, i32, i32) {
        unsafe {
            let mut r = RECT::default();
            if GetWindowRect(self.hwnd, &mut r).is_ok() {
                (r.left, r.top, r.right, r.bottom)
            } else {
                self.last_rect
            }
        }
    }

    pub fn render(
        &mut self,
        cfg: &AppConfig,
        sample: Option<&TelemetrySample>,
        monitors: &[MonitorInfo],
    ) {
        // Without a sample, which is only so at launch, the settings are read here, so that the
        // pill shows up in its final place and colors.
        let at_launch;
        let sys = match sample {
            Some(s) => &s.system,
            None => {
                at_launch = query_theme_state();
                &at_launch
            }
        };
        let ((x, y, right, bottom), readings) = self.compute_rect(cfg, monitors, sys.widgets_button);
        let w = (right - x).max(60);
        let h = (bottom - y).max(24);
        self.last_rect = (x, y, right, bottom);
        self.ensure_dib(w, h);
        if self.bits.is_null() {
            return;
        }

        let scale = monitors
            .get(cfg.pill.monitor_index)
            .or_else(|| monitors.first())
            .map(|m| m.dpi as f32 / 96.0)
            .unwrap_or(1.0);
        self.ensure_fonts(scale);

        // Without a box of its own the pill looks like the taskbar's buttons, and its text has to be
        // readable on the taskbar.
        let bare = cfg.pill.bg_opacity <= 0.0;
        let is_dark = match cfg.theme.mode {
            _ if bare => !sys.system_light_theme,
            ThemeMode::Auto => !sys.system_light_theme,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::Custom => find_preset(&cfg.theme.preset_id).is_dark,
        };
        let eff_opacity = if sys.enable_transparency {
            cfg.pill.bg_opacity
        } else {
            1.0
        };
        let win_accent = if is_dark { sys.accent_light_rgb } else { sys.accent_rgb };

        let mut is_warn = false;
        let mut is_crit = false;
        if cfg.alerts.pill_flash_on_alert {
            if let Some(s) = sample {
                let check = |v: f32, r: &crate::config::AlertRule, w_: &mut bool, c: &mut bool| {
                    if !r.enabled {
                        return;
                    }
                    if v >= r.critical {
                        *c = true;
                    } else if v >= r.warning {
                        *w_ = true;
                    }
                };
                check(s.cpu.total_pct, &cfg.alerts.cpu_pct, &mut is_warn, &mut is_crit);
                check(s.memory.used_pct, &cfg.alerts.mem_pct, &mut is_warn, &mut is_crit);
                if let Some(g) = s.gpus.first() {
                    check(g.util_pct, &cfg.alerts.gpu_pct, &mut is_warn, &mut is_crit);
                    if let Some(t) = g.temp_c {
                        check(t, &cfg.alerts.gpu_temp_c, &mut is_warn, &mut is_crit);
                    }
                }
            }
        }

        let (bg, border, text_primary, text_secondary, sep_color, track_color) = if is_dark {
            let alpha = if self.hovered { eff_opacity + 0.14 } else { eff_opacity };
            let bg = if is_crit {
                Rgba::from_u8(92, 24, 34, alpha)
            } else if is_warn {
                Rgba::from_u8(92, 58, 16, alpha)
            } else if sys.shell_color_prevalence && cfg.theme.sync_windows_accent {
                Rgba::from_u8(win_accent[0] / 3, win_accent[1] / 3, win_accent[2] / 3, alpha)
            } else if self.hovered {
                Rgba::from_u8(46, 46, 52, alpha)
            } else {
                Rgba::from_u8(28, 28, 32, alpha)
            };
            let border = if is_crit {
                Rgba::from_u8(248, 113, 113, 0.85)
            } else if is_warn {
                Rgba::from_u8(251, 191, 36, 0.78)
            } else if self.hovered && cfg.theme.sync_windows_accent {
                Rgba::from_u8(win_accent[0], win_accent[1], win_accent[2], 0.72)
            } else if self.hovered {
                Rgba::from_u8(255, 255, 255, 0.28)
            } else {
                Rgba::from_u8(255, 255, 255, 0.13)
            };
            (
                bg,
                border,
                Rgba::from_u8(244, 246, 250, 1.0),
                Rgba::from_u8(168, 174, 184, 0.92),
                Rgba::from_u8(255, 255, 255, 0.10),
                Rgba::from_u8(255, 255, 255, 0.16),
            )
        } else {
            let alpha = if self.hovered { eff_opacity + 0.12 } else { eff_opacity };
            let bg = if is_crit {
                Rgba::from_u8(254, 226, 226, alpha)
            } else if is_warn {
                Rgba::from_u8(254, 243, 199, alpha)
            } else if self.hovered {
                Rgba::from_u8(255, 255, 255, alpha)
            } else {
                Rgba::from_u8(245, 247, 250, alpha)
            };
            let border = if is_crit {
                Rgba::from_u8(220, 38, 38, 0.75)
            } else if is_warn {
                Rgba::from_u8(217, 119, 6, 0.70)
            } else if self.hovered && cfg.theme.sync_windows_accent {
                Rgba::from_u8(win_accent[0], win_accent[1], win_accent[2], 0.65)
            } else if self.hovered {
                Rgba::from_u8(0, 0, 0, 0.20)
            } else {
                Rgba::from_u8(0, 0, 0, 0.11)
            };
            (
                bg,
                border,
                Rgba::from_u8(24, 24, 27, 1.0),
                Rgba::from_u8(92, 99, 112, 0.92),
                Rgba::from_u8(0, 0, 0, 0.09),
                Rgba::from_u8(0, 0, 0, 0.12),
            )
        };

        // The colors of a taskbar button in Windows 11. An alert still gets the box in its color.
        let (bg, border) = if !bare || is_crit || is_warn {
            (if bare { Rgba { a: 1.0, ..bg } } else { bg }, cfg.pill.show_border.then_some(border))
        } else if !self.hovered {
            (Rgba::from_u8(0, 0, 0, 0.0), None)
        } else if is_dark {
            (Rgba::from_u8(255, 255, 255, 0.06), Some(Rgba::from_u8(255, 255, 255, 0.07)))
        } else {
            (Rgba::from_u8(255, 255, 255, 0.60), Some(Rgba::from_u8(0, 0, 0, 0.06)))
        };

        unsafe {
            let buf_len = (self.dib_w * self.dib_h * 4) as usize;
            let px = std::slice::from_raw_parts_mut(self.bits, buf_len);
            let mut canvas = Canvas {
                px,
                w: self.dib_w,
                h: self.dib_h,
            };
            canvas.clear();
            // Clicks go through a pixel that is fully transparent, so none may be.
            canvas.px.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 1);

            let fw = self.dib_w as f32;
            let fh = self.dib_h as f32;
            let pad_edge = 0.75 * scale;
            canvas.fill_and_stroke_rounded_rect(
                pad_edge,
                pad_edge,
                fw - pad_edge,
                fh - pad_edge,
                cfg.pill.corner_radius * scale,
                bg,
                border.map(|color| (color, 1.0 * scale)),
            );

            let active_metrics: Vec<_> = cfg.pill.metrics.iter().filter(|m| m.enabled).take(readings).collect();
            let count = active_metrics.len().max(1);
            let pad_x = PAD_X * scale;
            let usable_w = (fw - pad_x * 2.0).max(20.0 * scale);
            let seg_w = usable_w / count as f32;

            for (i, mc) in active_metrics.iter().enumerate() {
                let sx = pad_x + (i as f32) * seg_w;
                if i > 0 {
                    canvas.draw_line(
                        sx - 3.0 * scale,
                        7.0 * scale,
                        sx - 3.0 * scale,
                        fh - 7.0 * scale,
                        1.0 * scale,
                        sep_color,
                    );
                }

                let default_hex = match mc.kind {
                    PillMetricKind::Cpu | PillMetricKind::CpuPower => &cfg.theme.colors.cpu,
                    PillMetricKind::Gpu => &cfg.theme.colors.gpu,
                    PillMetricKind::GpuTemp => &cfg.theme.colors.gpu_temp,
                    PillMetricKind::Memory => &cfg.theme.colors.memory,
                    PillMetricKind::Disk => &cfg.theme.colors.disk,
                    PillMetricKind::Network => &cfg.theme.colors.net_recv,
                };
                let hex = mc.custom_color.as_deref().unwrap_or(default_hex);
                let accent = Rgba::from_hex(hex, 1.0);
                let accent_fill = Rgba::from_hex(hex, 0.28);

                let mut upload = None;
                let (val_text, pct, hist): (String, f32, Option<&VecDeque<f32>>) = match sample {
                    None => ("--".to_string(), 0.0, None),
                    Some(s) => match mc.kind {
                        PillMetricKind::Cpu => (
                            format!("{:.0}%", s.cpu.total_pct),
                            s.cpu.total_pct,
                            Some(&self.cpu_hist),
                        ),
                        PillMetricKind::CpuPower => {
                            if let Some(pw) = s.cpu.package_power_w {
                                (format!("{:.0}W", pw), (pw / 200.0 * 100.0).clamp(0.0, 100.0), None)
                            } else {
                                ("--".to_string(), 0.0, None)
                            }
                        }
                        PillMetricKind::Gpu => {
                            let u = s.gpus.first().map(|g| g.util_pct).unwrap_or(0.0);
                            (format!("{:.0}%", u), u, Some(&self.gpu_hist))
                        }
                        PillMetricKind::GpuTemp => {
                            if let Some(t) = s.gpus.first().and_then(|g| g.temp_c) {
                                (format_temp(t, cfg.telemetry.temp_unit), t.clamp(0.0, 100.0), None)
                            } else {
                                ("--".to_string(), 0.0, None)
                            }
                        }
                        PillMetricKind::Memory => (
                            format!("{:.0}%", s.memory.used_pct),
                            s.memory.used_pct,
                            Some(&self.mem_hist),
                        ),
                        PillMetricKind::Disk => {
                            let d = s.disks.iter().map(|d| d.active_pct).fold(0.0f32, f32::max);
                            (format!("{:.0}%", d), d, Some(&self.disk_hist))
                        }
                        PillMetricKind::Network => {
                            let recv: f64 = s.network.iter().map(|n| n.recv_bps).sum();
                            let send: f64 = s.network.iter().map(|n| n.send_bps).sum();
                            upload = Some(format!("↑{}", format_net_compact(send, cfg.telemetry.net_unit)));
                            (format!("↓{}", format_net_compact(recv, cfg.telemetry.net_unit)), 0.0, None)
                        }
                    },
                };

                let mut tx = sx + 2.0 * scale;
                match mc.style {
                    PillMetricStyle::Sparkline if seg_w >= 54.0 * scale => {
                        if let Some(hvals) = hist {
                            canvas.draw_sparkline(
                                tx,
                                (fh - 16.0 * scale) * 0.5,
                                24.0 * scale,
                                16.0 * scale,
                                hvals,
                                accent,
                                accent_fill,
                                1.25 * scale,
                            );
                            tx += 28.0 * scale;
                        }
                    }
                    PillMetricStyle::Bars if seg_w >= 50.0 * scale => {
                        if let Some(hvals) = hist {
                            let take = hvals.len().min(6);
                            let start = hvals.len().saturating_sub(take);
                            let mut bars = [0.0f32; 6];
                            for k in 0..take {
                                bars[k] = hvals[start + k];
                            }
                            canvas.draw_bars(
                                tx,
                                (fh - 16.0 * scale) * 0.5,
                                20.0 * scale,
                                16.0 * scale,
                                &bars[..take],
                                1.2 * scale,
                                accent,
                            );
                            tx += 24.0 * scale;
                        } else {
                            let bars = [pct * 0.6, pct * 0.85, pct];
                            canvas.draw_bars(
                                tx,
                                (fh - 16.0 * scale) * 0.5,
                                14.0 * scale,
                                16.0 * scale,
                                &bars,
                                1.2 * scale,
                                accent,
                            );
                            tx += 18.0 * scale;
                        }
                    }
                    PillMetricStyle::Ring => {
                        canvas.draw_ring(
                            tx + 8.0 * scale,
                            fh * 0.5,
                            6.5 * scale,
                            2.1 * scale,
                            pct,
                            accent,
                            track_color,
                        );
                        tx += 20.0 * scale;
                    }
                    _ => {
                        canvas.fill_circle(tx + 3.0 * scale, fh * 0.5, 2.5 * scale, accent);
                        tx += 9.0 * scale;
                    }
                }

                let text_x0 = tx.round() as i32;
                let text_x1 = (sx + seg_w - 2.0 * scale).round().max(tx + 20.0 * scale) as i32;
                // Download and upload rarely fit side by side, so they share the two lines.
                let two_lines = match &upload {
                    Some(up) => Some((
                        (val_text.as_str(), text_primary),
                        (up.as_str(), 0.42, self.font_label),
                    )),
                    None if mc.show_label && mc.kind != PillMetricKind::Network => Some((
                        (mc.kind.label(), text_secondary),
                        (val_text.as_str(), 0.36, self.font_value),
                    )),
                    None => None,
                };
                if let Some(((upper, upper_color), (lower, lower_top, lower_font))) = two_lines {
                    self.draw_text_composited(
                        &mut canvas,
                        upper,
                        text_x0,
                        (1.5 * scale).round() as i32,
                        text_x1,
                        (fh * 0.44).round() as i32,
                        self.font_label,
                        upper_color,
                    );
                    self.draw_text_composited(
                        &mut canvas,
                        lower,
                        text_x0,
                        (fh * lower_top).round() as i32,
                        text_x1,
                        (fh - 1.5 * scale).round() as i32,
                        lower_font,
                        text_primary,
                    );
                } else {
                    self.draw_text_composited(
                        &mut canvas,
                        &val_text,
                        text_x0,
                        0,
                        text_x1,
                        self.dib_h,
                        self.font_value,
                        text_primary,
                    );
                }
            }

            let pt_dst = POINT { x, y };
            let size = SIZE { cx: w, cy: h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for PillWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.font_value.0.is_null() {
                let _ = DeleteObject(self.font_value);
            }
            if !self.font_label.0.is_null() {
                let _ = DeleteObject(self.font_label);
            }
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(self.bitmap);
            }
            if !self.mem_dc.0.is_null() {
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.text_old.0.is_null() {
                SelectObject(self.text_dc, self.text_old);
            }
            if !self.text_bmp.0.is_null() {
                let _ = DeleteObject(self.text_bmp);
            }
            if !self.text_dc.0.is_null() {
                let _ = DeleteDC(self.text_dc);
            }
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default pill at 100 % scaling: 316 pixels for its four readings.
    fn width(readings: usize) -> i32 {
        16 + 75 * readings as i32
    }

    fn place(wanted: i32, screen: i32, start: i32, widgets_button: bool) -> (i32, usize) {
        let items = TaskbarItems { start: Some((start, start + 45)), tray: Some(screen - 274) };
        clear_of_items(wanted, 4, width, (0, screen), items, widgets_button, 1.0)
    }

    #[test]
    fn test_pill_keeps_clear_of_the_taskbar_items() {
        // Measured on a 3440 pixel wide screen: Weather button 6-158, Start 1300, last app 2141.
        assert_eq!(place(10, 3440, 1300, true), (166, 4));
        assert_eq!(place(10, 3440, 1300, false), (10, 4), "nothing is there without the Weather button");
        for free in [166, 400, 978, 2146, 2844] {
            assert_eq!(place(free, 3440, 1300, true), (free, 4), "a free place must be kept");
        }
        assert_eq!(place(1100, 3440, 1300, true), (978, 4), "in front of Start");
        assert_eq!(place(1900, 3440, 1300, true), (2146, 4), "behind the app icons");
        assert_eq!(place(2879, 3440, 1300, true), (2844, 4), "in front of the tray");

        // The second screen starts elsewhere, is scaled to 150 % and has no window for the tray.
        let items = TaskbarItems { start: Some((4640, 4708)), tray: None };
        let wide = |n: usize| 24 + 113 * n as i32;
        assert_eq!(clear_of_items(3455, 4, wide, (3440, 7280), items, true, 1.5), (3440 + 249, 4));
        // Without any window to ask only the Weather button is known.
        assert_eq!(clear_of_items(10, 4, width, (0, 1920), TaskbarItems::default(), true, 1.0), (166, 4));
    }

    #[test]
    fn test_pill_shows_fewer_readings_where_room_is_short() {
        assert_eq!(place(10, 1280, 488, true), (166, 4));
        assert_eq!(place(10, 1280, 487, true), (166, 3));
        assert_eq!(place(10, 1280, 263, true), (166, 1));
        // No room anywhere, so it stays where it was asked to be.
        assert_eq!(place(10, 1280, 262, true), (10, 4));
        assert_eq!(place(10, 1280, 262, false), (10, 3), "there is room without the Weather button");
    }

    #[test]
    fn test_pill_goes_to_the_tray_on_a_left_aligned_taskbar() {
        assert_eq!(place(10, 1920, 0, false), (1920 - 274 - 6 - 316, 4));
        assert_eq!(place(10, 1920, 0, true), (1920 - 274 - 6 - 166 - 316, 4), "Weather is there as well");
        assert_eq!(place(700, 1920, 0, true), (700, 4), "a place chosen by hand must be kept");
    }

    #[test]
    fn test_pill_never_covers_an_item_it_could_avoid() {
        for screen in [1280, 1366, 1920, 3440] {
            for start in (0..screen / 2).step_by(11) {
                for wanted in (0..screen - 316).step_by(23) {
                    let (x, n) = place(wanted, screen, start, true);
                    assert!((1..=4).contains(&n));
                    if (x, n) == (wanted, 4) || start < 80 {
                        continue;
                    }
                    let (end, last_app) = (x + width(n), screen - start);
                    let left = x >= 158 && end <= start;
                    let right = x >= last_app && end <= screen - 274;
                    assert!(left || right, "{screen} {start} {wanted}: {x}-{end}");
                }
            }
        }
    }
}
