//! Headless Win32 message loop for `NIVO Core`.
//!
//! Runs a native hidden Win32 window driven by `MsgWaitForMultipleObjects` +
//! `PeekMessageW` + `DispatchMessageW` with ZERO `eframe`/`egui`/OpenGL
//! initialization, ZERO filesystem polling, and native Win32 timers for
//! auto-refresh and the UI grace unload window.

use crate::{
    core::{
        scheduler::{
            OpenIntent, ScheduleEffects, UiLifecycle, UiScheduler, refresh_interval_ms,
            should_arm_refresh,
        },
        state::{CoreState, WakeFn},
        tray::{TrayAction, TrayController},
    },
    ipc::{
        protocol::{CoreToUi, DialogTarget, PROTOCOL_VERSION, UiTab, UiToCore},
        server::{PipeServer, ServerEvent},
    },
    platform::{
        instance::InstanceGuard,
        windows::{UiProcess, wide_null},
    },
    store,
};
use std::{
    path::PathBuf,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::INFINITE},
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, KillTimer, MSG,
        MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage,
        QS_ALLINPUT, RegisterClassW, SetTimer, TranslateMessage, WM_APP, WM_CLOSE, WM_ENDSESSION,
        WM_QUIT, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    },
};

const WM_CORE_WAKE: u32 = WM_APP + 1;

const TIMER_REFRESH: usize = 1;
const TIMER_UI_UNLOAD: usize = 2;
const TIMER_UI_LAUNCH: usize = 3;
const TIMER_UI_UNLOAD_WATCHDOG: usize = 4;

const BIT_TIMER_REFRESH: u32 = 1 << 0;
const BIT_TIMER_UI_UNLOAD: u32 = 1 << 1;
const BIT_TIMER_UI_LAUNCH: u32 = 1 << 2;
const BIT_TIMER_UI_UNLOAD_WATCHDOG: u32 = 1 << 3;

static PENDING_TIMERS: AtomicU32 = AtomicU32::new(0);
static SYSTEM_QUIT: AtomicBool = AtomicBool::new(false);

enum CoreEvent {
    Tray(TrayAction),
    Ipc(ServerEvent),
}

struct CoreWindow {
    hwnd: HWND,
}

impl CoreWindow {
    fn create() -> Result<Self, String> {
        PENDING_TIMERS.store(0, Ordering::Release);
        SYSTEM_QUIT.store(false, Ordering::Release);

        let class_name = wide_null("NivoCoreHiddenWindow");
        let hinstance = unsafe { GetModuleHandleW(ptr::null()) };
        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(core_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            // Re-registering an existing class returns 0; CreateWindowExW below
            // is the authoritative check.
            let _ = RegisterClassW(&wnd_class);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                hinstance,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err("Failed to create NIVO Core hidden message window".into());
        }
        Ok(Self { hwnd })
    }

    fn wake_fn(&self) -> WakeFn {
        let hwnd_raw = self.hwnd as usize;
        Arc::new(move || unsafe {
            let _ = PostMessageW(hwnd_raw as HWND, WM_CORE_WAKE, 0, 0);
        })
    }

    fn set_timer(&self, id: usize, interval_ms: u32) {
        unsafe {
            let _ = SetTimer(self.hwnd, id, interval_ms, None);
        }
    }

    fn kill_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(self.hwnd, id);
        }
    }
}

impl Drop for CoreWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            self.kill_timer(TIMER_REFRESH);
            self.kill_timer(TIMER_UI_UNLOAD);
            self.kill_timer(TIMER_UI_LAUNCH);
            self.kill_timer(TIMER_UI_UNLOAD_WATCHDOG);
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = ptr::null_mut();
        }
    }
}

unsafe extern "system" fn core_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CORE_WAKE => 0,
        WM_TIMER => {
            let bit = match wparam {
                TIMER_REFRESH => BIT_TIMER_REFRESH,
                TIMER_UI_UNLOAD => BIT_TIMER_UI_UNLOAD,
                TIMER_UI_LAUNCH => BIT_TIMER_UI_LAUNCH,
                TIMER_UI_UNLOAD_WATCHDOG => BIT_TIMER_UI_UNLOAD_WATCHDOG,
                _ => 0,
            };
            if bit != 0 {
                PENDING_TIMERS.fetch_or(bit, Ordering::AcqRel);
            }
            0
        }
        WM_CLOSE | WM_ENDSESSION => {
            SYSTEM_QUIT.store(true, Ordering::Release);
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct Runtime {
    window: CoreWindow,
    wake: WakeFn,
    events: Arc<Mutex<Vec<CoreEvent>>>,
    core: CoreState,
    scheduler: UiScheduler,
    tray: Option<TrayController>,
    server: PipeServer,
    ui_process: Option<UiProcess>,
    active_client_id: Option<u64>,
    last_sent_revision: u64,
    refresh_timer_ms: Option<u32>,
    should_quit: bool,
}

impl Runtime {
    fn start(
        dir: PathBuf,
        guard: &InstanceGuard,
        background: bool,
        open_settings: bool,
    ) -> Result<Self, String> {
        let core = CoreState::load(dir, store::global_home())?;
        let window = CoreWindow::create()?;
        let wake = window.wake_fn();
        let events: Arc<Mutex<Vec<CoreEvent>>> = Arc::new(Mutex::new(Vec::new()));

        let tray = {
            let queue = Arc::clone(&events);
            let wake_tray = Arc::clone(&wake);
            TrayController::new(core.state(), move |action| {
                if let Ok(mut list) = queue.lock() {
                    list.push(CoreEvent::Tray(action));
                }
                wake_tray();
            })
            .ok()
        };

        let server = {
            let queue = Arc::clone(&events);
            let wake_ipc = Arc::clone(&wake);
            PipeServer::start(guard.pipe_name().to_owned(), move |event| {
                if let Ok(mut list) = queue.lock() {
                    list.push(CoreEvent::Ipc(event));
                }
                wake_ipc();
            })?
        };

        let mut runtime = Self {
            window,
            wake,
            events,
            core,
            scheduler: UiScheduler::default(),
            tray,
            server,
            ui_process: None,
            active_client_id: None,
            last_sent_revision: 0,
            refresh_timer_ms: None,
            should_quit: false,
        };

        if runtime.core.has_profiles() {
            runtime.core.refresh(None, Arc::clone(&runtime.wake));
        }
        runtime.sync_refresh_timer();

        if !background || runtime.tray.is_none() {
            let intent = if open_settings {
                OpenIntent::Settings
            } else {
                OpenIntent::Show
            };
            runtime.handle_open_intent(intent);
        }

        Ok(runtime)
    }

    fn run(mut self, guard: InstanceGuard) -> Result<(), String> {
        let activate_handle = guard.activate_event().raw_handle();
        let settings_handle = guard.activate_settings_event().raw_handle();

        loop {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        self.should_quit = true;
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            if SYSTEM_QUIT.load(Ordering::Acquire) {
                self.should_quit = true;
            }

            self.process_pending();

            if self.should_quit {
                break;
            }

            // Reap any already-exited UI child before waiting on its handle.
            self.poll_ui_process();
            if self.should_quit {
                break;
            }

            let mut handles: [HANDLE; 3] = [activate_handle, settings_handle, ptr::null_mut()];
            let mut count: u32 = 2;
            if let Some(proc) = &self.ui_process {
                handles[2] = proc.raw_handle();
                count = 3;
            }

            let wait = unsafe {
                MsgWaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE, QS_ALLINPUT)
            };
            if wait == WAIT_FAILED {
                break;
            }
            if wait == WAIT_OBJECT_0 {
                self.handle_open_intent(OpenIntent::Show);
            } else if wait == WAIT_OBJECT_0 + 1 {
                self.handle_open_intent(OpenIntent::Settings);
            } else if count == 3 && wait == WAIT_OBJECT_0 + 2 {
                self.poll_ui_process();
            }
        }

        self.shutdown_cleanly();
        drop(guard);
        Ok(())
    }

    fn process_pending(&mut self) {
        // 1. Handle Win32 timer expirations.
        let timers = PENDING_TIMERS.swap(0, Ordering::AcqRel);
        if timers & BIT_TIMER_REFRESH != 0 {
            self.handle_refresh_timer();
        }
        if timers & BIT_TIMER_UI_UNLOAD != 0 {
            let fx = self.scheduler.on_unload_timer();
            self.apply_effects(fx);
        }
        if timers & BIT_TIMER_UI_LAUNCH != 0 {
            let fx = self.scheduler.on_launch_timeout();
            self.apply_effects(fx);
        }
        if timers & BIT_TIMER_UI_UNLOAD_WATCHDOG != 0 {
            let fx = self.scheduler.on_unload_timeout();
            self.apply_effects(fx);
        }

        // 2. Drain queued tray and IPC events.
        let queued = self
            .events
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default();
        for event in queued {
            if self.should_quit {
                break;
            }
            match event {
                CoreEvent::Tray(action) => self.handle_tray_action(action),
                CoreEvent::Ipc(server_event) => self.handle_ipc_event(server_event),
            }
        }

        // 3. Drain background worker replies.
        let drain = self.core.drain_replies();
        if drain.changed {
            self.sync_tray();
            for alert in &drain.alerts {
                if let Some(tray) = &self.tray {
                    let _ = tray.show_alert(alert);
                }
                if self.scheduler.state() == UiLifecycle::Open {
                    self.send_to_active(&CoreToUi::UserAttention);
                }
            }
            if drain.finished_busy {
                self.sync_refresh_timer();
            }
            self.push_snapshot_if_open();
        }
    }

    fn handle_refresh_timer(&mut self) {
        if should_arm_refresh(self.core.has_profiles(), self.core.is_busy()) {
            self.core.refresh(None, Arc::clone(&self.wake));
            self.sync_refresh_timer();
            self.push_snapshot_if_open();
        } else {
            self.sync_refresh_timer();
        }
    }

    fn handle_tray_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::Open => self.handle_open_intent(OpenIntent::Show),
            TrayAction::Settings => self.handle_open_intent(OpenIntent::Settings),
            TrayAction::Select(profile_id) => {
                if self.core.can_select_from_tray(profile_id) {
                    self.handle_open_intent(OpenIntent::Select(profile_id));
                } else {
                    self.handle_open_intent(OpenIntent::Show);
                }
            }
            TrayAction::Quit => {
                if !self.core.is_busy() {
                    self.request_quit();
                }
            }
        }
    }

    fn handle_open_intent(&mut self, intent: OpenIntent) {
        let fx = self.scheduler.request_open(intent);
        self.apply_effects(fx);
    }

    fn handle_ipc_event(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::Connected { client_id } => {
                self.active_client_id = Some(client_id);
                self.last_sent_revision = 0;
            }
            ServerEvent::Disconnected { client_id } => {
                if self.active_client_id == Some(client_id) {
                    self.active_client_id = None;
                    self.last_sent_revision = 0;
                    let fx = self.scheduler.on_ui_disconnected();
                    self.apply_effects(fx);
                }
            }
            ServerEvent::Message { client_id, msg } => {
                if self.active_client_id != Some(client_id) {
                    return;
                }
                self.handle_ui_message(client_id, msg);
            }
        }
    }

    fn handle_ui_message(&mut self, client_id: u64, msg: UiToCore) {
        match msg {
            UiToCore::Hello {
                protocol_version, ..
            } => {
                if protocol_version != PROTOCOL_VERSION {
                    let _ = self.server.send_to(client_id, &CoreToUi::ShutdownUi);
                    return;
                }
                let fx = self.scheduler.on_ui_connected();
                self.apply_effects(fx);
            }
            UiToCore::Ping => {
                let _ = self.server.send_to(client_id, &CoreToUi::Pong);
            }
            UiToCore::UiShown => {
                let fx = self.scheduler.on_ui_shown();
                self.apply_effects(fx);
            }
            UiToCore::UiHidden => {
                let fx = self.scheduler.on_ui_hidden();
                self.apply_effects(fx);
            }
            UiToCore::UiClosing => {
                // UI is exiting on its own; wait for pipe disconnect / process exit
                // to transition cleanly back to Absent (or respawn if queued).
                self.window.kill_timer(TIMER_UI_UNLOAD);
            }
            UiToCore::QuitApp => {
                self.request_quit();
            }
            UiToCore::Refresh => {
                if self.core.refresh(None, Arc::clone(&self.wake)) {
                    self.sync_refresh_timer();
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::BeginLogin => {
                if self.core.begin_login(Arc::clone(&self.wake)) {
                    self.sync_refresh_timer();
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::ImportCurrent => {
                if self.core.import_current(Arc::clone(&self.wake)) {
                    self.sync_refresh_timer();
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::StartSwitch { profile_id } => {
                if self.core.start_switch(profile_id, Arc::clone(&self.wake)) {
                    self.sync_refresh_timer();
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::BeginDeviceReset => {
                if self.core.begin_device_reset(Arc::clone(&self.wake)) {
                    self.sync_refresh_timer();
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::CancelBusy => {
                if self.core.cancel_busy() {
                    self.push_snapshot_if_open();
                }
            }
            UiToCore::LaunchCodex { desktop } => {
                self.core.launch_codex(desktop);
                self.push_snapshot_if_open();
            }
            UiToCore::EditNote { profile_id, note } => {
                self.core.edit_note(profile_id, note);
                self.sync_tray();
                self.push_snapshot_if_open();
            }
            UiToCore::RemoveProfile { profile_id } => {
                self.core.remove_profile(profile_id);
                self.sync_tray();
                self.sync_refresh_timer();
                self.push_snapshot_if_open();
            }
            UiToCore::MoveProfile { from, to } => {
                self.core.move_profile(from, to);
                self.sync_tray();
                self.push_snapshot_if_open();
            }
            UiToCore::UpdateSettings { settings } => {
                let redeem_changed = self.core.update_settings(settings);
                self.sync_tray();
                if redeem_changed {
                    self.sync_refresh_timer();
                }
                self.push_snapshot_if_open();
            }
            UiToCore::SetStartup { enabled } => {
                self.core.set_startup(enabled);
                self.push_snapshot_if_open();
            }
            UiToCore::DismissNotice { persist_error } => {
                self.core.dismiss_notice(persist_error);
                self.push_snapshot_if_open();
            }
            UiToCore::OpenDataFolder => {
                self.core.open_data_folder();
                self.push_snapshot_if_open();
            }
            UiToCore::OpenLastBackup => {
                self.core.open_last_backup();
                self.push_snapshot_if_open();
            }
        }
    }

    fn sync_tray(&mut self) {
        if let Some(tray) = &mut self.tray {
            tray.sync(self.core.state());
        }
    }

    fn poll_ui_process(&mut self) {
        let exited = match self.ui_process.as_mut() {
            Some(proc) => !proc.is_running(),
            None => false,
        };
        if exited {
            self.ui_process = None;
            // If the pipe has not disconnected yet (or UI crashed before connecting),
            // reset lifecycle cleanly so the next click spawns a fresh UI.
            if self.active_client_id.is_none() || self.scheduler.state() == UiLifecycle::Launching {
                let fx = self.scheduler.on_ui_disconnected();
                self.apply_effects(fx);
            }
        }
    }

    fn apply_effects(&mut self, fx: ScheduleEffects) {
        if fx.cancel_unload_timer {
            self.window.kill_timer(TIMER_UI_UNLOAD);
        }
        if fx.cancel_launch_timer {
            self.window.kill_timer(TIMER_UI_LAUNCH);
        }
        if fx.cancel_unload_watchdog {
            self.window.kill_timer(TIMER_UI_UNLOAD_WATCHDOG);
        }
        if fx.force_kill_ui
            && let Some(mut proc) = self.ui_process.take()
        {
            proc.terminate();
        }
        if fx.cleanup_ui_handle
            && let Some(mut proc) = self.ui_process.take()
        {
            let _ = proc.try_wait();
        }

        if fx.send_snapshot {
            self.send_snapshot_now();
        }

        if let Some(intent) = fx.focus_ui {
            let focus = self.focus_message(intent);
            self.send_to_active(&focus);
        }

        if fx.send_shutdown {
            self.send_to_active(&CoreToUi::ShutdownUi);
        }

        if fx.spawn_ui {
            let extra_args: &[&str] =
                if matches!(self.scheduler.pending_intent(), Some(OpenIntent::Settings)) {
                    &["--settings"]
                } else {
                    &[]
                };
            match UiProcess::spawn(self.server.pipe_name(), extra_args) {
                Ok(proc) => {
                    self.ui_process = Some(proc);
                    if let Some(ms) = fx.arm_launch_timer {
                        self.window.set_timer(TIMER_UI_LAUNCH, ms);
                    }
                }
                Err(_) => {
                    let fail_fx = self.scheduler.on_spawn_failed();
                    self.apply_effects(fail_fx);
                }
            }
        } else if let Some(ms) = fx.arm_launch_timer {
            self.window.set_timer(TIMER_UI_LAUNCH, ms);
        }

        if let Some(ms) = fx.arm_unload_timer {
            self.window.set_timer(TIMER_UI_UNLOAD, ms);
        }
        if let Some(ms) = fx.arm_unload_watchdog {
            self.window.set_timer(TIMER_UI_UNLOAD_WATCHDOG, ms);
        }
    }

    fn focus_message(&self, intent: OpenIntent) -> CoreToUi {
        match intent {
            OpenIntent::Show => CoreToUi::FocusWindow {
                tab: None,
                dialog: None,
            },
            OpenIntent::Settings => CoreToUi::FocusWindow {
                tab: Some(UiTab::Settings),
                dialog: None,
            },
            OpenIntent::Select(profile_id) => {
                if self.core.can_select_from_tray(profile_id) {
                    CoreToUi::FocusWindow {
                        tab: Some(UiTab::Accounts),
                        dialog: Some(DialogTarget::SelectProfile { profile_id }),
                    }
                } else {
                    CoreToUi::FocusWindow {
                        tab: None,
                        dialog: None,
                    }
                }
            }
        }
    }

    fn send_to_active(&self, msg: &CoreToUi) {
        if let Some(client_id) = self.active_client_id {
            let _ = self.server.send_to(client_id, msg);
        }
    }

    fn send_snapshot_now(&mut self) {
        if let Some(client_id) = self.active_client_id {
            let snapshot = self.core.snapshot();
            if self
                .server
                .send_to(client_id, &CoreToUi::Snapshot(snapshot.clone()))
                .is_ok()
            {
                self.last_sent_revision = snapshot.revision;
            }
        }
    }

    fn push_snapshot_if_open(&mut self) {
        if self.scheduler.state() != UiLifecycle::Open {
            return;
        }
        if let Some(client_id) = self.active_client_id {
            let snapshot = self.core.snapshot();
            if snapshot.revision != self.last_sent_revision
                && self
                    .server
                    .send_to(client_id, &CoreToUi::Snapshot(snapshot.clone()))
                    .is_ok()
            {
                self.last_sent_revision = snapshot.revision;
            }
        }
    }

    fn sync_refresh_timer(&mut self) {
        let desired = if should_arm_refresh(self.core.has_profiles(), self.core.is_busy()) {
            Some(refresh_interval_ms(self.core.redeem_enabled()))
        } else {
            None
        };
        if self.refresh_timer_ms != desired {
            match desired {
                Some(ms) => self.window.set_timer(TIMER_REFRESH, ms),
                None => self.window.kill_timer(TIMER_REFRESH),
            }
            self.refresh_timer_ms = desired;
        }
    }

    fn request_quit(&mut self) {
        if self.should_quit {
            return;
        }
        self.should_quit = true;
        let fx = self.scheduler.on_core_shutdown();
        self.apply_effects(fx);
        unsafe {
            PostQuitMessage(0);
        }
    }

    fn shutdown_cleanly(&mut self) {
        let fx = self.scheduler.on_core_shutdown();
        self.apply_effects(fx);

        // Give a connected UI a brief chance to receive `ShutdownUi` before
        // tearing down the Named Pipe server.
        if self.ui_process.is_some() {
            let deadline = Instant::now() + Duration::from_millis(1_500);
            while Instant::now() < deadline {
                if !self.ui_process.as_mut().is_some_and(UiProcess::is_running) {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }

        self.server.shutdown();

        if let Some(mut proc) = self.ui_process.take() {
            proc.terminate();
        }
        self.core.shutdown_workers();
    }
}

/// Entry point for persistent headless `NIVO Core`.
pub fn run(
    dir: PathBuf,
    guard: InstanceGuard,
    background: bool,
    open_settings: bool,
) -> Result<(), String> {
    let runtime = Runtime::start(dir, &guard, background, open_settings)?;
    runtime.run(guard)
}
