//! Typed JSON IPC protocol between persistent headless `NIVO Core` and
//! on-demand `NIVO UI` over a user-scoped Win32 Named Pipe.

use crate::{
    account::{Status, Window},
    store::{Profile, State},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    path::Path,
};

/// Wire protocol version verified during the `UiToCore::Hello` handshake.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum accepted framed JSON payload size (4 MiB).
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowDto {
    pub left: u64,
    pub reset: Option<i64>,
}

impl From<Window> for WindowDto {
    fn from(value: Window) -> Self {
        Self {
            left: value.left,
            reset: value.reset,
        }
    }
}

impl From<WindowDto> for Window {
    fn from(value: WindowDto) -> Self {
        Self {
            left: value.left,
            reset: value.reset,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct StatusDto {
    pub email: String,
    pub plan: String,
    pub week: Option<WindowDto>,
    pub short: Option<WindowDto>,
    pub credits: Option<u64>,
    pub warning: bool,
    pub outcome: Option<String>,
}

impl From<&Status> for StatusDto {
    fn from(value: &Status) -> Self {
        Self {
            email: value.email.clone(),
            plan: value.plan.clone(),
            week: value.week.map(Into::into),
            short: value.short.map(Into::into),
            credits: value.credits,
            warning: value.warning,
            outcome: value.outcome.clone(),
        }
    }
}

impl From<StatusDto> for Status {
    fn from(value: StatusDto) -> Self {
        Self {
            email: value.email,
            plan: value.plan,
            week: value.week.map(Into::into),
            short: value.short.map(Into::into),
            credits: value.credits,
            warning: value.warning,
            outcome: value.outcome,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct ProfileDto {
    pub id: u64,
    pub name: String,
    pub note: String,
    pub data: Option<StatusDto>,
    pub error: String,
}

impl From<&Profile> for ProfileDto {
    fn from(value: &Profile) -> Self {
        Self {
            id: value.id,
            name: value.name.clone(),
            note: value.note.clone(),
            data: value.data.as_ref().map(Into::into),
            error: value.error.clone(),
        }
    }
}

impl From<ProfileDto> for Profile {
    fn from(value: ProfileDto) -> Self {
        Self {
            id: value.id,
            name: value.name,
            note: value.note,
            data: value.data.map(Into::into),
            error: value.error,
        }
    }
}

/// Persisted UI/Core preference fields mirrored from `store::State`.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub reduce_motion: bool,
    pub theme: usize,
    pub color: usize,
    pub lang: usize,
    pub short: bool,
    pub threshold: u64,
    pub redeem: bool,
    pub tray_percent: bool,
    pub close_exit: bool,
    pub five_tray: bool,
}

impl AppSettings {
    pub fn from_state(state: &State) -> Self {
        Self {
            reduce_motion: state.reduce_motion,
            theme: state.theme,
            color: state.color,
            lang: state.lang,
            short: state.short,
            threshold: state.threshold,
            redeem: state.redeem,
            tray_percent: state.tray_percent,
            close_exit: state.close_exit,
            five_tray: state.five_tray,
        }
    }

    pub fn apply_to(&self, state: &mut State) {
        state.reduce_motion = self.reduce_motion;
        state.theme = self.theme.min(2);
        state.color = self.color.min(2);
        state.lang = self.lang.min(3);
        state.short = self.short;
        state.threshold = self.threshold.min(99);
        state.redeem = self.redeem;
        state.tray_percent = self.tray_percent;
        state.close_exit = self.close_exit;
        state.five_tray = self.five_tray;
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BusyKind {
    Refresh,
    Import,
    Login,
    Switching,
    DeviceReset,
}

impl BusyKind {
    pub fn is_login(self) -> bool {
        matches!(self, Self::Login)
    }

    pub fn is_switching(self) -> bool {
        matches!(self, Self::Switching)
    }

    pub fn is_resetting(self) -> bool {
        matches!(self, Self::DeviceReset)
    }

    /// Returns true for operations rendered by the header refresh cancel spinner
    /// rather than the notice banner (`Refresh` and `Import`).
    pub fn is_refresh_spinner(self) -> bool {
        matches!(self, Self::Refresh | Self::Import)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusyState {
    pub kind: BusyKind,
    pub cancelling: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiTab {
    Accounts,
    Settings,
}

impl UiTab {
    pub fn is_settings(self) -> bool {
        matches!(self, Self::Settings)
    }
}

impl From<bool> for UiTab {
    fn from(settings: bool) -> Self {
        if settings {
            Self::Settings
        } else {
            Self::Accounts
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DialogTarget {
    DeviceReset,
    SelectProfile { profile_id: u64 },
}

/// Complete authoritative state owned by Core and rendered by UI.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct CoreSnapshot {
    pub revision: u64,
    pub profiles: Vec<ProfileDto>,
    pub selected: Option<u64>,
    pub settings: AppSettings,
    pub startup: bool,
    pub busy: Option<BusyState>,
    pub msg: String,
    pub persist_error: String,
    pub last_backup: Option<String>,
}

impl CoreSnapshot {
    pub fn from_parts(
        revision: u64,
        state: &State,
        startup: bool,
        busy: Option<BusyState>,
        msg: String,
        persist_error: String,
        last_backup: Option<&Path>,
    ) -> Self {
        Self {
            revision,
            profiles: state.profiles.iter().map(ProfileDto::from).collect(),
            selected: state.selected,
            settings: AppSettings::from_state(state),
            startup,
            busy,
            msg,
            persist_error,
            last_backup: last_backup.map(|path| path.to_string_lossy().into_owned()),
        }
    }

    pub fn to_store_state(&self) -> State {
        let mut state = State {
            profiles: self.profiles.iter().cloned().map(Profile::from).collect(),
            selected: self.selected,
            ..Default::default()
        };
        self.settings.apply_to(&mut state);
        state
    }
}

/// Commands and lifecycle events sent from `NIVO UI` to `NIVO Core`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiToCore {
    Hello { pid: u32, protocol_version: u32 },
    Ping,
    UiShown,
    UiHidden,
    UiClosing,
    QuitApp,
    Refresh,
    BeginLogin,
    ImportCurrent,
    StartSwitch { profile_id: u64 },
    BeginDeviceReset,
    CancelBusy,
    LaunchCodex { desktop: bool },
    EditNote { profile_id: u64, note: String },
    RemoveProfile { profile_id: u64 },
    MoveProfile { from: usize, to: usize },
    UpdateSettings { settings: AppSettings },
    SetStartup { enabled: bool },
    DismissNotice { persist_error: bool },
    OpenDataFolder,
    OpenLastBackup,
}

/// Authoritative snapshots and lifecycle directives sent from `NIVO Core` to `NIVO UI`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreToUi {
    Snapshot(CoreSnapshot),
    FocusWindow {
        tab: Option<UiTab>,
        dialog: Option<DialogTarget>,
    },
    UserAttention,
    ShutdownUi,
    Pong,
}

/// Encodes a message into a 4-byte little-endian length-prefixed UTF-8 JSON frame.
pub fn encode_frame<T: Serialize>(message: &T) -> Result<Vec<u8>, String> {
    let payload = serde_json::to_vec(message).map_err(|e| format!("IPC serialize error: {e}"))?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(format!(
            "IPC frame size {} out of bounds (1..={})",
            payload.len(),
            MAX_FRAME_BYTES
        ));
    }
    let len = payload.len() as u32;
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Decodes a UTF-8 JSON frame payload (without the 4-byte length prefix).
pub fn decode_payload<T: DeserializeOwned>(payload: &[u8]) -> Result<T, String> {
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(format!(
            "IPC frame size {} out of bounds (1..={})",
            payload.len(),
            MAX_FRAME_BYTES
        ));
    }
    serde_json::from_slice(payload).map_err(|e| format!("IPC deserialize error: {e}"))
}

/// Writes one length-prefixed JSON frame to `writer`.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, message: &T) -> std::io::Result<()> {
    let frame = encode_frame(message)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    writer.write_all(&frame)?;
    writer.flush()
}

/// Reads one length-prefixed JSON frame from `reader`.
/// Returns `Ok(None)` on clean EOF before the header begins.
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> std::io::Result<Option<T>> {
    let mut header = [0u8; 4];
    let mut read = 0;
    while read < header.len() {
        match reader.read(&mut header[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "IPC frame truncated in header",
                ));
            }
            Ok(n) => read += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("IPC frame length {len} out of bounds"),
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    let msg = decode_payload(&payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(Some(msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn round_trip_ui_to_core_variants() {
        let messages = vec![
            UiToCore::Hello {
                pid: 4242,
                protocol_version: PROTOCOL_VERSION,
            },
            UiToCore::Ping,
            UiToCore::UiShown,
            UiToCore::UiHidden,
            UiToCore::UiClosing,
            UiToCore::QuitApp,
            UiToCore::Refresh,
            UiToCore::BeginLogin,
            UiToCore::ImportCurrent,
            UiToCore::StartSwitch { profile_id: 99 },
            UiToCore::BeginDeviceReset,
            UiToCore::CancelBusy,
            UiToCore::LaunchCodex { desktop: true },
            UiToCore::LaunchCodex { desktop: false },
            UiToCore::EditNote {
                profile_id: 7,
                note: "Рабочий профиль".into(),
            },
            UiToCore::RemoveProfile { profile_id: 7 },
            UiToCore::MoveProfile { from: 1, to: 3 },
            UiToCore::UpdateSettings {
                settings: AppSettings {
                    reduce_motion: true,
                    theme: 2,
                    color: 1,
                    lang: 3,
                    short: true,
                    threshold: 25,
                    redeem: true,
                    tray_percent: true,
                    close_exit: true,
                    five_tray: true,
                },
            },
            UiToCore::SetStartup { enabled: true },
            UiToCore::DismissNotice {
                persist_error: true,
            },
            UiToCore::OpenDataFolder,
            UiToCore::OpenLastBackup,
        ];
        let mut buf = Vec::new();
        for msg in &messages {
            write_frame(&mut buf, msg).unwrap();
        }
        let mut cursor = Cursor::new(buf);
        let mut decoded = Vec::new();
        while let Some(msg) = read_frame::<_, UiToCore>(&mut cursor).unwrap() {
            decoded.push(msg);
        }
        assert_eq!(decoded, messages);
    }

    #[test]
    fn round_trip_core_to_ui_and_state_conversion() {
        let mut state = State {
            profiles: vec![Profile {
                id: 10,
                name: "user@example.test".into(),
                note: "Main".into(),
                data: Some(Status {
                    email: "user@example.test".into(),
                    plan: "Plus".into(),
                    week: Some(Window {
                        left: 82,
                        reset: Some(1_857_700_000),
                    }),
                    short: Some(Window {
                        left: 44,
                        reset: None,
                    }),
                    credits: Some(3),
                    warning: false,
                    outcome: Some("reset".into()),
                }),
                error: String::new(),
            }],
            selected: Some(10),
            reduce_motion: true,
            theme: 2,
            color: 1,
            lang: 1,
            short: true,
            threshold: 15,
            redeem: true,
            tray_percent: true,
            close_exit: false,
            five_tray: true,
        };
        state.normalize();
        let snapshot = CoreSnapshot::from_parts(
            5,
            &state,
            true,
            Some(BusyState {
                kind: BusyKind::DeviceReset,
                cancelling: true,
            }),
            "Backing up…".into(),
            String::new(),
            Some(Path::new(r"C:\Temp\backup")),
        );
        let messages = vec![
            CoreToUi::Snapshot(snapshot.clone()),
            CoreToUi::FocusWindow {
                tab: Some(UiTab::Settings),
                dialog: Some(DialogTarget::SelectProfile { profile_id: 10 }),
            },
            CoreToUi::UserAttention,
            CoreToUi::ShutdownUi,
            CoreToUi::Pong,
        ];
        let mut buf = Vec::new();
        for msg in &messages {
            write_frame(&mut buf, msg).unwrap();
        }
        let mut cursor = Cursor::new(buf);
        let mut decoded = Vec::new();
        while let Some(msg) = read_frame::<_, CoreToUi>(&mut cursor).unwrap() {
            decoded.push(msg);
        }
        assert_eq!(decoded, messages);
        let restored = snapshot.to_store_state();
        assert_eq!(restored.profiles.len(), 1);
        assert_eq!(restored.profiles[0].id, 10);
        assert_eq!(restored.profiles[0].note, "Main");
        assert_eq!(
            restored.profiles[0].data.as_ref().unwrap().week,
            Some(Window {
                left: 82,
                reset: Some(1_857_700_000)
            })
        );
        assert_eq!(restored.threshold, 15);
        assert!(restored.five_tray);
    }

    #[test]
    fn rejects_invalid_frame_lengths() {
        let mut empty_len = Cursor::new(0u32.to_le_bytes());
        assert!(read_frame::<_, UiToCore>(&mut empty_len).is_err());

        let huge_len = ((MAX_FRAME_BYTES as u32) + 1).to_le_bytes();
        let mut huge = Cursor::new(huge_len);
        assert!(read_frame::<_, UiToCore>(&mut huge).is_err());

        let mut truncated = Cursor::new(vec![10, 0, 0, 0, b'{']);
        assert!(read_frame::<_, UiToCore>(&mut truncated).is_err());
    }
}
