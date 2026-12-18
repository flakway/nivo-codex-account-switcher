use crate::{
    account::{self, Cancel, Status},
    core::state::{CoreState, Reply},
    ipc::protocol::{BusyKind, BusyState, DialogTarget, UiTab},
    meter, sample,
    store::Profile,
    switch,
    ui::{App, Dialog, fonts},
};
use eframe::egui::*;
use std::{path::PathBuf, sync::mpsc};

struct Screen {
    c: Context,
    app: App,
    time: f64,
    size: Vec2,
}

fn test_core(label: &str) -> (PathBuf, CoreState) {
    let dir = std::env::temp_dir().join(format!(
        "nivo-checks-{label}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = CoreState::from_loaded(dir.clone(), dir.join("global"), sample(), false);
    (dir, core)
}

#[test]
fn device_reset_dialog_opens_without_an_account_and_demo_never_resets() {
    let mut s = Screen::new();
    s.app.state.profiles.clear();
    s.frames(3);
    let button = s.text_pos("Байпас");
    s.click(button + vec2(5., 5.));
    s.frames(3);
    assert!(matches!(s.app.dialog, Some(Dialog::DeviceReset)));
    let confirm = s.text_pos("Сбросить и войти");
    s.click(confirm + vec2(5., 5.));
    s.frames(2);
    assert!(s.app.dialog.is_none());
    assert!(s.app.busy.is_none());
    assert!(s.app.last_backup.is_none());
}

#[test]
fn device_reset_dialog_fits_minimum_window_in_every_language() {
    let mut s = Screen::new();
    s.size = vec2(820., 560.);
    for lang in 0..4 {
        s.app.state.lang = lang;
        s.app.dialog = Some(Dialog::DeviceReset);
        s.frames(3);
        for shape in s.input(vec![]).shapes {
            if let Shape::Text(t) = shape.shape {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                assert!(
                    shape.clip_rect.expand(1.).contains_rect(r),
                    "clipped {}",
                    t.galley.text()
                );
                assert!(
                    Rect::from_min_size(Pos2::ZERO, s.size).contains_rect(r),
                    "offscreen {}",
                    t.galley.text()
                );
            }
        }
        s.escape();
        assert!(s.app.dialog.is_none());
    }
}

impl Screen {
    fn new() -> Self {
        let c = Context::default();
        fonts::install(&c);
        let app = App::new_for_test(sample());
        let mut screen = Self {
            c,
            app,
            time: 1.,
            size: vec2(920., 660.),
        };
        screen.frames(3);
        screen
    }
    fn input(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 1. / 60.;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            time: Some(self.time),
            ..Default::default()
        };
        self.c.run(raw, |ctx| self.app.draw(ctx))
    }
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.input(vec![]);
        }
    }
    fn click(&mut self, pos: Pos2) {
        self.input(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.input(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
    }
    fn escape(&mut self) {
        for pressed in [true, false] {
            self.input(vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            }]);
        }
    }
    fn text_positions(&mut self, needle: &str) -> Vec<Pos2> {
        self.input(vec![])
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(txt) if txt.galley.text() == needle => Some(txt.pos),
                _ => None,
            })
            .collect()
    }
    fn text_pos(&mut self, needle: &str) -> Pos2 {
        self.text_positions(needle)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("missing text {needle}"))
    }
}

#[test]
fn switching_requires_confirmation_and_moves_the_profile_to_front() {
    let mut s = Screen::new();
    // Clicking the active card is passive.
    s.click(pos2(500., 260.));
    assert!(s.app.dialog.is_none());
    assert_eq!(s.app.state.profiles[0].id, 1);
    // Switching requires a separate action.
    let arrow = s.text_pos("Переключить");
    s.click(arrow);
    assert!(matches!(s.app.dialog, Some(Dialog::Select(2))));
    s.frames(3);
    s.escape();
    s.frames(3);
    assert!(s.app.dialog.is_none());
    assert_eq!(s.app.state.profiles[0].id, 1);
    let arrow = s.text_pos("Переключить");
    s.click(arrow);
    s.frames(3);
    assert_eq!(s.text_positions("studio@example.test").len(), 2);
    assert_eq!(s.text_positions("personal@example.test").len(), 2);
    let confirm = s.text_pos("Сменить");
    s.click(confirm);
    s.frames(3);
    assert!(s.app.dialog.is_none());
    assert_eq!(s.app.state.profiles[0].id, 2);
    assert_eq!(s.app.state.selected, Some(2));
}

#[test]
fn note_edit_and_remove_use_the_selected_target() {
    let mut s = Screen::new();
    let pencil = pos2(345., 251.);
    s.click(pencil);
    s.frames(3);
    assert!(matches!(s.app.dialog, Some(Dialog::Edit(1, _))));
    if let Some(Dialog::Edit(_, text)) = &mut s.app.dialog {
        *text = "   Личный   ".into();
    }
    let save = s.text_pos("Сохранить");
    s.click(save);
    s.frames(2);
    assert_eq!(s.app.state.profiles[0].note, "Личный");
    assert_eq!(s.app.state.profiles[0].title(), "Личный");
    // Cancelling a removal changes nothing.
    s.click(pos2(862., 420.));
    s.frames(4);
    let remove = s.text_pos("Убрать из списка");
    s.click(remove);
    s.frames(3);
    assert!(matches!(s.app.dialog, Some(Dialog::Remove(2))));
    s.escape();
    s.frames(3);
    assert_eq!(s.app.state.profiles.len(), 2);
    s.click(pos2(862., 420.));
    s.frames(4);
    let remove = s.text_pos("Убрать из списка");
    s.click(remove);
    s.frames(3);
    let confirm = s.text_pos("Убрать");
    s.click(confirm);
    s.frames(2);
    assert_eq!(s.app.state.profiles.len(), 1);
    assert_eq!(s.app.state.profiles[0].id, 1);
}

#[test]
fn preferences_are_available_and_escape_returns_to_accounts() {
    let mut s = Screen::new();
    let settings = s.text_pos("Настройки");
    s.click(settings);
    s.frames(2);
    assert!(s.app.tab);
    let rose = s.text_pos("Роза");
    s.click(rose);
    s.frames(2);
    assert_eq!(s.app.state.color, 2);
    s.escape();
    s.frames(2);
    assert!(!s.app.tab);
    // The settings tab is reached again through the header.
    let settings = s.text_pos("Настройки");
    s.click(settings);
    s.frames(2);
    assert!(s.app.tab);
}

#[test]
fn long_lists_scroll_below_a_fixed_header() {
    let mut s = Screen::new();
    for id in 6..20 {
        s.app.state.profiles.push(Profile {
            id,
            name: format!("{id}@example.test"),
            ..Default::default()
        })
    }
    s.frames(3);
    let header = s.text_pos("Nivo");
    let before = s.text_pos("studio@example.test");
    s.input(vec![
        Event::PointerMoved(pos2(700., 500.)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -400.),
            modifiers: Modifiers::NONE,
        },
    ]);
    s.frames(4);
    let after = s.text_pos("studio@example.test");
    assert!(after.y < before.y - 100., "{before:?} {after:?}");
    assert_eq!(s.text_pos("Nivo"), header);
    s.frames(40);
    // The active card stays fixed. A scrolled-out switch button must not receive the click.
    s.click(pos2(764., 240.));
    assert!(s.app.dialog.is_none());
    let visible = s
        .text_positions("Переключить")
        .into_iter()
        .find(|pt| (385.0..610.0).contains(&pt.y))
        .unwrap();
    s.click(visible);
    assert!(matches!(s.app.dialog, Some(Dialog::Select(id)) if id >= 6));
}

#[test]
fn tray_never_switches_a_profile_silently() {
    let mut s = Screen::new();
    s.app.apply_focus(Some(UiTab::Settings), None);
    assert!(s.app.tab);
    for id in [1, 999] {
        s.app
            .apply_focus(None, Some(DialogTarget::SelectProfile { profile_id: id }));
        assert!(s.app.dialog.is_none());
    }
    s.app.apply_focus(
        Some(UiTab::Accounts),
        Some(DialogTarget::SelectProfile { profile_id: 2 }),
    );
    assert!(!s.app.tab);
    assert!(matches!(s.app.dialog, Some(Dialog::Select(2))));
    s.app.apply_focus(
        Some(UiTab::Accounts),
        Some(DialogTarget::SelectProfile { profile_id: 1 }),
    );
    assert!(matches!(s.app.dialog, Some(Dialog::Select(2))));
    assert_eq!(s.app.state.profiles[0].id, 1);
}

#[test]
fn quota_failure_clears_stale_data_and_refresh_keeps_the_selection() {
    let (dir, mut core) = test_core("quota");
    let mut s = Screen::new();
    core.state_mut().select(2).unwrap();
    core.state_mut().tray_percent = true;
    let (tx, rx) = mpsc::channel();
    core.attach_test_task(BusyKind::Refresh, Cancel::default(), rx);
    tx.send(Reply::Data(2, Err("Timeout".into()))).unwrap();
    core.drain_replies();
    s.app.apply_snapshot(core.snapshot());
    let active = s.app.state.active().unwrap();
    assert_eq!(active.id, 2);
    assert!(active.data.is_none());
    assert_eq!(active.error, "Время ожидания истекло");
    assert_eq!(meter::value(&s.app.state), None);
    tx.send(Reply::Data(
        2,
        Ok(Status {
            email: "new@example.test".into(),
            week: Some(account::Window {
                left: 0,
                reset: None,
            }),
            ..Default::default()
        }),
    ))
    .unwrap();
    drop(tx);
    core.drain_replies();
    s.app.apply_snapshot(core.snapshot());
    assert!(s.app.busy.is_none());
    let active = s.app.state.active().unwrap();
    assert_eq!(active.id, 2);
    assert!(active.error.is_empty());
    assert_eq!(active.name, "new@example.test");
    assert_eq!(meter::value(&s.app.state), Some(0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_successful_switch_commits_only_the_real_selection() {
    let (dir, mut core) = test_core("switch-ok");
    let mut s = Screen::new();
    core.state_mut().profiles.push(Profile {
        id: 9,
        name: "group@example.test".into(),
        ..Default::default()
    });
    let (tx, rx) = mpsc::channel();
    core.attach_test_task(BusyKind::Switching, Cancel::default(), rx);
    tx.send(Reply::Switched(
        9,
        Ok(switch::Outcome {
            desktop_restarted: false,
            warning: None,
        }),
    ))
    .unwrap();
    drop(tx);
    core.drain_replies();
    s.app.apply_snapshot(core.snapshot());
    assert!(s.app.busy.is_none());
    assert!(!s.app.is_switching());
    assert_eq!(s.app.state.profiles[0].id, 9);
    assert_eq!(s.app.state.selected, Some(9));
    assert!(!s.app.msg.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn more_menu_moves_only_inactive_rows_and_edits_by_id() {
    let mut s = Screen::new();
    s.app.state.profiles.push(Profile {
        id: 3,
        name: "third@example.test".into(),
        ..Default::default()
    });
    s.frames(3);
    s.click(pos2(862., 420.));
    s.frames(4);
    let down = s.text_pos("Ниже");
    s.click(down);
    s.frames(4);
    assert_eq!(
        s.app
            .state
            .profiles
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [1, 3, 2]
    );
    assert_eq!(s.app.state.selected, Some(1));
    s.click(pos2(862., 420.));
    s.frames(4);
    let edit = s.text_pos("Заметка");
    s.click(edit);
    s.frames(3);
    assert!(matches!(s.app.dialog, Some(Dialog::Edit(3, _))));
}

#[test]
fn failed_switch_keeps_account_and_surfaces_the_error() {
    let (dir, mut core) = test_core("switch-err");
    let mut s = Screen::new();
    let (tx, rx) = mpsc::channel();
    core.attach_test_task(BusyKind::Switching, Cancel::default(), rx);
    tx.send(Reply::Switched(2, Err("Timeout".into()))).unwrap();
    drop(tx);
    core.drain_replies();
    s.app.apply_snapshot(core.snapshot());
    assert_eq!(s.app.state.selected, Some(1));
    assert!(!s.app.is_switching());
    assert!(!s.text_positions("Время ожидания истекло").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn both_periods_follow_the_same_preference_and_use_the_correct_reset() {
    let mut s = Screen::new();
    s.app.state.short = true;
    s.app.state.five_tray = true;
    s.frames(2);
    assert!(s.text_pos("54%").x < s.text_pos("83%").x);
    assert!(s.text_pos("42%").y < s.text_pos("56%").y);
    s.app.state.short = false;
    assert!(s.text_positions("83%").is_empty());
    assert!(s.text_positions("56%").is_empty());
    s.app.state.profiles[1].data.as_mut().unwrap().short = None;
    assert_eq!(s.text_positions("56%").len(), 1);
}

#[test]
fn import_is_persisted_even_if_the_fetched_name_is_unchanged() {
    let (dir, mut core) = test_core("import");
    let (tx, rx) = mpsc::channel();
    core.attach_test_task(BusyKind::Import, Cancel::default(), rx);
    tx.send(Reply::Imported(Ok((
        27,
        Status {
            email: "third@example.test".into(),
            ..Default::default()
        },
    ))))
    .unwrap();
    drop(tx);
    core.drain_replies();
    assert_eq!(core.last_good().profiles[2].id, 27);
    assert_eq!(core.last_good().profiles[2].name, "third@example.test");
    assert_eq!(core.state().selected, Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn background_refresh_keeps_list_in_place_and_can_be_cancelled() {
    let mut s = Screen::new();
    let position = s.text_pos("Переключить");
    s.app.busy = Some(BusyState {
        kind: BusyKind::Refresh,
        cancelling: false,
    });
    s.frames(3);
    assert_eq!(s.text_pos("Переключить"), position);
    s.click(position);
    assert!(s.app.dialog.is_none());
    s.click(pos2(703., 40.));
    assert!(s.app.busy.unwrap().cancelling);
}

#[test]
fn long_note_does_not_hide_the_target_in_confirmation() {
    let mut s = Screen::new();
    s.app.state.profiles[1].note = "Клиентский проект ".repeat(9);
    s.frames(2);
    let at = s.text_pos("Переключить");
    s.click(at);
    s.frames(3);
    assert_eq!(s.text_positions("studio@example.test").len(), 2);
    let cancel = s.text_pos("Отмена");
    s.click(cancel);
    assert_eq!(s.app.state.selected, Some(1));
    assert!(s.app.dialog.is_none());
}

#[test]
fn settings_content_is_fully_visible_on_the_click_frame() {
    let mut s = Screen::new();
    let pos = s.text_pos("Настройки") + vec2(5., 5.);
    s.input(vec![Event::PointerMoved(pos)]);
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.input(vec![button(true)]);
    let first = s.input(vec![button(false)]);
    let heading = |frame: FullOutput| {
        frame
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                Shape::Text(t) if t.galley.text() == "Оформление" => {
                    Some((t.pos, t.fallback_color.a()))
                }
                _ => None,
            })
            .expect("settings should appear immediately")
    };
    let (pos, opacity) = heading(first);
    assert_eq!(opacity, 255);
    s.frames(18);
    assert_eq!(heading(s.input(vec![])), (pos, opacity));
}

#[test]
fn settings_fit_minimum_window_in_every_language() {
    let mut s = Screen::new();
    s.app.tab = true;
    s.size = vec2(820., 560.);
    s.app.system_motion = false;
    for lang in 0..4 {
        s.app.state.lang = lang;
        s.frames(3);
        let mut count = 0;
        for shape in s.input(vec![]).shapes {
            if let Shape::Text(t) = shape.shape {
                count += 1;
                let label = t.galley.text();
                assert!(!t.galley.elided, "truncated {label}");
                let r = t.galley.rect.translate(t.pos.to_vec2());
                assert!(
                    shape.clip_rect.expand(1.).contains_rect(r),
                    "clipped {label} {r:?}"
                );
                assert!(
                    Rect::from_min_size(Pos2::ZERO, s.size).contains_rect(r),
                    "offscreen {label}"
                );
            }
        }
        assert!(count >= 30, "{count}");
    }
}

#[test]
fn settings_controls_save_and_return_to_the_correct_account_view() {
    let mut s = Screen::new();
    s.app.tab = true;
    s.frames(4);
    for label in [
        "5 часов",
        "Показывать оба лимита",
        "Процент в трее",
        "Выход при закрытии окна",
        "Меньше анимаций",
        "Мята",
        "Тёмная",
        "Автосброс лимитов",
    ] {
        let at = s.text_pos(label);
        s.click(at + vec2(5., 6.));
        s.frames(3);
    }
    let st = &s.app.last_good;
    assert_eq!((st.color, st.theme), (1, 2));
    assert!(st.five_tray && st.short && st.tray_percent && st.close_exit && st.reduce_motion);
    assert!(!st.redeem);
    s.escape();
    s.frames(3);
    assert_eq!(s.app.state.selected, Some(1));
    assert!(s.text_pos("54%").x < s.text_pos("83%").x);
}

#[test]
fn threshold_drag_saves_the_final_value() {
    let mut s = Screen::new();
    s.app.tab = true;
    s.frames(4);
    let at = pos2(710., 452.);
    let end = pos2(760., 452.);
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    s.input(vec![Event::PointerMoved(at)]);
    s.input(vec![press(at, true)]);
    s.input(vec![Event::PointerMoved(end)]);
    assert!((45..=60).contains(&s.app.state.threshold));
    assert_eq!(s.app.last_good.threshold, 0);
    s.input(vec![press(end, false)]);
    s.frames(2);
    assert_eq!(s.app.last_good.threshold, s.app.state.threshold);
}

#[test]
fn direct_palette_animation_avoids_unrelated_hues() {
    let mut s = Screen::new();
    s.app.state.color = 2;
    for _ in 0..20 {
        let color = s
            .input(vec![])
            .shapes
            .into_iter()
            .find_map(|s| match s.shape {
                Shape::Rect(r) if r.rect.size() == vec2(38., 38.) => Some(r.fill),
                _ => None,
            })
            .unwrap();
        assert!(color.r() > 90);
    }
}
