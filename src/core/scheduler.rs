//! UI process lifecycle state machine and refresh scheduling for NIVO Core.
//!
//! Pure, deterministic state transitions so timers, anti-duplicate launches,
//! warm reopens, grace unloads, and crash recovery are all unit-tested.

pub const REFRESH_INTERVAL_NORMAL_MS: u32 = 300_000;
pub const REFRESH_INTERVAL_REDEEM_MS: u32 = 45_000;
pub const UI_GRACE_UNLOAD_MS: u32 = 12_000;
pub const UI_LAUNCH_TIMEOUT_MS: u32 = 15_000;
pub const UI_UNLOAD_TIMEOUT_MS: u32 = 3_000;

/// What the user asked to display when opening or focusing the UI window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenIntent {
    Show,
    Settings,
    Select(u64),
}

impl OpenIntent {
    /// Merge an incoming intent onto a pending one without dropping a specific
    /// target (`Settings` or `Select`) when a plain `Show` follows rapidly.
    pub fn merge(existing: Option<Self>, incoming: Self) -> Self {
        match (existing, incoming) {
            (Some(prev @ (Self::Settings | Self::Select(_))), Self::Show) => prev,
            (_, next) => next,
        }
    }
}

/// Lifecycle state of the on-demand `Nivo.exe --ui` child process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiLifecycle {
    Absent,
    Launching,
    Open,
    Hidden,
    Unloading,
}

/// Side effects that the Win32 runtime executes for a lifecycle transition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleEffects {
    pub spawn_ui: bool,
    pub send_snapshot: bool,
    pub focus_ui: Option<OpenIntent>,
    pub send_shutdown: bool,
    pub arm_unload_timer: Option<u32>,
    pub cancel_unload_timer: bool,
    pub arm_launch_timer: Option<u32>,
    pub cancel_launch_timer: bool,
    pub arm_unload_watchdog: Option<u32>,
    pub cancel_unload_watchdog: bool,
    pub force_kill_ui: bool,
    pub cleanup_ui_handle: bool,
}

pub struct UiScheduler {
    state: UiLifecycle,
    pending_intent: Option<OpenIntent>,
    reopen_after_unload: Option<OpenIntent>,
    grace_unload_ms: u32,
}

impl Default for UiScheduler {
    fn default() -> Self {
        Self::new(UI_GRACE_UNLOAD_MS)
    }
}

impl UiScheduler {
    pub fn new(grace_unload_ms: u32) -> Self {
        Self {
            state: UiLifecycle::Absent,
            pending_intent: None,
            reopen_after_unload: None,
            grace_unload_ms,
        }
    }

    pub fn state(&self) -> UiLifecycle {
        self.state
    }

    pub fn pending_intent(&self) -> Option<OpenIntent> {
        self.pending_intent
    }

    /// User clicked tray, chose a tray menu item, or launched a second `Nivo.exe`.
    pub fn request_open(&mut self, intent: OpenIntent) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        match self.state {
            UiLifecycle::Absent => {
                self.state = UiLifecycle::Launching;
                self.pending_intent = Some(intent);
                self.reopen_after_unload = None;
                fx.spawn_ui = true;
                fx.arm_launch_timer = Some(UI_LAUNCH_TIMEOUT_MS);
            }
            UiLifecycle::Launching => {
                // Never spawn a second UI while one is already starting.
                self.pending_intent = Some(OpenIntent::merge(self.pending_intent, intent));
            }
            UiLifecycle::Open => {
                fx.focus_ui = Some(intent);
            }
            UiLifecycle::Hidden => {
                // Warm reopen within the grace window: cancel unload, sync latest
                // snapshot, and focus without respawning.
                self.state = UiLifecycle::Open;
                fx.cancel_unload_timer = true;
                fx.send_snapshot = true;
                fx.focus_ui = Some(intent);
            }
            UiLifecycle::Unloading => {
                // Wait for the unloading UI to finish exiting before spawning a fresh one.
                self.reopen_after_unload =
                    Some(OpenIntent::merge(self.reopen_after_unload, intent));
            }
        }
        fx
    }

    /// Spawn failed immediately (e.g. CreateProcess error).
    pub fn on_spawn_failed(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        if self.state == UiLifecycle::Launching {
            self.state = UiLifecycle::Absent;
            self.pending_intent = None;
            fx.cancel_launch_timer = true;
            fx.cleanup_ui_handle = true;
        }
        fx
    }

    /// UI connected over Named Pipe and sent `Hello`.
    pub fn on_ui_connected(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        match self.state {
            UiLifecycle::Launching | UiLifecycle::Absent => {
                self.state = UiLifecycle::Open;
                fx.cancel_launch_timer = true;
                fx.send_snapshot = true;
                fx.focus_ui = Some(self.pending_intent.take().unwrap_or(OpenIntent::Show));
            }
            UiLifecycle::Open | UiLifecycle::Hidden => {
                self.state = UiLifecycle::Open;
                fx.cancel_unload_timer = true;
                fx.send_snapshot = true;
            }
            UiLifecycle::Unloading => {
                fx.send_shutdown = true;
            }
        }
        fx
    }

    /// UI reported that it became visible again.
    pub fn on_ui_shown(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        if self.state == UiLifecycle::Hidden {
            self.state = UiLifecycle::Open;
            fx.cancel_unload_timer = true;
            fx.send_snapshot = true;
        }
        fx
    }

    /// UI reported that the user closed the window while `close_exit == false`.
    pub fn on_ui_hidden(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        match self.state {
            UiLifecycle::Open | UiLifecycle::Launching => {
                self.state = UiLifecycle::Hidden;
                fx.cancel_launch_timer = true;
                fx.arm_unload_timer = Some(self.grace_unload_ms);
            }
            UiLifecycle::Hidden | UiLifecycle::Absent | UiLifecycle::Unloading => {}
        }
        fx
    }

    /// The grace unload timer elapsed while UI remained hidden.
    pub fn on_unload_timer(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        if self.state == UiLifecycle::Hidden {
            self.state = UiLifecycle::Unloading;
            fx.cancel_unload_timer = true;
            fx.send_shutdown = true;
            fx.arm_unload_watchdog = Some(UI_UNLOAD_TIMEOUT_MS);
        }
        fx
    }

    /// Launch watchdog fired because a spawned UI never connected.
    pub fn on_launch_timeout(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        if self.state == UiLifecycle::Launching {
            self.state = UiLifecycle::Absent;
            self.pending_intent = None;
            fx.cancel_launch_timer = true;
            fx.force_kill_ui = true;
            fx.cleanup_ui_handle = true;
        }
        fx
    }

    /// Unload watchdog fired because a shutting-down UI did not exit in time.
    pub fn on_unload_timeout(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        if self.state == UiLifecycle::Unloading {
            fx.cancel_unload_watchdog = true;
            fx.force_kill_ui = true;
            fx.cleanup_ui_handle = true;
            if let Some(intent) = self.reopen_after_unload.take() {
                self.state = UiLifecycle::Launching;
                self.pending_intent = Some(intent);
                fx.spawn_ui = true;
                fx.arm_launch_timer = Some(UI_LAUNCH_TIMEOUT_MS);
            } else {
                self.state = UiLifecycle::Absent;
            }
        }
        fx
    }

    /// Pipe disconnected or the UI child process exited (gracefully or crashed).
    pub fn on_ui_disconnected(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        fx.cancel_unload_timer = true;
        fx.cancel_launch_timer = true;
        fx.cancel_unload_watchdog = true;
        fx.cleanup_ui_handle = true;
        match self.state {
            UiLifecycle::Unloading => {
                if let Some(intent) = self.reopen_after_unload.take() {
                    self.state = UiLifecycle::Launching;
                    self.pending_intent = Some(intent);
                    fx.spawn_ui = true;
                    fx.arm_launch_timer = Some(UI_LAUNCH_TIMEOUT_MS);
                } else {
                    self.state = UiLifecycle::Absent;
                }
            }
            UiLifecycle::Launching
            | UiLifecycle::Open
            | UiLifecycle::Hidden
            | UiLifecycle::Absent => {
                // Unexpected UI crash or external termination: Core stays alive
                // and returns cleanly to Absent so the next open spawns fresh.
                self.state = UiLifecycle::Absent;
                self.pending_intent = None;
                self.reopen_after_unload = None;
            }
        }
        fx
    }

    /// Core is shutting down cleanly; tell any live UI to exit too.
    pub fn on_core_shutdown(&mut self) -> ScheduleEffects {
        let mut fx = ScheduleEffects::default();
        fx.cancel_unload_timer = true;
        fx.cancel_launch_timer = true;
        fx.cancel_unload_watchdog = true;
        self.pending_intent = None;
        self.reopen_after_unload = None;
        if matches!(
            self.state,
            UiLifecycle::Open | UiLifecycle::Hidden | UiLifecycle::Launching
        ) {
            self.state = UiLifecycle::Unloading;
            fx.send_shutdown = true;
        }
        fx
    }
}

pub fn refresh_interval_ms(redeem: bool) -> u32 {
    if redeem {
        REFRESH_INTERVAL_REDEEM_MS
    } else {
        REFRESH_INTERVAL_NORMAL_MS
    }
}

pub fn should_arm_refresh(has_profiles: bool, is_busy: bool) -> bool {
    has_profiles && !is_busy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_clicks_spawn_only_once_and_preserve_specific_intent() {
        let mut s = UiScheduler::default();
        let first = s.request_open(OpenIntent::Show);
        assert!(first.spawn_ui);
        assert_eq!(s.state(), UiLifecycle::Launching);

        // 10 rapid clicks while launching never trigger another spawn.
        for i in 0..10 {
            let intent = if i == 3 {
                OpenIntent::Settings
            } else {
                OpenIntent::Show
            };
            let fx = s.request_open(intent);
            assert!(!fx.spawn_ui);
            assert!(fx.focus_ui.is_none());
            assert_eq!(s.state(), UiLifecycle::Launching);
        }

        let connected = s.on_ui_connected();
        assert_eq!(s.state(), UiLifecycle::Open);
        assert!(connected.send_snapshot);
        assert!(connected.cancel_launch_timer);
        assert_eq!(connected.focus_ui, Some(OpenIntent::Settings));
    }

    #[test]
    fn hidden_reopen_within_grace_cancels_unload_without_respawn() {
        let mut s = UiScheduler::new(12_000);
        s.request_open(OpenIntent::Show);
        s.on_ui_connected();

        let hidden = s.on_ui_hidden();
        assert_eq!(s.state(), UiLifecycle::Hidden);
        assert_eq!(hidden.arm_unload_timer, Some(12_000));

        let reopen = s.request_open(OpenIntent::Select(42));
        assert_eq!(s.state(), UiLifecycle::Open);
        assert!(!reopen.spawn_ui);
        assert!(reopen.cancel_unload_timer);
        assert_eq!(reopen.focus_ui, Some(OpenIntent::Select(42)));
    }

    #[test]
    fn grace_timeout_unloads_and_queued_reopen_spawns_after_exit() {
        let mut s = UiScheduler::new(12_000);
        s.request_open(OpenIntent::Show);
        s.on_ui_connected();
        s.on_ui_hidden();

        let unload = s.on_unload_timer();
        assert_eq!(s.state(), UiLifecycle::Unloading);
        assert!(unload.send_shutdown);
        assert!(unload.arm_unload_watchdog.is_some());

        // Click during unload queues a reopen instead of spawning a duplicate.
        let queued = s.request_open(OpenIntent::Settings);
        assert!(!queued.spawn_ui);
        assert_eq!(s.state(), UiLifecycle::Unloading);

        // Once the old UI exits, Core immediately spawns a fresh UI with the queued intent.
        let exited = s.on_ui_disconnected();
        assert_eq!(s.state(), UiLifecycle::Launching);
        assert!(exited.spawn_ui);

        let reconnected = s.on_ui_connected();
        assert_eq!(s.state(), UiLifecycle::Open);
        assert_eq!(reconnected.focus_ui, Some(OpenIntent::Settings));
    }

    #[test]
    fn unexpected_ui_crash_resets_to_absent_for_fresh_reopen() {
        let mut s = UiScheduler::default();
        s.request_open(OpenIntent::Show);
        s.on_ui_connected();
        assert_eq!(s.state(), UiLifecycle::Open);

        let crash = s.on_ui_disconnected();
        assert_eq!(s.state(), UiLifecycle::Absent);
        assert!(crash.cleanup_ui_handle);
        assert!(!crash.spawn_ui);

        let next = s.request_open(OpenIntent::Show);
        assert_eq!(s.state(), UiLifecycle::Launching);
        assert!(next.spawn_ui);
    }

    #[test]
    fn refresh_schedule_respects_redeem_and_busy() {
        assert_eq!(refresh_interval_ms(false), 300_000);
        assert_eq!(refresh_interval_ms(true), 45_000);
        assert!(should_arm_refresh(true, false));
        assert!(!should_arm_refresh(false, false));
        assert!(!should_arm_refresh(true, true));
    }
}
