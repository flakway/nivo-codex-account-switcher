use super::{App, Dialog, design};
use crate::store::Profile;
use design::*;
use eframe::egui::*;

fn identity(ui: &mut Ui, d: Paint, p: &Profile, active: bool) {
    let named = p.title() != p.name;
    let (r, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), if named { 66. } else { 54. }),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(r, 14, if active { d.rail } else { d.container });
    let at = r.left_center() + vec2(27., 0.);
    glyph(
        painter,
        at,
        if active {
            Glyph::Profiles
        } else {
            Glyph::Arrow
        },
        21.,
        d.accent,
        0.,
    );
    let w = r.width() - 64.;
    let y = r.center().y;
    let x = r.left() + 48.;
    let mut cut = clipped_line(
        painter,
        box_at(x, y - if named { 23. } else { 12. }, w, 24.),
        p.title(),
        16.,
        d.ink,
        !active,
    );
    if named {
        cut |= clipped_line(painter, box_at(x, y, w, 21.), &p.name, 14., d.dim, false);
    }
    if cut {
        ui.interact(r, Id::new(("identity", p.id)), Sense::hover())
            .on_hover_text(format!("{}\n{}", p.title(), p.name));
    }
}
impl App {
    pub fn dialog_view(&mut self, c: &Context, d: Paint) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        if matches!(dialog, Dialog::DeviceReset) {
            self.device_reset_dialog(c, d);
            return;
        }
        let tr = |s| d.tr(s);
        let target = match &dialog {
            Dialog::DeviceReset => None,
            Dialog::Edit(id, _) | Dialog::Remove(id) | Dialog::Select(id) => Some(*id),
        };
        let Some(profile) = target
            .and_then(|id| self.state.profiles.iter().find(|p| p.id == id))
            .cloned()
        else {
            return;
        };
        let cancel = tr(["Отмена", "Cancel", "Annulla", "取消"]);
        let title = match &dialog {
            Dialog::DeviceReset => unreachable!(),
            Dialog::Edit(..) => tr(["Заметка", "Note", "Nota", "备注"]),
            Dialog::Remove(_) => tr([
                "Убрать из списка",
                "Remove from list",
                "Rimuovi dalla lista",
                "从列表移除",
            ]),
            Dialog::Select(_) => tr([
                "Сменить аккаунт?",
                "Switch accounts?",
                "Cambiare account?",
                "切换账户？",
            ]),
        };
        let confirm = match &dialog {
            Dialog::DeviceReset => unreachable!(),
            Dialog::Edit(..) => tr(["Сохранить", "Save", "Salva", "保存"]),
            Dialog::Remove(_) => tr(["Убрать", "Remove", "Rimuovi", "移除"]),
            Dialog::Select(_) => tr(["Сменить", "Switch", "Cambia", "切换"]),
        };
        let source = self.state.active().cloned();
        let modal_id = Id::new((
            "dialog",
            match &dialog {
                Dialog::DeviceReset => unreachable!(),
                Dialog::Edit(id, _) => (0_u8, *id),
                Dialog::Remove(id) => (1, *id),
                Dialog::Select(id) => (2, *id),
            },
        ));
        let frame = Frame::NONE
            .fill(d.card)
            .corner_radius(shape::DIALOG)
            .inner_margin(24);
        let modal = Modal::new(modal_id)
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(95))
            .area(Modal::default_area(modal_id).anchor(Align2::CENTER_CENTER, vec2(0., 0.)));
        let mut commit = false;
        let mut dismiss = false;
        let confirm_enabled = match &dialog {
            Dialog::Select(_) => self.busy.is_none(),
            _ => true,
        };
        let content = |ui: &mut Ui| {
            ui.set_width(416.);
            ui.spacing_mut().item_spacing = vec2(8., 10.);
            ui.visuals_mut().override_text_color = Some(d.ink);
            ui.style_mut().override_font_id = Some(FontId::proportional(15.));
            let (head, _) = ui.allocate_exact_size(vec2(416., 40.), Sense::hover());
            ui.painter().text(
                head.left_center(),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(24.),
                d.ink,
            );
            match &mut dialog {
                Dialog::DeviceReset => unreachable!(),
                Dialog::Select(_) => {
                    if let Some(source) = &source {
                        identity(ui, d, source, true);
                    }
                    identity(ui, d, &profile, false);
                    ui.label(tr([
                        "Сохраните работу перед сменой аккаунта. Если Codex Desktop открыт, он перезапустится. В открытых окнах CLI останется прежний аккаунт.",
                        "Save your work first. Codex Desktop will restart if open. Existing CLI windows will keep using the previous account.",
                        "Salva il lavoro. Se aperto, Codex Desktop si riavvierà. Le finestre CLI aperte manterranno l’account precedente.",
                        "请先保存工作。已打开的 Codex Desktop 会重启。现有 CLI 窗口仍将使用原账户。",
                    ]));
                }
                Dialog::Remove(_) => {
                    identity(ui, d, &profile, false);
                    ui.label(tr([
                        "Файлы профиля и вход останутся на компьютере.",
                        "Profile files and the Codex login stay on this computer.",
                        "I file e l’accesso a Codex resteranno sul computer.",
                        "账户文件和 Codex 登录将保留在此电脑上。",
                    ]));
                }
                Dialog::Edit(_, s) => {
                    ui.label(profile.name.clone());
                    Frame::NONE
                        .fill(d.paper)
                        .corner_radius(14)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            let response = ui.add(
                                TextEdit::singleline(s)
                                    .desired_width(f32::INFINITY)
                                    .char_limit(180)
                                    .font(FontId::proportional(16.))
                                    .hint_text(tr(["Заметка", "Note", "Nota", "备注"]))
                                    .frame(false),
                            );
                            if ui.memory(|m| m.focused().is_none()) {
                                response.request_focus()
                            }
                            if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                commit = true;
                            }
                        });
                }
            }
            ui.add_space(8.);
            let (actions, _) = ui.allocate_exact_size(vec2(416., 46.), Sense::hover());
            if pill(
                ui,
                d,
                center(actions.right_center() - vec2(198., 0.), 108., 42.),
                "dialog-cancel",
                cancel,
                C::TRANSPARENT,
                d.accent,
                true,
            ) {
                dismiss = true;
            }
            let removing = matches!(dialog, Dialog::Remove(_));
            if pill(
                ui,
                d,
                center(actions.right_center() - vec2(68., 0.), 136., 42.),
                "dialog-confirm",
                confirm,
                if removing { d.danger } else { d.accent },
                d.on,
                confirm_enabled,
            ) {
                commit = true;
            }
        };
        let modal = modal.show(c, content);
        if modal.should_close() {
            dismiss = true;
        }
        if dismiss {
            return;
        }
        if !commit {
            self.dialog = Some(dialog);
            return;
        }
        match dialog {
            Dialog::DeviceReset => unreachable!(),
            Dialog::Edit(id, s) => self.commit_edit_note(id, s),
            Dialog::Remove(id) => self.commit_remove_profile(id),
            Dialog::Select(id) => self.commit_select_profile(id),
        }
    }
    fn device_reset_dialog(&mut self, c: &Context, d: Paint) {
        let tr = |s| d.tr(s);
        let mut commit = false;
        let mut dismiss = false;
        let mut open_backup = false;
        let has_backup = self.last_backup.is_some();
        let id = Id::new("device-reset-dialog");
        let modal = Modal::new(id)
            .frame(
                Frame::NONE
                    .fill(d.card)
                    .corner_radius(shape::DIALOG)
                    .inner_margin(24),
            )
            .backdrop_color(Color32::from_black_alpha(95))
            .area(Modal::default_area(id).anchor(Align2::CENTER_CENTER, Vec2::ZERO))
            .show(c, |ui| {
                ui.set_width(416.);
                ui.spacing_mut().item_spacing = vec2(8., 14.);
                ui.visuals_mut().override_text_color = Some(d.ink);
                ui.style_mut().override_font_id = Some(FontId::proportional(15.));
                ui.label(
                    RichText::new(tr([
                        "Байпас лимита устройств",
                        "Device limit reset",
                        "Reimposta limite dispositivi",
                        "重置设备限制",
                    ]))
                    .size(23.),
                );
                ui.label(tr([
                    "Codex Desktop закроется, текущие задачи прервутся. После резервного копирования сбросятся локальные данные устройства. Вход откроется в отдельном профиле браузера.",
                    "Codex Desktop will close and interrupt running tasks. Local device data will be reset after a backup. Sign-in opens in a separate browser profile.",
                    "Codex Desktop si chiuderà interrompendo le attività. Dopo il backup verranno reimpostati i dati locali. L’accesso si aprirà in un profilo del browser separato.",
                    "Codex Desktop 将关闭并中断任务。备份后将重置本地设备数据，登录将在独立的浏览器配置文件中打开。",
                ]));
                ui.label(tr([
                    "Сохранённые аккаунты и переписки остаются. Результат входа определяет сервер.",
                    "Saved accounts and conversations stay. The server determines the sign-in result.",
                    "Account e conversazioni salvati restano. L’esito dell’accesso dipende dal server.",
                    "已保存的账户和对话将保留，登录结果由服务器决定。",
                ]));
                if has_backup
                    && ui
                        .link(tr([
                            "Открыть резервную копию",
                            "Open backup",
                            "Apri backup",
                            "打开备份",
                        ]))
                        .clicked()
                {
                    open_backup = true;
                }
                let (actions, _) = ui.allocate_exact_size(vec2(416., 46.), Sense::hover());
                dismiss = pill(
                    ui,
                    d,
                    center(actions.left_center() + vec2(54., 0.), 108., 42.),
                    "device-reset-cancel",
                    tr(["Отмена", "Cancel", "Annulla", "取消"]),
                    C::TRANSPARENT,
                    d.accent,
                    true,
                );
                commit = pill(
                    ui,
                    d,
                    center(actions.right_center() - vec2(136., 0.), 272., 42.),
                    "device-reset-confirm",
                    tr([
                        "Сбросить и войти",
                        "Reset and sign in",
                        "Reimposta e accedi",
                        "重置并登录",
                    ]),
                    d.accent,
                    d.on,
                    self.busy.is_none(),
                );
            });
        if open_backup {
            self.open_last_backup();
        }
        if commit {
            self.begin_device_reset();
        } else if !dismiss && !modal.should_close() {
            self.dialog = Some(Dialog::DeviceReset);
        }
    }
}
