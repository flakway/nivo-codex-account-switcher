use super::*;
use chrono::{DateTime, Local};
use design::*;
use std::f32::consts::TAU;
pub fn date(w: Option<account::Window>) -> String {
    w.and_then(|v| v.reset)
        .and_then(|v| DateTime::from_timestamp(v, 0))
        .map(|d| d.with_timezone(&Local).format("%d.%m %H:%M").to_string())
        .unwrap_or("—".into())
}
fn pct(w: Option<account::Window>) -> String {
    w.map(|a| format!("{}%", a.left)).unwrap_or("—".into())
}
impl Profile {
    pub fn title(&self) -> &str {
        if self.note.trim().is_empty() {
            &self.name
        } else {
            &self.note
        }
    }
    pub fn plan(&self) -> String {
        let Some(st) = &self.data else {
            return "—".into();
        };
        let mut chars = st.plan.chars();
        match chars.next() {
            Some(ch) => format!("{}{}", ch.to_uppercase(), chars.as_str()),
            None => "—".into(),
        }
    }
    pub fn quota(&self, five: bool) -> (Option<account::Window>, bool) {
        let Some(s) = &self.data else {
            return (None, five);
        };
        if let Some(q) = s.short.filter(|_| five || s.week.is_none()) {
            (Some(q), true)
        } else {
            (s.week, false)
        }
    }
}

enum Action {
    Add,
    Import,
    Refresh,
    Edit(u64, String),
    Remove(u64),
    Switch(u64),
    Desktop,
    Cli,
    Move(usize, usize),
}

fn row(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover())
        .0
}

fn note(d: Paint) -> &'static str {
    d.tr(["Заметка", "Note", "Nota", "备注"])
}

fn details(p: &Profile, d: Paint) -> (String, C) {
    if !p.error.is_empty() {
        return (p.error.clone(), d.danger);
    }
    let Some(status) = p.data.as_ref() else {
        return (
            d.tr(["Нет данных", "No data", "Nessun dato", "暂无数据"])
                .into(),
            d.dim,
        );
    };
    if status.warning {
        return (
            d.tr([
                "Лимит недоступен",
                "Quota unavailable",
                "Limite non disponibile",
                "额度不可用",
            ])
            .into(),
            d.danger,
        );
    }
    let mut parts = Vec::new();
    if p.plan() != "—" {
        parts.push(p.plan());
    }
    if let Some(n) = status.credits {
        parts.push(format!(
            "{}  {n}",
            d.tr([
                "Осталось сбросов",
                "Reset credits",
                "Ripristini",
                "重置次数"
            ])
        ));
    }
    (parts.join("   ·   "), d.dim)
}

fn quota_windows(p: &Profile, s: &State) -> Vec<(Option<account::Window>, bool)> {
    if s.short {
        let data = p.data.as_ref();
        let short = (data.and_then(|v| v.short), true);
        let week = (data.and_then(|v| v.week), false);
        if s.five_tray {
            vec![short, week]
        } else {
            vec![week, short]
        }
    } else {
        vec![p.quota(s.five_tray)]
    }
}

fn meter_color(d: Paint, s: &State, w: Option<account::Window>) -> C {
    if s.threshold > 0 && w.is_some_and(|q| q.left <= s.threshold) {
        d.danger
    } else {
        d.accent
    }
}

fn ring(
    ui: &Ui,
    d: Paint,
    c: Pos2,
    radius: f32,
    window: Option<account::Window>,
    short: bool,
    ink: C,
    id: u64,
) {
    let p = ui.painter();
    let value = window.map_or(0., |w| w.left.min(100) as f32 * 0.01);
    let value = if d.speed > 0. && window.is_some() {
        ui.ctx()
            .animate_value_with_time(Id::new(("dial", id, short)), value, 0.3)
    } else {
        value
    };
    let width = radius * 0.15;
    let track = mix(d.container, ink, 0.17);
    let point = |t: f32| c + radius * vec2((TAU * t).sin(), -(TAU * t).cos());
    let arc = |start: f32, end: f32, color: C| {
        if end <= start {
            return;
        }
        let n = ((end - start) * 140.).ceil() as usize;
        let points = (0..=n)
            .map(|i| point(lerp(start..=end, i as f32 / n as f32)))
            .collect();
        p.add(Shape::line(points, Stroke::new(width, color)));
        for t in [start, end] {
            p.circle_filled(point(t), width * 0.5, color);
        }
    };
    if value == 0. || value == 1. {
        p.circle_stroke(
            c,
            radius,
            Stroke::new(width, if value == 0. { track } else { ink }),
        );
    } else {
        let gap = (width + 4.) / (TAU * radius);
        arc(value + gap, 1. - gap, track);
        arc(0., value, ink);
    }
    text(
        p,
        c - vec2(0., 30.),
        Align2::CENTER_CENTER,
        d.tr(["Осталось", "Remaining", "Residuo", "剩余"]),
        12.,
        d.dim,
        false,
    );
    text(
        p,
        c - vec2(0., 2.),
        Align2::CENTER_CENTER,
        &pct(window),
        radius * 0.54,
        d.ink,
        true,
    );
    text(
        p,
        c + vec2(0., 26.),
        Align2::CENTER_CENTER,
        meter::period(d.lang, short),
        14.,
        d.dim,
        false,
    );
    let reset = d.tr(["Сброс", "Reset", "Ripristino", "重置"]);
    let date = if window.and_then(|q| q.reset).is_some() {
        format!("{reset} {}", date(window))
    } else {
        "—".into()
    };
    text(
        p,
        c + vec2(0., radius + 25.),
        Align2::CENTER_CENTER,
        &date,
        13.,
        d.dim,
        false,
    );
}

fn active(ui: &mut Ui, d: Paint, s: &State, launch: bool) -> Option<Action> {
    let profile = s.active()?;
    let r = row(ui, 218.);
    let p = ui.painter().clone();
    p.rect_filled(r, 28, d.container);
    let x = r.left() + 28.;
    let y = r.top();
    let meters = quota_windows(profile, s);
    let dual = meters.len() > 1;
    let spacing = if dual {
        (r.width() * 0.22).clamp(160., 192.)
    } else {
        228.
    };
    let right = r.right() - spacing * meters.len() as f32 - 12.;
    let w = right - x;
    let status = d.tr([
        "Активный аккаунт",
        "Active account",
        "Account attivo",
        "当前账户",
    ]);
    let dot = pos2(x + 9., y + 35.);
    p.circle_filled(dot, 9., d.accent);
    glyph(&p, dot, Glyph::Check, 15., d.on, 0.);
    text(
        &p,
        dot + vec2(17., 0.),
        Align2::LEFT_CENTER,
        status,
        14.,
        d.accent,
        true,
    );
    let title = profile.title();
    let has_note = title != profile.name;
    line(
        &p,
        box_at(x, y + 54., w, 38.),
        title,
        if w < 390. { 23. } else { 28. },
        d.ink,
        true,
    );
    let (info, fg) = details(profile, d);
    let subtitle = if has_note {
        line(
            &p,
            box_at(x, y + 91., w, 22.),
            &profile.name,
            14.,
            d.dim,
            false,
        );
        line(&p, box_at(x, y + 113., w, 22.), &info, 14., fg, false);
        format!("{}\n{info}", profile.name)
    } else {
        line(&p, box_at(x, y + 95., w, 24.), &info, 14., fg, false);
        info
    };
    ui.interact(
        box_at(x, y + 48., w, 82.),
        Id::new(("active-info", profile.id)),
        Sense::hover(),
    )
    .on_hover_text(format!("{title}\n{subtitle}"));
    for (i, (q, short)) in meters.into_iter().enumerate() {
        let c = pos2(right + spacing * (i as f32 + 0.5), y + 94.);
        ring(
            ui,
            d,
            c,
            if dual { 59. } else { 66. },
            q,
            short,
            meter_color(d, s, q),
            profile.id,
        );
    }
    let mut action = None;
    if button(
        ui,
        d,
        box_at(x, y + 148., 166., 42.),
        "desktop",
        Glyph::Desktop,
        "Codex Desktop",
        "",
        d.card,
        d.accent,
        launch,
    ) {
        action = Some(Action::Desktop);
    }
    if button(
        ui,
        d,
        box_at(x + 176., y + 148., 88., 42.),
        "cli",
        Glyph::Terminal,
        "CLI",
        d.tr([
            "Открыть терминал",
            "Open terminal",
            "Apri terminale",
            "打开终端",
        ]),
        d.card,
        d.accent,
        launch,
    ) {
        action = Some(Action::Cli);
    }
    if button(
        ui,
        d,
        box_at(x + 272., y + 148., 42., 42.),
        ("edit", profile.id),
        Glyph::Edit,
        "",
        note(d),
        C::TRANSPARENT,
        d.accent,
        true,
    ) {
        action = Some(Action::Edit(profile.id, profile.note.clone()));
    }
    action
}

fn quota_bar(
    ui: &Ui,
    d: Paint,
    s: &State,
    r: Rect,
    w: Option<account::Window>,
    short: bool,
    id: u64,
) {
    let p = ui.painter();
    let at = r.left_top() + vec2(0., 10.);
    text(
        p,
        at,
        Align2::LEFT_CENTER,
        meter::period(d.lang, short),
        13.,
        d.dim,
        false,
    );
    text(
        p,
        at + vec2(60., 0.),
        Align2::LEFT_CENTER,
        &pct(w),
        14.,
        d.ink,
        true,
    );
    text(
        p,
        pos2(r.right(), at.y),
        Align2::RIGHT_CENTER,
        &date(w),
        13.,
        d.dim,
        false,
    );
    let track = box_at(r.left(), r.bottom() - 6., r.width(), 6.);
    p.rect_filled(track, 3, d.rail);
    if let Some(q) = w {
        let amount = q.left.min(100) as f32 / 100.;
        let amount = if d.speed > 0. {
            ui.ctx()
                .animate_value_with_time(Id::new(("bar", id, short)), amount, 0.25)
        } else {
            amount
        };
        if amount > 0. {
            let mut fill = track;
            fill.set_width((track.width() * amount).max(6.));
            p.rect_filled(fill, 3, meter_color(d, s, w));
        }
    }
}

fn more(
    ui: &mut Ui,
    d: Paint,
    r: Rect,
    profile: &Profile,
    i: usize,
    len: usize,
    enabled: bool,
) -> Option<Action> {
    let id = profile.id;
    let resp = hot(
        ui,
        r,
        ("more", id),
        d.tr(["Ещё", "More", "Altro", "更多"]),
        enabled,
    );
    let menu = resp.id.with("menu");
    if preview::menu(id) {
        ui.memory_mut(|m| m.open_popup(menu));
    }
    if resp.clicked() && enabled {
        ui.memory_mut(|m| m.toggle_popup(menu));
    }
    let open = ui.memory(|m| m.is_popup_open(menu));
    let fg = surface(
        ui,
        d,
        r,
        &resp,
        if open { d.rail } else { C::TRANSPARENT },
        d.dim,
        enabled,
    );
    glyph(ui.painter(), r.center(), Glyph::More, 22., fg, 0.);
    if !open {
        return None;
    }
    if !enabled || !ui.is_rect_visible(r) || !ui.is_enabled() {
        ui.memory_mut(|m| m.close_popup());
        return None;
    }
    let mut action = None;
    let entries = 2 + usize::from(i > 1) + usize::from(i + 1 < len);
    let popup_height = entries as f32 * 50. + 32.;
    let direction = if r.bottom() + 8. + popup_height > ui.ctx().screen_rect().bottom() {
        AboveOrBelow::Above
    } else {
        AboveOrBelow::Below
    };
    let mut anchor = resp.clone();
    let offset = if direction == AboveOrBelow::Above {
        -8.
    } else {
        8.
    };
    anchor.rect = Rect::from_min_max(
        pos2(r.right() - 236., r.top() + offset),
        pos2(r.right(), r.bottom() + offset),
    );
    ui.scope(|ui| {
        ui.spacing_mut().menu_margin = Margin::same(8);
        let visuals = ui.visuals_mut();
        visuals.menu_corner_radius = shape::MENU.into();
        visuals.window_fill = d.floating;
        visuals.window_stroke = Stroke::new(1_f32, d.outline);
        visuals.popup_shadow = epaint::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: d.shadow,
        };
        popup_above_or_below_widget(
            ui,
            menu,
            &anchor,
            direction,
            PopupCloseBehavior::CloseOnClick,
            |ui| {
                ui.set_width(218.);
                ui.spacing_mut().item_spacing.y = 2.;
                let item = |ui: &mut Ui, g, label: &str, ink| {
                    let r = row(ui, 48.);
                    let hit = hot(ui, r, label, "", true);
                    if hit.hovered() || hit.has_focus() {
                        ui.painter()
                            .rect_filled(r, shape::ITEM, mix(d.floating, ink, 0.08));
                    }
                    focus(ui.painter(), r, &hit, d);
                    glyph(
                        ui.painter(),
                        r.left_center() + vec2(20., 0.),
                        g,
                        22.,
                        ink,
                        0.,
                    );
                    text(
                        ui.painter(),
                        r.left_center() + vec2(42., 0.),
                        Align2::LEFT_CENTER,
                        label,
                        14.,
                        ink,
                        false,
                    );
                    hit.clicked()
                };
                if item(ui, Glyph::Edit, note(d), d.ink) {
                    action = Some(Action::Edit(id, profile.note.clone()))
                }
                if i > 1
                    && item(
                        ui,
                        Glyph::Up,
                        d.tr(["Выше", "Move up", "Sposta su", "上移"]),
                        d.ink,
                    )
                {
                    action = Some(Action::Move(i, i - 1))
                }
                if i + 1 < len
                    && item(
                        ui,
                        Glyph::Down,
                        d.tr(["Ниже", "Move down", "Sposta giù", "下移"]),
                        d.ink,
                    )
                {
                    action = Some(Action::Move(i, i + 1))
                }
                ui.add_space(6.);
                let separator = row(ui, 1.);
                ui.painter().hline(
                    (separator.left() + 12.)..=(separator.right() - 12.),
                    separator.center().y,
                    Stroke::new(1_f32, d.outline),
                );
                ui.add_space(6.);
                if item(
                    ui,
                    Glyph::Trash,
                    d.tr([
                        "Убрать из списка",
                        "Remove from list",
                        "Rimuovi dalla lista",
                        "从列表移除",
                    ]),
                    d.danger,
                ) {
                    action = Some(Action::Remove(id))
                }
            },
        );
    });
    if action.is_some() {
        ui.memory_mut(|m| m.close_popup())
    }
    action
}

fn profile_row(
    ui: &mut Ui,
    d: Paint,
    s: &State,
    i: usize,
    h: f32,
    enabled: bool,
) -> Option<Action> {
    let profile = &s.profiles[i];
    let len = s.profiles.len();
    let r = row(ui, h);
    let p = ui.painter().clone();
    let top = if i == 1 { shape::CARD } else { 4 };
    let bottom = if i + 1 == len { shape::CARD } else { 4 };
    p.rect_filled(
        r,
        CornerRadius {
            nw: top,
            ne: top,
            sw: bottom,
            se: bottom,
        },
        d.card,
    );
    let y = r.center().y;
    let end = r.right();
    let mut action = None;
    let mut left = r.left() + 20.;
    if len > 2 {
        let grip = box_at(r.left() + 3., y - 28., 32., 56.);
        let resp = ui.interact(
            grip,
            Id::new(("grip", profile.id)),
            if enabled {
                Sense::drag()
            } else {
                Sense::hover()
            },
        );
        let fg = if resp.dragged() {
            d.accent
        } else {
            mix(d.dim, d.card, 0.3)
        };
        glyph(&p, grip.center(), Glyph::Grip, 20., fg, 0.);
        left += 16.;
        if enabled {
            let resp = resp.on_hover_cursor(CursorIcon::Grab);
            if resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            if (resp.dragged() || resp.drag_stopped())
                && let Some(pt) = resp.interact_pointer_pos()
            {
                let step = h + ui.spacing().item_spacing.y;
                let offset = ((pt.y - y) / step).round() as isize;
                let dest = (i as isize + offset).clamp(1, len as isize - 1) as usize;
                if dest != i {
                    let pos = y
                        + (dest as f32 - i as f32) * step
                        + if dest > i { step * 0.5 } else { -step * 0.5 };
                    ui.ctx()
                        .layer_painter(ui.layer_id())
                        .with_clip_rect(ui.clip_rect())
                        .hline(r.x_range(), pos, Stroke::new(3_f32, d.accent));
                    if resp.drag_stopped() {
                        action = Some(Action::Move(i, dest))
                    }
                }
            }
        }
    }
    let at = pos2(left + 22., y);
    p.circle_filled(at, 22., d.container);
    text(
        &p,
        at,
        Align2::CENTER_CENTER,
        &profile
            .title()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        18.,
        d.accent,
        true,
    );
    let bar_w = (r.width() * 0.265).clamp(195., 286.);
    let start = end - 229. - bar_w;
    let x = left + 58.;
    let width = start - x - 24.;
    let (info, fg) = details(profile, d);
    let named = profile.title() != profile.name;
    line(
        &p,
        box_at(x, y - if named { 32. } else { 22. }, width, 22.),
        profile.title(),
        16.,
        d.ink,
        true,
    );
    if named {
        line(
            &p,
            box_at(x, y - 10., width, 20.),
            &profile.name,
            13.,
            d.dim,
            false,
        );
    }
    line(
        &p,
        box_at(x, y + if named { 10. } else { 2. }, width, 20.),
        &info,
        13.,
        fg,
        false,
    );
    let tip = if named {
        format!("{}\n{}\n{info}", profile.title(), profile.name)
    } else {
        format!("{}\n{info}", profile.name)
    };
    ui.interact(
        box_at(x, r.top(), width, h),
        Id::new(("profile", profile.id)),
        Sense::hover(),
    )
    .on_hover_text(tip);
    for (j, (w, short)) in quota_windows(profile, s).into_iter().enumerate() {
        let mid = if s.short { y - 21. + j as f32 * 42. } else { y };
        quota_bar(
            ui,
            d,
            s,
            box_at(start, mid - 16., bar_w, 32.),
            w,
            short,
            profile.id,
        );
    }
    if button(
        ui,
        d,
        box_at(end - 200., y - 20., 142., 40.),
        ("switch", profile.id),
        Glyph::Switch,
        d.tr(["Переключить", "Switch", "Cambia", "切换"]),
        &profile.name,
        d.rail,
        d.accent,
        enabled,
    ) {
        action = Some(Action::Switch(profile.id))
    }
    more(
        ui,
        d,
        box_at(end - 54., y - 20., 40., 40.),
        profile,
        i,
        len,
        enabled,
    )
    .or(action)
}

fn list(ui: &mut Ui, d: Paint, s: &State, enabled: bool) -> Option<Action> {
    let mut action = None;
    let len = s.profiles.len();
    let add = d.tr([
        "Добавить аккаунт",
        "Add account",
        "Aggiungi account",
        "添加账户",
    ]);
    let import = d.tr([
        "Импортировать текущий вход Codex",
        "Import current Codex login",
        "Importa l’accesso attuale a Codex",
        "导入当前 Codex 登录",
    ]);
    if len == 0 {
        let r = ui.available_rect_before_wrap();
        let c = r.center() - vec2(0., 20.);
        let p = ui.painter();
        p.circle_filled(c - vec2(0., 82.), 44., d.container);
        glyph(p, c - vec2(0., 82.), Glyph::Profiles, 44., d.accent, 0.);
        text(
            p,
            c,
            Align2::CENTER_CENTER,
            d.tr([
                "Добавьте аккаунт Codex",
                "Add a Codex account",
                "Aggiungi un account Codex",
                "添加 Codex 账户",
            ]),
            26.,
            d.ink,
            true,
        );
        if button(
            ui,
            d,
            center(c + vec2(0., 60.), 208., 44.),
            "add",
            Glyph::Plus,
            d.tr([
                "Войти в браузере",
                "Sign in via browser",
                "Accedi nel browser",
                "在浏览器中登录",
            ]),
            "",
            d.accent,
            d.on,
            enabled,
        ) {
            action = Some(Action::Add);
        }
        if button(
            ui,
            d,
            center(c + vec2(0., 116.), 336., 44.),
            "import",
            Glyph::Import,
            import,
            "",
            C::TRANSPARENT,
            d.accent,
            enabled,
        ) {
            action = Some(Action::Import);
        }
        return action;
    }
    let r = row(ui, 76.);
    let end = r.right();
    let y = r.center().y;
    text(
        ui.painter(),
        r.left_center() + vec2(4., 0.),
        Align2::LEFT_CENTER,
        if len > 1 {
            d.tr([
                "Другие аккаунты",
                "Other accounts",
                "Altri account",
                "其他账户",
            ])
        } else {
            d.tr(["Аккаунты", "Accounts", "Account", "账户"])
        },
        21.,
        d.ink,
        true,
    );
    if button(
        ui,
        d,
        box_at(end - 188., y - 21., 188., 42.),
        "add",
        Glyph::Plus,
        add,
        "",
        d.accent,
        d.on,
        enabled,
    ) {
        action = Some(Action::Add);
    }
    if button(
        ui,
        d,
        box_at(end - 240., y - 21., 42., 42.),
        "import",
        Glyph::Import,
        "",
        import,
        d.rail,
        d.accent,
        enabled,
    ) {
        action = Some(Action::Import);
    }
    if len == 1 {
        let r = row(ui, 88.);
        ui.painter().rect_filled(r, 16, d.card);
        text(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            d.tr([
                "Добавьте второй аккаунт, чтобы переключаться между ними.",
                "Add a second account to switch between accounts.",
                "Aggiungi un altro account per poter cambiare.",
                "添加另一个账户以进行切换。",
            ]),
            15.,
            d.dim,
            false,
        );
        return action;
    }
    let height = if s.short { 108. } else { 88. };
    ui.spacing_mut().item_spacing.y = 3.;
    ScrollArea::vertical()
        .id_salt(("accounts", s.active().map(|p| p.id)))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for i in 1..len {
                if let Some(a) = profile_row(ui, d, s, i, height, enabled) {
                    action = Some(a);
                }
            }
        });
    action
}

impl App {
    fn theme(&self, c: &Context) -> Paint {
        let speed = if self.system_motion
            && !self.state.reduce_motion
            && (!self.smoke || self.capture.motion)
        {
            1.
        } else {
            0.
        };
        let dark =
            self.state.theme == 2 || self.state.theme == 0 && c.system_theme() == Some(Theme::Dark);
        c.set_theme(if dark { Theme::Dark } else { Theme::Light });
        if speed == 0. {
            c.clear_animations();
        }
        c.style_mut(|s| s.animation_time = 0.15 * speed);
        let amount = if speed > 0. {
            tween(c, "dark-theme", dark, 0.20 * speed)
        } else {
            f32::from(dark)
        };
        // Interpolate the actual palettes, never pass through Mint on an Iris to Rose change.
        let weights = std::array::from_fn(|i| {
            tween(c, ("palette-weight", i), self.state.color == i, 0.2 * speed)
        });
        Paint::new(amount, weights, self.state.lang, speed)
    }

    fn header(&mut self, ui: &mut Ui, d: Paint) -> bool {
        let r = row(ui, 48.);
        let y = r.center().y;
        let p = ui.painter().clone();
        let mark = pos2(r.left() + 19., y);
        p.rect_filled(center(mark, 38., 38.), 12, d.accent);
        for (a, b) in [
            ((-8., 8.), (-8., -8.)),
            ((-8., -8.), (8., 8.)),
            ((8., 8.), (8., -8.)),
        ] {
            segment(&p, mark + vec2(a.0, a.1), mark + vec2(b.0, b.1), 4.3, d.on);
        }
        text(
            &p,
            mark + vec2(31., 0.),
            Align2::LEFT_CENTER,
            "Nivo",
            24.,
            d.ink,
            true,
        );
        if self.demo && !self.smoke {
            text(
                &p,
                mark + vec2(92., 2.),
                Align2::LEFT_CENTER,
                "Demo",
                13.,
                d.dim,
                false,
            );
        }
        let rail = center(r.center(), 304., 48.);
        p.rect_filled(rail, 24, d.rail);
        let at = tween(ui.ctx(), "tab-selection", self.tab, 0.25 * d.speed);
        p.rect_filled(
            box_at(rail.left() + 4. + 148. * at, rail.top() + 4., 148., 40.),
            20,
            d.selection,
        );
        for (i, (g, label)) in [
            (
                Glyph::Profiles,
                d.tr(["Аккаунты", "Accounts", "Account", "账户"]),
            ),
            (
                Glyph::Settings,
                d.tr(["Настройки", "Settings", "Impostazioni", "设置"]),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let b = box_at(
                rail.left() + 4. + 148. * i as f32,
                rail.top() + 4.,
                148.,
                40.,
            );
            let active = self.tab == (i == 1);
            if button(
                ui,
                d,
                b,
                ("nav", i),
                g,
                label,
                "",
                C::TRANSPARENT,
                if active { d.ink } else { d.dim },
                true,
            ) && !active
            {
                self.tab = i == 1;
                ui.memory_mut(|m| m.close_popup());
            }
        }
        let dark = ui.visuals().dark_mode;
        if button(
            ui,
            d,
            box_at(r.right() - 164., y - 21., 114., 42.),
            "device-reset",
            Glyph::Desktop,
            d.tr(["Байпас", "Reset", "Ripristina", "重置"]),
            d.tr([
                "Байпас лимита устройств",
                "Device limit reset",
                "Reimposta limite dispositivi",
                "重置设备限制",
            ]),
            d.rail,
            d.accent,
            self.busy.is_none(),
        ) {
            self.dialog = Some(Dialog::DeviceReset);
        }
        if button(
            ui,
            d,
            box_at(r.right() - 42., y - 21., 42., 42.),
            "theme",
            if dark { Glyph::Sun } else { Glyph::Moon },
            "",
            if dark {
                d.tr(["Светлая тема", "Light theme", "Tema chiaro", "浅色主题"])
            } else {
                d.tr(["Тёмная тема", "Dark theme", "Tema scuro", "深色主题"])
            },
            d.rail,
            d.accent,
            true,
        ) {
            self.state.theme = if dark { 1 } else { 2 };
            return true;
        }
        false
    }

    fn refresh_control(&self, ui: &mut Ui, d: Paint, r: Rect) -> bool {
        if let Some((stop, _)) = &self.busy
            && !self.login
            && !self.switching
            && !self.resetting
        {
            let cancel = d.tr([
                "Отменить обновление",
                "Cancel update",
                "Annulla aggiornamento",
                "取消刷新",
            ]);
            let resp = hot(ui, r, "stop-refresh", cancel, !stop.load(Ordering::Acquire));
            let ink = surface(ui, d, r, &resp, C::TRANSPARENT, d.accent, true);
            glyph(ui.painter(), r.center(), Glyph::Close, 16., ink, 0.);
            let angle = if d.speed > 0. {
                ui.ctx().request_repaint();
                (ui.input(|i| i.time) % 1.2) as f32 * TAU / 1.2
            } else {
                0.
            };
            let points = (0..=48)
                .map(|i| {
                    let a = angle + i as f32 * TAU / 62.;
                    r.center() + vec2(a.cos(), a.sin()) * 13.
                })
                .collect();
            ui.painter()
                .add(Shape::line(points, Stroke::new(2_f32, ink)));
            if resp.clicked() {
                stop.store(true, Ordering::Release)
            }
            false
        } else {
            button(
                ui,
                d,
                r,
                "refresh",
                Glyph::Refresh,
                "",
                d.tr([
                    "Обновить лимиты",
                    "Refresh limits",
                    "Aggiorna limiti",
                    "刷新限额",
                ]),
                C::TRANSPARENT,
                d.dim,
                self.busy.is_none() && !self.state.profiles.is_empty(),
            )
        }
    }

    fn notices(&mut self, ui: &mut Ui, d: Paint) {
        let t = |a| d.tr(a);
        let busy = self.busy.is_some();
        if busy && !self.login && !self.switching && !self.resetting {
            return;
        }
        let error = !self.persist_error.is_empty();
        let message = if busy {
            if self.resetting {
                &self.msg
            } else if self.switching {
                t([
                    "Переключаем аккаунт…",
                    "Switching accounts…",
                    "Cambio account…",
                    "正在切换账户…",
                ])
            } else {
                t([
                    "Завершите вход в браузере",
                    "Finish signing in through your browser",
                    "Completa l’accesso nel browser",
                    "请在浏览器中登录",
                ])
            }
        } else if error {
            &self.persist_error
        } else {
            &self.msg
        };
        if message.is_empty() {
            return;
        }
        let r = row(ui, 44.);
        let y = r.center().y;
        let ink = if error && !busy { d.danger } else { d.ink };
        ui.painter().rect_filled(r, 12, d.card);
        let area = box_at(r.left() + 16., r.top(), r.width() - 132., 44.);
        if clipped_line(ui.painter(), area, message, 14., ink, false) {
            ui.interact(area, Id::new("notice"), Sense::hover())
                .on_hover_text(message);
        }
        if let Some((stop, _)) = &self.busy {
            if pill(
                ui,
                d,
                box_at(r.right() - 102., y - 18., 96., 36.),
                "cancel",
                t(["Отмена", "Cancel", "Annulla", "取消"]),
                C::TRANSPARENT,
                d.accent,
                !stop.load(Ordering::Acquire),
            ) {
                stop.store(true, Ordering::Release)
            }
        } else if button(
            ui,
            d,
            box_at(r.right() - 42., y - 19., 38., 38.),
            "dismiss",
            Glyph::Close,
            "",
            t(["Закрыть", "Close", "Chiudi", "关闭"]),
            C::TRANSPARENT,
            d.dim,
            true,
        ) {
            if error {
                self.persist_error.clear()
            } else {
                self.msg.clear()
            }
        }
        ui.add_space(10.);
    }

    pub fn draw(&mut self, c: &Context) {
        let d = self.theme(c);
        if self.dialog.is_none() {
            if c.input(|i| i.key_pressed(Key::Escape))
                || c.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Num1))
            {
                self.tab = false
            }
            if c.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Num2)) {
                self.tab = true
            }
        }
        let mut changed = false;
        let mut action = None;
        let inset = ((c.screen_rect().width() - 1060.) * 0.5).max(24.);
        CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(d.paper)
                    .inner_margin(Margin::symmetric(0, 16)),
            )
            .show(c, |ui| {
                let bounds = ui.max_rect().shrink2(vec2(inset, 0.));
                let mut body = ui.new_child(UiBuilder::new().max_rect(bounds));
                let ui = &mut body;
                ui.visuals_mut().override_text_color = Some(d.ink);
                ui.visuals_mut().window_fill = d.card;
                ui.visuals_mut().window_stroke = Stroke::NONE;
                ui.visuals_mut().window_corner_radius = 16.into();
                ui.style_mut().override_font_id = Some(font(14., false));
                ui.spacing_mut().item_spacing.y = 0.;
                if self.dialog.is_some() {
                    ui.disable()
                }
                changed |= self.header(ui, d);
                let busy = self.busy.is_some();
                if self.refresh_control(
                    ui,
                    d,
                    box_at(bounds.right() - 214., bounds.top() + 3., 42., 42.),
                ) {
                    action = Some(Action::Refresh);
                }
                ui.add_space(18.);
                self.notices(ui, d);
                if d.speed > 0. {
                    let progress = tween(c, "page", self.tab, 0.2);
                    let amount = if self.tab { progress } else { 1. - progress };
                    ui.set_opacity(0.65 + 0.35 * amount);
                }
                if self.tab {
                    ScrollArea::vertical()
                        .id_salt("settings-panel")
                        .show(ui, |ui| {
                            changed |= self.settings(ui, d);
                        });
                } else {
                    if let Some(a) = active(ui, d, &self.state, !self.switching) {
                        action = Some(a);
                    }
                    if let Some(a) = list(ui, d, &self.state, !busy) {
                        action = Some(a);
                    }
                }
            });
        if let Some(a) = action {
            match a {
                Action::Add => self.begin_login(),
                Action::Import => self.import_current(),
                Action::Refresh => self.refresh(None),
                Action::Edit(id, note) => self.dialog = Some(Dialog::Edit(id, note)),
                Action::Remove(id) => self.dialog = Some(Dialog::Remove(id)),
                Action::Switch(id) => self.dialog = Some(Dialog::Select(id)),
                Action::Desktop | Action::Cli => {
                    if !self.demo
                        && let Err(e) =
                            account::launch(std::path::Path::new(""), matches!(a, Action::Desktop))
                    {
                        self.msg = account_message(&e, self.state.lang);
                    }
                }
                Action::Move(from, to) => {
                    let len = self.state.profiles.len();
                    if from > 0 && to > 0 && from < len && to < len && from != to {
                        let p = self.state.profiles.remove(from);
                        self.state.profiles.insert(to, p);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.save()
        }
        self.dialog_view(c, d);
    }
}
