#![windows_subsystem = "windows"]
//! Vitals: CPU, RAM, GPU and Claude Code usage plus the weather, inside the left end of the taskbar.
//! Click the strip for 60-second graphs, right-click it for options.
//! An optional tray icon shows the same numbers.

mod autostart;
mod claude;
mod metrics;
mod settings;
mod strip;
mod tray;
mod ui;
mod weather;

use claude::{Claude, Usage};
use metrics::{Cpu, Memory, Nvml};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use strip::{Strip, WM_STRIP_CLICK, WM_STRIP_GONE, WM_STRIP_MENU, WM_STRIP_REDRAW};
use tray::Tray;
use ui::{Painter, Row, WIDTH};
use windows::core::{w, Result, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{NINF_KEY, NIN_SELECT};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("VitalsWindow");
const TICK: usize = 1;
/// Seconds between attempts to reach the GPU after a failure (a driver update, say).
const GPU_RETRY: u32 = 30;
/// Space between the panel and the screen edge or taskbar.
const MARGIN: f32 = 12.0;

const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second start of the program.
const WM_OPEN: u32 = WM_APP + 2;
/// A new weather reading (or a failed attempt) is in.
const WM_WEATHER: u32 = WM_APP + 3;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

const MENU_AUTOSTART: usize = 1;
const MENU_CLOSE: usize = 2;
const MENU_CELSIUS: usize = 3;
const MENU_FAHRENHEIT: usize = 4;
const MENU_TRAY: usize = 5;

struct App {
    instance: HINSTANCE,
    cpu: Cpu,
    nvml: Option<Nvml>,
    gpu_wait: u32,
    rows: [Row; 3],
    claude: Claude,
    usage: Vec<Usage>,
    painter: Painter,
    tray: Tray,
    tray_on: bool,
    strip: Option<Strip>,
    hidden_at: Option<Instant>,
}

// Only ever borrowed for a moment: never across a call that can send window messages
// to this thread's windows (the strip's own window procedure never borrows it).
thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn tick(&mut self) {
        let cpu = self.cpu.sample();
        self.rows[0].push(Some(cpu), String::new());

        let ram = metrics::ram();
        self.rows[1].push(Some(ram.percent()), gigabytes(ram));

        if self.nvml.is_none() {
            self.gpu_wait = self.gpu_wait.saturating_sub(1);
            if self.gpu_wait == 0 {
                self.nvml = Nvml::open();
                self.gpu_wait = GPU_RETRY;
            }
        }
        match self.nvml.as_ref().and_then(Nvml::sample) {
            Some(gpu) => {
                let mut detail = gigabytes(gpu.memory);
                if let Some(c) = gpu.celsius {
                    detail += &format!("  ·  {c}°C");
                }
                self.rows[2].push(Some(gpu.load), detail);
            }
            None => {
                self.nvml = None;
                self.rows[2].push(None, "not available".into());
            }
        }
        self.usage = self.claude.sample();
        if self.tray_on {
            self.tray.update(&self.rows, &self.usage);
        }
        self.draw_strip();
    }

    /// Draws the strip, first putting it (back) on the taskbar if needed.
    fn draw_strip(&mut self) {
        if self.strip.as_ref().is_some_and(|s| !s.alive()) {
            self.strip = None;
        }
        if self.strip.is_none() {
            self.strip = Strip::new(self.instance);
        }
        if let Some(strip) = &mut self.strip {
            let _ = strip.draw(&self.rows, &self.usage, weather::now());
        }
    }
}

fn gigabytes(m: Memory) -> String {
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    format!("{:.1} / {:.0} GB", gb(m.used), gb(m.total))
}

fn main() -> Result<()> {
    unsafe {
        // Started twice: open the panel of the running one instead.
        if let Ok(other) = FindWindowW(CLASS, None) {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = PostMessageW(Some(other), WM_OPEN, WPARAM(0), LPARAM(0));
            return Ok(());
        }
        dark_menus();
        // Explorer announces itself with this after a restart.
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Vitals"),
            WS_POPUP,
            0,
            0,
            WIDTH as i32,
            ui::height(0) as i32,
            None,
            None,
            Some(instance),
            None,
        )?;
        let set = |attribute, value: u32| {
            let _ = DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), 4);
        };
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        set(DWMWA_BORDER_COLOR, 0x0038302c); // 0x00BBGGRR

        strip::register(instance, hwnd)?;
        weather::start(hwnd, WM_WEATHER);

        let mut app = App {
            instance,
            cpu: Cpu::default(),
            nvml: Nvml::open(),
            gpu_wait: GPU_RETRY,
            rows: [Row::new("CPU"), Row::new("RAM"), Row::new("GPU")],
            claude: Claude::default(),
            usage: Vec::new(),
            painter: Painter::new()?,
            tray: Tray::new(hwnd, WM_TRAY),
            tray_on: settings::tray(),
            strip: None,
            hidden_at: None,
        };
        // CPU load needs two readings.
        app.cpu.sample();
        std::thread::sleep(Duration::from_millis(120));
        app.tick();
        APP.with(|a| *a.borrow_mut() = Some(app));
        SetTimer(Some(hwnd), TICK, 1000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn unpack(lp: LPARAM) -> POINT {
    POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => {
                with_app(App::tick);
                if IsWindowVisible(hwnd).as_bool() {
                    fit(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            WM_PAINT => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let dpi = GetDpiForWindow(hwnd) as f32;
                with_app(|a| {
                    let size = (r.right as u32, r.bottom as u32);
                    a.painter.paint(hwnd, size, dpi, &a.rows, &a.usage)
                });
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE | WM_DPICHANGED => {
                with_app(|a| a.painter.reset());
            }
            WM_TRAY => {
                // Version 4 icons: event in the low word, icon position in wParam.
                let at = POINT { x: wp.0 as i16 as i32, y: (wp.0 >> 16) as i16 as i32 };
                match lp.0 as u32 & 0xffff {
                    NIN_SELECT | NIN_KEYSELECT => toggle(hwnd, at),
                    WM_CONTEXTMENU => menu(hwnd, at),
                    _ => {}
                }
            }
            WM_STRIP_CLICK => toggle(hwnd, unpack(lp)),
            WM_STRIP_MENU => menu(hwnd, unpack(lp)),
            WM_STRIP_REDRAW | WM_WEATHER => {
                with_app(App::draw_strip);
            }
            WM_STRIP_GONE => {
                with_app(|a| {
                    if a.strip.as_ref().is_some_and(|s| s.hwnd.0 as isize == lp.0) {
                        a.strip = None;
                    }
                });
            }
            WM_OPEN => {
                // No icon was clicked: use the corner of the main screen.
                let corner = POINT {
                    x: GetSystemMetrics(SM_CXSCREEN) - 1,
                    y: GetSystemMetrics(SM_CYSCREEN) - 1,
                };
                open(hwnd, corner);
            }
            WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => hide(hwnd),
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => hide(hwnd),
            WM_DESTROY => {
                // Taken out first: dropping the strip destroys its window.
                let strip = with_app(|a| {
                    a.tray.remove();
                    a.strip.take()
                });
                drop(strip);
                PostQuitMessage(0);
            }
            _ if msg == TASKBAR_CREATED.load(Ordering::Relaxed) && msg != 0 => {
                let old = with_app(|a| {
                    a.tray.lost();
                    if a.tray_on {
                        a.tray.update(&a.rows, &a.usage);
                    }
                    a.strip.take()
                });
                drop(old);
                with_app(App::draw_strip);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

/// Opens the panel, unless this click is the one that just closed it.
unsafe fn toggle(hwnd: HWND, at: POINT) {
    // Clicking the icon or strip takes the focus, which has just hidden an open panel.
    // So a click right after hiding means "close".
    let just_hidden = with_app(|a| a.hidden_at)
        .flatten()
        .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if !just_hidden {
        open(hwnd, at);
    }
}

/// Shows the panel centred on `at`, just above the taskbar of that screen.
unsafe fn open(hwnd: HWND, at: POINT) {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
        return;
    }
    let area = info.rcWork;
    // Move there first: the size depends on that screen's scale.
    let quiet = SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = SetWindowPos(hwnd, None, area.left, area.top, 0, 0, quiet | SWP_NOSIZE);
    let dpi = GetDpiForWindow(hwnd) as f32 / 96.0;
    let px = |v: f32| (v * dpi).round() as i32;
    let limits = with_app(|a| a.usage.len()).unwrap_or(0);
    let (width, height, margin) = (px(WIDTH), px(ui::height(limits)), px(MARGIN));
    let x = (at.x - width / 2).min(area.right - margin - width).max(area.left + margin);
    let y = area.bottom - margin - height;
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, width, height, SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = InvalidateRect(Some(hwnd), None, false);
}

/// Grows or shrinks the open panel, bottom edge fixed, when the number of limits changes.
unsafe fn fit(hwnd: HWND) {
    let limits = with_app(|a| a.usage.len()).unwrap_or(0);
    let height = (ui::height(limits) * GetDpiForWindow(hwnd) as f32 / 96.0).round() as i32;
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_ok() && r.bottom - r.top != height {
        let quiet = SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, r.left, r.bottom - height, r.right - r.left, height, quiet);
    }
}

unsafe fn hide(hwnd: HWND) {
    if IsWindowVisible(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_HIDE);
        with_app(|a| a.hidden_at = Some(Instant::now()));
    }
}

unsafe fn menu(hwnd: HWND, at: POINT) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    let fahrenheit = settings::fahrenheit();
    let tray_on = settings::tray();
    let autostart = autostart::enabled();
    let _ = AppendMenuW(menu, MF_STRING | check(!fahrenheit), MENU_CELSIUS, w!("Celsius (°C)"));
    let _ = AppendMenuW(menu, MF_STRING | check(fahrenheit), MENU_FAHRENHEIT, w!("Fahrenheit (°F)"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING | check(tray_on), MENU_TRAY, w!("Tray icon"));
    let _ = AppendMenuW(menu, MF_STRING | check(autostart), MENU_AUTOSTART, w!("Start with Windows"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_CLOSE, w!("Close Vitals"));
    let _ = SetForegroundWindow(hwnd); // otherwise a click elsewhere leaves the menu open
    let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
    let picked = TrackPopupMenu(menu, flags, at.x, at.y, None, hwnd, None);
    let _ = DestroyMenu(menu);
    match picked.0 as usize {
        MENU_AUTOSTART => autostart::set(!autostart),
        MENU_CELSIUS | MENU_FAHRENHEIT => {
            settings::set_units(if picked.0 as usize == MENU_CELSIUS { 1 } else { 2 });
            weather::refresh();
        }
        MENU_TRAY => {
            settings::set_tray(!tray_on);
            with_app(|a| {
                a.tray_on = !tray_on;
                if a.tray_on {
                    a.tray.update(&a.rows, &a.usage);
                } else {
                    a.tray.remove();
                }
            });
        }
        MENU_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

/// Dark right-click menu. Windows has no public switch for this, only uxtheme's
/// unnamed SetPreferredAppMode (135); if it is missing the menu is just light.
unsafe fn dark_menus() {
    const FORCE_DARK: i32 = 2;
    if let Ok(theme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
        if let Some(f) = GetProcAddress(theme, PCSTR(135 as _)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(FORCE_DARK);
        }
    }
}
