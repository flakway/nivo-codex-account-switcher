//! Overlapped Win32 Named Pipe server owned by persistent `NIVO Core`.
//!
//! Security:
//! - Creates pipes with `UserSecurityAttributes::current_user()` (Protected
//!   DACL scoped to the current logon session / user SID).
//! - Sets `PIPE_REJECT_REMOTE_CLIENTS` and `FILE_FLAG_FIRST_PIPE_INSTANCE` on
//!   initial creation to prevent remote access and pipe squatting.
//!
//! Reliability:
//! - Full-duplex overlapped I/O so concurrent reads and writes never deadlock.
//! - Cleanly handles abrupt UI crashes / disconnects and immediately listens
//!   for the next UI process without affecting Core.

use crate::{
    ipc::{
        RawPipeHandle,
        protocol::{CoreToUi, UiToCore},
        read_frame_overlapped, write_frame_overlapped,
    },
    platform::{
        events::{NamedEvent, wait_multiple},
        windows::{UserSecurityAttributes, wide_null},
    },
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_WAIT,
        },
        Threading::INFINITE,
    },
};

const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
const PIPE_MAX_INSTANCES: u32 = 2;

/// Events delivered from the Named Pipe server to `NIVO Core`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Connected { client_id: u64 },
    Message { client_id: u64, msg: UiToCore },
    Disconnected { client_id: u64 },
}

struct WriterState {
    io_event: NamedEvent,
}

/// Persistent Win32 Named Pipe server for `NIVO Core`.
pub struct PipeServer {
    pipe_name: String,
    stop_event: Arc<NamedEvent>,
    stopped: Arc<AtomicBool>,
    active_client: Arc<Mutex<Option<(u64, Arc<RawPipeHandle>)>>>,
    writer: Mutex<WriterState>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl PipeServer {
    /// Creates the first DACL-protected Named Pipe instance immediately and
    /// spawns the accept/reader thread.
    pub fn start<F>(pipe_name: String, on_event: F) -> Result<Self, String>
    where
        F: Fn(ServerEvent) + Send + Sync + 'static,
    {
        let security = UserSecurityAttributes::current_user()?;
        let first_pipe = Arc::new(create_pipe_instance(&pipe_name, &security, true)?);
        drop(security);

        let stop_event = Arc::new(NamedEvent::create_anonymous_manual()?);
        let stopped = Arc::new(AtomicBool::new(false));
        let active_client: Arc<Mutex<Option<(u64, Arc<RawPipeHandle>)>>> =
            Arc::new(Mutex::new(None));
        let write_event = NamedEvent::create_anonymous_manual()?;

        let thread_pipe_name = pipe_name.clone();
        let thread_stop = Arc::clone(&stop_event);
        let thread_stopped = Arc::clone(&stopped);
        let thread_active = Arc::clone(&active_client);

        let worker = thread::Builder::new()
            .name("nivo-ipc-server".into())
            .spawn(move || {
                run_server_loop(
                    thread_pipe_name,
                    first_pipe,
                    thread_stop,
                    thread_stopped,
                    thread_active,
                    on_event,
                );
            })
            .map_err(|e| format!("Failed to spawn IPC server thread: {e}"))?;

        Ok(Self {
            pipe_name,
            stop_event,
            stopped,
            active_client,
            writer: Mutex::new(WriterState {
                io_event: write_event,
            }),
            worker: Mutex::new(Some(worker)),
        })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// Returns `true` if a UI client is currently connected.
    pub fn has_client(&self) -> bool {
        self.active_client
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    /// Sends a message to the currently connected UI client, if any.
    pub fn send(&self, message: &CoreToUi) -> Result<(), String> {
        let pipe = self
            .active_client
            .lock()
            .map_err(|_| "IPC server client lock poisoned".to_owned())?
            .as_ref()
            .map(|(_, pipe)| Arc::clone(pipe))
            .ok_or_else(|| "No UI client connected".to_owned())?;
        let writer = self
            .writer
            .lock()
            .map_err(|_| "IPC server writer lock poisoned".to_owned())?;
        write_frame_overlapped(&pipe, &self.stop_event, &writer.io_event, message)
    }

    /// Sends a message only if `client_id` is still the active connected client.
    pub fn send_to(&self, client_id: u64, message: &CoreToUi) -> Result<(), String> {
        let pipe = self
            .active_client
            .lock()
            .map_err(|_| "IPC server client lock poisoned".to_owned())?
            .as_ref()
            .filter(|(id, _)| *id == client_id)
            .map(|(_, pipe)| Arc::clone(pipe))
            .ok_or_else(|| format!("UI client {client_id} is no longer connected"))?;
        let writer = self
            .writer
            .lock()
            .map_err(|_| "IPC server writer lock poisoned".to_owned())?;
        write_frame_overlapped(&pipe, &self.stop_event, &writer.io_event, message)
    }

    /// Gracefully stops the server, cancels pending I/O, disconnects any
    /// attached UI client, and joins the server thread.
    pub fn shutdown(&self) {
        if !self.stopped.swap(true, Ordering::AcqRel) {
            let _ = self.stop_event.signal();
            if let Ok(guard) = self.active_client.lock() {
                if let Some((_, pipe)) = guard.as_ref() {
                    pipe.cancel_all();
                }
            }
        }
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn create_pipe_instance(
    pipe_name: &str,
    security: &UserSecurityAttributes,
    first_instance: bool,
) -> Result<RawPipeHandle, String> {
    let wide_name = wide_null(pipe_name);
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first_instance {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let handle = unsafe {
        CreateNamedPipeW(
            wide_name.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_MAX_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            security.as_ptr(),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(format!(
            "CreateNamedPipeW({pipe_name}) failed (err={})",
            unsafe { GetLastError() }
        ));
    }
    RawPipeHandle::new(handle, true)
}

fn connect_overlapped(
    pipe: &RawPipeHandle,
    stop: &NamedEvent,
    io_event: &NamedEvent,
) -> Result<bool, String> {
    io_event.reset()?;
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = io_event.raw_handle();
    let ok = unsafe { ConnectNamedPipe(pipe.raw(), &mut ov) };
    if ok != 0 {
        return Ok(true);
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_PIPE_CONNECTED {
        return Ok(true);
    }
    if err != ERROR_IO_PENDING {
        return Err(format!("ConnectNamedPipe failed (err={err})"));
    }
    let handles = [io_event.raw_handle(), stop.raw_handle()];
    match wait_multiple(&handles, INFINITE)? {
        Some(0) => {
            let mut bytes = 0u32;
            let done = unsafe { GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1) };
            if done == 0 {
                return Err(format!(
                    "ConnectNamedPipe overlapped completion failed (err={})",
                    unsafe { GetLastError() }
                ));
            }
            Ok(true)
        }
        _ => {
            let mut bytes = 0u32;
            unsafe {
                let _ = CancelIoEx(pipe.raw(), &ov);
                let _ = GetOverlappedResult(pipe.raw(), &ov, &mut bytes, 1);
            }
            Ok(false)
        }
    }
}

fn run_server_loop<F>(
    pipe_name: String,
    first_pipe: Arc<RawPipeHandle>,
    stop: Arc<NamedEvent>,
    stopped: Arc<AtomicBool>,
    active_client: Arc<Mutex<Option<(u64, Arc<RawPipeHandle>)>>>,
    on_event: F,
) where
    F: Fn(ServerEvent) + Send + Sync + 'static,
{
    let Ok(io_event) = NamedEvent::create_anonymous_manual() else {
        return;
    };
    let Ok(security) = UserSecurityAttributes::current_user() else {
        return;
    };

    let mut next_pipe = Some(first_pipe);
    let mut next_client_id = 0u64;

    while !stopped.load(Ordering::Acquire) {
        let pipe = match next_pipe.take() {
            Some(p) => p,
            None => match create_pipe_instance(&pipe_name, &security, false) {
                Ok(p) => Arc::new(p),
                Err(_) => {
                    if stop.wait(50).unwrap_or(true) {
                        break;
                    }
                    continue;
                }
            },
        };

        let connected = match connect_overlapped(&pipe, &stop, &io_event) {
            Ok(true) => true,
            Ok(false) => break,
            Err(_) => {
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                continue;
            }
        };
        if !connected {
            break;
        }

        next_client_id += 1;
        let client_id = next_client_id;
        if let Ok(mut guard) = active_client.lock() {
            *guard = Some((client_id, Arc::clone(&pipe)));
        }
        on_event(ServerEvent::Connected { client_id });

        loop {
            match read_frame_overlapped::<UiToCore>(&pipe, &stop, &io_event) {
                Ok(Some(msg)) => on_event(ServerEvent::Message { client_id, msg }),
                Ok(None) | Err(_) => break,
            }
        }

        if let Ok(mut guard) = active_client.lock() {
            if guard.as_ref().is_some_and(|(id, _)| *id == client_id) {
                *guard = None;
            }
        }
        drop(pipe);
        on_event(ServerEvent::Disconnected { client_id });
    }

    if let Ok(mut guard) = active_client.lock() {
        *guard = None;
    }
}
