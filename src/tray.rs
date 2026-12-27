//! The tray icon: one live bar each for CPU, RAM and GPU, with the numbers as tooltip.
use crate::claude::Usage;
use crate::ui::{Row, ACCENT, HOT, HOT_FROM};
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TRACK: u32 = 0x4d_a0a6b2; // ARGB, visible on dark and light taskbars

pub struct Tray {
    hwnd: HWND,
    message: u32,
    added: bool,
    icon: HICON,
    /// What the icon shows now, to redraw it only when a bar changes by a pixel.
    shown: Option<(i32, [(i32, bool); 3])>,
}

impl Tray {
    pub fn new(hwnd: HWND, message: u32) -> Self {
        Self { hwnd, message, added: false, icon: HICON::default(), shown: None }
    }

    /// Explorer restarted and lost all icons.
    pub fn lost(&mut self) {
        self.added = false;
    }

    pub fn update(&mut self, rows: &[Row; 3], usage: &[Usage]) {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let bars = [0, 1, 2].map(|i| {
            let v = rows[i].value.unwrap_or(0.0).clamp(0.0, 100.0);
            ((v / 100.0 * size as f32).round() as i32, v >= HOT_FROM)
        });
        if self.shown != Some((size, bars)) {
            if let Ok(icon) = unsafe { draw(size, bars) } {
                let old = std::mem::replace(&mut self.icon, icon);
                self.shown = Some((size, bars));
                self.send(rows, usage);
                let _ = unsafe { DestroyIcon(old) };
                return;
            }
        }
        self.send(rows, usage);
    }

    fn send(&mut self, rows: &[Row; 3], usage: &[Usage]) {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = self.message;
        data.hIcon = self.icon;
        let mut tip: Vec<String> = rows
            .iter()
            .map(|r| match r.value {
                Some(v) => format!("{} {v:.0}%   {}", r.label, r.detail),
                None => format!("{} {}", r.label, r.detail),
            })
            .map(|line| line.trim_end().to_string())
            .collect();
        let claude: Vec<String> = usage.iter().map(|u| format!("{} {:.0}%", u.label, u.used)).collect();
        if !claude.is_empty() {
            tip.push(claude.join("   "));
        }
        let room = data.szTip.len() - 1;
        for (to, from) in data.szTip[..room].iter_mut().zip(tip.join("\n").encode_utf16()) {
            *to = from;
        }
        unsafe {
            // At logon the taskbar may not be there yet: then the next tick tries again.
            if self.added && Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
                return;
            }
            self.added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
            if self.added {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
        }
    }

    pub fn remove(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
        self.added = false;
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }
}

unsafe fn draw(size: i32, bars: [(i32, bool); 3]) -> Result<HICON> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top row first
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let picture = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
    let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size * size) as usize);
    let gap = (size / 8).max(1);
    let width = (size - 2 * gap) / 3;
    let left = (size - 3 * width - 2 * gap) / 2;
    for (i, (height, hot)) in bars.into_iter().enumerate() {
        let x0 = left + i as i32 * (width + gap);
        let fill = 0xff00_0000 | if hot { HOT } else { ACCENT };
        for y in 0..size {
            let argb = if y >= size - height { fill } else { TRACK };
            let row = (y * size + x0) as usize;
            pixels[row..row + width as usize].fill(argb);
        }
    }
    // The mask is ignored for pictures with alpha, but has to exist.
    let mask = CreateBitmap(size, size, 1, 1, None);
    let icon = CreateIconIndirect(&ICONINFO {
        fIcon: true.into(),
        hbmMask: mask,
        hbmColor: picture,
        ..Default::default()
    });
    let _ = DeleteObject(mask.into());
    let _ = DeleteObject(picture.into());
    icon
}
