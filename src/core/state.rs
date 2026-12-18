//! Authoritative Core state, persistence (`state.json`), registry startup
//! management, and background Codex worker orchestration.
//!
//! All disk writes (`state.json`) and `codex.exe` child processes live here so
//! `NIVO UI` remains a thin, stateless client.

use crate::{
    account::{self, Cancel, Status},
    core::notifications::{AlertTracker, LowQuotaAlert},
    device_reset,
    ipc::protocol::{AppSettings, BusyKind, BusyState, CoreSnapshot},
    store::{self, Profile, State, home_in},
    switch,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};

pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

pub enum Reply {
    DeviceProgress(String),
    DeviceReset(account::Result<PathBuf>),
    Data(u64, account::Result<Status>),
    Imported(account::Result<(u64, Status)>),
    Switched(u64, account::Result<switch::Outcome>),
}

struct ActiveTask {
    kind: BusyKind,
    stop: Cancel,
    cancelling: bool,
    rx: mpsc::Receiver<Reply>,
}

#[derive(Default)]
pub struct DrainOutcome {
    pub changed: bool,
    pub finished_busy: bool,
    pub alerts: Vec<LowQuotaAlert>,
}

pub fn account_message(message: &str, lang: usize) -> String {
    let lang = lang.min(3);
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

pub struct CoreState {
    dir: PathBuf,
    global_home: PathBuf,
    state: State,
    last_good: State,
    startup: bool,
    msg: String,
    persist_error: String,
    last_backup: Option<PathBuf>,
    busy: Option<ActiveTask>,
    alerts: AlertTracker,
    revision: u64,
}

impl CoreState {
    /// Load persisted state, synchronize with the real global Codex login, and
    /// read the Windows Run startup registry status.
    pub fn load(dir: PathBuf, global_home: PathBuf) -> Result<Self, String> {
        let mut state = State::load(&dir)?;
        if switch::prepare(&mut state, &dir, &global_home)? {
            state.save(&dir)?;
        }
        let startup = store::startup(None).unwrap_or(false);
        Ok(Self::from_loaded(dir, global_home, state, startup))
    }

    pub fn from_loaded(dir: PathBuf, global_home: PathBuf, state: State, startup: bool) -> Self {
        Self {
            dir,
            global_home,
            last_good: state.clone(),
            state,
            startup,
            msg: String::new(),
            persist_error: String::new(),
            last_backup: None,
            busy: None,
            alerts: AlertTracker::default(),
            revision: 1,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn is_switching(&self) -> bool {
        self.busy
            .as_ref()
            .is_some_and(|task| task.kind.is_switching())
    }

    pub fn has_profiles(&self) -> bool {
        !self.state.profiles.is_empty()
    }

    pub fn redeem_enabled(&self) -> bool {
        self.state.redeem
    }

    pub fn can_select_from_tray(&self, profile_id: u64) -> bool {
        self.state.active().is_some_and(|p| p.id != profile_id)
            && self.state.profiles.iter().any(|p| p.id == profile_id)
    }

    pub fn snapshot(&self) -> CoreSnapshot {
        let busy = self.busy.as_ref().map(|task| BusyState {
            kind: task.kind,
            cancelling: task.cancelling,
        });
        CoreSnapshot::from_parts(
            self.revision,
            &self.state,
            self.startup,
            busy,
            self.msg.clone(),
            self.persist_error.clone(),
            self.last_backup.as_deref(),
        )
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn save(&mut self) {
        if let Err(e) = self.state.save(&self.dir) {
            self.persist_error = e;
            self.state = self.last_good.clone();
            self.bump();
            return;
        }
        self.persist_error.clear();
        self.last_good = self.state.clone();
        self.bump();
    }

    /// After the global credential changed, the visible selection must follow
    /// the real login even when writing `state.json` fails.
    fn save_after_switch(&mut self) {
        if let Err(e) = self.state.save(&self.dir) {
            self.persist_error = e;
        } else {
            self.persist_error.clear();
        }
        self.last_good = self.state.clone();
        self.bump();
    }

    fn next_profile_id(&self) -> u64 {
        let mut id = chrono::Utc::now().timestamp_millis().max(1) as u64;
        while self.state.profiles.iter().any(|p| p.id == id) || home_in(&self.dir, id).exists() {
            id = id.wrapping_add(1).max(1);
        }
        id
    }

    pub fn refresh(&mut self, add: Option<u64>, wake: WakeFn) -> bool {
        if self.busy.is_some() {
            return false;
        }
        if add.is_none() && self.state.profiles.is_empty() {
            return false;
        }
        let kind = if add.is_some() {
            BusyKind::Login
        } else {
            BusyKind::Refresh
        };
        self.msg.clear();
        let ids: Vec<u64> = if let Some(id) = add {
            vec![id]
        } else {
            self.state.profiles.iter().map(|p| p.id).collect()
        };
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        self.busy = Some(ActiveTask {
            kind,
            stop: stop.clone(),
            cancelling: false,
            rx,
        });
        let redeem = self.state.redeem && add.is_none();
        let active = self.state.active().map(|p| p.id);
        let dir = self.dir.clone();
        self.bump();
        thread::spawn(move || {
            for id in ids {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                // The active profile is the real global Codex login, so its
                // quota and identity are read from that live home. Saved
                // profiles use their own private homes.
                let path = if add.is_none() && Some(id) == active {
                    PathBuf::new()
                } else {
                    home_in(&dir, id)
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
                wake();
            }
            drop(tx);
            wake();
        });
        true
    }

    pub fn begin_login(&mut self, wake: WakeFn) -> bool {
        if self.busy.is_some() {
            return false;
        }
        let id = self.next_profile_id();
        self.refresh(Some(id), wake)
    }

    pub fn begin_device_reset(&mut self, wake: WakeFn) -> bool {
        if self.busy.is_some() {
            return false;
        }
        let id = self.next_profile_id();
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        self.busy = Some(ActiveTask {
            kind: BusyKind::DeviceReset,
            stop: stop.clone(),
            cancelling: false,
            rx,
        });
        self.msg.clear();
        let dir = self.dir.clone();
        self.bump();
        thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress_wake = wake.clone();
            let result = device_reset::run(&dir, &stop, move |message| {
                let _ = progress_tx.send(Reply::DeviceProgress(message.to_owned()));
                progress_wake();
            });
            let success = result.is_ok();
            if tx.send(Reply::DeviceReset(result)).is_err() {
                return;
            }
            wake();
            if success && !stop.load(Ordering::Acquire) {
                let profile_home = home_in(&dir, id);
                let result = account::login_clean(&profile_home, &dir, &stop)
                    .and_then(|_| account::read(&profile_home, &stop, false));
                let _ = tx.send(Reply::Data(id, result));
            }
            drop(tx);
            wake();
        });
        true
    }

    pub fn import_current(&mut self, wake: WakeFn) -> bool {
        if self.busy.is_some() {
            return false;
        }
        self.msg.clear();
        let snapshot = self.state.clone();
        let dir = self.dir.clone();
        let global_home = self.global_home.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        self.busy = Some(ActiveTask {
            kind: BusyKind::Import,
            stop: stop.clone(),
            cancelling: false,
            rx,
        });
        self.bump();
        thread::spawn(move || {
            let result = switch::import_current(&dir, &global_home, &snapshot, &stop).map(
                |(imported, status)| {
                    let id = match imported {
                        switch::Imported::New(id) | switch::Imported::Existing(id) => id,
                    };
                    (id, status)
                },
            );
            let _ = tx.send(Reply::Imported(result));
            drop(tx);
            wake();
        });
        true
    }

    pub fn start_switch(&mut self, target: u64, wake: WakeFn) -> bool {
        if self.busy.is_some() {
            return false;
        }
        if !self.state.profiles.iter().any(|p| p.id == target) {
            return false;
        }
        self.msg.clear();
        let dir = self.dir.clone();
        let global_home = self.global_home.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Cancel::default();
        self.busy = Some(ActiveTask {
            kind: BusyKind::Switching,
            stop: stop.clone(),
            cancelling: false,
            rx,
        });
        self.bump();
        thread::spawn(move || {
            let result = switch::switch_to(&dir, &global_home, target, &stop, true);
            let _ = tx.send(Reply::Switched(target, result));
            drop(tx);
            wake();
        });
        true
    }

    pub fn cancel_busy(&mut self) -> bool {
        let Some(task) = &mut self.busy else {
            return false;
        };
        if task.cancelling {
            return false;
        }
        task.stop.store(true, Ordering::Release);
        task.cancelling = true;
        self.bump();
        true
    }

    pub fn edit_note(&mut self, profile_id: u64, note: String) {
        if let Some(p) = self.state.profiles.iter_mut().find(|p| p.id == profile_id) {
            p.note = note.trim().to_owned();
        }
        self.save();
    }

    pub fn remove_profile(&mut self, profile_id: u64) {
        if Some(profile_id) != self.state.active().map(|p| p.id) {
            self.state.profiles.retain(|p| p.id != profile_id);
            self.state.normalize();
            self.alerts.on_profile_removed(profile_id);
            self.save();
        }
    }

    pub fn move_profile(&mut self, from: usize, to: usize) {
        let len = self.state.profiles.len();
        if from > 0 && to > 0 && from < len && to < len && from != to {
            let profile = self.state.profiles.remove(from);
            self.state.profiles.insert(to, profile);
            self.save();
        }
    }

    /// Apply settings, persist `state.json`, and return whether `redeem` changed.
    pub fn update_settings(&mut self, settings: AppSettings) -> bool {
        let old_redeem = self.state.redeem;
        let old_threshold = self.state.threshold;
        settings.apply_to(&mut self.state);
        self.save();
        if self.state.threshold != old_threshold {
            self.alerts
                .on_threshold_changed(self.state.threshold, &self.state.profiles);
        }
        self.state.redeem != old_redeem
    }

    pub fn set_startup(&mut self, enabled: bool) {
        match store::startup(Some(enabled)) {
            Ok(actual) => {
                self.startup = actual;
            }
            Err(e) => {
                self.msg = e;
            }
        }
        self.bump();
    }

    pub fn launch_codex(&mut self, desktop: bool) {
        if self.is_switching() {
            return;
        }
        if let Err(e) = account::launch(Path::new(""), desktop) {
            self.msg = account_message(&e, self.state.lang);
            self.bump();
        }
    }

    pub fn open_data_folder(&mut self) {
        if let Err(e) = std::process::Command::new("explorer.exe")
            .arg(&self.dir)
            .spawn()
        {
            self.msg = e.to_string();
            self.bump();
        }
    }

    pub fn open_last_backup(&mut self) {
        if let Some(path) = &self.last_backup
            && let Err(e) = std::process::Command::new("explorer.exe").arg(path).spawn()
        {
            self.msg = e.to_string();
            self.bump();
        }
    }

    pub fn dismiss_notice(&mut self, persist_error: bool) {
        if persist_error {
            self.persist_error.clear();
        } else {
            self.msg.clear();
        }
        self.bump();
    }

    /// Drain all pending worker replies without blocking.
    pub fn drain_replies(&mut self) -> DrainOutcome {
        let mut outcome = DrainOutcome::default();
        loop {
            let reply = {
                let Some(task) = &self.busy else {
                    break;
                };
                match task.rx.try_recv() {
                    Ok(reply) => reply,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.busy = None;
                        self.bump();
                        outcome.changed = true;
                        outcome.finished_busy = true;
                        break;
                    }
                }
            };
            outcome.changed = true;
            match reply {
                Reply::DeviceProgress(message) => {
                    let lang = self.state.lang.min(3);
                    self.msg = match message.as_str() {
                        "Closing Codex Desktop…" => [
                            "Закрываем Codex Desktop…",
                            "Closing Codex Desktop…",
                            "Chiusura di Codex Desktop…",
                            "正在关闭 Codex Desktop…",
                        ][lang],
                        "Backing up local device data…" => [
                            "Сохраняем резервную копию…",
                            "Backing up local device data…",
                            "Backup dei dati locali…",
                            "正在备份本地数据…",
                        ][lang],
                        _ => [
                            "Сбрасываем данные устройства…",
                            "Resetting local device data…",
                            "Reimpostazione dei dati locali…",
                            "正在重置本地设备数据…",
                        ][lang],
                    }
                    .into();
                    self.bump();
                }
                Reply::DeviceReset(result) => {
                    let lang = self.state.lang.min(3);
                    match result {
                        Ok(backup) => {
                            self.last_backup = Some(backup);
                            if let Some(task) = &mut self.busy {
                                task.kind = BusyKind::Login;
                            }
                            self.msg = [
                                "Локальные данные сброшены. Войдите в браузере.",
                                "Local data reset. Sign in through your browser.",
                                "Dati locali reimpostati. Accedi nel browser.",
                                "本地数据已重置，请在浏览器中登录。",
                            ][lang]
                                .into();
                        }
                        Err(error) => {
                            self.msg = account_message(&error, lang);
                        }
                    }
                    self.bump();
                }
                Reply::Data(id, result) => match result {
                    Ok(data) => {
                        if let Some(alert) = self.apply_data(id, data) {
                            outcome.alerts.push(alert);
                        }
                    }
                    Err(error) => {
                        let error = account_message(&error, self.state.lang);
                        if let Some(profile) = self.state.profiles.iter_mut().find(|p| p.id == id) {
                            profile.error = error;
                            profile.data = None;
                        } else {
                            self.msg = error;
                        }
                        self.bump();
                    }
                },
                Reply::Imported(result) => match result {
                    Ok((id, data)) => {
                        let is_new = !self.state.profiles.iter().any(|p| p.id == id);
                        if let Some(alert) = self.apply_data(id, data) {
                            outcome.alerts.push(alert);
                        }
                        let lang = self.state.lang.min(3);
                        self.msg = if is_new {
                            [
                                "Текущий вход добавлен в список",
                                "Current login added",
                                "Accesso attuale aggiunto",
                                "当前登录已添加",
                            ][lang]
                                .into()
                        } else {
                            [
                                "Этот вход уже в списке",
                                "This login is already in the list",
                                "Questo accesso è già nell’elenco",
                                "此登录已在列表中",
                            ][lang]
                                .into()
                        };
                        self.bump();
                    }
                    Err(error) => {
                        self.msg = account_message(&error, self.state.lang);
                        self.bump();
                    }
                },
                Reply::Switched(target, result) => match result {
                    Ok(switch_outcome) => {
                        if let Err(error) = self.state.select(target) {
                            self.msg = error;
                            self.bump();
                        } else {
                            self.save_after_switch();
                            if let Some(warning) = switch_outcome.warning {
                                self.msg = warning;
                            } else {
                                let lang = self.state.lang.min(3);
                                self.msg = [
                                    "Аккаунт выбран. Новые окна Codex используют его вход.",
                                    "Account selected. New Codex windows use this login.",
                                    "Account selezionato. Le nuove finestre Codex usano questo accesso.",
                                    "已切换账户，新打开的 Codex 窗口将使用此登录。",
                                ][lang]
                                    .into();
                            }
                            self.bump();
                        }
                    }
                    Err(error) => {
                        self.msg = account_message(&error, self.state.lang);
                        self.bump();
                    }
                },
            }
        }
        outcome
    }

    fn apply_data(&mut self, id: u64, data: Status) -> Option<LowQuotaAlert> {
        // Only identity and selection are persisted. Quotas are transient.
        let existing = self.state.profiles.iter().position(|p| p.id == id);
        let changed = existing.is_none_or(|i| self.state.profiles[i].name != data.email)
            || self.state.selected.is_none();
        let index = existing.unwrap_or_else(|| {
            self.state.profiles.push(Profile {
                id,
                ..Default::default()
            });
            self.state.profiles.len() - 1
        });
        let alert = self.alerts.evaluate(
            id,
            &data.email,
            &data,
            self.state.threshold,
            self.state.lang,
        );
        if let Some(ref alert) = alert {
            self.msg = alert.banner_msg.clone();
        }
        let profile = &mut self.state.profiles[index];
        profile.name = data.email.clone();
        if let Some(result) = &data.outcome {
            self.msg = format!("{} · Reset credit · {result}", profile.name);
        }
        profile.error.clear();
        profile.data = Some(data);
        if self.state.selected.is_none() {
            self.state.normalize();
        }
        if changed {
            self.save();
        } else {
            self.bump();
        }
        alert
    }

    /// Signal any running background task to stop and give it a brief window to clean up.
    pub fn shutdown_workers(&mut self) {
        if let Some(task) = self.busy.take() {
            task.stop.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(220));
        }
    }

    #[cfg(test)]
    pub(crate) fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }

    #[cfg(test)]
    pub(crate) fn last_good(&self) -> &State {
        &self.last_good
    }

    #[cfg(test)]
    pub(crate) fn attach_test_task(
        &mut self,
        kind: BusyKind,
        stop: Cancel,
        rx: mpsc::Receiver<Reply>,
    ) {
        self.busy = Some(ActiveTask {
            kind,
            stop,
            cancelling: false,
            rx,
        });
    }
}

impl Drop for CoreState {
    fn drop(&mut self) {
        self.shutdown_workers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Window;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nivo-core-state-{label}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_core(label: &str) -> (PathBuf, CoreState) {
        let dir = temp_dir(label);
        let state = crate::sample();
        let core = CoreState::from_loaded(dir.clone(), dir.join("global"), state, false);
        (dir, core)
    }

    #[test]
    fn quota_failure_clears_stale_data_and_keeps_selection() {
        let (dir, mut core) = make_core("quota");
        core.state.select(2).unwrap();
        core.state.tray_percent = true;
        let (tx, rx) = mpsc::channel();
        core.attach_test_task(BusyKind::Refresh, Cancel::default(), rx);

        tx.send(Reply::Data(2, Err("Timeout".into()))).unwrap();
        let out = core.drain_replies();
        assert!(out.changed);
        assert!(!out.finished_busy);
        let active = core.state().active().unwrap();
        assert_eq!(active.id, 2);
        assert!(active.data.is_none());
        assert_eq!(active.error, "Время ожидания истекло");

        tx.send(Reply::Data(
            2,
            Ok(Status {
                email: "new@example.test".into(),
                week: Some(Window {
                    left: 0,
                    reset: None,
                }),
                ..Default::default()
            }),
        ))
        .unwrap();
        drop(tx);
        let out = core.drain_replies();
        assert!(out.finished_busy);
        assert!(!core.is_busy());
        let active = core.state().active().unwrap();
        assert_eq!(active.id, 2);
        assert!(active.error.is_empty());
        assert_eq!(active.name, "new@example.test");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn switch_success_and_failure_preserve_invariants() {
        let (dir, mut core) = make_core("switch");
        let (tx, rx) = mpsc::channel();
        core.attach_test_task(BusyKind::Switching, Cancel::default(), rx);
        tx.send(Reply::Switched(2, Err("Timeout".into()))).unwrap();
        drop(tx);
        core.drain_replies();
        assert_eq!(core.state().selected, Some(1));
        assert_eq!(core.snapshot().msg, "Время ожидания истекло");

        let (tx, rx) = mpsc::channel();
        core.attach_test_task(BusyKind::Switching, Cancel::default(), rx);
        tx.send(Reply::Switched(
            2,
            Ok(switch::Outcome {
                desktop_restarted: false,
                warning: None,
            }),
        ))
        .unwrap();
        drop(tx);
        core.drain_replies();
        assert_eq!(core.state().selected, Some(2));
        assert_eq!(core.state().profiles[0].id, 2);
        assert!(dir.join("state.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn low_quota_alert_triggers_once_and_recovers() {
        let (dir, mut core) = make_core("alert");
        core.state.threshold = 20;
        let (tx, rx) = mpsc::channel();
        core.attach_test_task(BusyKind::Refresh, Cancel::default(), rx);

        tx.send(Reply::Data(
            1,
            Ok(Status {
                email: "personal@example.test".into(),
                week: Some(Window {
                    left: 15,
                    reset: None,
                }),
                ..Default::default()
            }),
        ))
        .unwrap();
        let first = core.drain_replies();
        assert_eq!(first.alerts.len(), 1);
        assert_eq!(first.alerts[0].banner_msg, "personal@example.test · ≤ 20%");

        tx.send(Reply::Data(
            1,
            Ok(Status {
                email: "personal@example.test".into(),
                week: Some(Window {
                    left: 10,
                    reset: None,
                }),
                ..Default::default()
            }),
        ))
        .unwrap();
        let second = core.drain_replies();
        assert!(second.alerts.is_empty());

        tx.send(Reply::Data(
            1,
            Ok(Status {
                email: "personal@example.test".into(),
                week: Some(Window {
                    left: 50,
                    reset: None,
                }),
                ..Default::default()
            }),
        ))
        .unwrap();
        let recovered = core.drain_replies();
        assert!(recovered.alerts.is_empty());

        tx.send(Reply::Data(
            1,
            Ok(Status {
                email: "personal@example.test".into(),
                week: Some(Window {
                    left: 18,
                    reset: None,
                }),
                ..Default::default()
            }),
        ))
        .unwrap();
        drop(tx);
        let third = core.drain_replies();
        assert_eq!(third.alerts.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edit_move_remove_and_settings_persist_cleanly() {
        let (dir, mut core) = make_core("ops");
        core.state.profiles.push(Profile {
            id: 3,
            name: "third@example.test".into(),
            ..Default::default()
        });
        core.edit_note(2, "  Studio  ".into());
        assert_eq!(core.state().profiles[1].note, "Studio");

        core.move_profile(1, 2);
        assert_eq!(
            core.state()
                .profiles
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec![1, 3, 2]
        );

        // Removing active profile is ignored; removing inactive profile works.
        core.remove_profile(1);
        assert_eq!(core.state().profiles.len(), 3);
        core.remove_profile(3);
        assert_eq!(core.state().profiles.len(), 2);

        let mut settings = AppSettings::from_state(core.state());
        settings.redeem = true;
        settings.threshold = 25;
        assert!(core.update_settings(settings));
        assert_eq!(core.state().threshold, 25);

        let loaded = State::load(&dir).unwrap();
        assert_eq!(loaded.threshold, 25);
        assert!(loaded.redeem);
        assert_eq!(loaded.profiles.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
