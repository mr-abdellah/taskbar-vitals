//! Settings, kept in HKCU\Software\Vitals.
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE, LOCALE_RETURN_NUMBER};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};

const KEY: PCWSTR = w!("Software\\Vitals");

fn get(name: &str) -> Option<u32> {
    let (mut value, mut len) = (0u32, 4u32);
    let name = HSTRING::from(name);
    let data = Some((&raw mut value).cast());
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, KEY, &name, RRF_RT_REG_DWORD, None, data, Some(&mut len))
    };
    found.is_ok().then_some(value)
}

fn set(name: &str, value: u32) {
    let name = HSTRING::from(name);
    let data = Some((&raw const value).cast());
    let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, KEY, &name, REG_DWORD.0, data, 4) };
}

/// 0 = like Windows (its measurement system), 1 = °C, 2 = °F.
pub fn units() -> u32 {
    get("Units").unwrap_or(0)
}

pub fn set_units(units: u32) {
    set("Units", units);
}

pub fn fahrenheit() -> bool {
    match units() {
        1 => false,
        2 => true,
        _ => windows_uses_us_units(),
    }
}

fn windows_uses_us_units() -> bool {
    // With LOCALE_RETURN_NUMBER the answer is a number in the buffer: 0 metric, 1 US.
    let mut buffer = [0u16; 2];
    let len = unsafe {
        GetLocaleInfoEx(PCWSTR::null(), LOCALE_IMEASURE | LOCALE_RETURN_NUMBER, Some(&mut buffer))
    };
    len > 0 && buffer[0] == 1
}

/// The tray icon is optional now that the taskbar strip shows the same numbers.
pub fn tray() -> bool {
    get("Tray") == Some(1)
}

pub fn set_tray(on: bool) {
    set("Tray", on as u32);
}

/// Last known place, as Windows' location service reported it (about 1 km precise).
pub fn location() -> Option<(f64, f64)> {
    let mut buffer = [0u16; 64];
    let mut len = (buffer.len() * 2) as u32;
    let data = Some(buffer.as_mut_ptr().cast());
    let name = w!("Location");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_SZ, None, data, Some(&mut len)) }
        .ok()
        .ok()?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..end]);
    let (lat, lon) = text.split_once(',')?;
    Some((lat.trim().parse().ok()?, lon.trim().parse().ok()?))
}

pub fn set_location((lat, lon): (f64, f64)) {
    let value = HSTRING::from(format!("{lat:.2},{lon:.2}"));
    let bytes = (value.len() as u32 + 1) * 2;
    let data = Some(value.as_ptr().cast());
    let name = w!("Location");
    let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_SZ.0, data, bytes) };
}
