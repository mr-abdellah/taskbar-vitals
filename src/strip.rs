//! The taskbar strip: weather, CPU, RAM and GPU, then Claude's limits, inside the left end of the taskbar.
//!
//! It is a child window of the taskbar, so it hides with it (full-screen games, auto-hide)
//! and never fights over "always on top". It is layered with per-pixel alpha, so the
//! taskbar's own background shows through and the text sits on it like the clock's does.
//! Drawn by Direct2D in software, like the panel, so the GPU numbers stay honest.
use crate::claude::Usage;
use crate::ui::{Row, ACCENT, HOT, HOT_FROM};
use crate::weather::{self, Weather};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows::core::{w, Error, Interface, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

const CLASS: PCWSTR = w!("VitalsStrip");
/// Not in the WindowsAndMessaging module of the windows crate.
const WM_MOUSELEAVE: u32 = 0x02a3;

/// Sent to the main window. Click and menu carry the screen point in lParam.
pub const WM_STRIP_CLICK: u32 = WM_APP + 10;
pub const WM_STRIP_MENU: u32 = WM_APP + 11;
pub const WM_STRIP_REDRAW: u32 = WM_APP + 12;
/// The strip window is gone (Explorer restarted); lParam is its handle.
pub const WM_STRIP_GONE: u32 = WM_APP + 13;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static HOVER: AtomicBool = AtomicBool::new(false);

const TEXT: u32 = 0xf3f4f6;
const MUTED: u32 = 0xaeb4bf;
/// Sizes in DIPs (1/96 inch); the taskbar's scale is applied when drawing.
const LEFT: f32 = 4.0;
const PAD: f32 = 9.0;
const GAP: f32 = 15.0;
const ICON: f32 = 22.0;
const RING: f32 = 8.0;
const STROKE: f32 = 2.4;
const BESIDE_RING: f32 = 7.0;

pub fn register(instance: HINSTANCE, main: HWND) -> Result<()> {
    MAIN.store(main.0 as isize, Ordering::Relaxed);
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(strip_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(Error::from_thread());
        }
    }
    Ok(())
}

pub struct Strip {
    pub hwnd: HWND,
    taskbar: HWND,
    pen: Pen,
    canvas: Option<Canvas>,
    placed: RECT,
}

impl Strip {
    /// None while there is no taskbar (Explorer starting or restarting).
    pub fn new(instance: HINSTANCE) -> Option<Self> {
        let pen = Pen::new().ok()?;
        unsafe {
            let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY,
                CLASS,
                None,
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                Some(taskbar),
                None,
                Some(instance),
                None,
            )
            .ok()?;
            Some(Self { hwnd, taskbar, pen, canvas: None, placed: RECT::default() })
        }
    }

    /// False once Explorer has restarted: the old taskbar and this window went with it.
    pub fn alive(&self) -> bool {
        unsafe {
            IsWindow(Some(self.hwnd)).as_bool()
                && FindWindowW(w!("Shell_TrayWnd"), None).ok() == Some(self.taskbar)
        }
    }

    pub fn draw(
        &mut self,
        rows: &[Row; 3],
        usage: &[Usage],
        weather: Option<Weather>,
    ) -> Result<()> {
        unsafe {
            let mut client = RECT::default();
            GetClientRect(self.taskbar, &mut client)?;
            let (width, height) = (client.right, client.bottom);
            // A taskbar on the left or right side of the screen has no room for it.
            if height <= 0 || width < height * 6 {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                return Ok(());
            }
            let dpi = GetDpiForWindow(self.taskbar).max(96) as f32;
            let scale = dpi / 96.0;
            let h = height as f32 / scale;
            let layout = self.pen.layout(rows, usage, weather)?;
            let px = (layout.width * scale).ceil() as i32;
            let left = match windows10_tray_left(self.taskbar) {
                Some(tray) => (tray - px).max(0),
                None => (LEFT * scale).round() as i32,
            };
            let place = RECT { left, top: 0, right: left + px, bottom: height };
            let quiet = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            if self.placed != place {
                let (x, w) = (place.left, place.right - place.left);
                SetWindowPos(self.hwnd, Some(HWND_TOP), x, 0, w, height, quiet | SWP_SHOWWINDOW)?;
                self.placed = place;
            } else if GetWindow(self.taskbar, GW_CHILD).ok() != Some(self.hwnd) {
                // Stay above the taskbar's own content, which Explorer may bring forward.
                let keep = quiet | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), 0, 0, 0, 0, keep);
            }

            let fits = |c: &Canvas| c.size == (px, height) && c.dpi == dpi;
            if !self.canvas.as_ref().is_some_and(fits) {
                self.canvas = None;
                self.canvas = Some(Canvas::new(&self.pen.factory, (px, height), dpi)?);
            }
            let canvas = self.canvas.as_ref().unwrap();
            let hover = HOVER.load(Ordering::Relaxed);
            if let Err(e) = self.pen.paint(&canvas.target, &layout, h, hover) {
                self.canvas = None;
                return Err(e);
            }
            let size = SIZE { cx: px, cy: height };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&size),
                Some(canvas.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

/// Where the tray area starts, in taskbar coordinates, on Windows 10 only. There the left end
/// belongs to the Start button and the pinned apps, so the strip goes beside the tray instead.
/// The Windows 11 taskbar is recognised by its XAML host window.
unsafe fn windows10_tray_left(taskbar: HWND) -> Option<i32> {
    let xaml = w!("Windows.UI.Composition.DesktopWindowContentBridge");
    if FindWindowExW(Some(taskbar), None, xaml, None).is_ok() {
        return None;
    }
    let tray = FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None).ok()?;
    let (mut bar, mut area) = (RECT::default(), RECT::default());
    GetWindowRect(taskbar, &mut bar).ok()?;
    GetWindowRect(tray, &mut area).ok()?;
    Some(area.left - bar.left)
}

impl Drop for Strip {
    fn drop(&mut self) {
        self.canvas = None;
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// A 32-bit bitmap in a memory DC, with a Direct2D target drawing into it.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: (i32, i32),
    dpi: f32,
    target: ID2D1DCRenderTarget,
}

impl Canvas {
    unsafe fn new(factory: &ID2D1Factory1, size: (i32, i32), dpi: f32) -> Result<Self> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let target = factory.CreateDCRenderTarget(&props)?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0,
                biHeight: -size.1, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e);
            }
        };
        let old = SelectObject(dc, bitmap.into());
        let canvas = Self { dc, bitmap, old, size, dpi, target };
        let all = RECT { left: 0, top: 0, right: size.0, bottom: size.1 };
        canvas.target.BindDC(dc, &all)?;
        Ok(canvas)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Positions and text of one frame.
struct Layout {
    width: f32,
    weather: Option<(IDWriteTextLayout, IDWriteTextLayout, IDWriteTextLayout)>,
    /// x of the lines between weather, meters and Claude's limits.
    dividers: Vec<f32>,
    /// x, reading, its text, label.
    meters: Vec<(f32, Option<f32>, IDWriteTextLayout, IDWriteTextLayout)>,
}

struct Pen {
    factory: ID2D1Factory1,
    dw: IDWriteFactory,
    icon: IDWriteTextFormat,
    big: IDWriteTextFormat,
    small: IDWriteTextFormat,
    round: ID2D1StrokeStyle,
    /// Room for "100%", so the strip does not change width as numbers change.
    value_width: f32,
}

impl Pen {
    fn new() -> Result<Self> {
        unsafe {
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |family: PCWSTR, size: f32, weight| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let caps = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                ..Default::default()
            };
            let round = ID2D1Factory::CreateStrokeStyle(&factory, &caps, None)?;
            let ui = w!("Segoe UI Variable Text");
            let mut pen = Self {
                icon: format(w!("Segoe UI Emoji"), 17.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                big: format(ui, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
                small: format(ui, 11.5, DWRITE_FONT_WEIGHT_NORMAL)?,
                factory,
                dw,
                round: round.cast()?,
                value_width: 0.0,
            };
            pen.value_width = metrics(&pen.text("100%", &pen.big)?)?.0;
            Ok(pen)
        }
    }

    fn text(&self, s: &str, format: &IDWriteTextFormat) -> Result<IDWriteTextLayout> {
        let s: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&s, format, 600.0, 100.0) }
    }

    fn layout(
        &self,
        rows: &[Row; 3],
        usage: &[Usage],
        weather: Option<Weather>,
    ) -> Result<Layout> {
        let mut x = PAD;
        let mut out = Layout { width: 0.0, weather: None, dividers: Vec::new(), meters: Vec::new() };
        if let Some(w) = weather {
            let (icon, words) = weather::describe(w.code, w.day);
            let unit = if w.fahrenheit { 'F' } else { 'C' };
            // + 0.0 turns -0 into 0.
            let temperature = format!("{:.0}°{unit}", w.temperature.round() + 0.0);
            let temperature = self.text(&temperature, &self.big)?;
            let words = self.text(words, &self.small)?;
            let text = metrics(&temperature)?.0.max(metrics(&words)?.0);
            out.weather = Some((self.text(icon, &self.icon)?, temperature, words));
            x += ICON + 6.0 + text + GAP;
            out.dividers.push(x - GAP / 2.0);
        }
        let system = rows.iter().map(|r| (r.label, r.value));
        let claude = usage.iter().map(|u| (u.label, Some(u.used)));
        for (i, (label, reading)) in system.chain(claude).enumerate() {
            if i == rows.len() {
                out.dividers.push(x - GAP / 2.0);
            }
            let value = reading.map_or("–".into(), |v| format!("{v:.0}%"));
            let value = self.text(&value, &self.big)?;
            let label = self.text(label, &self.small)?;
            let text = metrics(&label)?.0.max(self.value_width);
            out.meters.push((x, reading, value, label));
            x += RING * 2.0 + BESIDE_RING + text + GAP;
        }
        out.width = x - GAP + PAD;
        Ok(out)
    }

    unsafe fn paint(
        &self,
        t: &ID2D1DCRenderTarget,
        l: &Layout,
        h: f32,
        hover: bool,
    ) -> Result<()> {
        t.BeginDraw();
        t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        // Almost clear, not fully: a pixel with no alpha at all lets clicks fall through.
        t.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 / 255.0 }));
        let drawn = self.content(t, l, h, hover);
        t.EndDraw(None, None).and(drawn)
    }

    unsafe fn content(
        &self,
        t: &ID2D1DCRenderTarget,
        l: &Layout,
        h: f32,
        hover: bool,
    ) -> Result<()> {
        let brush = |rgb: u32, a: f32| t.CreateSolidColorBrush(&color(rgb, a), None);
        let cy = h / 2.0;
        if hover {
            let rect = D2D_RECT_F { left: 2.0, top: 4.0, right: l.width - 2.0, bottom: h - 4.0 };
            let shape = D2D1_ROUNDED_RECT { rect, radiusX: 5.0, radiusY: 5.0 };
            t.FillRoundedRectangle(&shape, &brush(0xffffff, 0.08)?);
        }
        let (text, muted) = (brush(TEXT, 1.0)?, brush(MUTED, 1.0)?);
        if let Some((icon, temperature, words)) = &l.weather {
            let at = Vector2 { X: PAD, Y: cy - metrics(icon)?.1 / 2.0 };
            t.DrawTextLayout(at, icon, &text, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            two_lines(t, PAD + ICON + 6.0, cy, (temperature, &text), (words, &muted))?;
        }
        for &x in &l.dividers {
            let line = brush(0xffffff, 0.16)?;
            let (top, bottom) = (Vector2 { X: x, Y: cy - 11.0 }, Vector2 { X: x, Y: cy + 11.0 });
            t.DrawLine(top, bottom, &line, 1.0, None);
        }
        for (x, reading, value, label) in &l.meters {
            let hot = reading.is_some_and(|v| v >= HOT_FROM);
            let accent = if hot { HOT } else { ACCENT };
            self.ring(t, Vector2 { X: x + RING, Y: cy }, *reading, accent)?;
            let number = brush(if hot { HOT } else { TEXT }, 1.0)?;
            two_lines(t, x + RING * 2.0 + BESIDE_RING, cy, (value, &number), (label, &muted))?;
        }
        Ok(())
    }

    /// A ring that fills clockwise from the top.
    unsafe fn ring(&self, t: &ID2D1DCRenderTarget, c: Vector2, value: Option<f32>, rgb: u32) -> Result<()> {
        let circle = D2D1_ELLIPSE { point: c, radiusX: RING, radiusY: RING };
        let track = t.CreateSolidColorBrush(&color(0xffffff, 0.16), None)?;
        t.DrawEllipse(&circle, &track, STROKE, None);
        let Some(v) = value.map(|v| v.clamp(0.0, 100.0)) else { return Ok(()) };
        let fill = t.CreateSolidColorBrush(&color(rgb, 1.0), None)?;
        if v >= 99.5 {
            t.DrawEllipse(&circle, &fill, STROKE, None);
            return Ok(());
        }
        // Even 0% shows a dot, so an idle GPU still reads as "measured".
        let angle = (v / 100.0 * TAU).max(0.02);
        let start = Vector2 { X: c.X, Y: c.Y - RING };
        let end = Vector2 { X: c.X + RING * angle.sin(), Y: c.Y - RING * angle.cos() };
        let path = self.factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F { width: RING, height: RING },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if v > 50.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        t.DrawGeometry(&path, &fill, STROKE, &self.round);
        Ok(())
    }
}

/// Two lines of text centred on `cy`, the second tucked close under the first.
unsafe fn two_lines(
    t: &ID2D1DCRenderTarget,
    x: f32,
    cy: f32,
    top: (&IDWriteTextLayout, &ID2D1SolidColorBrush),
    bottom: (&IDWriteTextLayout, &ID2D1SolidColorBrush),
) -> Result<()> {
    const TUCK: f32 = 3.0;
    let (h1, h2) = (metrics(top.0)?.1, metrics(bottom.0)?.1);
    let y = cy - (h1 + h2 - TUCK) / 2.0;
    t.DrawTextLayout(Vector2 { X: x, Y: y }, top.0, top.1, D2D1_DRAW_TEXT_OPTIONS_NONE);
    let below = Vector2 { X: x, Y: y + h1 - TUCK };
    t.DrawTextLayout(below, bottom.0, bottom.1, D2D1_DRAW_TEXT_OPTIONS_NONE);
    Ok(())
}

/// (width, height) of laid-out text.
fn metrics(layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { layout.GetMetrics(&mut m)? };
    Ok((m.widthIncludingTrailingWhitespace, m.height))
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let c = |shift: u32| (rgb >> shift & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a }
}

fn pack(p: POINT) -> LPARAM {
    LPARAM((p.x as u16 as isize) | (p.y as u16 as isize) << 16)
}

extern "system" fn strip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Never touches the app state: it only posts to the main window.
    unsafe {
        let main = HWND(MAIN.load(Ordering::Relaxed) as _);
        let post = |message: u32, lp: LPARAM| {
            let _ = PostMessageW(Some(main), message, WPARAM(0), lp);
        };
        match msg {
            WM_MOUSEMOVE => {
                if !HOVER.swap(true, Ordering::Relaxed) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                    post(WM_STRIP_REDRAW, LPARAM(0));
                }
            }
            WM_MOUSELEAVE => {
                HOVER.store(false, Ordering::Relaxed);
                post(WM_STRIP_REDRAW, LPARAM(0));
            }
            WM_LBUTTONUP => {
                // The panel opens centred above the strip.
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                post(WM_STRIP_CLICK, pack(POINT { x: (r.left + r.right) / 2, y: r.top }));
            }
            WM_RBUTTONUP => {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                post(WM_STRIP_MENU, pack(at));
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DESTROY => {
                HOVER.store(false, Ordering::Relaxed);
                post(WM_STRIP_GONE, LPARAM(hwnd.0 as isize));
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
