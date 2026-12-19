use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use winreg::{enums::*, RegKey};
pub const NA: &str = "Нет данных";
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub date: String,
    pub bytes: Option<u64>,
    pub kind: &'static str,
}
pub fn programs() -> Vec<Program> {
    let mut list = vec![];
    for (root, view) in [
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    ] {
        let Ok(base) = RegKey::predef(root).open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | view,
        ) else {
            continue;
        };
        for key in base.enum_keys().flatten() {
            let Ok(k) = base.open_subkey(key) else {
                continue;
            };
            let get = |v: &str| {
                k.get_value::<String, _>(v)
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| NA.into())
            };
            let name = get("DisplayName");
            if name == NA || k.get_value::<u32, _>("SystemComponent").ok() == Some(1) {
                continue;
            }
            let date = get("InstallDate");
            list.push(Program {
                name,
                publisher: get("Publisher"),
                version: get("DisplayVersion"),
                date: chrono::NaiveDate::parse_from_str(&date, "%Y%m%d")
                    .map(|v| v.format("%d.%m.%Y").to_string())
                    .unwrap_or(date),
                bytes: k
                    .get_value::<u32, _>("EstimatedSize")
                    .ok()
                    .filter(|n| *n > 0)
                    .map(|v| v as u64 * 1024),
                kind: if k.get_value::<u32, _>("WindowsInstaller").ok() == Some(1) {
                    "MSI"
                } else {
                    "Классическое"
                },
            });
        }
    }
    list.sort_by_cached_key(|a| a.name.to_lowercase());
    list
}
pub fn disk() -> Option<(u64, u64)> {
    let path: Vec<_> = format!("{}\\\0", std::env::var("SystemDrive").ok()?)
        .encode_utf16()
        .collect();
    let (mut free, mut total) = (0, 0);
    (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) }
        != 0
        && total > 0)
        .then_some((free, total))
}
pub fn settings() -> bool {
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            windows_sys::w!("ms-settings:appsfeatures"),
            std::ptr::null(),
            std::ptr::null(),
            1,
        ) as usize
            > 32
    }
}
pub fn memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::*;
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of_val(&m) as _;
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.ullTotalPhys > 0)
        .then_some((m.ullAvailPhys, m.ullTotalPhys))
}
