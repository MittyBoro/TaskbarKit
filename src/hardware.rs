use crate::widgets::{Field, Metric, Preferences};
use std::{
    ffi::{CStr, c_void},
    io::Read,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, FreeLibrary, GetLastError, HMODULE, HWND,
        },
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Power::{CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation},
            SystemInformation::{
                GetPhysicallyInstalledSystemMemory, GlobalMemoryStatusEx, MEMORYSTATUSEX,
            },
            Threading::{
                ALL_PROCESSOR_GROUPS, CREATE_NO_WINDOW, CreateMutexW, GetActiveProcessorCount,
                GetSystemTimes,
            },
        },
        UI::{
            Shell::{CSIDL_PROGRAM_FILES, SHGetFolderPathW, ShellExecuteW},
            WindowsAndMessaging::{
                FindWindowW, GetWindowThreadProcessId, PostMessageW, SW_HIDE, WM_APP,
            },
        },
    },
    core::w,
};

pub const CPU_SAMPLE: u32 = WM_APP + 3;
const GIB: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gpu {
    pub clock_mhz: Option<u32>,
    pub load: Option<u8>,
    pub temperature: Option<i32>,
    pub memory: Option<Usage>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sensors {
    pub cpu_clock_mhz: Option<u32>,
    pub cpu_load: Option<u8>,
    pub gpu: Gpu,
    pub ram: Option<Usage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    used_percent: Option<u8>,
    used_tenths: u64,
    capacity: Option<u64>,
}

impl Usage {
    fn new(used: u64, capacity: Option<u64>, usable: u64) -> Self {
        Self {
            used_percent: (usable > 0 && used <= usable)
                .then(|| (100.0 * used as f64 / usable as f64).round() as u8),
            used_tenths: (used as f64 * 10.0 / GIB as f64).round() as u64,
            capacity,
        }
    }
}

fn gib_label(tenths: u64) -> String {
    if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        format!("{},{}", tenths / 10, tenths % 10)
    }
}

pub fn memory_label(sample: Option<Usage>) -> String {
    let Some(sample) = sample else {
        return "—".into();
    };
    let capacity = sample.capacity.map_or_else(
        || "—".into(),
        |n| {
            let gib = n as f64 / GIB as f64;
            // The driver can reserve a few MiB of a board's nominal capacity.
            if gib >= 1.0 && (gib - gib.round()).abs() < 0.1 {
                format!("{gib:.0}")
            } else {
                gib_label((gib * 10.0).round() as u64)
            }
        },
    );
    format!("{}/{capacity} ГБ", gib_label(sample.used_tenths))
}

pub fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

impl Sensors {
    pub fn processor_column(self, metric: Metric, cpu_temp: Option<i32>) -> [String; 2] {
        match metric {
            Metric::Temperature => [degrees(cpu_temp), degrees(self.gpu.temperature)],
            Metric::Load => [percent(self.cpu_load), percent(self.gpu.load)],
            Metric::Clock => [self.cpu_clock_mhz, self.gpu.clock_mhz].map(|mhz| {
                mhz.map_or_else(
                    || "—".into(),
                    |n| format!("{:.2} ГГц", n as f64 / 1000.0).replace('.', ","),
                )
            }),
        }
    }

    pub fn memory_rows(self, prefs: Preferences) -> [String; 2] {
        let label = |field, usage: Option<Usage>| match prefs.key(field) {
            "percent" => percent(usage.and_then(|sample| sample.used_percent)),
            "used-gb" => usage.map_or_else(
                || "—".into(),
                |sample| format!("{} ГБ", gib_label(sample.used_tenths)),
            ),
            _ => memory_label(usage),
        };
        [
            label(Field::RamDisplay, self.ram),
            label(Field::VramDisplay, self.gpu.memory),
        ]
    }
}

fn cpu_clock_mhz(cores: &mut [PROCESSOR_POWER_INFORMATION]) -> Option<u32> {
    let len = u32::try_from(std::mem::size_of_val(cores)).ok()?;
    if cores.is_empty()
        || unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                null(),
                0,
                cores.as_mut_ptr().cast(),
                len,
            )
        } != 0
    {
        return None;
    }
    let mut total = 0u64;
    let mut count = 0u64;
    for core in cores.iter().filter(|core| core.CurrentMhz > 0) {
        total += u64::from(core.CurrentMhz);
        count += 1;
    }
    total.checked_div(count).map(|mhz| mhz as u32)
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    total: u64,
}

impl CpuTimes {
    fn read() -> Option<Self> {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        let ticks = |v: FILETIME| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime);
        // GetSystemTimes includes idle ticks in the kernel counter.
        Some(Self {
            idle: ticks(idle),
            total: ticks(kernel).checked_add(ticks(user))?,
        })
    }

    fn load_since(self, previous: Self) -> Option<u8> {
        let total = self.total.checked_sub(previous.total)?;
        let idle = self.idle.checked_sub(previous.idle)?;
        let busy = total.checked_sub(idle)?;
        (total != 0).then(|| (100.0 * busy as f64 / total as f64).round() as u8)
    }
}

fn installed_ram() -> Option<u64> {
    let mut kib = 0;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) } == 0 || kib == 0 {
        return None;
    }
    kib.checked_mul(1024)
}

fn ram_sample(installed: Option<u64>) -> Option<Usage> {
    let mut info = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut info) } == 0 || info.ullTotalPhys == 0 {
        return None;
    }
    // Windows excludes hardware-reserved RAM from ullTotalPhys. Only the denominator uses SMBIOS.
    Some(Usage::new(
        info.ullTotalPhys.checked_sub(info.ullAvailPhys)?,
        installed,
        info.ullTotalPhys,
    ))
}

fn parse_temperature(text: &str) -> Option<i32> {
    let n: f64 = text.replace(',', ".").parse().ok()?;
    (-50.0..=150.0).contains(&n).then(|| n.round() as i32)
}

pub fn degrees(value: Option<i32>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n} °C"))
}

// NVML is supplied by the display driver. Keep it loaded while the adapter is online.
#[repr(C)]
#[derive(Default)]
struct MemoryInfo {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct MemoryInfoV2 {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

type ReadUtilization = unsafe extern "C" fn(Device, *mut Utilization) -> i32;

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
type Device = *mut c_void;
struct Nvml {
    _library: Library,
    utilization: Option<ReadUtilization>,
    clock: Option<unsafe extern "C" fn(Device, u32, *mut u32) -> i32>,
    shutdown: unsafe extern "C" fn() -> i32,
    temperature: unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
    memory: unsafe extern "C" fn(Device, *mut MemoryInfo) -> i32,
    memory_v2: Option<unsafe extern "C" fn(Device, *mut MemoryInfoV2) -> i32>,
    device: Device,
}

impl Nvml {
    fn open() -> Option<Self> {
        unsafe {
            let dll = LoadLibraryExW(w!("nvml.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if dll.is_null() {
                return None;
            }
            let library = Library(dll);
            let symbol = |name: &CStr| GetProcAddress(dll, name.as_ptr().cast());
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(symbol(c"nvmlInit_v2")?);
            let shutdown: unsafe extern "C" fn() -> i32 =
                std::mem::transmute(symbol(c"nvmlShutdown")?);
            let by_index: unsafe extern "C" fn(u32, *mut Device) -> i32 =
                std::mem::transmute(symbol(c"nvmlDeviceGetHandleByIndex_v2")?);
            let temperature = std::mem::transmute::<
                _,
                unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
            >(symbol(c"nvmlDeviceGetTemperature")?);
            let memory = std::mem::transmute::<
                _,
                unsafe extern "C" fn(Device, *mut MemoryInfo) -> i32,
            >(symbol(c"nvmlDeviceGetMemoryInfo")?);
            let memory_v2 = symbol(c"nvmlDeviceGetMemoryInfo_v2").map(|f| {
                std::mem::transmute::<_, unsafe extern "C" fn(Device, *mut MemoryInfoV2) -> i32>(f)
            });
            let utilization = symbol(c"nvmlDeviceGetUtilizationRates")
                .map(|f| std::mem::transmute::<_, ReadUtilization>(f));
            let clock = symbol(c"nvmlDeviceGetClockInfo").map(|f| {
                std::mem::transmute::<_, unsafe extern "C" fn(Device, u32, *mut u32) -> i32>(f)
            });
            if init() != 0 {
                return None;
            }
            let mut device = null_mut();
            if by_index(0, &mut device) != 0 {
                shutdown();
                return None;
            }
            Some(Self {
                _library: library,
                utilization,
                clock,
                shutdown,
                temperature,
                memory,
                memory_v2,
                device,
            })
        }
    }

    fn sample(&self) -> Gpu {
        let mut temperature = 0;

        unsafe {
            let temp_status = (self.temperature)(self.device, 0, &mut temperature);
            Gpu {
                clock_mhz: self.clock.and_then(|read| {
                    let mut mhz = 0;
                    const NVML_CLOCK_GRAPHICS: u32 = 0;
                    (read(self.device, NVML_CLOCK_GRAPHICS, &mut mhz) == 0 && mhz > 0)
                        .then_some(mhz)
                }),
                temperature: (temp_status == 0 && temperature <= 150).then_some(temperature as i32),
                load: self.utilization.and_then(|read| {
                    let mut rates = Utilization::default();
                    (read(self.device, &mut rates) == 0 && rates.gpu <= 100)
                        .then_some(rates.gpu as u8)
                }),
                memory: self.used_memory(),
            }
        }
    }
    fn used_memory(&self) -> Option<Usage> {
        if let Some(read) = self.memory_v2 {
            let mut info = MemoryInfoV2 {
                version: (2 << 24) | size_of::<MemoryInfoV2>() as u32,
                ..Default::default()
            };
            if unsafe { read(self.device, &mut info) } == 0
                && info.total > 0
                && info.used <= info.total
            {
                return Some(Usage::new(info.used, Some(info.total), info.total));
            }
        }
        let mut info = MemoryInfo::default();
        let status = unsafe { (self.memory)(self.device, &mut info) };
        (status == 0 && info.total > 0 && info.used <= info.total)
            .then(|| Usage::new(info.used, Some(info.total), info.total))
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}

pub fn monitor(mut publish: impl FnMut(Sensors) -> bool) {
    let installed = installed_ram();
    let mut previous_cpu = None;
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
    let mut cores = vec![PROCESSOR_POWER_INFORMATION::default(); count];
    let mut driver = None;
    let mut next_retry = Instant::now();
    loop {
        if driver.is_none() && Instant::now() >= next_retry {
            driver = Nvml::open();
            next_retry = Instant::now() + Duration::from_secs(15);
        }
        let gpu = driver.as_ref().map(Nvml::sample).unwrap_or_default();
        if gpu == Gpu::default() {
            driver = None;
        }
        let cpu = CpuTimes::read();
        let cpu_load = cpu
            .zip(previous_cpu)
            .and_then(|(now, last)| now.load_since(last));
        previous_cpu = cpu;
        if !publish(Sensors {
            cpu_clock_mhz: cpu_clock_mhz(&mut cores),
            cpu_load,
            gpu,
            ram: ram_sample(installed),
        }) {
            return;
        }
        thread::sleep(Duration::from_secs(4));
    }
}

fn ryzen_cli() -> Option<PathBuf> {
    let mut buffer = [0; 260];
    unsafe {
        if SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            buffer.as_mut_ptr(),
        ) < 0
        {
            return None;
        }
    }
    let end = buffer.iter().position(|&n| n == 0)?;
    let dir = PathBuf::from(String::from_utf16(&buffer[..end]).ok()?);
    let path = dir.join(r"AMD\RyzenMasterSDK\AMDRyzenMasterCLI\bin-prebuilt\AMDRyzenMasterCLI.exe");
    path.is_file().then_some(path)
}

pub fn request_cpu(owner: HWND) {
    let (Some(cli), Ok(app)) = (ryzen_cli(), std::env::current_exe()) else {
        return;
    };
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let app = wide(app.as_os_str());
    let args = wide(format!("--ryzen-sensor {}", std::process::id()).as_ref());
    let cwd = wide(cli.parent().unwrap().as_os_str());
    unsafe {
        ShellExecuteW(
            owner,
            w!("runas"),
            app.as_ptr(),
            args.as_ptr(),
            cwd.as_ptr(),
            SW_HIDE,
        );
    }
}

fn cpu_from_output(text: &str) -> Option<i32> {
    text.lines().find_map(|line| {
        let before = line
            .trim()
            .strip_prefix("GetCurrentTemperature")?
            .strip_suffix("Celsius")?;
        parse_temperature(before.split_whitespace().last()?)
    })
}

fn read_cpu(cli: &Path) -> Option<i32> {
    let mut child = Command::new(cli)
        .args(["-a", "GetPMTableData"])
        .current_dir(cli.parent()?)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // The full power-management report may exceed the Windows pipe buffer.
    let mut pipe = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).ok()?;
        cpu_from_output(&String::from_utf8_lossy(&bytes))
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(8) => {
                thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok().flatten()
}

pub fn cpu_helper(parent: u32) {
    let Some(cli) = ryzen_cli() else { return };
    let find_parent = || unsafe {
        let window = FindWindowW(w!("TaskbarKit.TaskbarStrip"), null());
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        (!window.is_null() && pid == parent).then_some(window)
    };
    let Some(owner) = find_parent() else { return };
    let name: Vec<_> = format!("Local\\TaskbarKit.CpuSensor.{parent}\0")
        .encode_utf16()
        .collect();
    unsafe {
        let guard = CreateMutexW(null(), 0, name.as_ptr());
        if guard.is_null() {
            return;
        }
        if GetLastError() != ERROR_ALREADY_EXISTS {
            while find_parent() == Some(owner) {
                let value = read_cpu(&cli);
                if find_parent() != Some(owner) {
                    break;
                }
                PostMessageW(
                    owner,
                    CPU_SAMPLE,
                    value.is_some() as usize,
                    value.unwrap_or_default() as isize,
                );
                thread::sleep(Duration::from_secs(4));
            }
        }
        CloseHandle(guard);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats_used_and_installed_separately() {
        let usable = 614 * GIB / 10;
        let available = 325 * GIB / 10;
        assert_eq!(
            memory_label(Some(Usage::new(usable - available, Some(64 * GIB), usable))),
            "28,9/64 ГБ"
        );
        assert_eq!(
            memory_label(Some(Usage::new(3 * GIB, Some(16303 << 20), 16303 << 20))),
            "3/16 ГБ"
        );
        assert_eq!(memory_label(Some(Usage::new(0, None, 0))), "0/— ГБ");
        assert_eq!(memory_label(None), "—");
    }
    #[test]
    fn hardware_rows_use_independent_formats() {
        let sensors = Sensors {
            cpu_load: Some(23),
            cpu_clock_mhz: Some(4620),
            gpu: Gpu {
                load: Some(8),
                clock_mhz: Some(1350),
                memory: Some(Usage::new(GIB, Some(16 * GIB), 16 * GIB)),
                ..Default::default()
            },
            ram: Some(Usage::new(30 * GIB, Some(64 * GIB), 60 * GIB)),
        };
        let mut prefs = Preferences::default();
        assert_eq!(sensors.processor_column(Metric::Load, None), ["23%", "8%"]);
        assert_eq!(sensors.memory_rows(prefs), ["30/64 ГБ", "1/16 ГБ"]);
        prefs.set(Field::RamDisplay, 1);
        assert_eq!(
            sensors.processor_column(Metric::Temperature, Some(51)),
            ["51 °C", "—"]
        );
        assert_eq!(sensors.memory_rows(prefs), ["50%", "1/16 ГБ"]);
        prefs.set(Field::VramDisplay, 1);
        assert_eq!(
            sensors.processor_column(Metric::Clock, None),
            ["4,62 ГГц", "1,35 ГГц"]
        );
        assert_eq!(sensors.memory_rows(prefs), ["50%", "6%"]);
        assert_eq!(
            Sensors::default().processor_column(Metric::Clock, None),
            ["—", "—"]
        );
        assert_eq!(Sensors::default().memory_rows(prefs), ["—", "—"]);
    }

    #[test]
    fn used_memory_format_is_independent_of_capacity_and_other_row() {
        let sensors = Sensors {
            ram: Some(Usage::new(251 * GIB / 10, None, 60 * GIB)),
            gpu: Gpu {
                memory: Some(Usage::new(26 * GIB / 10, Some(16 * GIB), 16 * GIB)),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut prefs = Preferences::default();
        prefs.set(Field::VramDisplay, 2);
        assert_eq!(sensors.memory_rows(prefs), ["25,1/— ГБ", "2,6 ГБ"]);
        prefs.set(Field::RamDisplay, 2);
        assert_eq!(sensors.memory_rows(prefs), ["25,1 ГБ", "2,6 ГБ"]);
        assert_eq!(Sensors::default().memory_rows(prefs), ["—", "—"]);
    }

    #[test]
    fn cpu_load_uses_busy_delta_and_handles_invalid_samples() {
        let previous = CpuTimes {
            idle: 20,
            total: 100,
        };
        let load = |idle, total| CpuTimes { idle, total }.load_since(previous);
        assert_eq!(load(95, 200), Some(25));
        assert_eq!(load(120, 200), Some(0));
        assert_eq!(load(20, 200), Some(100));
        assert_eq!(load(20, 100), None);
        assert_eq!(load(0, 0), None);
        assert_eq!(load(121, 200), None);
    }
    #[test]
    fn amd_reports_celsius_only_on_success() {
        assert_eq!(
            cpu_from_output("cHTC Limit: 95 Celsius\nGetCurrentTemperature .... 58.73 Celsius\n"),
            Some(59)
        );
        assert_eq!(cpu_from_output("GetCurrentTemperature .... error"), None);
    }
}
