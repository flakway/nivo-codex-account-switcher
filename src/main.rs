#![windows_subsystem = "windows"]
mod account;
mod credits;
mod design;
mod device_reset;
mod device_sqlite;
mod dialogs;
mod fonts;
mod meter;
mod preview;
mod settings;
mod store;
mod switch;
mod view;
mod wake;
use account::{Cancel, Status};
use eframe::egui::*;
use std::{
    sync::{atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};
use store::*;
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent, menu::MenuEvent};
include!("logo.rs");
fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    let smoke = std::env::args().any(|a| a == "--smoke");
    let bg = std::env::args().any(|a| a == "--background");
    let dir = root();
    let mut state: State;
    let mut lock = None;
    if demo || smoke {
        state = sample();
        for arg in std::env::args() {
            match arg.as_str() {
                "--dark" => state.theme = 2,
                "--empty" => state.profiles.clear(),
                "--solo" => state.profiles.truncate(1),
                "--many" => {
                    for i in 6..25 {
                        let Some(mut p) = state.profiles.first().cloned() else {
                            break;
                        };
                        p.id = i;
                        p.name = format!("workspace-{i}@example.test");
                        p.note = String::new();
                        state.profiles.push(p);
                    }
                }
                "--dual" => state.short = true,
                "--preferences" => {
                    state.threshold = 15;
                    state.tray_percent = true;
                    state.five_tray = true;
                    state.short = true;
                }
                "--english" => state.lang = 1,
                "--italian" => state.lang = 2,
                "--chinese" => state.lang = 3,
                "--mint" => state.color = 1,
                "--rose" => state.color = 2,
                "--long" => {
                    for p in &mut state.profiles {
                        p.note = format!(
                            "Рабочий аккаунт для совместных проектов студии дизайна • {}",
                            p.id
                        );
                        p.name = format!(
                            "workspace-{}-design-and-development-team@example.test",
                            p.id
                        );
                    }
                }
                _ => {}
            }
        }
        state.normalize();
    } else {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return fail(&e.to_string());
        }
        let file = match std::fs::File::create(dir.join("instance.lock")) {
            Ok(f) => f,
            Err(e) => return fail(&e.to_string()),
        };
        if file.try_lock().is_err() {
            let _ = std::fs::write(dir.join("show"), []);
            wake::signal_existing();
            return;
        }
        lock = Some(file);
        state = match State::load(&dir) {
            Ok(s) => s,
            Err(e) => return fail(&e),
        };
        match switch::prepare(&mut state, &dir, &global_home()) {
            Ok(true) => {
                if let Err(e) = state.save(&dir) {
                    return fail(&e);
                }
            }
            Ok(false) => {}
            Err(e) => return fail(&e),
        }
    }
    let icon = IconData {
        rgba: logo(),
        width: 64,
        height: 64,
    };
    let narrow = smoke && std::env::args().any(|a| a == "--small");
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Nivo")
            .with_inner_size(if narrow { [820., 560.] } else { [920., 660.] })
            .with_min_inner_size([820., 560.])
            .with_icon(icon)
            .with_visible(!bg),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "Nivo",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, state, demo || smoke, smoke)))),
    ) {
        fail(&e.to_string())
    }
    drop(lock);
}
fn fail(message: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: usize, text: *const u16, title: *const u16, flags: u32) -> i32;
    }
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Nivo".encode_utf16().chain([0]).collect();
    // The UTF-16 buffers live until the modal call returns.
    unsafe {
        MessageBoxW(0, text.as_ptr(), title.as_ptr(), 16);
    }
}

fn sample() -> State {
    let mut s = State {
        theme: 1,
        ..Default::default()
    };
    for (id, name, left, short) in [
        (1, "personal@example.test", 83, 54),
        (2, "studio@example.test", 56, 42),
    ] {
        s.profiles.push(Profile {
            id,
            name: name.into(),
            data: Some(Status {
                email: name.into(),
                plan: "Plus".into(),
                week: Some(account::Window {
                    left,
                    reset: Some(1857700000),
                }),
                short: Some(account::Window {
                    left: short,
                    reset: Some(1857700000 - 8 * 3600),
                }),
                credits: Some(2),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    s.selected = Some(1);
    s
}
#[derive(Clone, Debug)]
enum Dialog {
    DeviceReset,
    Edit(u64, String),
    Remove(u64),
    Select(u64),
}
fn account_message(message: &str, lang: usize) -> String {
    let text = match message {
        "ChatGPT login required" => [
            "Войдите в Codex через браузер",
            "Sign in to Codex in your browser",
            "Accedi a Codex nel browser",
            "请在浏览器中登录 Codex",
        ][lang],
        "Timeout" => [
            "Время ожидания истекло",
            "Timed out",
            "Tempo scaduto",
            "请求超时",
        ][lang],
        "Codex disconnected" => [
            "Codex завершил соединение",
            "Codex disconnected",
            "Codex si è disconnesso",
            "Codex 已断开连接",
        ][lang],
        "Cancelled" => ["Отменено", "Cancelled", "Annullato", "已取消"][lang],
        "Codex CLI unavailable. Set NIVO_CODEX or TAKT_CODEX." => [
            "Укажите путь к codex.exe в NIVO_CODEX или TAKT_CODEX",
            message,
            "Indica codex.exe in NIVO_CODEX o TAKT_CODEX",
            "请在 NIVO_CODEX 或 TAKT_CODEX 中设置 codex.exe 路径",
        ][lang],
        "This profile has no saved login. Sign in to it again before switching." => [
            "У профиля нет сохранённого входа. Войдите в него заново.",
            message,
            "Il profilo non ha un accesso salvato. Accedi di nuovo.",
            "该账户没有已保存的登录，请重新登录。",
        ][lang],
        "This profile login cannot be verified. Sign in to it again." => [
            "Не удалось проверить вход профиля. Войдите в него заново.",
            message,
            "Impossibile verificare l’accesso del profilo. Accedi di nuovo.",
            "无法验证该账户登录，请重新登录。",
        ][lang],
        "Unsupported Codex login format" => [
            "Неподдерживаемый формат входа Codex",
            message,
            "Formato di accesso Codex non supportato",
            "不支持的 Codex 登录格式",
        ][lang],
        "The selected login could not be verified; the previous login was restored." => [
            "Не удалось проверить выбранный вход; прежний вход восстановлен.",
            message,
            "Impossibile verificare l’accesso scelto; ripristinato quello precedente.",
            "无法验证所选登录，已恢复原登录。",
        ][lang],
        _ => message,
    };
    text.to_owned()
}
fn windows_motion() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut i32, flags: u32) -> i32;
    }
    let mut on = 1;
    // SPI_GETCLIENTAREAANIMATION writes a Windows BOOL.
    unsafe {
        SystemParametersInfoW(0x1042, 0, &mut on, 0);
    }
    on != 0
}
enum Reply {
    DeviceProgress(String),
    DeviceReset(account::Result<std::path::PathBuf>),
    Data(u64, account::Result<Status>),
    Imported(account::Result<(u64, Status)>),
    Switched(u64, account::Result<switch::Outcome>),
}
struct App {
    state: State,
    tab: bool,
    demo: bool,
    smoke: bool,
    capture: preview::Capture,
    frame: u32,
    busy: Option<(Cancel, mpsc::Receiver<Reply>)>,
    msg: String,
    last: Instant,
    tray: Option<TrayIcon>,
    tray_value: Option<(u64, bool)>,
    tray_label: String,
    tray_items: meter::Items,
    startup: bool,
    dialog: Option<Dialog>,
    system_motion: bool,
    wake_hwnd: Option<isize>,
    event_wake: bool,
    persist_error: String,
    login: bool,
    switching: bool,
    resetting: bool,
    last_backup: Option<std::path::PathBuf>,
    last_good: State,
    quit: bool,
}
impl App {
    fn new(cc: &eframe::CreationContext, state: State, demo: bool, smoke: bool) -> Self {
        fonts::install(&cc.egui_ctx);
        let wake_hwnd = if demo { None } else { wake::install(cc) };
        let event_wake = wake_hwnd.is_some();
        if let Some(hwnd) = wake_hwnd {
            wake::watch_show(store::root().join("show"), hwnd);
        }
        let tray_items = meter::Items::from_state(&state);
        let menu = tray_items.menu();
        let tray = TrayIconBuilder::new()
            .with_tooltip("Nivo")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(tray_icon::Icon::from_rgba(logo(), 64, 64).unwrap())
            .build()
            .ok()
            .filter(|_| demo || event_wake);
        if tray.is_none() {
            cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::Visible(true))
        }
        let mut app = Self {
            last_good: state.clone(),
            state,
            tab: std::env::args().any(|a| a == "--settings"),
            system_motion: windows_motion(),
            wake_hwnd,
            event_wake,
            persist_error: String::new(),
            login: false,
            switching: false,
            resetting: false,
            last_backup: None,
            demo,
            smoke,
            capture: preview::Capture::new(smoke && std::env::args().any(|a| a == "--motion")),
            frame: 0,
            busy: None,
            msg: String::new(),
            last: Instant::now(),
            tray,
            tray_value: None,
            tray_label: String::new(),
            tray_items,
            startup: startup(None).unwrap_or(false),
            dialog: None,
            quit: false,
        };
        if smoke && std::env::args().any(|a| a == "--switch") && app.state.profiles.len() > 1 {
            app.dialog = Some(Dialog::Select(app.state.profiles[1].id));
        }
        if smoke && std::env::args().any(|a| a == "--device-reset") {
            app.dialog = Some(Dialog::DeviceReset);
        }
        if !app.state.profiles.is_empty() {
            app.refresh(None);
        }
        app
    }

    fn save(&mut self) {
        if !self.demo
            && let Err(e) = self.state.save(&root())
        {
            self.persist_error = e;
            self.state = self.last_good.clone();
            return;
        }
        self.persist_error.clear();
        self.last_good = self.state.clone();
        self.update_menu();
    }
    /// After the global credential changed, the visible selection must follow
    /// the real login even when writing state.json fails.
    fn save_after_switch(&mut self) {
        if !self.demo
            && let Err(e) = self.state.save(&root())
        {
            self.persist_error = e;
        } else {
            self.persist_error.clear();
        }
        self.last_good = self.state.clone();
        self.update_menu();
    }
    fn update_menu(&mut self) {
        if let Some(tray) = &self.tray {
            let items = meter::Items::from_state(&self.state);
            if items != self.tray_items {
                tray.set_menu(Some(Box::new(items.menu())));
                self.tray_items = items;
            }
        }
    }
    fn refresh(&mut self, add: Option<u64>) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.login = add.is_some();
        self.switching = false;
        self.last = Instant::now();
        self.msg.clear();
        let ids: Vec<u64> = if let Some(id) = add {
            vec![id]
        } else {
            self.state.profiles.iter().map(|p| p.id).collect()
        };
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        let wake_hwnd = self.wake_hwnd;
        self.busy = Some((stop.clone(), rx));
        let redeem = self.state.redeem && add.is_none();
        let active = self.state.active().map(|p| p.id);
        thread::spawn(move || {
            for id in ids {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                // The active profile is the real global Codex login, so its
                // quota and identity are read from that live home. Saved
                // profiles use their own private homes.
                let path = if add.is_none() && Some(id) == active {
                    std::path::PathBuf::new()
                } else {
                    home(id)
                };
                let result = if add.is_some() {
                    account::login(&path, &stop)
                } else {
                    Ok(())
                }
                .and_then(|_| account::read(&path, &stop, redeem && Some(id) != active));
                if stop.load(Ordering::Acquire) || tx.send(Reply::Data(id, result)).is_err() {
                    break;
                }
                wake::wake(wake_hwnd);
            }
            wake::wake(wake_hwnd);
        });
    }
    fn begin_login(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        let mut id = chrono::Utc::now().timestamp_millis().max(1) as u64;
        while self.state.profiles.iter().any(|p| p.id == id) || home(id).exists() {
            id = id.wrapping_add(1).max(1);
        }
        self.refresh(Some(id));
    }
    fn begin_device_reset(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        let mut id = chrono::Utc::now().timestamp_millis().max(1) as u64;
        while self.state.profiles.iter().any(|p| p.id == id) || home(id).exists() {
            id = id.wrapping_add(1).max(1);
        }
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        self.busy = Some((stop.clone(), rx));
        self.resetting = true;
        self.login = false;
        self.switching = false;
        self.msg.clear();
        self.last = Instant::now();
        let wake_hwnd = self.wake_hwnd;
        thread::spawn(move || {
            let result = device_reset::run(&root(), &stop, |message| {
                let _ = tx.send(Reply::DeviceProgress(message.to_owned()));
                wake::wake(wake_hwnd);
            });
            let success = result.is_ok();
            if tx.send(Reply::DeviceReset(result)).is_err() {
                return;
            }
            wake::wake(wake_hwnd);
            if success && !stop.load(Ordering::Acquire) {
                let result = account::login_clean(&home(id), &root(), &stop)
                    .and_then(|_| account::read(&home(id), &stop, false));
                let _ = tx.send(Reply::Data(id, result));
            }
            wake::wake(wake_hwnd);
        });
    }
    fn import_current(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.login = false;
        self.switching = false;
        self.last = Instant::now();
        self.msg.clear();
        let snapshot = self.state.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        let wake_hwnd = self.wake_hwnd;
        self.busy = Some((stop.clone(), rx));
        thread::spawn(move || {
            let result = switch::import_current(&root(), &global_home(), &snapshot, &stop).map(
                |(imported, status)| {
                    let id = match imported {
                        switch::Imported::New(id) | switch::Imported::Existing(id) => id,
                    };
                    (id, status)
                },
            );
            let _ = tx.send(Reply::Imported(result));
            wake::wake(wake_hwnd);
        });
    }
    fn start_switch(&mut self, target: u64) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.login = false;
        self.switching = true;
        self.last = Instant::now();
        self.msg.clear();
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        let wake_hwnd = self.wake_hwnd;
        self.busy = Some((stop.clone(), rx));
        thread::spawn(move || {
            let result = switch::switch_to(&root(), &global_home(), target, &stop, true);
            let _ = tx.send(Reply::Switched(target, result));
            wake::wake(wake_hwnd);
        });
    }
    fn from_tray(&mut self, c: &Context, id: &str) {
        if self.dialog.is_some() {
            return;
        }
        if id == "settings" {
            self.tab = true;
        } else if let Some(key) = id
            .strip_prefix("select-")
            .and_then(|v| v.parse::<u64>().ok())
            && self.state.active().is_some_and(|p| p.id != key)
            && self.state.profiles.iter().any(|p| p.id == key)
        {
            self.tab = false;
            self.dialog = Some(Dialog::Select(key));
        }
        let _ = c;
    }
    fn poll(&mut self, c: &Context) {
        if self.frame == 1
            && self.tray.is_some()
            && !self.demo
            && std::env::args().any(|a| a == "--background")
        {
            c.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        let mut show = false;
        let menu_events = if self.event_wake {
            wake::menu()
        } else {
            let mut events = Vec::new();
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                events.push(event)
            }
            events
        };
        for event in menu_events {
            if event.id.as_ref() == "quit" {
                if self.busy.is_none() {
                    self.quit = true;
                    c.send_viewport_cmd(ViewportCommand::Close)
                }
            } else {
                self.from_tray(c, event.id.as_ref());
                show = true;
            }
        }
        let icon_events = if self.event_wake {
            wake::tray()
        } else {
            let mut events = Vec::new();
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                events.push(event)
            }
            events
        };
        for event in icon_events {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    ..
                }
            ) {
                show = true
            }
        }
        if !self.demo {
            show |= std::fs::remove_file(root().join("show")).is_ok();
        }
        if show {
            c.send_viewport_cmd(ViewportCommand::Visible(true));
            c.send_viewport_cmd(ViewportCommand::Minimized(false));
            c.send_viewport_cmd(ViewportCommand::Focus)
        }
        if !self.quit
            && !self.demo
            && !self.state.close_exit
            && self.tray.is_some()
            && c.input(|i| i.viewport().close_requested())
        {
            c.send_viewport_cmd(ViewportCommand::CancelClose);
            c.send_viewport_cmd(ViewportCommand::Visible(false))
        }
        if self.busy.is_none()
            && self.dialog.is_none()
            && !self.state.profiles.is_empty()
            && self.last.elapsed() > Duration::from_secs(if self.state.redeem { 45 } else { 300 })
        {
            self.refresh(None)
        }
        while let Some((_, rx)) = &self.busy {
            let reply = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.login = false;
                    self.switching = false;
                    self.resetting = false;
                    self.busy = None;
                    break;
                }
            };
            match reply {
                Reply::DeviceProgress(message) => {
                    self.msg = match message.as_str() {
                        "Closing Codex Desktop…" => [
                            "Закрываем Codex Desktop…",
                            "Closing Codex Desktop…",
                            "Chiusura di Codex Desktop…",
                            "正在关闭 Codex Desktop…",
                        ][self.state.lang],
                        "Backing up local device data…" => [
                            "Сохраняем резервную копию…",
                            "Backing up local device data…",
                            "Backup dei dati locali…",
                            "正在备份本地数据…",
                        ][self.state.lang],
                        _ => [
                            "Сбрасываем данные устройства…",
                            "Resetting local device data…",
                            "Reimpostazione dei dati locali…",
                            "正在重置本地设备数据…",
                        ][self.state.lang],
                    }
                    .into();
                }
                Reply::DeviceReset(result) => {
                    self.resetting = false;
                    match result {
                        Ok(backup) => {
                            self.last_backup = Some(backup);
                            self.login = true;
                            self.msg = [
                                "Локальные данные сброшены. Войдите в браузере.",
                                "Local data reset. Sign in through your browser.",
                                "Dati locali reimpostati. Accedi nel browser.",
                                "本地数据已重置，请在浏览器中登录。",
                            ][self.state.lang]
                                .into();
                        }
                        Err(error) => self.msg = account_message(&error, self.state.lang),
                    }
                }
                Reply::Data(id, r) => match r {
                    Ok(data) => {
                        self.apply_data(id, data, c);
                    }
                    Err(e) => {
                        let e = account_message(&e, self.state.lang);
                        if let Some(p) = self.state.profiles.iter_mut().find(|a| a.id == id) {
                            p.error = e;
                            p.data = None;
                            self.update_menu();
                        } else {
                            self.msg = e
                        }
                    }
                },
                Reply::Imported(r) => match r {
                    Ok((id, data)) => {
                        let is_new = !self.state.profiles.iter().any(|p| p.id == id);
                        // Let apply_data insert the row so the change is detected and persisted.
                        self.apply_data(id, data, c);
                        self.msg = if is_new {
                            [
                                "Текущий вход добавлен в список",
                                "Current login added",
                                "Accesso attuale aggiunto",
                                "当前登录已添加",
                            ][self.state.lang]
                                .into()
                        } else {
                            [
                                "Этот вход уже в списке",
                                "This login is already in the list",
                                "Questo accesso è già nell’elenco",
                                "此登录已在列表中",
                            ][self.state.lang]
                                .into()
                        };
                    }
                    Err(e) => self.msg = account_message(&e, self.state.lang),
                },
                Reply::Switched(target, r) => {
                    self.switching = false;
                    match r {
                        Ok(outcome) => {
                            if let Err(e) = self.state.select(target) {
                                self.msg = e;
                            } else {
                                self.save_after_switch();
                                if let Some(warning) = outcome.warning {
                                    self.msg = warning;
                                } else {
                                    self.msg = ["Аккаунт выбран. Новые окна Codex используют его вход.", "Account selected. New Codex windows use this login.", "Account selezionato. Le nuove finestre Codex usano questo accesso.", "已切换账户，新打开的 Codex 窗口将使用此登录。"][self.state.lang].into();
                                }
                            }
                        }
                        Err(e) => self.msg = account_message(&e, self.state.lang),
                    }
                }
            }
        }
        if let Some(t) = &self.tray {
            let value = meter::value(&self.state)
                .map(|n| (n, self.state.threshold > 0 && n <= self.state.threshold));
            if self.tray_value != value {
                let (pixels, size) = match value {
                    Some((percent, low)) => (meter::pixels(percent, low), 32),
                    None => (logo(), 64),
                };
                if let Ok(icon) = tray_icon::Icon::from_rgba(pixels, size, size)
                    && t.set_icon(Some(icon)).is_ok()
                {
                    self.tray_value = value;
                }
            }
            let label = meter::tooltip(&self.state);
            if self.tray_label != label && t.set_tooltip(Some(&label)).is_ok() {
                self.tray_label = label
            }
        }
    }
    fn apply_data(&mut self, id: u64, data: Status, c: &Context) {
        // Only identity and selection are persisted. Quotas are transient.
        let existing = self.state.profiles.iter().position(|a| a.id == id);
        let changed = existing.is_none_or(|i| self.state.profiles[i].name != data.email)
            || self.state.selected.is_none();
        let index = existing.unwrap_or_else(|| {
            self.state.profiles.push(Profile {
                id,
                ..Default::default()
            });
            self.state.profiles.len() - 1
        });
        let p = &mut self.state.profiles[index];
        if self.state.threshold > 0
            && [data.short, data.week]
                .iter()
                .flatten()
                .any(|w| w.left <= self.state.threshold)
        {
            if !p.data.as_ref().is_some_and(|prev| {
                [prev.week, prev.short]
                    .into_iter()
                    .flatten()
                    .any(|w| w.left <= self.state.threshold)
            }) {
                self.msg = format!("{} · ≤ {}%", data.email, self.state.threshold);
                c.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                    eframe::egui::UserAttentionType::Informational,
                ));
            }
        }
        p.name = data.email.clone();
        if let Some(result) = &data.outcome {
            self.msg = format!("{} · Reset credit · {result}", p.name);
        }
        p.error.clear();
        p.data = Some(data);
        if self.state.selected.is_none() {
            self.state.normalize();
        }
        if changed {
            self.save();
        } else {
            self.update_menu();
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        if let Some((stop, _)) = &self.busy {
            stop.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(220))
        }
    }
}
impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        // Keep the glyph atlas narrow so small additions don't upload
        // full 16k-wide rows. It grows vertically on demand at native DPI.
        input.max_texture_side = Some(input.max_texture_side.unwrap_or(4096).min(4096));
        if self.smoke {
            self.capture.input(self.frame, input);
        }
    }
    fn update(&mut self, c: &Context, _: &mut eframe::Frame) {
        self.frame += 1;
        self.poll(c);
        self.draw(c);
        if self.smoke {
            self.capture.update(c, self.frame);
        }
        if self.busy.is_some() {
            c.request_repaint_after(Duration::from_millis(90));
        }
        if !self.demo && self.busy.is_none() && !self.state.profiles.is_empty() {
            let seconds = if self.state.redeem { 45 } else { 300 };
            if let Some(wait) =
                (self.last + Duration::from_secs(seconds)).checked_duration_since(Instant::now())
            {
                c.request_repaint_after(wait);
            }
        }
    }
}

#[cfg(test)]
mod checks;
