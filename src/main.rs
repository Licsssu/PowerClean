#![windows_subsystem = "windows"]
mod cleanup;
mod system;
mod ui;
use cleanup::*;
use eframe::egui::*;
use std::{
    fs, io,
    sync::{atomic::Ordering::Relaxed, Arc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use system::*;
fn now() -> String {
    chrono::Local::now().format("%d.%m.%Y %H:%M:%S").to_string()
}
fn size(n: u64) -> String {
    let mut x = n as f64;
    for unit in ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ"] {
        if x < 1024. {
            return format!("{x:.1} {unit}");
        }
        x /= 1024.
    }
    format!("{n} Б")
}
fn read(name: &str) -> String {
    local()
        .and_then(|p| fs::read_to_string(p.join("PowerClean").join(name)))
        .unwrap_or_default()
}
fn save(name: &str, value: &str) -> io::Result<()> {
    let dir = local()?.join("PowerClean");
    fs::create_dir_all(&dir)?;
    let tmp = temp_path(&dir)?;
    fs::write(&tmp, value)?;
    fs::rename(tmp, dir.join(name))
}
fn temp_path(dir: &std::path::Path) -> io::Result<std::path::PathBuf> {
    let p = dir.join(format!("{}.new", std::process::id()));
    fs::File::create_new(&p)?;
    Ok(p)
}
enum Outcome {
    Preview(Scan),
    Report(String),
}
#[derive(Default)]
struct App {
    page: usize,
    apps: Vec<Program>,
    loading: Option<JoinHandle<Vec<Program>>>,
    search: String,
    large: bool,
    unknown: bool,
    incomplete: bool,
    by_size: bool,
    job: Arc<Job>,
    task: Option<JoinHandle<Outcome>>,
    preview: Option<Scan>,
    temp: bool,
    trash: bool,
    confirm: bool,
    clear: bool,
    status: String,
    last: String,
    history: String,
    blue: bool,
    refresh: Option<Instant>,
    space: Option<(u64, u64)>,
    ram: Option<(u64, u64)>,
}
impl App {
    fn store(&mut self, key: &str, v: String) {
        if let Err(e) = save(key, &v) {
            self.status
                .push_str(&format!("\nОшибка записи {key} • {e}"))
        }
    }
    fn start(&mut self, delete: bool) {
        self.page = 1;
        self.job = Arc::default();
        let j = self.job.clone();
        let (a, b) = (self.temp, self.trash);
        self.temp = false;
        self.trash = false;
        let old = self.preview.take();
        self.status = if delete {
            "Очистка…"
        } else {
            "Анализ… "
        }
        .into();
        self.task = Some(thread::spawn(move || {
            use windows_sys::Win32::System::Com::*;
            let init =
                unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as _) };
            let result = if delete {
                Outcome::Report(clean(old.unwrap(), a, b, &j))
            } else {
                Outcome::Preview(scan(&j))
            };
            if init >= 0 {
                unsafe { CoUninitialize() }
            }
            result
        }))
    }
    fn poll(&mut self, c: &Context) {
        if self.loading.as_ref().is_some_and(|t| t.is_finished()) {
            self.apps = self.loading.take().unwrap().join().unwrap_or_default()
        }
        if self.task.as_ref().is_some_and(|t| t.is_finished()) {
            match self.task.take().unwrap().join() {
                Ok(Outcome::Preview(s)) => {
                    if self.job.stop.load(Relaxed) {
                        self.status = "Анализ отменён".into()
                    } else {
                        self.last = format!(
                            "{}\n{}\n{}",
                            now(),
                            s.summary(true, false),
                            s.summary(false, true)
                        );
                        self.status = format!(
                            "Анализ завершён   •   Пропущено кандидатов {}   {}",
                            s.skipped, s.error
                        );
                        self.store("last.txt", self.last.clone());
                        self.preview = Some(s)
                    }
                }
                Ok(Outcome::Report(r)) => {
                    self.status = r.clone();
                    self.history = format!("{r}\n{}", self.history);
                    self.store("history.txt", self.history.clone());
                    self.refresh = None
                }
                Err(_) => self.status = "Ошибка операции. Проверьте состояние файлов.".into(),
            }
        }
        if self.loading.is_some() || self.task.is_some() {
            c.request_repaint_after(Duration::from_millis(100))
        }
    }
}
impl Scan {
    fn summary(&self, a: bool, b: bool) -> String {
        let mut lines = vec![];
        if a {
            lines.push(if self.error.is_empty() {
                format!(
                    "Temp   •   {} файлов   •   {}",
                    self.files.len(),
                    size(self.files.iter().map(|f| f.size).sum())
                )
            } else {
                format!("Temp   •   {}", self.error)
            })
        }
        if b {
            lines.push(self.bin.map_or(
                "Корзина   •   Нет данных".into(),
                |(n, v)| format!("Корзина   •   {n} объектов   •   {}", size(v)),
            ))
        }
        lines.join("\n")
    }
}
fn main() -> eframe::Result {
    eframe::run_native(
        "PowerClean",
        eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_inner_size([980., 680.])
                .with_min_inner_size([740., 520.]),
            ..Default::default()
        },
        Box::new(|cc| {
            let c = &cc.egui_ctx;
            c.set_visuals(Visuals::dark());
            if let Ok(bytes) = fs::read(
                std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
                    .join(r"Fonts\segmdl2.ttf"),
            ) {
                let mut fonts = FontDefinitions::default();
                fonts
                    .font_data
                    .insert("icons".into(), FontData::from_owned(bytes).into());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .push("icons".into());
                c.set_fonts(fonts);
            }
            c.style_mut(|s| {
                s.spacing.item_spacing = vec2(10., 10.);
                s.spacing.button_padding = vec2(14., 9.);
                s.visuals.panel_fill = Color32::from_rgb(19, 22, 28);
                s.visuals.override_text_color = Some(Color32::from_rgb(227, 234, 244));
                s.visuals.selection.bg_fill = Color32::from_rgb(36, 75, 92);
                for f in s.text_styles.values_mut() {
                    f.size += 2.
                }
            });
            Ok(Box::new(App {
                loading: Some(thread::spawn(programs)),
                history: read("history.txt"),
                last: read("last.txt"),
                blue: read("color") == "blue",
                ..Default::default()
            }))
        }),
    )
}
