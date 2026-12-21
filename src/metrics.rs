//! CPU and RAM come from Win32, GPU from NVIDIA's NVML (nvml.dll ships with the driver).
use std::ffi::c_void;
use windows::core::{s, w, PCSTR};
use windows::Win32::Foundation::{FILETIME, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}

impl Memory {
    pub fn percent(self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used as f64 / self.total as f64 * 100.0) as f32
        }
    }
}

#[derive(Clone, Copy)]
pub struct Gpu {
    pub load: f32,
    pub memory: Memory,
    pub celsius: Option<u32>,
}

/// Share of time the CPU was busy between two GetSystemTimes readings.
#[derive(Default)]
pub struct Cpu {
    last: Option<(u64, u64)>, // (idle, total)
}

impl Cpu {
    pub fn sample(&mut self) -> f32 {
        let (mut idle, mut kernel, mut user) = Default::default();
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return 0.0;
        }
        let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        // Kernel time already includes idle time.
        let now = (ticks(idle), ticks(kernel) + ticks(user));
        let Some(last) = self.last.replace(now) else {
            return 0.0;
        };
        let total = now.1.saturating_sub(last.1);
        if total == 0 {
            return 0.0;
        }
        let idle = now.0.saturating_sub(last.0).min(total);
        ((total - idle) as f64 / total as f64 * 100.0) as f32
    }
}

pub fn ram() -> Memory {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    Memory {
        used: m.ullTotalPhys - m.ullAvailPhys,
        total: m.ullTotalPhys,
    }
}

type Device = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default)]
struct NvmlMemoryV2 {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

pub struct Nvml {
    device: Device,
    utilization: unsafe extern "C" fn(Device, *mut NvmlUtilization) -> i32,
    memory: unsafe extern "C" fn(Device, *mut NvmlMemoryV2) -> i32,
    temperature: unsafe extern "C" fn(Device, i32, *mut u32) -> i32,
}

impl Nvml {
    /// None when there is no NVIDIA driver or no GPU.
    pub fn open() -> Option<Self> {
        unsafe {
            let dll = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let init: unsafe extern "C" fn() -> i32 = symbol(dll, s!("nvmlInit_v2"))?;
            let by_index: unsafe extern "C" fn(u32, *mut Device) -> i32 =
                symbol(dll, s!("nvmlDeviceGetHandleByIndex_v2"))?;
            if init() != 0 {
                return None;
            }
            let mut device = std::ptr::null_mut();
            if by_index(0, &mut device) != 0 {
                return None;
            }
            Some(Self {
                device,
                utilization: symbol(dll, s!("nvmlDeviceGetUtilizationRates"))?,
                memory: symbol(dll, s!("nvmlDeviceGetMemoryInfo_v2"))?,
                temperature: symbol(dll, s!("nvmlDeviceGetTemperature"))?,
            })
        }
    }

    pub fn sample(&self) -> Option<Gpu> {
        let mut util = NvmlUtilization::default();
        let mut mem = NvmlMemoryV2 {
            version: size_of::<NvmlMemoryV2>() as u32 | 2 << 24,
            ..Default::default()
        };
        let mut celsius = 0;
        unsafe {
            if (self.utilization)(self.device, &mut util) != 0
                || (self.memory)(self.device, &mut mem) != 0
            {
                return None;
            }
            let has_temp = (self.temperature)(self.device, 0, &mut celsius) == 0;
            Some(Gpu {
                load: util.gpu as f32,
                memory: Memory {
                    used: mem.used,
                    total: mem.total,
                },
                celsius: has_temp.then_some(celsius),
            })
        }
    }
}

/// Safety: `F` must be the function pointer type of the exported symbol.
unsafe fn symbol<F: Copy>(dll: HMODULE, name: PCSTR) -> Option<F> {
    let f = GetProcAddress(dll, name)?;
    assert_eq!(size_of::<F>(), size_of_val(&f));
    Some(std::mem::transmute_copy(&f))
}
