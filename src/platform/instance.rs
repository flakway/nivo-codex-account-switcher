//! Single-instance guard and zero-polling activation forwarding between a
//! newly launched `Nivo.exe` and the running persistent `NIVO Core`.

use crate::{
    ipc::pipe_name_for_dir,
    platform::{
        events::{NamedEvent, event_name},
        windows::{UserSecurityAttributes, dir_hash, wide_null},
    },
};
use std::{
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE,
        WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
};

/// Result of attempting to acquire the single-instance Core guard.
pub enum AcquireOutcome {
    /// This process is the sole `NIVO Core` instance for the data directory.
    Acquired(InstanceGuard),
    /// Another `NIVO Core` is already running and has been signaled to show/focus UI.
    SignaledExisting,
}

/// Owns the single-instance mutex and activation Named Events for `NIVO Core`.
pub struct InstanceGuard {
    mutex: HANDLE,
    activate: NamedEvent,
    activate_settings: NamedEvent,
    pipe_name: String,
}

unsafe impl Send for InstanceGuard {}

impl InstanceGuard {
    /// Attempts to become the single `NIVO Core` instance for `dir`.
    ///
    /// If Core is already running, signals its `Activate` (or `ActivateSettings`
    /// when `settings == true`) Named Event and returns `AcquireOutcome::SignaledExisting`.
    pub fn acquire(dir: &Path, settings: bool) -> Result<AcquireOutcome, String> {
        let sa = UserSecurityAttributes::current_user()?;
        let mutex_name = mutex_name_for_dir(dir);
        let wide_mutex = wide_null(&mutex_name);
        let mutex = unsafe { CreateMutexW(sa.as_ptr(), 1, wide_mutex.as_ptr()) };
        if mutex.is_null() {
            return Err(format!(
                "CreateMutexW({mutex_name}) failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_exists {
            // Handle the case where a previous process crashed or just exited
            // without closing the kernel mutex yet.
            let wait = unsafe { WaitForSingleObject(mutex, 0) };
            if wait == WAIT_TIMEOUT {
                unsafe {
                    CloseHandle(mutex);
                }
                signal_existing(dir, settings)?;
                return Ok(AcquireOutcome::SignaledExisting);
            }
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                let err = unsafe { GetLastError() };
                unsafe {
                    CloseHandle(mutex);
                }
                return Err(format!(
                    "WaitForSingleObject({mutex_name}) failed (status={wait}, err={err})"
                ));
            }
        }

        let activate = match NamedEvent::create_auto_reset(&event_name(dir, "Activate"), Some(&sa))
        {
            Ok(ev) => ev,
            Err(e) => {
                unsafe {
                    ReleaseMutex(mutex);
                    CloseHandle(mutex);
                }
                return Err(e);
            }
        };
        let activate_settings =
            match NamedEvent::create_auto_reset(&event_name(dir, "ActivateSettings"), Some(&sa)) {
                Ok(ev) => ev,
                Err(e) => {
                    unsafe {
                        ReleaseMutex(mutex);
                        CloseHandle(mutex);
                    }
                    return Err(e);
                }
            };

        Ok(AcquireOutcome::Acquired(Self {
            mutex,
            activate,
            activate_settings,
            pipe_name: pipe_name_for_dir(dir),
        }))
    }

    /// Auto-reset Named Event signaled when a second `Nivo.exe` launches normally.
    pub fn activate_event(&self) -> &NamedEvent {
        &self.activate
    }

    /// Auto-reset Named Event signaled when a second `Nivo.exe --settings` launches.
    pub fn activate_settings_event(&self) -> &NamedEvent {
        &self.activate_settings
    }

    /// Session- and directory-scoped Named Pipe path owned by this Core instance.
    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.mutex.is_null() {
            unsafe {
                ReleaseMutex(self.mutex);
                CloseHandle(self.mutex);
            }
            self.mutex = ptr::null_mut();
        }
    }
}

fn mutex_name_for_dir(dir: &Path) -> String {
    format!("Local\\Nivo-{:016x}-Instance", dir_hash(dir))
}

/// Signals the running `NIVO Core` instance for `dir` via its Win32 Named Event.
///
/// Retries briefly if the running Core is still finishing its initial startup
/// between creating the mutex and creating its Named Events.
pub fn signal_existing(dir: &Path, settings: bool) -> Result<(), String> {
    let kind = if settings {
        "ActivateSettings"
    } else {
        "Activate"
    };
    let name = event_name(dir, kind);
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match NamedEvent::open(&name) {
            Ok(event) => return event.signal(),
            Err(code) if code == ERROR_FILE_NOT_FOUND && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(code) => {
                return Err(format!(
                    "Failed to open activation event {name} (err={code})"
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn single_instance_guard_signals_activate_and_settings() {
        let dir = PathBuf::from(format!(
            r"C:\Temp\nivo-instance-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let guard = match InstanceGuard::acquire(&dir, false).unwrap() {
            AcquireOutcome::Acquired(guard) => guard,
            AcquireOutcome::SignaledExisting => panic!("first acquire should own instance"),
        };
        assert!(!guard.activate_event().wait(10).unwrap());
        assert!(!guard.activate_settings_event().wait(10).unwrap());

        // Second launch signals normal activation (note: same thread owns mutex in Win32,
        // so test second-instance contention from another thread!).
        let dir_normal = dir.clone();
        let t1 = thread::spawn(move || InstanceGuard::acquire(&dir_normal, false).unwrap());
        assert!(matches!(
            t1.join().unwrap(),
            AcquireOutcome::SignaledExisting
        ));
        assert!(guard.activate_event().wait(1_000).unwrap());
        assert!(!guard.activate_settings_event().wait(10).unwrap());

        // Second launch with --settings signals ActivateSettings.
        let dir_settings = dir.clone();
        let t2 = thread::spawn(move || InstanceGuard::acquire(&dir_settings, true).unwrap());
        assert!(matches!(
            t2.join().unwrap(),
            AcquireOutcome::SignaledExisting
        ));
        assert!(guard.activate_settings_event().wait(1_000).unwrap());
        assert!(!guard.activate_event().wait(10).unwrap());

        drop(guard);

        // After Core drops its guard, another thread can acquire cleanly.
        let dir_after = dir;
        let t3 = thread::spawn(move || InstanceGuard::acquire(&dir_after, false).unwrap());
        assert!(matches!(t3.join().unwrap(), AcquireOutcome::Acquired(_)));
    }
}
