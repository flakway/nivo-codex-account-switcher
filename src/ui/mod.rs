//! On-demand `egui`/`eframe` UI client for NIVO 5.0.
//!
//! Supports two runtime modes:
//! - Standalone (`--demo` / `--smoke`): local `sample()` state + `preview::Capture`,
//!   zero Named Pipe dependency.
//! - Connected (`--ui`): thin client connected to `NIVO Core` over a user-scoped
//!   Win32 Named Pipe. Never runs `codex.exe`, never owns the tray icon, never
//!   writes `state.json`, and never polls disk.

pub mod design;
pub mod dialogs;
pub mod fonts;
pub mod preview;
pub mod settings;
pub mod view;

use crate::{
    account::{self, Status},
    ipc::{
        self,
        client::{PipeClient, PipeSender},
        protocol::{
            AppSettings, BusyState, CoreSnapshot, CoreToUi, DialogTarget, PROTOCOL_VERSION, UiTab,
            UiToCore,
        },
    },
    platform::windows::{fail, post_paint_wake, windows_motion},
    store::{Profile, State},
};
use eframe::egui::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const INITIAL_SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    DeviceReset,
    Edit(u64, String),
    Remove(u64),
    Select(u64),
}

pub fn sample() -> State {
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

enum UiEvent {
    Message(CoreToUi),
    Disconnected,
}

struct WakeTarget {
    ctx: Context,
    hwnd: Option<isize>,
    visible: Arc<AtomicBool>,
}

impl WakeTarget {
    fn wake(&self) {
        // When hidden, calling `ctx.request_repaint()` pushes eframe into
        // `ControlFlow::Poll` while Win32 suppresses `InvalidateRect` paints,
        // causing a 100% CPU busy-spin. Posting a single `WM_PAINT` wakes the
        // hidden window cleanly without entering `ControlFlow::Poll`.
        if self.visible.load(Ordering::Acquire) {
            self.ctx.request_repaint();
        }
        if let Some(hwnd) = self.hwnd {
            post_paint_wake(hwnd);
        }
    }
}

struct ConnectedIpc {
    sender: PipeSender,
    rx: mpsc::Receiver<UiEvent>,
    pending: VecDeque<CoreToUi>,
    reader: Option<JoinHandle<()>>,
}

pub struct App {
    pub state: State,
    pub tab: bool,
    pub demo: bool,
    pub smoke: bool,
    pub capture: preview::Capture,
    pub frame: u32,
    pub busy: Option<BusyState>,
    pub msg: String,
    pub startup: bool,
    pub dialog: Option<Dialog>,
    pub system_motion: bool,
    pub persist_error: String,
    pub last_backup: Option<PathBuf>,
    pub last_good: State,
    pub visible: bool,
    pub quit: bool,
    hwnd: Option<isize>,
    visible_flag: Arc<AtomicBool>,
    last_revision: u64,
    ipc: Option<ConnectedIpc>,
}

impl App {
    fn new_standalone(cc: &eframe::CreationContext, state: State, smoke: bool) -> Self {
        fonts::install(&cc.egui_ctx);
        let mut app = Self {
            last_good: state.clone(),
            state,
            tab: std::env::args().any(|a| a == "--settings"),
            demo: true,
            smoke,
            capture: preview::Capture::new(smoke && std::env::args().any(|a| a == "--motion")),
            frame: 0,
            busy: None,
            msg: String::new(),
            startup: false,
            dialog: None,
            system_motion: windows_motion(),
            persist_error: String::new(),
            last_backup: None,
            visible: true,
            quit: false,
            hwnd: None,
            visible_flag: Arc::new(AtomicBool::new(true)),
            last_revision: 0,
            ipc: None,
        };
        if smoke && std::env::args().any(|a| a == "--switch") && app.state.profiles.len() > 1 {
            app.dialog = Some(Dialog::Select(app.state.profiles[1].id));
        }
        if smoke && std::env::args().any(|a| a == "--device-reset") {
            app.dialog = Some(Dialog::DeviceReset);
        }
        app
    }

    #[allow(clippy::too_many_arguments)]
    fn new_connected(
        cc: &eframe::CreationContext,
        initial_snapshot: Option<CoreSnapshot>,
        pending: VecDeque<CoreToUi>,
        initial_settings: bool,
        sender: PipeSender,
        rx: mpsc::Receiver<UiEvent>,
        wake_target: Arc<Mutex<Option<WakeTarget>>>,
        reader: JoinHandle<()>,
    ) -> Self {
        fonts::install(&cc.egui_ctx);
        let hwnd = extract_hwnd(cc);
        if let Some(hwnd) = hwnd {
            crate::platform::windows::install_hidden_window_wake(hwnd);
        }
        let visible_flag = Arc::new(AtomicBool::new(true));
        if let Ok(mut guard) = wake_target.lock() {
            *guard = Some(WakeTarget {
                ctx: cc.egui_ctx.clone(),
                hwnd,
                visible: Arc::clone(&visible_flag),
            });
        }
        let mut app = Self {
            last_good: State::default(),
            state: State::default(),
            tab: initial_settings,
            demo: false,
            smoke: false,
            capture: preview::Capture::default(),
            frame: 0,
            busy: None,
            msg: String::new(),
            startup: false,
            dialog: None,
            system_motion: windows_motion(),
            persist_error: String::new(),
            last_backup: None,
            visible: true,
            quit: false,
            hwnd,
            visible_flag,
            last_revision: 0,
            ipc: Some(ConnectedIpc {
                sender,
                rx,
                pending,
                reader: Some(reader),
            }),
        };
        if let Some(snapshot) = initial_snapshot {
            app.apply_snapshot(snapshot);
        }
        app.send(UiToCore::UiShown);
        // Ensure any message queued between handshake and wake_target registration
        // is processed on the first frame.
        cc.egui_ctx.request_repaint();
        app
    }

    #[cfg(test)]
    pub fn new_for_test(state: State) -> Self {
        Self {
            last_good: state.clone(),
            state,
            tab: false,
            demo: true,
            smoke: false,
            capture: preview::Capture::default(),
            frame: 0,
            busy: None,
            msg: String::new(),
            startup: false,
            dialog: None,
            system_motion: true,
            persist_error: String::new(),
            last_backup: None,
            visible: true,
            quit: false,
            hwnd: None,
            visible_flag: Arc::new(AtomicBool::new(true)),
            last_revision: 0,
            ipc: None,
        }
    }

    #[cfg(test)]
    fn new_connected_for_test(sender: PipeSender, rx: mpsc::Receiver<UiEvent>) -> Self {
        Self {
            last_good: State::default(),
            state: State::default(),
            tab: false,
            demo: false,
            smoke: false,
            capture: preview::Capture::default(),
            frame: 0,
            busy: None,
            msg: String::new(),
            startup: false,
            dialog: None,
            system_motion: true,
            persist_error: String::new(),
            last_backup: None,
            visible: true,
            quit: false,
            hwnd: None,
            visible_flag: Arc::new(AtomicBool::new(true)),
            last_revision: 0,
            ipc: Some(ConnectedIpc {
                sender,
                rx,
                pending: VecDeque::new(),
                reader: None,
            }),
        }
    }

    fn wake_hwnd(&self) {
        if let Some(hwnd) = self.hwnd {
            post_paint_wake(hwnd);
        }
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.visible_flag.store(visible, Ordering::Release);
    }

    pub fn is_switching(&self) -> bool {
        self.busy.is_some_and(|b| b.kind.is_switching())
    }

    fn send(&mut self, msg: UiToCore) {
        if let Some(ipc) = &self.ipc {
            let _ = ipc.sender.send(&msg);
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: CoreSnapshot) {
        if snapshot.revision < self.last_revision {
            return;
        }
        self.last_revision = snapshot.revision;
        self.state = snapshot.to_store_state();
        self.last_good = self.state.clone();
        self.startup = snapshot.startup;
        self.busy = snapshot.busy;
        self.msg = snapshot.msg;
        self.persist_error = snapshot.persist_error;
        self.last_backup = snapshot.last_backup.map(PathBuf::from);
    }

    pub fn apply_focus(&mut self, tab: Option<UiTab>, dialog: Option<DialogTarget>) {
        if self.dialog.is_none() {
            if let Some(target_tab) = tab {
                self.tab = target_tab.is_settings();
            }
            if let Some(target_dialog) = dialog {
                match target_dialog {
                    DialogTarget::DeviceReset => {
                        self.dialog = Some(Dialog::DeviceReset);
                    }
                    DialogTarget::SelectProfile { profile_id } => {
                        if self.state.active().is_some_and(|p| p.id != profile_id)
                            && self.state.profiles.iter().any(|p| p.id == profile_id)
                        {
                            self.tab = false;
                            self.dialog = Some(Dialog::Select(profile_id));
                        }
                    }
                }
            }
        }
    }

    fn handle_core_message(&mut self, c: &Context, message: CoreToUi) {
        match message {
            CoreToUi::Snapshot(snapshot) => {
                self.apply_snapshot(snapshot);
            }
            CoreToUi::FocusWindow { tab, dialog } => {
                self.apply_focus(tab, dialog);
                let was_hidden = !self.visible;
                self.set_visible(true);
                c.send_viewport_cmd(ViewportCommand::Visible(true));
                c.send_viewport_cmd(ViewportCommand::Minimized(false));
                c.send_viewport_cmd(ViewportCommand::Focus);
                c.request_repaint();
                if was_hidden {
                    self.send(UiToCore::UiShown);
                }
            }
            CoreToUi::UserAttention => {
                if self.visible {
                    c.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        UserAttentionType::Informational,
                    ));
                }
            }
            CoreToUi::ShutdownUi => {
                self.close_ui(c);
            }
            CoreToUi::Pong => {}
        }
    }

    fn close_ui(&mut self, c: &Context) {
        if !self.quit {
            self.quit = true;
            c.send_viewport_cmd(ViewportCommand::Close);
            // Eframe consumes the close event on the following frame.
            self.wake_hwnd();
        }
    }

    pub fn poll(&mut self, c: &Context) {
        if self.ipc.is_some() {
            let mut events = Vec::new();
            let mut disconnected = false;
            if let Some(ipc) = &mut self.ipc {
                while let Some(msg) = ipc.pending.pop_front() {
                    events.push(msg);
                }
                loop {
                    match ipc.rx.try_recv() {
                        Ok(UiEvent::Message(msg)) => events.push(msg),
                        Ok(UiEvent::Disconnected) | Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
            }
            for msg in events {
                self.handle_core_message(c, msg);
            }
            if disconnected {
                self.close_ui(c);
            }
        }

        if self.quit {
            return;
        }

        if !self.demo && c.input(|i| i.viewport().close_requested()) {
            if self.state.close_exit {
                self.quit = true;
                self.send(UiToCore::QuitApp);
            } else {
                c.clear_animations();
                c.send_viewport_cmd(ViewportCommand::CancelClose);
                c.send_viewport_cmd(ViewportCommand::Visible(false));
                if self.visible {
                    self.set_visible(false);
                    self.send(UiToCore::UiHidden);
                }
            }
        }
        // Windows suppresses normal redraws when hidden. Egui requests another
        // frame both for pending repaints and, at end of pass, for focus/input
        // events. Drain these requests until eframe can return to Wait.
        if !self.visible
            && (c.has_requested_repaint()
                || c.input(|i| i.wants_repaint_after() == Some(Duration::ZERO)))
        {
            self.wake_hwnd();
        }
    }

    pub(super) fn save_settings(&mut self) {
        if self.demo {
            self.last_good = self.state.clone();
        } else {
            let settings = AppSettings::from_state(&self.state);
            self.send(UiToCore::UpdateSettings { settings });
        }
    }

    pub(super) fn refresh(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.send(UiToCore::Refresh);
    }

    pub(super) fn begin_login(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.send(UiToCore::BeginLogin);
    }

    pub(super) fn import_current(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.send(UiToCore::ImportCurrent);
    }

    pub(super) fn begin_device_reset(&mut self) {
        if self.demo || self.busy.is_some() {
            return;
        }
        self.send(UiToCore::BeginDeviceReset);
    }

    pub(super) fn cancel_busy(&mut self) {
        if let Some(busy) = &mut self.busy {
            if !busy.cancelling {
                busy.cancelling = true;
                if !self.demo {
                    self.send(UiToCore::CancelBusy);
                }
            }
        }
    }

    pub(super) fn launch_codex(&mut self, desktop: bool) {
        if self.demo {
            return;
        }
        self.send(UiToCore::LaunchCodex { desktop });
    }

    pub(super) fn move_profile(&mut self, from: usize, to: usize) {
        let len = self.state.profiles.len();
        if from > 0 && to > 0 && from < len && to < len && from != to {
            let p = self.state.profiles.remove(from);
            self.state.profiles.insert(to, p);
            if self.demo {
                self.last_good = self.state.clone();
            } else {
                self.send(UiToCore::MoveProfile { from, to });
            }
        }
    }

    pub(super) fn commit_edit_note(&mut self, id: u64, note: String) {
        let note = note.trim().to_owned();
        if let Some(p) = self.state.profiles.iter_mut().find(|p| p.id == id) {
            p.note = note.clone();
        }
        if self.demo {
            self.last_good = self.state.clone();
        } else {
            self.send(UiToCore::EditNote {
                profile_id: id,
                note,
            });
        }
    }

    pub(super) fn commit_remove_profile(&mut self, id: u64) {
        if Some(id) != self.state.active().map(|p| p.id) {
            self.state.profiles.retain(|p| p.id != id);
            self.state.normalize();
            if self.demo {
                self.last_good = self.state.clone();
            } else {
                self.send(UiToCore::RemoveProfile { profile_id: id });
            }
        }
    }

    pub(super) fn commit_select_profile(&mut self, id: u64) {
        if self.demo {
            if let Err(e) = self.state.select(id) {
                self.msg = e;
            } else {
                self.last_good = self.state.clone();
            }
        } else if self.busy.is_none() {
            self.send(UiToCore::StartSwitch { profile_id: id });
        }
    }

    pub(super) fn set_startup(&mut self, enabled: bool) {
        if self.demo {
            return;
        }
        self.send(UiToCore::SetStartup { enabled });
    }

    pub(super) fn open_data_folder(&mut self) {
        if self.demo {
            return;
        }
        self.send(UiToCore::OpenDataFolder);
    }

    pub(super) fn open_last_backup(&mut self) {
        if self.demo {
            return;
        }
        self.send(UiToCore::OpenLastBackup);
    }

    pub(super) fn dismiss_notice(&mut self, persist_error: bool) {
        if persist_error {
            self.persist_error.clear();
        } else {
            self.msg.clear();
        }
        if !self.demo {
            self.send(UiToCore::DismissNotice { persist_error });
        }
    }

    pub(super) fn request_quit(&mut self, c: &Context) {
        if self.busy.is_some() {
            return;
        }
        self.quit = true;
        if !self.demo {
            self.send(UiToCore::QuitApp);
        }
        c.send_viewport_cmd(ViewportCommand::Close);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(ipc) = self.ipc.take() {
            if !self.quit {
                let _ = ipc.sender.send(&UiToCore::UiClosing);
            }
            ipc.sender.close();
            if let Some(handle) = ipc.reader {
                let _ = handle.join();
            }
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
        // While hidden during Core's unload grace period (or closing), do not
        // draw or schedule periodic repaints so idle CPU stays at 0%.
        if self.quit || !self.visible {
            return;
        }
        self.draw(c);
        if self.smoke {
            self.capture.update(c, self.frame);
        }
    }
}

fn extract_hwnd(cc: &eframe::CreationContext) -> Option<isize> {
    let handle = cc.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(raw) => Some(raw.hwnd.get() as isize),
        _ => None,
    }
}

fn parse_pipe_arg() -> String {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--pipe"
            && let Some(value) = args.next()
            && !value.is_empty()
        {
            return value;
        }
        if let Some(value) = arg.strip_prefix("--pipe=")
            && !value.is_empty()
        {
            return value.to_owned();
        }
    }
    ipc::default_pipe_name()
}

fn build_demo_state() -> State {
    let mut state = sample();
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
    state
}

/// Runs standalone UI mode (`--demo` / `--smoke`) with local `sample()` state
/// and zero Named Pipe dependency so `capture.ps1` stays pixel-identical.
pub fn run_standalone() {
    let smoke = std::env::args().any(|a| a == "--smoke");
    let bg = std::env::args().any(|a| a == "--background");
    let state = build_demo_state();
    let icon = IconData {
        rgba: crate::logo(),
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
        Box::new(move |cc| Ok(Box::new(App::new_standalone(cc, state, smoke)))),
    ) {
        fail(&e.to_string());
    }
}

/// Runs on-demand connected UI mode (`--ui`), attaching to `NIVO Core` over
/// the session- and user-scoped Win32 Named Pipe.
pub fn run_connected() {
    let pipe_name = parse_pipe_arg();
    let initial_settings = std::env::args().any(|a| a == "--settings");

    let client = match PipeClient::connect(&pipe_name, CONNECT_TIMEOUT) {
        Ok(c) => c,
        Err(_) => return,
    };
    if client
        .send(&UiToCore::Hello {
            pid: std::process::id(),
            protocol_version: PROTOCOL_VERSION,
        })
        .is_err()
    {
        return;
    }

    let wake_target: Arc<Mutex<Option<WakeTarget>>> = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel();

    let tx_msg = tx.clone();
    let wake_msg = Arc::clone(&wake_target);
    let wake_disc = Arc::clone(&wake_target);
    let (sender, reader) = match client.spawn_reader(
        move |msg| {
            let _ = tx_msg.send(UiEvent::Message(msg));
            if let Ok(guard) = wake_msg.lock()
                && let Some(target) = guard.as_ref()
            {
                target.wake();
            }
        },
        move || {
            let _ = tx.send(UiEvent::Disconnected);
            if let Ok(guard) = wake_disc.lock()
                && let Some(target) = guard.as_ref()
            {
                target.wake();
            }
        },
    ) {
        Ok(pair) => pair,
        Err(_) => return,
    };

    // Wait briefly for Core's initial snapshot so Frame 1 renders with the real
    // theme, palette, language, and profiles without any visual flash.
    let mut initial_snapshot = None;
    let mut pending = VecDeque::new();
    let deadline = Instant::now() + INITIAL_SNAPSHOT_TIMEOUT;
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline.saturating_duration_since(now)) {
            Ok(UiEvent::Message(CoreToUi::Snapshot(snap))) => {
                initial_snapshot = Some(snap);
                // Drain any immediately queued messages (e.g. FocusWindow).
                while let Ok(ev) = rx.try_recv() {
                    match ev {
                        UiEvent::Message(CoreToUi::Snapshot(s)) => initial_snapshot = Some(s),
                        UiEvent::Message(CoreToUi::ShutdownUi) | UiEvent::Disconnected => {
                            sender.close();
                            let _ = reader.join();
                            return;
                        }
                        UiEvent::Message(other) => pending.push_back(other),
                    }
                }
                break;
            }
            Ok(UiEvent::Message(CoreToUi::ShutdownUi))
            | Ok(UiEvent::Disconnected)
            | Err(mpsc::RecvTimeoutError::Disconnected) => {
                sender.close();
                let _ = reader.join();
                return;
            }
            Ok(UiEvent::Message(other)) => pending.push_back(other),
            Err(mpsc::RecvTimeoutError::Timeout) => break,
        }
    }

    let icon = IconData {
        rgba: crate::logo(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Nivo")
            .with_inner_size([920., 660.])
            .with_min_inner_size([820., 560.])
            .with_icon(icon)
            .with_visible(true),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "Nivo",
        options,
        Box::new(move |cc| {
            Ok(Box::new(App::new_connected(
                cc,
                initial_snapshot,
                pending,
                initial_settings,
                sender,
                rx,
                wake_target,
                reader,
            )))
        }),
    ) {
        fail(&e.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{
        protocol::BusyKind,
        server::{PipeServer, ServerEvent},
    };

    fn test_pipe_name(label: &str) -> String {
        format!(
            r"\\.\pipe\nivo-ui-test-{}-{}-{}",
            label,
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        )
    }

    fn connect_test_app(
        label: &str,
    ) -> (
        PipeServer,
        mpsc::Receiver<ServerEvent>,
        App,
        JoinHandle<()>,
        Context,
    ) {
        let pipe = test_pipe_name(label);
        let (srv_tx, srv_rx) = mpsc::channel();
        let server = PipeServer::start(pipe.clone(), move |ev| {
            let _ = srv_tx.send(ev);
        })
        .expect("start server");
        let client = PipeClient::connect(&pipe, Duration::from_secs(2)).expect("connect");
        match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Connected { .. } => {}
            other => panic!("expected Connected, got {other:?}"),
        }
        let (ui_tx, ui_rx) = mpsc::channel();
        let ui_tx2 = ui_tx.clone();
        let (sender, reader) = client
            .spawn_reader(
                move |msg| {
                    let _ = ui_tx.send(UiEvent::Message(msg));
                },
                move || {
                    let _ = ui_tx2.send(UiEvent::Disconnected);
                },
            )
            .expect("spawn reader");
        let ctx = Context::default();
        fonts::install(&ctx);
        let app = App::new_connected_for_test(sender, ui_rx);
        (server, srv_rx, app, reader, ctx)
    }

    #[test]
    fn connected_ui_handles_snapshot_focus_hide_reopen_and_shutdown() {
        let (server, srv_rx, mut app, reader, ctx) = connect_test_app("lifecycle");
        let sample_state = sample();
        let snapshot = CoreSnapshot::from_parts(
            1,
            &sample_state,
            true,
            Some(BusyState {
                kind: BusyKind::Refresh,
                cancelling: false,
            }),
            "Updated".into(),
            String::new(),
            None,
        );
        server.send(&CoreToUi::Snapshot(snapshot)).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        app.poll(&ctx);
        assert_eq!(app.state.profiles.len(), 2);
        assert!(app.startup);
        assert_eq!(
            app.busy,
            Some(BusyState {
                kind: BusyKind::Refresh,
                cancelling: false,
            })
        );

        // Close request with close_exit == false hides window and sends UiHidden.
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 660.))),
            ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().events = vec![ViewportEvent::Close];
        let _ = ctx.run(raw, |c| app.poll(c));
        assert!(!app.visible);
        assert!(!app.quit);
        match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Message {
                msg: UiToCore::UiHidden,
                ..
            } => {}
            other => panic!("expected UiHidden, got {other:?}"),
        }

        // FocusWindow reopens window, sets dialog, and sends UiShown.
        server
            .send(&CoreToUi::FocusWindow {
                tab: Some(UiTab::Settings),
                dialog: Some(DialogTarget::SelectProfile { profile_id: 2 }),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let empty = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 660.))),
            ..Default::default()
        };
        let _ = ctx.run(empty.clone(), |c| app.poll(c));
        assert!(app.visible);
        assert!(!app.tab);
        assert_eq!(app.dialog, Some(Dialog::Select(2)));
        match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Message {
                msg: UiToCore::UiShown,
                ..
            } => {}
            other => panic!("expected UiShown, got {other:?}"),
        }

        // ShutdownUi marks quit so viewport closes cleanly.
        server.send(&CoreToUi::ShutdownUi).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let _ = ctx.run(empty, |c| app.poll(c));
        assert!(app.quit);

        drop(app);
        let _ = reader.join();
        server.shutdown();
    }

    #[test]
    fn connected_ui_close_exit_sends_quit_app_and_disconnect_exits() {
        let (server, srv_rx, mut app, reader, ctx) = connect_test_app("close-exit");
        app.state.close_exit = true;
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 660.))),
            ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().events = vec![ViewportEvent::Close];
        let _ = ctx.run(raw, |c| app.poll(c));
        assert!(app.quit);
        match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Message {
                msg: UiToCore::QuitApp,
                ..
            } => {}
            other => panic!("expected QuitApp, got {other:?}"),
        }
        drop(app);
        let _ = reader.join();
        server.shutdown();

        // Core shutdown/disconnect must also mark UI to quit.
        let (server2, _srv_rx2, mut app2, reader2, ctx2) = connect_test_app("disconnect");
        server2.shutdown();
        let _ = reader2.join();
        app2.poll(&ctx2);
        assert!(app2.quit);
        drop(app2);
    }

    #[test]
    fn connected_ui_forwards_actions_over_named_pipe() {
        let (server, srv_rx, mut app, reader, _ctx) = connect_test_app("actions");
        app.state = sample();
        app.refresh();
        app.launch_codex(true);
        app.commit_edit_note(1, "  Work  ".into());
        app.commit_select_profile(2);
        app.set_startup(true);
        app.open_data_folder();
        app.open_last_backup();

        let mut received = Vec::new();
        for _ in 0..7 {
            match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
                ServerEvent::Message { msg, .. } => received.push(msg),
                other => panic!("expected Message, got {other:?}"),
            }
        }
        assert_eq!(
            received,
            vec![
                UiToCore::Refresh,
                UiToCore::LaunchCodex { desktop: true },
                UiToCore::EditNote {
                    profile_id: 1,
                    note: "Work".into(),
                },
                UiToCore::StartSwitch { profile_id: 2 },
                UiToCore::SetStartup { enabled: true },
                UiToCore::OpenDataFolder,
                UiToCore::OpenLastBackup,
            ]
        );
        app.quit = true;
        drop(app);
        let _ = reader.join();
        server.shutdown();
    }
}
