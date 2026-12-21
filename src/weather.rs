//! Weather for the taskbar strip. Where: Windows' location service, asked now and then and
//! remembered in the registry. What: Open-Meteo, which needs no key and no account.
//! All of it runs on its own thread; the window only reads the latest result.
use crate::settings;
use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Devices::Geolocation::Geolocator;
use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Copy, PartialEq)]
pub struct Weather {
    pub temperature: f32,
    pub code: u32,
    pub day: bool,
    pub fahrenheit: bool,
}

const EVERY: Duration = Duration::from_secs(15 * 60);
const RETRY: Duration = Duration::from_secs(2 * 60);
const RELOCATE: Duration = Duration::from_secs(3 * 60 * 60);

static NOW: Mutex<Option<Weather>> = Mutex::new(None);
/// Set to wake the thread early (the unit was changed).
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub fn now() -> Option<Weather> {
    NOW.lock().ok().and_then(|now| *now)
}

pub fn refresh() {
    if let Ok(mut wake) = WAKE.0.lock() {
        *wake = true;
        WAKE.1.notify_one();
    }
}

/// Starts the weather thread; it posts `message` to `hwnd` after each new reading.
pub fn start(hwnd: HWND, message: u32) {
    let target = hwnd.0 as isize;
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut located: Option<Instant> = None;
        loop {
            if located.is_none_or(|at| at.elapsed() > RELOCATE) {
                if let Some(place) = locate() {
                    settings::set_location(place);
                }
                located = Some(Instant::now());
            }
            let fresh = settings::location().and_then(|place| fetch(place, settings::fahrenheit()));
            if let (Some(weather), Ok(mut now)) = (fresh, NOW.lock()) {
                *now = Some(weather);
            }
            let _ = unsafe { PostMessageW(Some(HWND(target as _)), message, WPARAM(0), LPARAM(0)) };

            let wait = if fresh.is_some() { EVERY } else { RETRY };
            let Ok(wake) = WAKE.0.lock() else { return };
            let mut wake = match WAKE.1.wait_timeout_while(wake, wait, |woken| !*woken) {
                Ok((wake, _)) => wake,
                Err(poisoned) => poisoned.into_inner().0,
            };
            *wake = false;
        }
    });
}

/// Where this PC is, from Windows' location service. None when it is off or has no fix.
fn locate() -> Option<(f64, f64)> {
    let hour = TimeSpan { Duration: 60 * 60 * 10_000_000 };
    let patience = TimeSpan { Duration: 15 * 10_000_000 };
    let position = Geolocator::new()
        .ok()?
        .GetGeopositionAsyncWithAgeAndTimeout(hour, patience)
        .ok()?
        .join()
        .ok()?
        .Coordinate()
        .ok()?
        .Point()
        .ok()?
        .Position()
        .ok()?;
    Some((position.Latitude, position.Longitude))
}

fn fetch((lat, lon): (f64, f64), fahrenheit: bool) -> Option<Weather> {
    let unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let path = format!(
        "/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
         &current=temperature_2m,weather_code,is_day&temperature_unit={unit}&timezone=auto"
    );
    let body = get(w!("api.open-meteo.com"), &path)?;
    // "current_units" comes first and has the same names, so start at "current":{.
    let current = &body[body.find("\"current\":{")?..];
    Some(Weather {
        temperature: number(current, "temperature_2m")? as f32,
        code: number(current, "weather_code")? as u32,
        day: number(current, "is_day").unwrap_or(1.0) != 0.0,
        fahrenheit,
    })
}

/// The number after "key": in a flat JSON object.
fn number(json: &str, key: &str) -> Option<f64> {
    let start = json.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = json[start..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+')))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// HTTPS GET with WinHTTP (part of Windows, uses its proxy settings).
fn get(host: PCWSTR, path: &str) -> Option<String> {
    unsafe {
        let session = Handle(WinHttpOpen(
            w!("Vitals"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return None;
        }
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000).ok()?;
        let connect = Handle(WinHttpConnect(session.0, host, INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connect.0.is_null() {
            return None;
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return None;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read)
                .ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > 64 * 1024 {
                return None;
            }
        }
        String::from_utf8(body).ok()
    }
}

/// Emoji and words for a WMO weather code, as Open-Meteo reports it.
pub fn describe(code: u32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 => (if day { "\u{2600}\u{fe0f}" } else { "\u{1f319}" }, "Clear"),
        1 => (if day { "\u{1f324}\u{fe0f}" } else { "\u{1f319}" }, "Mostly clear"),
        2 => (if day { "\u{26c5}" } else { "\u{2601}\u{fe0f}" }, "Partly cloudy"),
        3 => ("\u{2601}\u{fe0f}", "Cloudy"),
        45 | 48 => ("\u{1f32b}\u{fe0f}", "Fog"),
        51 | 53 | 55 => ("\u{1f326}\u{fe0f}", "Drizzle"),
        56 | 57 | 66 | 67 => ("\u{1f327}\u{fe0f}", "Freezing rain"),
        61 | 63 | 65 => ("\u{1f327}\u{fe0f}", "Rain"),
        71 | 73 | 75 | 77 => ("\u{1f328}\u{fe0f}", "Snow"),
        80..=82 => (if day { "\u{1f326}\u{fe0f}" } else { "\u{1f327}\u{fe0f}" }, "Showers"),
        85 | 86 => ("\u{1f328}\u{fe0f}", "Snow showers"),
        95..=99 => ("\u{26c8}\u{fe0f}", "Thunderstorm"),
        _ => ("\u{1f321}\u{fe0f}", "Weather"),
    }
}
