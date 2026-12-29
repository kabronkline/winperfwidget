use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, HICON, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 101;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, tip: &str) -> Self {
        let hicon = create_waveform_icon();
        let mut tray = Self {
            hwnd,
            hicon,
            added: false,
        };
        tray.add(tip);
        tray
    }

    fn make_nid(&self, tip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: self.hicon,
            ..Default::default()
        };
        let utf16: Vec<u16> = tip.encode_utf16().collect();
        let n = utf16.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&utf16[..n]);
        nid
    }

    /// Adds the icon. The shell refuses an icon it already has, so that one is updated instead.
    pub fn add(&mut self, tip: &str) {
        let nid = self.make_nid(tip);
        self.added = unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool()
        };
    }

    pub fn update_tooltip(&self, tip: &str) {
        if !self.added {
            return;
        }
        unsafe {
            let nid = self.make_nid(tip);
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if !self.hicon.0.is_null() {
                let _ = DestroyIcon(self.hicon);
            }
        }
        let _ = w!("unused");
    }
}

/// Generates a crisp 32x32 RGBA waveform icon programmatically with zero external image files.
fn create_waveform_icon() -> HICON {
    const W: usize = 32;
    const H: usize = 32;
    // Windows CreateIcon expects bottom-up? No, AND/XOR masks are top-down for 32-bit BGRA in modern Windows.
    let mut xor_bits = vec![0u8; W * H * 4];
    let and_bits = vec![0u8; (W * H) / 8];

    // Waveform points (normalized 0..31)
    let wave: [(f32, f32); 9] = [
        (3.0, 20.0),
        (7.0, 20.0),
        (10.0, 14.0),
        (13.0, 23.0),
        (16.0, 8.0),
        (19.0, 21.0),
        (22.0, 15.0),
        (25.0, 19.0),
        (29.0, 19.0),
    ];

    for y in 0..H {
        for x in 0..W {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            // Rounded square badge
            let cx = (fx - 16.0).abs() - 10.0;
            let cy = (fy - 16.0).abs() - 10.0;
            let sdf = cx.max(0.0).hypot(cy.max(0.0)) + cx.max(cy).min(0.0) - 5.0;
            let badge_alpha = (0.7 - sdf).clamp(0.0, 1.0);

            // Distance to waveform polyline
            let mut min_d = 999.0f32;
            for seg in wave.windows(2) {
                let d = dist_to_seg(fx, fy, seg[0].0, seg[0].1, seg[1].0, seg[1].1);
                if d < min_d {
                    min_d = d;
                }
            }
            let line_alpha = (1.6 - min_d).clamp(0.0, 1.0);

            let (mut r, mut g, mut b, a) = if badge_alpha > 0.0 {
                // Fluent dark slate badge
                let border = if sdf > -1.4 { 0.25 } else { 0.0 };
                let br = 18.0 + border * 120.0;
                let bg = 28.0 + border * 160.0;
                let bb = 44.0 + border * 200.0;
                (br, bg, bb, badge_alpha * 255.0)
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };

            if line_alpha > 0.0 {
                // Cyan-blue pulse line
                r = r * (1.0 - line_alpha) + 56.0 * line_alpha;
                g = g * (1.0 - line_alpha) + 189.0 * line_alpha;
                b = b * (1.0 - line_alpha) + 248.0 * line_alpha;
            }

            let idx = (y * W + x) * 4;
            xor_bits[idx] = b.clamp(0.0, 255.0) as u8;
            xor_bits[idx + 1] = g.clamp(0.0, 255.0) as u8;
            xor_bits[idx + 2] = r.clamp(0.0, 255.0) as u8;
            xor_bits[idx + 3] = a.clamp(0.0, 255.0) as u8;
        }
    }

    unsafe {
        CreateIcon(
            None,
            W as i32,
            H as i32,
            1,
            32,
            and_bits.as_ptr(),
            xor_bits.as_ptr(),
        )
        .unwrap_or_default()
    }
}

fn dist_to_seg(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0001 {
        return (px - x1).hypot(py - y1);
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len2).clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    (px - proj_x).hypot(py - proj_y)
}
