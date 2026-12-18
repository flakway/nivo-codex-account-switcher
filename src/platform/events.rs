//! Win32 Named Event primitives (`CreateEventW`, `OpenEventW`, `SetEvent`,
//! `WaitForSingleObject`, `WaitForMultipleObjects`) replacing periodic disk
//! polling with zero-CPU kernel event notification.

use crate::platform::windows::{UserSecurityAttributes, dir_hash, wide_null};
use std::{path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::SYNCHRONIZE,
    System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
        WaitForSingleObject,
    },
};

/// Builds a session-local kernel event name scoped to `dir` and `kind`.
pub fn event_name(dir: &Path, kind: &str) -> String {
    format!("Local\\Nivo-{:016x}-{kind}", dir_hash(dir))
}

/// Owned Win32 Event object (`HANDLE`), automatically closed on drop.
pub struct NamedEvent {
    handle: HANDLE,
}

// Win32 kernel Event handles are safe to signal and wait on across threads.
unsafe impl Send for NamedEvent {}
unsafe impl Sync for NamedEvent {}

impl NamedEvent {
    /// Creates or opens an auto-reset named event (initially non-signaled).
    pub fn create_auto_reset(
        name: &str,
        security: Option<&UserSecurityAttributes>,
    ) -> Result<Self, String> {
        Self::create_named(name, false, security)
    }

    /// Creates or opens a manual-reset named event (initially non-signaled).
    pub fn create_manual_reset(
        name: &str,
        security: Option<&UserSecurityAttributes>,
    ) -> Result<Self, String> {
        Self::create_named(name, true, security)
    }

    fn create_named(
        name: &str,
        manual_reset: bool,
        security: Option<&UserSecurityAttributes>,
    ) -> Result<Self, String> {
        let wide = wide_null(name);
        let sa = security.map_or(ptr::null(), UserSecurityAttributes::as_ptr);
        let handle = unsafe { CreateEventW(sa, i32::from(manual_reset), 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(format!("CreateEventW({name}) failed (err={})", unsafe {
                GetLastError()
            }));
        }
        Ok(Self { handle })
    }

    /// Creates an unnamed manual-reset event for internal overlapped I/O or
    /// thread shutdown signaling.
    pub fn create_anonymous_manual() -> Result<Self, String> {
        let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if handle.is_null() {
            return Err(format!("CreateEventW(anonymous) failed (err={})", unsafe {
                GetLastError()
            }));
        }
        Ok(Self { handle })
    }

    /// Opens an existing named event created by another process in this session.
    pub fn open(name: &str) -> Result<Self, u32> {
        let wide = wide_null(name);
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(unsafe { GetLastError() });
        }
        Ok(Self { handle })
    }

    /// Sets the event to the signaled state.
    pub fn signal(&self) -> Result<(), String> {
        let ok = unsafe { SetEvent(self.handle) };
        if ok == 0 {
            return Err(format!("SetEvent failed (err={})", unsafe {
                GetLastError()
            }));
        }
        Ok(())
    }

    /// Resets a manual-reset event to the non-signaled state.
    pub fn reset(&self) -> Result<(), String> {
        let ok = unsafe { ResetEvent(self.handle) };
        if ok == 0 {
            return Err(format!("ResetEvent failed (err={})", unsafe {
                GetLastError()
            }));
        }
        Ok(())
    }

    /// Waits up to `timeout_ms` milliseconds (or `INFINITE`) for the event.
    /// Returns `Ok(true)` if signaled, `Ok(false)` on timeout.
    pub fn wait(&self, timeout_ms: u32) -> Result<bool, String> {
        let status = unsafe { WaitForSingleObject(self.handle, timeout_ms) };
        match status {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_ABANDONED => Ok(true),
            _ => Err(format!(
                "WaitForSingleObject failed (status={status}, err={})",
                unsafe { GetLastError() }
            )),
        }
    }

    /// Returns the raw Win32 `HANDLE` for `WaitForMultipleObjects` /
    /// `MsgWaitForMultipleObjects`.
    pub fn raw_handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for NamedEvent {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = ptr::null_mut();
        }
    }
}

/// Waits for any handle in `handles` to become signaled, returning its index
/// or `Ok(None)` on timeout.
pub fn wait_multiple(handles: &[HANDLE], timeout_ms: u32) -> Result<Option<usize>, String> {
    if handles.is_empty() {
        return Ok(None);
    }
    let count = u32::try_from(handles.len()).map_err(|_| "Too many wait handles".to_owned())?;
    let status = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout_ms) };
    if status == WAIT_TIMEOUT {
        return Ok(None);
    }
    if status == WAIT_FAILED {
        return Err(format!("WaitForMultipleObjects failed (err={})", unsafe {
            GetLastError()
        }));
    }
    if status >= WAIT_OBJECT_0 && status < WAIT_OBJECT_0 + count {
        return Ok(Some((status - WAIT_OBJECT_0) as usize));
    }
    if status >= WAIT_ABANDONED && status < WAIT_ABANDONED + count {
        return Ok(Some((status - WAIT_ABANDONED) as usize));
    }
    Err(format!("Unexpected WaitForMultipleObjects status {status}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn named_event_signals_across_threads() {
        let name = format!(
            "Local\\Nivo-TestEvent-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        let sa = UserSecurityAttributes::current_user().unwrap();
        let receiver = NamedEvent::create_auto_reset(&name, Some(&sa)).unwrap();
        assert!(!receiver.wait(10).unwrap());

        let sender_name = name.clone();
        let handle = thread::spawn(move || {
            let sender = NamedEvent::open(&sender_name).expect("open named event");
            sender.signal().expect("signal named event");
        });

        assert!(receiver.wait(2_000).unwrap());
        handle.join().unwrap();
        // Auto-reset event is cleared after waking one waiter.
        assert!(!receiver.wait(10).unwrap());
    }

    #[test]
    fn wait_multiple_returns_signaled_index() {
        let ev0 = NamedEvent::create_anonymous_manual().unwrap();
        let ev1 = NamedEvent::create_anonymous_manual().unwrap();
        assert_eq!(
            wait_multiple(&[ev0.raw_handle(), ev1.raw_handle()], 10).unwrap(),
            None
        );
        ev1.signal().unwrap();
        assert_eq!(
            wait_multiple(&[ev0.raw_handle(), ev1.raw_handle()], 500).unwrap(),
            Some(1)
        );
    }
}
