use super::*;
const PAGES: [&str; 5] = ["Главная", "Очистка", "Приложения", "История", "Настройки"];
fn card(u: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(Color32::from_rgb(32, 38, 47))
        .corner_radius(14)
        .inner_margin(18)
        .show(u, |u| {
            u.set_width(u.available_width());
            body(u);
        });
}
impl App {
    fn accent(&self) -> Color32 {
        if self.blue {
            Color32::from_rgb(138, 190, 255)
        } else {
            Color32::from_rgb(98, 222, 201)
        }
    }
    fn action(&self, u: &mut Ui, title: &str) -> bool {
        u.add_enabled(
            self.task.is_none(),
            Button::new(
                RichText::new(title)
                    .strong()
                    .color(Color32::from_rgb(12, 30, 38)),
            )
            .fill(self.accent())
            .corner_radius(9),
        )
        .clicked()
    }
    fn home(&mut self, u: &mut Ui) {
        if self
            .refresh
            .is_none_or(|t| t.elapsed() > Duration::from_secs(5))
        {
            self.space = disk();
            self.ram = memory();
            self.refresh = Some(Instant::now())
        }
        u.ctx().request_repaint_after(Duration::from_secs(5));
        u.label("Проверьте свободное место и выберите, какие файлы можно удалить.");
        for (title, value) in [
            ("Системный диск", self.space),
            ("Оперативная память", self.ram),
        ] {
            card(u, |u| {
                u.strong(title);
                if let Some((free, total)) = value {
                    u.label(format!("Свободно {} из {}", size(free), size(total)));
                    u.add(
                        ProgressBar::new(1. - free as f32 / total as f32)
                            .fill(self.accent())
                            .desired_height(7.),
                    );
                } else {
                    u.label(NA);
                }
            });
        }
        card(u, |u| {
            u.strong(format!(
                "Установленные приложения   •   {}",
                if self.loading.is_some() {
                    "Загрузка…".into()
                } else if self.apps.is_empty() {
                    NA.into()
                } else {
                    self.apps.len().to_string()
                }
            ));
            u.separator();
            u.weak("Последний анализ");
            u.label(if self.last.is_empty() {
                "Ещё не проводился"
            } else {
                &self.last
            });
            if self.action(u, "Начать анализ") {
                self.start(false)
            }
        });
    }
    fn cleanup(&mut self, u: &mut Ui) {
        if self.action(u, "Анализировать") {
            self.start(false)
        }
        let Some(s) = &self.preview else {
            u.label("Анализ не удаляет файлы. После проверки выберите категории.");
            return;
        };
        let mut temp = self.temp;
        let mut trash = self.trash;
        card(u, |u| {
            u.add_enabled(
                !s.files.is_empty() && s.error.is_empty(),
                Checkbox::new(&mut temp, s.summary(true, false)),
            );
            u.label("Временные файлы старше 7 дней в корне Temp с именами вида tmpA12.tmp. Удаляются без корзины. Проверьте список, особенно если есть незавершённые работы.");
            if !s.files.is_empty() {
                u.collapsing("Список файлов", |u| {
                    ScrollArea::vertical().max_height(155.).show_rows(
                        u,
                        21.,
                        s.files.len(),
                        |u, range| {
                            for i in range {
                                let f = &s.files[i];
                                u.label(format!("{}   •   {}", f.path.display(), size(f.size)));
                            }
                        },
                    );
                });
            }
        });
        card(u, |u| {
            u.add_enabled(
                s.bin.is_some_and(|v| v.0 > 0),
                Checkbox::new(&mut trash, s.summary(false, true)),
            );
            u.label("Вся ваша корзина на всех дисках, включая личные файлы. Восстановление обычным способом станет невозможно. Windows запросит подтверждение.");
        });
        self.temp = temp;
        self.trash = trash;
        if s.files.is_empty() && s.bin == Some((0, 0)) && s.error.is_empty() {
            u.label("Ничего не найдено");
        }
        if (temp || trash) && self.action(u, "Очистить выбранное") {
            self.confirm = true
        }
    }
    fn programs(&mut self, u: &mut Ui) {
        u.label("Для удаления откройте параметры Windows и найдите программу по названию. Решение принимаете вы. Неполные данные не говорят об опасности или ненужности программы.");
        u.horizontal_wrapped(|u| {
            u.add(TextEdit::singleline(&mut self.search).hint_text("Поиск по названию"));
            u.selectable_value(&mut self.by_size, false, "По имени");
            u.selectable_value(&mut self.by_size, true, "По размеру");
            if u.add_enabled(self.loading.is_none(), Button::new("Обновить"))
                .clicked()
            {
                self.loading = Some(thread::spawn(programs))
            }
        });
        u.horizontal_wrapped(|u| {
            u.checkbox(&mut self.large, "От 1 ГиБ");
            u.checkbox(&mut self.unknown, "Без издателя");
            u.checkbox(&mut self.incomplete, "Неполные данные");
        });
        if self.loading.is_some() {
            u.spinner();
            return;
        }
        let q = self.search.to_lowercase();
        let mut list: Vec<_> = self
            .apps
            .iter()
            .filter(|a| {
                a.name.to_lowercase().contains(&q)
                    && (!self.large || a.bytes >= Some(1 << 30))
                    && (!self.unknown || a.publisher == NA)
                    && (!self.incomplete
                        || a.publisher == NA
                        || a.version == NA
                        || a.date == NA
                        || a.bytes.is_none())
            })
            .collect();
        if self.by_size {
            list.sort_by_key(|a| std::cmp::Reverse(a.bytes))
        }
        if list.is_empty() {
            u.label(if self.apps.is_empty() {
                NA
            } else {
                "Ничего не найдено"
            });
        }
        for a in list {
            card(u, |u| {
                u.strong(&a.name);
                u.label(format!(
                    "{}   •   {}   •   Размер ≈ {}",
                    a.publisher,
                    a.kind,
                    a.bytes.map_or(NA.into(), size)
                ));
                u.label(format!("Версия {}   •   Установка {}", a.version, a.date));
                if u.button("Открыть приложения Windows ↗").clicked() && !settings()
                {
                    self.status = "Не удалось открыть параметры Windows".into()
                }
            });
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, c: &Context, _: &mut eframe::Frame) {
        self.poll(c);
        let accent = self.accent();
        SidePanel::left("nav")
            .exact_width(188.)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(25, 30, 38))
                    .inner_margin(16),
            )
            .show(c, |u| {
                u.add_space(15.);
                u.label(
                    RichText::new("⚡ PowerClean")
                        .strong()
                        .size(22.)
                        .color(accent),
                );
                u.add_space(28.);
                for (i, name) in PAGES.iter().enumerate() {
                    let label = format!(
                        "{}    {name}",
                        ["\u{e80f}", "\u{e74d}", "\u{e71d}", "\u{e81c}", "\u{e713}"][i]
                    );
                    if u.add_sized(
                        [155., 40.],
                        Button::new(label).selected(i == self.page).corner_radius(9),
                    )
                    .clicked()
                    {
                        self.page = i
                    }
                }
                u.with_layout(Layout::bottom_up(Align::LEFT), |u| {
                    u.weak("Windows  •  v0.1.0");
                });
            });
        CentralPanel::default().frame(Frame::new().inner_margin(26).fill(Color32::from_rgb(19,22,28))).show(c,|u|{
u.label(RichText::new(PAGES[self.page]).size(29.).strong());
if self.task.is_some(){
u.horizontal(|u|{u.spinner();u.label(format!("{}   {}",self.status,self.job.count.load(Relaxed)));if u.button("Остановить").clicked(){self.job.stop.store(true,Relaxed)}});
}else if !self.status.is_empty(){u.colored_label(accent,&self.status);}
ScrollArea::vertical().id_salt(self.page).show(u,|u|{
u.set_width(u.available_width());
match self.page{
0=>self.home(u),1=>self.cleanup(u),2=>self.programs(u),
3|4=>{
if self.page==4{
card(u,|u|{
u.strong("PowerClean 0.1.0");
u.hyperlink_to("Проект на GitHub ↗","https://github.com/Licsssu/PowerClean");
if u.checkbox(&mut self.blue,"Голубой акцент вместо бирюзового").changed(){self.store("color",if self.blue{"blue"}else{"mint"}.into())}
});
}
if u.add_enabled(!self.history.is_empty()&&self.task.is_none(),Button::new("Очистить историю")).clicked(){self.clear=true}
if self.page==3{
u.label("Указан объём удалённых файлов. Изменение свободного места может отличаться. Для корзины показана разница замеров Windows.");
if self.history.is_empty(){u.label("Очисток пока нет");}
for line in self.history.lines(){card(u,|u|{u.label(line);})}
}
},_=>{}
}
});
});
        if self.confirm || self.clear {
            Modal::new(Id::new("confirm")).show(c,|u|{
u.set_width(410.);
if self.clear{u.heading("Стереть историю очисток?");}else{
u.heading("Удалить без восстановления?");
if let Some(s)=&self.preview{u.label(s.summary(self.temp,self.trash));}
if self.trash{u.label("Будет очищена вся корзина на всех дисках. Вернуть файлы через корзину будет невозможно.");}
}
u.horizontal(|u|{
if u.button("Отмена").clicked(){self.confirm=false;self.clear=false}
if u.button("Подтверждаю удаление").clicked(){
if self.clear{match save("history.txt",""){Ok(())=>{self.history.clear();self.status.clear()},Err(e)=>self.status=e.to_string()}self.clear=false}
else if self.confirm{self.confirm=false;self.start(true)}
}
});
});
        }
    }
}
