//! Named Pipe IPC layer between persistent headless `NIVO Core` and on-demand
//! `NIVO UI`.

pub mod client;
pub mod protocol;
pub mod server;

use crate::{
    ipc::protocol::{MAX_FRAME_BYTES, decode_payload, encode_frame},
    platform::{
        events::{NamedEvent, wait_multiple},
        windows::{current_session_id, dir_hash},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
        ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{ReadFile, WriteFile},
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::DisconnectNamedPipe,
        Threading::INFINITE,
    },
};

/// Default overlapped write timeout so a hung peer can never stall Core.
const WRITE_TIMEOUT_MS: u32 = 5_000;

/// Builds a session- and directory-scoped Named Pipe path so isolated test or
/// benchmark runs never collide with a live user instance.
pub fn pipe_name_for_dir(dir: &Path) -> String {
    format!(
        r"\\.\pipe\nivo-core-s{}-{:016x}",
        current_session_id(),
        dir_hash(dir)
    )
}

/// Returns the default Named Pipe path for `store::root()`.
pub fn default_pipe_name() -> String {
    pipe_name_for_dir(&crate::store::root())
}

/// Owned Win32 Named Pipe `HANDLE` wrapped for safe `Arc` sharing between a
/// reader thread and concurrent writer calls.
pub(crate) struct RawPipeHandle {
    handle: HANDLE,
    is_server: bool,
}

unsafe impl Send for RawPipeHandle {}
unsafe impl Sync for RawPipeHandle {}

impl RawPipeHandle {
    pub(crate) fn new(handle: HANDLE, is_server: bool) -> Result<Self, String> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err("Invalid Win32 pipe handle".into());
        }
        Ok(Self { handle, is_server })
    }

    pub(crate) fn raw(&self) -> HANDLE {
        self.handle
    }

    pub(crate) fn cancel_all(&self) {
        unsafe {
            let _ = CancelIoEx(self.handle, ptr::null());
        }
    }
}

impl Drop for RawPipeHandle {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                if self.is_server {
                    let _ = DisconnectNamedPipe(self.handle);
                }
                CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

pub(crate) fn is_disconnect_error(err: u32) -> bool {
    matches!(
        err,
        ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
    )
}

fn read_exact_overlapped(
    pipe: &RawPipeHandle,
    stop: &NamedEvent,
    io_event: &NamedEvent,
    buf: &mut [u8],
    allow_clean_eof_at_start: bool,
) -> Result<bool, String> {
    let mut offset = 0usize;
    while offset < buf.len() {
        io_event.reset()?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = io_event.raw_handle();
        let mut bytes: u32 = 0;
        let remaining = (buf.len() - offset) as u32;
        let ok = unsafe {
            ReadFile(
                pipe.raw(),
                buf[offset..].as_mut_ptr(),
                remaining,
                &mut bytes,
                &mut ov,
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let handles = [io_event.raw_handle(), stop.raw_handle()];
                match wait_multiple(&handles, INFINITE)? {
                    Some(0) => {
                        let done = unsafe { GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1) };
                        if done == 0 {
                            let ov_err = unsafe { GetLastError() };
                            if is_disconnect_error(ov_err) {
                                return if allow_clean_eof_at_start && offset == 0 {
                                    Ok(false)
                                } else {
                                    Err(format!("IPC pipe disconnected (err={ov_err})"))
                                };
                            }
                            return Err(format!(
                                "ReadFile overlapped completion failed (err={ov_err})"
                            ));
                        }
                    }
                    _ => {
                        // Cancel pending I/O and wait for completion before `ov`
                        // leaves the stack.
                        unsafe {
                            let _ = CancelIoEx(pipe.raw(), &ov);
                            let _ = GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1);
                        }
                        return Ok(false);
                    }
                }
            } else if is_disconnect_error(err) {
                return if allow_clean_eof_at_start && offset == 0 {
                    Ok(false)
                } else {
                    Err(format!("IPC pipe disconnected (err={err})"))
                };
            } else {
                return Err(format!("ReadFile failed (err={err})"));
            }
        }
        if bytes == 0 {
            return if allow_clean_eof_at_start && offset == 0 {
                Ok(false)
            } else {
                Err("IPC pipe unexpected EOF".into())
            };
        }
        offset += bytes as usize;
    }
    Ok(true)
}

pub(crate) fn read_frame_overlapped<T: DeserializeOwned>(
    pipe: &RawPipeHandle,
    stop: &NamedEvent,
    io_event: &NamedEvent,
) -> Result<Option<T>, String> {
    let mut header = [0u8; 4];
    if !read_exact_overlapped(pipe, stop, io_event, &mut header, true)? {
        return Ok(None);
    }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(format!("IPC frame length {len} out of bounds"));
    }
    let mut payload = vec![0u8; len];
    if !read_exact_overlapped(pipe, stop, io_event, &mut payload, false)? {
        return Ok(None);
    }
    decode_payload(&payload).map(Some)
}

pub(crate) fn write_frame_overlapped<T: Serialize>(
    pipe: &RawPipeHandle,
    stop: &NamedEvent,
    io_event: &NamedEvent,
    message: &T,
) -> Result<(), String> {
    let frame = encode_frame(message)?;
    let mut offset = 0usize;
    while offset < frame.len() {
        io_event.reset()?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = io_event.raw_handle();
        let mut bytes: u32 = 0;
        let remaining = (frame.len() - offset) as u32;
        let ok = unsafe {
            WriteFile(
                pipe.raw(),
                frame[offset..].as_ptr(),
                remaining,
                &mut bytes,
                &mut ov,
            )
        };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let handles = [io_event.raw_handle(), stop.raw_handle()];
                match wait_multiple(&handles, WRITE_TIMEOUT_MS)? {
                    Some(0) => {
                        let done = unsafe { GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1) };
                        if done == 0 {
                            let ov_err = unsafe { GetLastError() };
                            return Err(format!(
                                "WriteFile overlapped completion failed (err={ov_err})"
                            ));
                        }
                    }
                    Some(1) => {
                        unsafe {
                            let _ = CancelIoEx(pipe.raw(), &ov);
                            let _ = GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1);
                        }
                        return Err("IPC write aborted by shutdown".into());
                    }
                    _ => {
                        unsafe {
                            let _ = CancelIoEx(pipe.raw(), &ov);
                            let _ = GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1);
                        }
                        return Err("IPC write timed out".into());
                    }
                }
            } else {
                return Err(format!("WriteFile failed (err={err})"));
            }
        }
        if bytes == 0 {
            return Err("WriteFile wrote 0 bytes".into());
        }
        offset += bytes as usize;
    }
    Ok(())
}
