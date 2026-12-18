//! Overlapped Win32 Named Pipe client owned by on-demand `NIVO UI`.
//!
//! Full-duplex overlapped I/O ensures concurrent UI action writes and the
//! background reader thread never deadlock, and Core shutdown or disconnect
//! immediately delivers clean EOF to wake and close the UI process.

use crate::{
    ipc::{
        RawPipeHandle,
        protocol::{CoreToUi, UiToCore},
        read_frame_overlapped, write_frame_overlapped,
    },
    platform::{events::NamedEvent, windows::wide_null},
};
use std::{
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, GetLastError,
        INVALID_HANDLE_VALUE,
    },
    Storage::FileSystem::{CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING},
    System::Pipes::WaitNamedPipeW,
};

struct ClientInner {
    pipe: Arc<RawPipeHandle>,
    stop_event: Arc<NamedEvent>,
    closed: AtomicBool,
    write_lock: Mutex<NamedEvent>,
}

/// Cloneable sender handle for transmitting `UiToCore` messages from the UI thread.
#[derive(Clone)]
pub struct PipeSender {
    inner: Arc<ClientInner>,
}

impl PipeSender {
    /// Sends one framed `UiToCore` message to `NIVO Core`.
    pub fn send(&self, message: &UiToCore) -> Result<(), String> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err("IPC client is closed".into());
        }
        let io_event = self
            .inner
            .write_lock
            .lock()
            .map_err(|_| "IPC client write lock poisoned".to_owned())?;
        write_frame_overlapped(&self.inner.pipe, &self.inner.stop_event, &io_event, message)
    }

    /// Signals the underlying pipe connection to abort pending I/O and close.
    pub fn close(&self) {
        if !self.inner.closed.swap(true, Ordering::AcqRel) {
            let _ = self.inner.stop_event.signal();
            self.inner.pipe.cancel_all();
        }
    }
}

/// Connected Win32 Named Pipe client for `NIVO UI`.
pub struct PipeClient {
    inner: Arc<ClientInner>,
    read_event: NamedEvent,
}

impl PipeClient {
    /// Connects to `NIVO Core`'s Named Pipe, retrying on `ERROR_PIPE_BUSY` and
    /// transient startup `ERROR_FILE_NOT_FOUND` up to `timeout`.
    pub fn connect(pipe_name: &str, timeout: Duration) -> Result<Self, String> {
        let wide_name = wide_null(pipe_name);
        let deadline = Instant::now() + timeout;
        let handle = loop {
            let handle = unsafe {
                CreateFileW(
                    wide_name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                break handle;
            }
            let err = unsafe { GetLastError() };
            let now = Instant::now();
            if now >= deadline {
                return Err(format!(
                    "Timed out connecting to pipe {pipe_name} (err={err})"
                ));
            }
            let remaining_ms = deadline.saturating_duration_since(now).as_millis() as u32;
            if err == ERROR_PIPE_BUSY {
                unsafe {
                    let _ = WaitNamedPipeW(wide_name.as_ptr(), remaining_ms.min(100).max(1));
                }
            } else if err == ERROR_FILE_NOT_FOUND {
                thread::sleep(Duration::from_millis(15.min(remaining_ms as u64).max(1)));
            } else {
                return Err(format!("CreateFileW({pipe_name}) failed (err={err})"));
            }
        };

        let pipe = Arc::new(RawPipeHandle::new(handle, false)?);
        let stop_event = Arc::new(NamedEvent::create_anonymous_manual()?);
        let write_event = NamedEvent::create_anonymous_manual()?;
        let read_event = NamedEvent::create_anonymous_manual()?;

        Ok(Self {
            inner: Arc::new(ClientInner {
                pipe,
                stop_event,
                closed: AtomicBool::new(false),
                write_lock: Mutex::new(write_event),
            }),
            read_event,
        })
    }

    /// Returns a cloneable sender handle for dispatching UI actions.
    pub fn sender(&self) -> PipeSender {
        PipeSender {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Sends one framed `UiToCore` message to `NIVO Core`.
    pub fn send(&self, message: &UiToCore) -> Result<(), String> {
        self.sender().send(message)
    }

    /// Synchronously reads one `CoreToUi` message (returns `Ok(None)` on clean EOF).
    pub fn read_one(&self) -> Result<Option<CoreToUi>, String> {
        read_frame_overlapped(&self.inner.pipe, &self.inner.stop_event, &self.read_event)
    }

    /// Spawns a dedicated background reader thread that delivers every incoming
    /// `CoreToUi` message to `on_message` and invokes `on_disconnect` once when
    /// the pipe closes (Core exited or client closed).
    pub fn spawn_reader<F, D>(
        self,
        mut on_message: F,
        on_disconnect: D,
    ) -> Result<(PipeSender, JoinHandle<()>), String>
    where
        F: FnMut(CoreToUi) + Send + 'static,
        D: FnOnce() + Send + 'static,
    {
        let sender = self.sender();
        let inner = Arc::clone(&self.inner);
        let read_event = self.read_event;
        let handle = thread::Builder::new()
            .name("nivo-ipc-client".into())
            .spawn(move || {
                while !inner.closed.load(Ordering::Acquire) {
                    match read_frame_overlapped::<CoreToUi>(
                        &inner.pipe,
                        &inner.stop_event,
                        &read_event,
                    ) {
                        Ok(Some(msg)) => on_message(msg),
                        Ok(None) | Err(_) => break,
                    }
                }
                on_disconnect();
            })
            .map_err(|e| format!("Failed to spawn IPC client reader thread: {e}"))?;
        Ok((sender, handle))
    }

    /// Closes the pipe connection and cancels any in-flight reads.
    pub fn close(&self) {
        self.sender().close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{
        protocol::{CoreSnapshot, DialogTarget, PROTOCOL_VERSION, UiTab},
        server::{PipeServer, ServerEvent},
    };
    use std::sync::mpsc;

    fn test_pipe_name(label: &str) -> String {
        format!(
            r"\\.\pipe\nivo-test-{}-{}-{}",
            label,
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        )
    }

    #[test]
    fn named_pipe_full_duplex_round_trip_and_reconnect_after_client_drop() {
        let pipe_name = test_pipe_name("roundtrip");
        let (tx, rx) = mpsc::channel();
        let server = PipeServer::start(pipe_name.clone(), move |ev| {
            let _ = tx.send(ev);
        })
        .expect("start PipeServer");

        // First client connects, exchanges messages in both directions, then drops abruptly.
        let client1 = PipeClient::connect(&pipe_name, Duration::from_secs(2)).expect("connect 1");
        let client1_id = match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Connected { client_id } => client_id,
            other => panic!("expected Connected, got {other:?}"),
        };
        assert!(server.has_client());

        client1
            .send(&UiToCore::Hello {
                pid: std::process::id(),
                protocol_version: PROTOCOL_VERSION,
            })
            .unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ServerEvent::Message {
                client_id: client1_id,
                msg: UiToCore::Hello {
                    pid: std::process::id(),
                    protocol_version: PROTOCOL_VERSION,
                },
            }
        );

        let snap = CoreSnapshot {
            revision: 1,
            msg: "ready".into(),
            ..Default::default()
        };
        server
            .send_to(client1_id, &CoreToUi::Snapshot(snap.clone()))
            .unwrap();
        assert_eq!(client1.read_one().unwrap(), Some(CoreToUi::Snapshot(snap)));

        // Simulate abrupt UI crash by dropping client1 without sending UiClosing.
        drop(client1);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ServerEvent::Disconnected {
                client_id: client1_id
            }
        );

        // Server MUST stay healthy and accept a fresh second UI client.
        let client2 = PipeClient::connect(&pipe_name, Duration::from_secs(2)).expect("connect 2");
        let client2_id = match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Connected { client_id } => client_id,
            other => panic!("expected Connected for client2, got {other:?}"),
        };
        assert!(client2_id > client1_id);
        assert!(server.send_to(client1_id, &CoreToUi::Pong).is_err());

        let (msg_tx, msg_rx) = mpsc::channel();
        let (disc_tx, disc_rx) = mpsc::channel();
        let (sender2, reader_handle) = client2
            .spawn_reader(
                move |msg| {
                    let _ = msg_tx.send(msg);
                },
                move || {
                    let _ = disc_tx.send(());
                },
            )
            .unwrap();

        sender2.send(&UiToCore::Ping).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ServerEvent::Message {
                client_id: client2_id,
                msg: UiToCore::Ping,
            }
        );

        let focus = CoreToUi::FocusWindow {
            tab: Some(UiTab::Settings),
            dialog: Some(DialogTarget::DeviceReset),
        };
        server.send(&focus).unwrap();
        assert_eq!(msg_rx.recv_timeout(Duration::from_secs(2)).unwrap(), focus);

        // Core shutdown must cleanly disconnect the UI reader thread.
        server.shutdown();
        disc_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("UI reader must observe disconnect when Core shuts down");
        reader_handle.join().unwrap();
    }

    #[test]
    fn rejects_duplicate_first_pipe_instance_squatting() {
        let pipe_name = test_pipe_name("squat");
        let server = PipeServer::start(pipe_name.clone(), |_| {}).expect("first server");
        let dup = PipeServer::start(pipe_name, |_| {});
        assert!(
            dup.is_err(),
            "second PipeServer on the same pipe name must fail (FILE_FLAG_FIRST_PIPE_INSTANCE)"
        );
        server.shutdown();
    }

    #[test]
    fn concurrent_full_duplex_burst_does_not_deadlock_or_corrupt() {
        let pipe_name = test_pipe_name("duplex");
        let (srv_tx, srv_rx) = mpsc::channel();
        let server = Arc::new(
            PipeServer::start(pipe_name.clone(), move |ev| {
                let _ = srv_tx.send(ev);
            })
            .expect("start server"),
        );

        let client = PipeClient::connect(&pipe_name, Duration::from_secs(2)).expect("connect");
        match srv_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ServerEvent::Connected { .. } => {}
            other => panic!("expected Connected, got {other:?}"),
        }

        let (cli_tx, cli_rx) = mpsc::channel();
        let (sender, reader) = client
            .spawn_reader(
                move |msg| {
                    let _ = cli_tx.send(msg);
                },
                || {},
            )
            .unwrap();

        const COUNT: u64 = 40;
        let server_writer = Arc::clone(&server);
        let t_srv = thread::spawn(move || {
            for rev in 1..=COUNT {
                let snap = CoreSnapshot {
                    revision: rev,
                    msg: format!("Обновление #{rev} · 进度 · aggiornamento"),
                    ..Default::default()
                };
                server_writer.send(&CoreToUi::Snapshot(snap)).unwrap();
            }
        });
        let t_cli = thread::spawn(move || {
            for idx in 1..=COUNT {
                sender
                    .send(&UiToCore::EditNote {
                        profile_id: idx,
                        note: format!("Заметка #{idx} · 备注"),
                    })
                    .unwrap();
            }
            sender
        });

        t_srv.join().unwrap();
        let sender = t_cli.join().unwrap();

        for rev in 1..=COUNT {
            match cli_rx.recv_timeout(Duration::from_secs(3)).unwrap() {
                CoreToUi::Snapshot(s) => assert_eq!(s.revision, rev),
                other => panic!("unexpected client msg: {other:?}"),
            }
        }
        for idx in 1..=COUNT {
            match srv_rx.recv_timeout(Duration::from_secs(3)).unwrap() {
                ServerEvent::Message {
                    msg: UiToCore::EditNote { profile_id, .. },
                    ..
                } => assert_eq!(profile_id, idx),
                other => panic!("unexpected server event: {other:?}"),
            }
        }

        sender.close();
        reader.join().unwrap();
        server.shutdown();
    }
}
