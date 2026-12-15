use super::*;
use design::*;

fn heading(p: &Painter, d: Paint, r: Rect, g: Glyph, title: &str) {
    glyph(p, r.left_center() + vec2(12., 0.), g, 24., d.accent, 0.);
    text(
        p,
        r.left_center() + vec2(36., 0.),
        Align2::LEFT_CENTER,
        title,
        21.,
        d.ink,
        true,
    );
}

fn caption(p: &Painter, d: Paint, r: Rect, title: &str, info: &str) {
    let y = r.center().y;
    let x = r.left();
    let w = r.width();
    line(
        p,
        box_at(x, y - if info.is_empty() { 11. } else { 21. }, w, 22.),
        title,
        15.,
        d.ink,
        true,
    );
    if !info.is_empty() {
        line(p, box_at(x, y + 1., w, 19.), info, 13., d.dim, false);
    }
}

fn toggle(
    ui: &mut Ui,
    d: Paint,
    r: Rect,
    key: &str,
    title: &str,
    info: &str,
    value: &mut bool,
    enabled: bool,
) -> bool {
    let track = center(r.right_center() - vec2(24., 0.), 48., 28.);
    // Credit spending must only be enabled by an explicit switch press.
    let hit = if key == "redeem" { track.expand(6.) } else { r };
    let resp = hot(ui, hit, key, "", enabled);
    let changed = enabled && resp.clicked();
    if changed {
        *value = !*value;
    }
    let p = ui.painter();
    let mut label = r;
    label.max.x -= 60.;
    let mut style = d;
    if !enabled {
        style.ink = d.dim;
    }
    caption(p, style, label, title, info);
    let k = tween(ui.ctx(), ("switcher", key), *value, d.speed * 0.20);
    let hover = tween(
        ui.ctx(),
        ("over", key),
        resp.hovered() && enabled,
        d.speed * 0.15,
    );
    let edge = mix(d.dim, d.card, if enabled { 0.20 } else { 0.55 });
    let accent = if enabled { d.accent } else { edge };
    let knob = track.left_center() + vec2(14. + 20. * k, 0.);
    p.rect_filled(track, 14, mix(d.rail, accent, k));
    p.rect_stroke(
        track,
        14,
        Stroke::new(1.6_f32, mix(edge, accent, k)),
        StrokeKind::Inside,
    );
    p.circle_filled(knob, 19., d.accent.gamma_multiply(hover * 0.12));
    p.circle_filled(knob, 7.5 + 3. * k + hover, mix(edge, d.on, k));
    if k > 0.6 {
        glyph(p, knob, Glyph::Check, 14., accent, 0.);
    }
    focus(p, track, &resp, d);
    changed
}

fn choices(
    ui: &mut Ui,
    d: Paint,
    r: Rect,
    key: &str,
    labels: &[&str],
    value: &mut usize,
    bg: C,
) -> bool {
    let rail = r.shrink(4.);
    let w = rail.width() / labels.len() as f32;
    let mut chosen = *value;
    let mut responses = Vec::with_capacity(labels.len());
    for (i, label) in labels.iter().enumerate() {
        let b = box_at(rail.left() + i as f32 * w, rail.top(), w, rail.height());
        let resp = hot(ui, b, (key, i), "", i != *value);
        if resp.clicked() {
            chosen = i;
        }
        responses.push((resp, b, label));
    }
    let at = if d.speed == 0. {
        chosen as f32
    } else {
        ui.ctx()
            .animate_value_with_time(Id::new(("choices", key)), chosen as f32, 0.2)
    };
    let p = ui.painter();
    p.rect_filled(r, 22, bg);
    p.rect_filled(
        box_at(rail.left() + w * at, rail.top(), w, rail.height()),
        18,
        d.selection,
    );
    for (i, (resp, b, label)) in responses.into_iter().enumerate() {
        let hover = tween(
            ui.ctx(),
            ("over", resp.id),
            resp.hovered() && i != chosen,
            d.speed * 0.15,
        );
        p.rect_filled(b, 18, d.accent.gamma_multiply(0.08 * hover));
        text(
            p,
            b.center(),
            Align2::CENTER_CENTER,
            label,
            if w < 87. { 13. } else { 14. },
            if chosen == i { d.ink } else { d.dim },
            true,
        );
        focus(p, b, &resp, d);
    }
    let changed = chosen != *value;
    *value = chosen;
    changed
}

fn palette(ui: &mut Ui, d: Paint, r: Rect, value: &mut usize) -> bool {
    let names = [
        d.tr(["Ирис", "Iris", "Iris", "鸢尾"]),
        d.tr(["Мята", "Mint", "Menta", "薄荷"]),
        d.tr(["Роза", "Rose", "Rosa", "玫瑰"]),
    ];
    let w = (r.width() - 16.) / 3.;
    let mut changed = false;
    for (i, name) in names.iter().enumerate() {
        let b = box_at(r.left() + i as f32 * (w + 8.), r.top(), w, r.height());
        let resp = hot(ui, b, ("palette", i), "", i != *value);
        if resp.clicked() && i != *value {
            *value = i;
            changed = true;
        }
        let selected = *value == i;
        let sample = Paint::new(
            f32::from(ui.visuals().dark_mode),
            std::array::from_fn(|j| f32::from(i == j)),
            d.lang,
            0.,
        );
        let p = ui.painter();
        let k = tween(ui.ctx(), ("selected", i), selected, d.speed * 0.2);
        let hover = tween(
            ui.ctx(),
            ("palette-over", i),
            resp.hovered(),
            d.speed * 0.15,
        );
        p.rect_filled(b, 16, mix(d.card, sample.container, hover * 0.24));
        if k > 0. || resp.has_focus() {
            let color = if resp.has_focus() {
                d.ink
            } else {
                sample.accent.gamma_multiply(k)
            };
            p.rect_stroke(b, 16, Stroke::new(2_f32, color), StrokeKind::Inside);
        }
        let c = b.center() - vec2(0., 12.);
        let rad = (b.height() * 0.22).clamp(13., 19.);
        p.circle_filled(c, rad + hover, sample.accent);
        if selected {
            glyph(p, c, Glyph::Check, 20., sample.on, 0.);
        }
        text(
            p,
            b.center() + vec2(0., rad + 6.),
            Align2::CENTER_CENTER,
            name,
            14.,
            d.ink,
            true,
        );
    }
    changed
}

fn appearance(ui: &mut Ui, d: Paint, panel: Rect, s: &mut State, motion: bool) -> bool {
    let tr = |a| d.tr(a);
    let p = ui.painter().clone();
    p.rect_filled(panel, 28, d.container);
    let r = panel.shrink2(vec2(20., 0.));
    let extra = (r.height() - 332.).max(0.);
    let strip = |y, h| box_at(r.left(), r.top() + y, r.width(), h);
    heading(
        &p,
        d,
        strip(2. + extra * 0.04, 52.),
        Glyph::Palette,
        tr(["Оформление", "Appearance", "Aspetto", "外观"]),
    );
    let mut dirty = palette(
        ui,
        d,
        strip(55. + extra * 0.1, 74. + extra * 0.22),
        &mut s.color,
    );
    let theme = strip(139. + extra * 0.41, 24.);
    caption(&p, d, theme, tr(["Тема", "Theme", "Tema", "主题"]), "");
    dirty |= choices(
        ui,
        d,
        strip(167. + extra * 0.46, 42.),
        "theme",
        &[
            tr(["Системная", "System", "Sistema", "系统"]),
            tr(["Светлая", "Light", "Chiara", "浅色"]),
            tr(["Тёмная", "Dark", "Scura", "深色"]),
        ],
        &mut s.theme,
        d.card,
    );
    caption(
        &p,
        d,
        strip(215. + extra * 0.62, 24.),
        tr(["Язык", "Language", "Lingua", "语言"]),
        "",
    );
    dirty |= choices(
        ui,
        d,
        strip(243. + extra * 0.67, 42.),
        "language",
        &["Русский", "English", "Italiano", "中文"],
        &mut s.lang,
        d.card,
    );
    dirty |= toggle(
        ui,
        d,
        strip(287. + extra * 0.81, 44. + extra * 0.12),
        "motion",
        tr([
            "Меньше анимаций",
            "Reduce motion",
            "Riduci movimento",
            "减少动画",
        ]),
        if motion {
            ""
        } else {
            tr([
                "Отключены в Windows",
                "Off in Windows",
                "Disattivate in Windows",
                "Windows 已关闭动画",
            ])
        },
        &mut s.reduce_motion,
        true,
    );
    dirty
}

// Draw the native slider with the same color roles as the other controls.
// Defer persistence until release instead of synchronously flushing on every pixel.
fn threshold(ui: &mut Ui, d: Paint, r: Rect, value: &mut u64) -> bool {
    let mut slider = ui.new_child(
        UiBuilder::new()
            .id_salt("threshold")
            .max_rect(r)
            .layout(Layout::left_to_right(Align::Center)),
    );
    slider.spacing_mut().slider_width = r.width() - 62.;
    slider.spacing_mut().interact_size = vec2(50., 32.);
    slider.spacing_mut().item_spacing.x = 12.;
    // Keep egui's slider input and keyboard behavior. Paint the track and
    // thumb separately to match the Material controls at any scale.
    slider.set_opacity(0.);
    let resp = slider.add(
        Slider::new(value, 0..=99)
            .show_value(false)
            .step_by(1.)
            .handle_shape(style::HandleShape::Rect { aspect_ratio: 0.2 }),
    );
    slider.set_opacity(1.);
    let visuals = slider.visuals_mut();
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        widget.corner_radius = 12.into();
        widget.weak_bg_fill = d.rail;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1_f32, d.accent);
    }
    let edit = slider.add(DragValue::new(value).speed(1.).range(0..=99).suffix("%"));
    let p = ui.painter();
    let track = resp.rect;
    let inset = track.height() * 0.08;
    let x = lerp(
        (track.left() + inset)..=(track.right() - inset),
        *value as f32 / 99.,
    );
    let y = track.center().y;
    if x - track.left() > 6. {
        p.rect_filled(
            box_at(track.left(), y - 4., x - track.left() - 5., 8.),
            4,
            d.accent,
        );
    }
    if track.right() - x > 6. {
        p.rect_filled(
            box_at(x + 5., y - 4., track.right() - x - 5., 8.),
            4,
            d.selection,
        );
    }
    let w = if resp.dragged() { 4. } else { 6. };
    p.rect_filled(center(pos2(x, y), w, 27.), 3, d.accent);
    focus(p, track, &resp, d);
    let response = resp.union(edit);
    response.drag_stopped() || (response.changed() && !response.dragged())
}

fn limits(ui: &mut Ui, d: Paint, panel: Rect, s: &mut State) -> bool {
    let tr = |a| d.tr(a);
    let p = ui.painter().clone();
    p.rect_filled(panel, 28, d.card);
    let r = panel.shrink2(vec2(20., 0.));
    let extra = (r.height() - 332.).max(0.);
    let header = 54. + extra * 0.08;
    heading(
        &p,
        d,
        box_at(r.left(), r.top() + 2. + extra * 0.04, r.width(), 52.),
        Glyph::Clock,
        tr(["Лимиты", "Limits", "Limiti", "限额"]),
    );
    let step = (r.height() - header - 10.) / 5.;
    let slot = |i: f32| box_at(r.left(), r.top() + header + i * step, r.width(), step);
    let mut preference = usize::from(s.five_tray);
    let periods = [
        tr(["Неделя", "Week", "Settimana", "一周"]),
        tr(["5 часов", "5 hours", "5 ore", "5 小时"]),
    ];
    let control = center(slot(0.).right_center() - vec2(86., 0.), 172., 42.);
    caption(
        &p,
        d,
        Rect::from_min_max(slot(0.).min, pos2(control.left() - 4., slot(0.).bottom())),
        tr([
            "Основной лимит",
            "Primary limit",
            "Limite principale",
            "主要限额",
        ]),
        "",
    );
    let mut dirty = choices(ui, d, control, "period", &periods, &mut preference, d.rail);
    s.five_tray = preference == 1;
    dirty |= toggle(
        ui,
        d,
        slot(1.),
        "dual",
        tr([
            "Показывать оба лимита",
            "Show both limits",
            "Mostra entrambi i limiti",
            "显示两种限额",
        ]),
        tr([
            "За 5 часов и за неделю",
            "5-hour and weekly",
            "5 ore e una settimana",
            "5 小时和每周",
        ]),
        &mut s.short,
        true,
    );
    dirty |= toggle(
        ui,
        d,
        slot(2.),
        "percent",
        tr([
            "Процент в трее",
            "Tray percentage",
            "Percentuale nella barra",
            "托盘百分比",
        ]),
        tr([
            "Остаток основного лимита",
            "Remaining primary quota",
            "Residuo del limite principale",
            "主要限额剩余量",
        ]),
        &mut s.tray_percent,
        true,
    );
    dirty |= toggle(
        ui,
        d,
        slot(3.),
        "redeem",
        tr([
            "Автосброс лимитов",
            "Use reset credits",
            "Usa crediti di ripristino",
            "使用重置次数",
        ]),
        tr([
            "Другие аккаунты, за 10 мин до истечения",
            "Other accounts, 10 min before expiry",
            "Altri account, 10 min prima della scadenza",
            "其他账户到期前 10 分钟",
        ]),
        &mut s.redeem,
        true,
    );
    let last = slot(4.);
    let mut label = last;
    label.max.x -= 172.;
    caption(
        &p,
        d,
        label,
        tr(["Порог уведомления", "Alert below", "Avvisa al", "提醒阈值"]),
        tr(["При 0% отключено", "0% disables", "0% disattiva", "0% 关闭"]),
    );
    dirty |= threshold(
        ui,
        d,
        center(last.right_center() - vec2(86., 0.), 172., 36.),
        &mut s.threshold,
    );
    dirty
}

impl App {
    pub fn settings(&mut self, ui: &mut Ui, d: Paint) -> bool {
        let tr = |a| d.tr(a);
        let h = ui.available_height().clamp(462., 600.);
        let width = ui.available_width();
        let gap = if h < 510. { 12. } else { 16. };
        let system_h = if h < 510. { 62. } else { 76. };
        let main_h = h - system_h - gap - 56.;
        let left_w = ((width - gap) * 0.48).max(360.);
        let (top, _) = ui.allocate_exact_size(vec2(width, main_h), Sense::hover());
        let left = box_at(top.left(), top.top(), left_w, main_h);
        let right = Rect::from_min_max(pos2(left.right() + gap, top.top()), top.max);
        let mut dirty = appearance(ui, d, left, &mut self.state, self.system_motion);
        dirty |= limits(ui, d, right, &mut self.state);
        ui.add_space(gap);
        let (system, _) = ui.allocate_exact_size(vec2(width, system_h), Sense::hover());
        ui.painter().rect_filled(system, 16, d.card);
        let mid = left.right() + gap / 2.;
        ui.painter().vline(
            mid,
            (system.top() + 16.)..=(system.bottom() - 16.),
            Stroke::new(1_f32, d.rail),
        );
        let startup_area = box_at(
            left.left() + 20.,
            system.top(),
            left.width() - 40.,
            system_h,
        );
        if toggle(
            ui,
            d,
            startup_area,
            "startup",
            tr([
                "Запускать с Windows",
                "Start with Windows",
                "Avvia con Windows",
                "开机启动",
            ]),
            "",
            &mut self.startup,
            !self.demo,
        ) {
            if let Err(e) = startup(Some(self.startup)) {
                self.startup = !self.startup;
                self.msg = e;
            }
        }
        let exit_area = box_at(
            right.left() + 20.,
            system.top(),
            right.width() - 40.,
            system_h,
        );
        dirty |= toggle(
            ui,
            d,
            exit_area,
            "exit",
            tr([
                "Выход при закрытии окна",
                "Exit on close",
                "Esci alla chiusura",
                "关闭时退出",
            ]),
            tr([
                "Иначе Nivo останется в трее",
                "Otherwise Nivo stays in the tray",
                "Altrimenti Nivo resta nella barra",
                "否则最小化到托盘",
            ]),
            &mut self.state.close_exit,
            true,
        );
        ui.add_space(12.);
        let (tools, _) = ui.allocate_exact_size(vec2(width, 44.), Sense::hover());
        text(
            ui.painter(),
            tools.left_center() + vec2(8., 0.),
            Align2::LEFT_CENTER,
            "Nivo 4.0",
            14.,
            d.dim,
            true,
        );
        if button(
            ui,
            d,
            center(tools.right_center() - vec2(201., 0.), 168., 40.),
            "folder",
            Glyph::Folder,
            tr(["Папка данных", "Data folder", "Cartella dati", "数据文件夹"]),
            "",
            C::TRANSPARENT,
            d.accent,
            !self.demo,
        ) && let Err(e) = std::process::Command::new("explorer.exe")
            .arg(root())
            .spawn()
        {
            self.msg = e.to_string();
        }
        if button(
            ui,
            d,
            center(tools.right_center() - vec2(55., 0.), 110., 40.),
            "exit-now",
            Glyph::Exit,
            tr(["Выйти", "Quit", "Esci", "退出"]),
            "",
            d.rail,
            d.danger,
            self.busy.is_none(),
        ) {
            self.quit = true;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close)
        }
        dirty
    }
}
