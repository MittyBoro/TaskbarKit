use crate::widgets::{Entry, Field};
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
            CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, FreeLibrary, GetLastError, HMODULE,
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
pub const DRIVE_GLYPH: &str = "\u{eda2}";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gpu {
    pub clock_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub memory_temperature: Option<i32>,
    pub load: Option<u8>,
    pub temperature: Option<i32>,
    pub memory: Option<Usage>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sensors {
    pub cpu_clock_mhz: Option<u32>,
    pub cpu_max_mhz: Option<u32>,
    pub cpu_load: Option<u8>,
    pub gpu: Gpu,
    pub ram: Option<Usage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    used_percent: Option<u8>,
    used: DisplaySize,
    capacity: Option<u64>,
}

impl Usage {
    fn new(used: u64, capacity: Option<u64>, usable: u64) -> Self {
        Self {
            used_percent: (usable > 0 && used <= usable)
                .then(|| (100.0 * used as f64 / usable as f64).round() as u8),
            used: DisplaySize::new(used, capacity.unwrap_or(used) > 1000 * GIB),
            capacity,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DisplaySize {
    tenths: u64,
    terabytes: bool,
}

impl DisplaySize {
    fn new(bytes: u64, terabytes: bool) -> Self {
        let unit = if terabytes { 1024 * GIB } else { GIB };
        Self {
            tenths: (bytes / unit) * 10 + ((bytes % unit) * 10 + unit / 2) / unit,
            terabytes,
        }
    }

    fn unit(self) -> &'static str {
        if self.terabytes {
            crate::language::pick("TB", "ТБ")
        } else {
            crate::language::pick("GB", "ГБ")
        }
    }

    fn label(self) -> String {
        format!("{} {}", decimal_label(self.tenths), self.unit())
    }
}

fn decimal_label(tenths: u64) -> String {
    if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        format!(
            "{}{}{}",
            tenths / 10,
            crate::language::pick(".", ","),
            tenths % 10
        )
    }
}

pub fn memory_label(sample: Option<Usage>) -> String {
    let Some(sample) = sample else {
        return "—".into();
    };
    let used = sample.used;
    let Some(bytes) = sample.capacity else {
        return format!("{}/— {}", decimal_label(used.tenths), used.unit());
    };
    let mut total = DisplaySize::new(bytes, used.terabytes);
    let gib = bytes as f64 / GIB as f64;
    // The driver can reserve a few MiB of a board's nominal capacity.
    if !total.terabytes && gib >= 1.0 && (gib - gib.round()).abs() < 0.1 {
        total.tenths = gib.round() as u64 * 10;
    }
    format!("{}/{}", decimal_label(used.tenths), total.label())
}

pub fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

impl Sensors {
    pub fn reading(self, e: Entry, cpu_temp: Option<i32>, storage: &Storage) -> String {
        let component = e.prefs.key(Field::Component);
        let metric = e.prefs.key(Field::Reading);
        if matches!(component, "cpu" | "gpu") {
            let (temp, load, current, max) = if component == "cpu" {
                (
                    cpu_temp,
                    self.cpu_load,
                    self.cpu_clock_mhz,
                    self.cpu_max_mhz,
                )
            } else {
                (
                    self.gpu.temperature,
                    self.gpu.load,
                    self.gpu.clock_mhz,
                    self.gpu.max_mhz,
                )
            };
            let ghz = |n: u32| {
                format!("{:.2}", n as f64 / 1000.).replace('.', crate::language::pick(".", ","))
            };
            return match metric {
                "temperature" => degrees(temp),
                "percent" => percent(load),
                "current" => current.map_or_else(
                    || "—".into(),
                    |n| format!("{} {}", ghz(n), crate::language::pick("GHz", "ГГц")),
                ),
                _ if current.is_some() || max.is_some() => format!(
                    "{} / {} {}",
                    current.map(ghz).unwrap_or_else(|| "—".into()),
                    max.map(ghz).unwrap_or_else(|| "—".into()),
                    crate::language::pick("GHz", "ГГц")
                ),
                _ => "—".into(),
            };
        }
        let (temp, usage) = match component {
            "ram" => (storage.ram_temperature, self.ram),
            "vram" => (self.gpu.memory_temperature, self.gpu.memory),
            _ => storage
                .disk(e)
                .map_or((None, None), |d| (d.temperature, d.usage)),
        };
        match metric {
            "temperature" => degrees(temp),
            "percent" => percent(usage.and_then(|u| u.used_percent)),
            "current" => usage.map_or_else(|| "—".into(), |u| u.used.label()),
            _ => memory_label(usage),
        }
    }
}

fn cpu_clock_mhz(cores: &mut [PROCESSOR_POWER_INFORMATION]) -> Option<(Option<u32>, Option<u32>)> {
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
    let mean = |frequency: fn(&PROCESSOR_POWER_INFORMATION) -> u32| {
        let (total, count) = cores
            .iter()
            .map(frequency)
            .filter(|n| *n > 0)
            .fold((0u64, 0u64), |(total, count), mhz| {
                (total + u64::from(mhz), count + 1)
            });
        total.checked_div(count).map(|mhz| mhz as u32)
    };
    Some((mean(|c| c.CurrentMhz), mean(|c| c.MaxMhz)))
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
#[repr(C)]
#[derive(Default)]
struct NvmlField {
    id: u32,
    scope: u32,
    timestamp: i64,
    latency: i64,
    kind: i32,
    status: i32,
    value: u64,
}
type ClockReader = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
struct Nvml {
    max_clock: Option<ClockReader>,
    fields: Option<unsafe extern "C" fn(Device, i32, *mut NvmlField) -> i32>,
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
                max_clock: symbol(c"nvmlDeviceGetMaxClockInfo")
                    .map(|f| std::mem::transmute::<_, ClockReader>(f)),
                fields:
                    symbol(c"nvmlDeviceGetFieldValues").map(|f| {
                        std::mem::transmute::<
                            _,
                            unsafe extern "C" fn(Device, i32, *mut NvmlField) -> i32,
                        >(f)
                    }),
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
                max_mhz: self.max_clock.and_then(|read| {
                    let mut mhz = 0;
                    (read(self.device, 0, &mut mhz) == 0 && mhz > 0).then_some(mhz)
                }),
                memory_temperature: self.fields.and_then(|read| {
                    let mut field = NvmlField {
                        id: 82,
                        ..Default::default()
                    };
                    if read(self.device, 1, &mut field) != 0 || field.status != 0 {
                        return None;
                    }
                    let n = match field.kind {
                        0 => f64::from_bits(field.value),
                        1 | 2 => field.value as u32 as f64,
                        3 => field.value as f64,
                        4 => field.value as i64 as f64,
                        _ => return None,
                    };
                    (-50.0..=150.0).contains(&n).then(|| n.round() as i32)
                }),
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
        let (cpu_clock_mhz, cpu_max_mhz) = cpu_clock_mhz(&mut cores).unwrap_or_default();
        if !publish(Sensors {
            cpu_clock_mhz,
            cpu_max_mhz,
            cpu_load,
            gpu,
            ram: ram_sample(installed),
        }) {
            return;
        }
        thread::sleep(Duration::from_secs(4));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Storage {
    pub disks: Vec<Disk>,
    ram_temperature: Option<i32>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub id: u64,
    pub kind: String,
    pub name: String,
    temperature: Option<i32>,
    usage: Option<Usage>,
}
impl Storage {
    pub fn disk(&self, e: Entry) -> Option<&Disk> {
        self.disks
            .iter()
            .find(|d| d.kind == e.prefs.key(Field::Component) && e.disk.is_none_or(|id| d.id == id))
    }
    pub fn parse(data: &[u8]) -> Option<Self> {
        let sample: serde_json::Value = serde_json::from_slice(data).ok()?;
        let temp = |v: &serde_json::Value| {
            v.as_f64()
                .filter(|n| (-50.0..=150.0).contains(n))
                .map(|n| n.round() as i32)
        };
        let mut disks = Vec::new();
        for row in sample["disks"].as_array()? {
            let (Some(key), Some(kind), Some(name)) = (
                row["id"].as_str(),
                row["kind"].as_str(),
                row["name"].as_str(),
            ) else {
                continue;
            };
            if key.is_empty() || !matches!(kind, "ssd" | "hdd") {
                continue;
            }
            // Stable FNV-1a key for a Windows disk identifier with arbitrary whitespace.
            let id = key.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
            let usage =
                row["total"]
                    .as_u64()
                    .zip(row["free"].as_u64())
                    .and_then(|(total, free)| {
                        (total > 0 && free <= total)
                            .then(|| Usage::new(total - free, Some(total), total))
                    });
            disks.push(Disk {
                id,
                kind: kind.into(),
                name: name.into(),
                temperature: temp(&row["temperature"]),
                usage,
            });
        }
        Some(Self {
            disks,
            ram_temperature: temp(&sample["ram"]),
        })
    }
    pub fn sample() -> Self {
        Self::sample_bytes()
            .and_then(|bytes| Self::parse(&bytes))
            .unwrap_or_default()
    }
    fn sample_bytes() -> Option<Vec<u8>> {
        powershell()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("storage.ps1"),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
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

fn powershell() -> Command {
    let mut system = [0u16; 260];
    let len = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            system.as_mut_ptr(),
            system.len() as u32,
        )
    } as usize;
    let system = PathBuf::from(String::from_utf16_lossy(&system[..len.min(system.len())]));
    let mut cmd = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.current_dir(&system).creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn install_sensor_task() -> std::io::Result<()> {
    let result = powershell()
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("sensor_setup.ps1"),
        ])
        .env("TASKBARKIT_LANGUAGE", crate::language::pick("en", "ru"))
        .env("TASKBARKIT_SENSOR_SOURCE", std::env::current_exe()?)
        .output()?;
    if result.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        ))
    }
}

// Only the fixed, installed sensor action runs elevated. The editor and shell actions
// keep the interactive user's normal token.
pub fn start_sensors(manual: bool, login: bool) -> std::io::Result<()> {
    if !manual {
        let run = powershell().args(["-NoProfile","-NonInteractive","-Command",
        "$ErrorActionPreference='Stop'; $s=New-Object -ComObject Schedule.Service; $s.Connect(); $sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value; $t=$s.GetFolder('\\').GetTask(\"TaskbarKit Sensors $sid\"); [void]$t.Run($null)"]).output()?;
        if run.status.success() {
            return Ok(());
        }
    }
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?)
        .join("TaskbarKit");
    std::fs::create_dir_all(&dir)?;
    let attempted = dir.join("sensor-setup");
    if !manual && (login || attempted.exists()) {
        return Ok(());
    }
    std::fs::write(&attempted, b"1")?;
    let exe: Vec<_> = std::env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("runas"),
            exe.as_ptr(),
            w!("--install-sensors"),
            null(),
            SW_HIDE,
        )
    };
    if result as isize <= 32 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

pub fn sensor_worker() {
    use windows_sys::Win32::{
        System::DataExchange::COPYDATASTRUCT,
        UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA},
    };
    let window = unsafe { FindWindowW(w!("TaskbarKit.TaskbarStrip"), null()) };
    if window.is_null() {
        return;
    }
    let mut parent = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut parent);
    }
    if parent == 0 {
        return;
    }
    thread::spawn(move || cpu_helper(parent));
    loop {
        let alive = || unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            pid == parent
        };
        if !alive() {
            break;
        }
        if let Some(data) =
            Storage::sample_bytes().filter(|v| !v.is_empty() && v.len() <= 1024 * 1024)
            && alive()
        {
            let packet = COPYDATASTRUCT {
                dwData: STORAGE_PACKET,
                cbData: data.len() as u32,
                lpData: data.as_ptr() as *mut _,
            };
            unsafe {
                SendMessageTimeoutW(
                    window,
                    WM_COPYDATA,
                    0,
                    &packet as *const _ as isize,
                    SMTO_ABORTIFHUNG,
                    2000,
                    null_mut(),
                );
            }
        }
        for _ in 0..30 {
            if !alive() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}
pub const STORAGE_PACKET: usize = 0x54424b53;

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
            "28.9/64 GB"
        );
        assert_eq!(
            memory_label(Some(Usage::new(3 * GIB, Some(16303 << 20), 16303 << 20))),
            "3/16 GB"
        );
        assert_eq!(memory_label(Some(Usage::new(0, None, 0))), "0/— GB");
        assert_eq!(memory_label(None), "—");
    }

    #[test]
    fn total_capacity_selects_the_unit_for_both_readings() {
        let threshold = 1000 * GIB;
        for (used, total, current, ratio) in [
            (750 * GIB, threshold, "750 GB", "750/1000 GB"),
            (750 * GIB, threshold + 1, "0.7 TB", "0.7/1 TB"),
            (0, 2048 * GIB, "0 TB", "0/2 TB"),
            (1536 * GIB, 2048 * GIB, "1.5 TB", "1.5/2 TB"),
        ] {
            let usage = Usage::new(used, Some(total), total);
            assert_eq!(usage.used.label(), current);
            assert_eq!(memory_label(Some(usage)), ratio);
        }
    }
    #[test]
    fn readings_keep_zero_missing_and_capacity_independent() {
        let storage=Storage::parse(br#"{"disks":[{"id":"stable","kind":"ssd","name":"SSD","total":10737418240,"free":10737418240,"temperature":35}],"ram":null}"#).unwrap();
        let sensors = Sensors {
            cpu_clock_mhz: Some(4250),
            cpu_max_mhz: Some(4900),
            cpu_load: Some(0),
            ram: Some(Usage::new(30 * GIB, Some(64 * GIB), 60 * GIB)),
            gpu: Gpu {
                memory: Some(Usage::new(GIB, Some(16 * GIB), 16 * GIB)),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut e = crate::widgets::Settings::default().entries[0];
        let rows = |e: &mut Entry, component| {
            e.prefs.set(Field::Component, component);
            [0, 1, 2, 3].map(|reading| {
                e.prefs.set(Field::Reading, reading);
                sensors.reading(*e, Some(0), &storage)
            })
        };
        assert_eq!(
            rows(&mut e, 0),
            ["0%", "0 °C", "4.25 GHz", "4.25 / 4.90 GHz"]
        );
        assert_eq!(rows(&mut e, 2), ["50%", "—", "30 GB", "30/64 GB"]);
        assert_eq!(rows(&mut e, 3), ["6%", "—", "1 GB", "1/16 GB"]);
        assert_eq!(rows(&mut e, 4), ["0%", "35 °C", "0 GB", "0/10 GB"]);
        e.disk = Some(0);
        assert_eq!(rows(&mut e, 4), ["—", "—", "—", "—"]);
        assert_eq!(rows(&mut e, 5), ["—", "—", "—", "—"]);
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
