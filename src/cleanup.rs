use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    time::SystemTime,
};
use windows_sys::Win32::{Storage::FileSystem::*, UI::Shell::*};
pub fn local() -> io::Result<PathBuf> {
    let mut buf = [0; 260];
    if unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_LOCAL_APPDATA as _,
            null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::other("Нет доступа к профилю"));
    }
    Ok(
        std::ffi::OsString::from_wide(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(260)])
            .into(),
    )
}
fn root() -> io::Result<PathBuf> {
    let p = local()?.join("Temp");
    if p != std::env::temp_dir() {
        return Err(io::Error::other("Перенаправленный Temp отключён"));
    }
    Ok(p)
}
fn guard(p: &Path) -> io::Result<Vec<File>> {
    let mut locks = vec![];
    for dir in p.ancestors().collect::<Vec<_>>().into_iter().rev().skip(1) {
        let f = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(3)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)?;
        if f.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("Ссылка"));
        }
        locks.push(f)
    }
    Ok(locks)
}
#[derive(Default)]
pub struct Job {
    pub stop: AtomicBool,
    pub count: AtomicUsize,
}
#[derive(PartialEq, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub size: u64,
    id: (u32, u32, u32),
    modified: SystemTime,
    created: SystemTime,
}
fn candidate(p: &Path) -> bool {
    let n = p
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    n.strip_prefix("tmp")
        .and_then(|v| v.strip_suffix(".tmp"))
        .is_some_and(|s| (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn inspect(p: &Path, age: u64) -> io::Result<(Item, File)> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    let m = f.metadata()?;
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if !m.is_file()
        || m.file_attributes()
            & !(FILE_ATTRIBUTE_ARCHIVE
                | FILE_ATTRIBUTE_NORMAL
                | FILE_ATTRIBUTE_TEMPORARY
                | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED)
            != 0
        || i.nNumberOfLinks != 1
        || [m.modified()?, m.created()?]
            .iter()
            .any(|t| t.elapsed().map_or(true, |d| d.as_secs() < age))
    {
        return Err(io::Error::other("Защищён или недавно изменён"));
    }
    Ok((
        Item {
            path: p.into(),
            size: m.len(),
            modified: m.modified()?,
            created: m.created()?,
            id: (i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow),
        },
        f,
    ))
}
const WEEK: u64 = 604800;
fn erase(root: &Path, item: &Item, age: u64) -> io::Result<bool> {
    if item.path.parent() != Some(root) || !candidate(&item.path) {
        return Ok(false);
    }
    let _locks = guard(root)?;
    let (current, f) = inspect(&item.path, age)?;
    if &current != item {
        return Ok(false);
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as _,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    drop(f);
    Ok(matches!(fs::symlink_metadata(&item.path),Err(e) if e.kind()==io::ErrorKind::NotFound))
}
fn bin() -> Option<(u64, u64)> {
    let mut q: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    q.cbSize = std::mem::size_of_val(&q) as _;
    (unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut q) } == 0)
        .then_some((q.i64NumItems.max(0) as _, q.i64Size.max(0) as _))
}
#[derive(Default)]
pub struct Scan {
    pub files: Vec<Item>,
    pub bin: Option<(u64, u64)>,
    pub skipped: usize,
    pub error: String,
}
pub fn scan(j: &Job) -> Scan {
    let mut s = Scan::default();
    let result = (|| -> io::Result<()> {
        let p = root()?;
        let _locks = guard(&p)?;
        for entry in fs::read_dir(p)? {
            if j.stop.load(Relaxed) {
                break;
            }
            j.count.fetch_add(1, Relaxed);
            let Ok(e) = entry else {
                s.skipped += 1;
                continue;
            };
            if candidate(&e.path()) {
                match inspect(&e.path(), WEEK) {
                    Ok((i, _)) => s.files.push(i),
                    Err(_) => s.skipped += 1,
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        s.error = e.to_string()
    }
    s.bin = bin();
    s
}
pub fn clean(s: Scan, temp: bool, trash: bool, j: &Job) -> String {
    let (mut n, mut bytes, mut skipped, mut errors) = (0u64, 0u64, 0u64, 0);
    let mut note = "";
    if temp {
        let p = root();
        for i in s.files {
            if j.stop.load(Relaxed) {
                skipped += 1;
                continue;
            }
            match p
                .as_ref()
                .map_err(|_| io::Error::other("Temp"))
                .and_then(|r| erase(r, &i, WEEK))
            {
                Ok(true) => {
                    n += 1;
                    bytes += i.size
                }
                Ok(false) => skipped += 1,
                Err(e) => {
                    skipped += 1;
                    if !matches!(e.raw_os_error(), Some(2 | 3 | 5 | 32 | 33)) {
                        errors += 1
                    }
                }
            }
            j.count.fetch_add(1, Relaxed);
        }
    }
    if trash {
        if let Some(before) = s.bin {
            if j.stop.load(Relaxed) || bin() != Some(before) {
                skipped += before.0;
                note = "Корзина пропущена"
            } else {
                let hr = unsafe { SHEmptyRecycleBinW(null_mut(), std::ptr::null(), 0) };
                if hr != 0 {
                    errors += 1;
                    note = "Windows не подтвердила очистку корзины"
                }
                if let Some(after) = bin() {
                    n += before.0.saturating_sub(after.0);
                    bytes += before.1.saturating_sub(after.1);
                    skipped += after.0.min(before.0)
                } else {
                    errors += 1;
                    note = "Итог корзины неизвестен и не учтён"
                }
            }
        }
    }
    format!("{}  •  {} {}  {}  |  Удалено объектов {n}  •  {}  |  Пропущено {skipped}  •  Ошибок {errors}  {note}",crate::now(),if temp{"Temp"}else{""},if trash{"Корзина"}else{""},if j.stop.load(Relaxed){"Остановлено"}else{"Завершено"},crate::size(bytes))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("tmpA12.tmp");
        fs::write(&p, "abc").unwrap();
        assert!(!candidate(Path::new("photo.tmp")));
        assert!(inspect(&p, WEEK).is_err());
        let i = inspect(&p, 0).unwrap().0;
        assert!(!erase(d.path().parent().unwrap(), &i, 0).unwrap());
        assert!(erase(d.path(), &i, 0).unwrap());
        assert!(d.path().exists());
        assert!(!p.exists());
    }
    #[test]
    fn changed_and_linked() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("tmpA.tmp");
        fs::write(&p, "a").unwrap();
        let i = inspect(&p, 0).unwrap().0;
        fs::write(&p, "longer").unwrap();
        assert!(!erase(d.path(), &i, 0).unwrap());
        fs::hard_link(&p, d.path().join("keep")).unwrap();
        assert!(inspect(&p, 0).is_err());
        assert!(p.exists())
    }
}
#[cfg(test)]
#[test]
fn locked_and_missing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tmpFF.tmp");
    fs::write(&path, "test").unwrap();
    let (item, lock) = inspect(&path, 0).unwrap();
    assert!(erase(dir.path(), &item, 0).is_err());
    drop(lock);
    fs::remove_file(&path).unwrap();
    assert!(erase(dir.path(), &item, 0).is_err());
}
