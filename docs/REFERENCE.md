# Nivo 5.0 for Windows x64

Nivo manages Codex accounts: it shows the remaining quota of every saved
profile and switches the Codex login used by CLI and Codex Desktop. The
Material 3 layout keeps the active account and its quota visible while the
other profiles scroll. The Rust UI uses egui, winit and Windows fonts.
A C++ Direct3D 11 renderer uses hardware by default and tries Windows WARP
if hardware initialization fails. The tray process does not create a graphics
device. Shaders are compiled during the build. Nivo uses the local
Codex app-server. Account features require the Codex CLI. If discovery fails,
set `NIVO_CODEX` to the absolute path of `codex.exe`; `TAKT_CODEX` is still
read when `NIVO_CODEX` is not set.

## Accounts and switching

- The active panel shows the account name, plan, remaining quota and reset
  time. Use the pencil to edit the note. Settings lets you show both the
  weekly and 5-hour limits and choose which one appears first.
- Choose Switch on another account to review the current and target
  accounts. After you
  confirm, Nivo closes Codex Desktop, saves the current global login back to
  the profile that owns it, copies the selected profile's `auth.json` into
  the global Codex home (`CODEX_HOME`, otherwise `%USERPROFILE%\.codex`),
  verifies the result and starts Codex Desktop again if it was running.
  Unsaved work in Desktop is lost because the process is stopped.
- The CLI button and the Desktop button use the normal global login, so they
  always work with the account shown as active. A switch applies to the next
  CLI or Desktop window; already running CLI sessions keep their old login.
- Add account opens the official browser flow in a separate Codex home.
  The import button next to it saves the current Codex login as a profile.
  Use the three-dot menu to edit a note, move a profile up or down, or
  remove it from the list. You can also drag the handle on the left.
  Removing a profile keeps its files on disk.
- On startup Nivo compares the real global login with the saved profiles and
  marks the matching profile active (or registers the login if it is new).
  A legacy profile with id `0` (the old "current login" entry) is converted
  into an ordinary saved profile the first time the new version starts.
- If the selected profile cannot be activated, the previous global login is
  restored and nothing is selected.

Start with `--settings` to open Settings directly. Ctrl+1 opens Accounts, Ctrl+2 opens Settings, Escape closes a dialog or
returns to Accounts. Closing the window leaves Nivo in the tray. Click the
tray icon or start Nivo again to show it; use Settings or the tray menu to
quit. The theme button switches between light and dark. Choose System
in Settings to follow Windows. The palette options are Iris, Mint and Rose.

## Manual device reset

The monitor button beside the theme button opens **Device limit reset**
(**Байпас лимита устройств** in Russian). This runs only after **Reset and
sign in** is pressed. It closes Codex Desktop, backs up the affected local
web stores, clears OpenAI web sessions, and rotates the local Statsig and
conversation-device identifiers. Saved account logins and conversations are
kept. Sign-in then opens in a separate Chrome, Edge, Brave, Vivaldi or Yandex
profile, without changing your normal browser profile.

Backups, including a file manifest, are stored in
`<data-directory>\device-reset-backups`. The dialog can open the latest
backup made in the current session. A `complete.txt` marker records a
verified local reset; a failed attempt reports the backup path and does not
start sign-in. Locked or malformed stores stop the operation. Backups and
isolated browser profiles are restricted to their owner and SYSTEM.

This operation changes local web data. Whether a subsequent sign-in is
accepted is determined by the server. It is separate from the optional
expiring-credit feature below, and never runs automatically.

## Data

Nivo keeps the existing data-directory choice: `%LOCALAPPDATA%\Takt` is used
when it contains `state.json`; otherwise an existing `%LOCALAPPDATA%\NivoRust`
directory is reused; new installations use `%LOCALAPPDATA%\Takt`. Files in
both locations are left in place. Settings, notes, profile ids and the active
profile are stored in `state.json`. Every profile owns a private Codex home
under `profiles\<id>`. Codex keeps its own data there; treat the folder as
private. The earlier `scheme` field (including `"slate"`) is ignored and no
longer written, so older Takt builds can still read the file.

Quota refresh normally runs every five minutes; the expiring-credit feature
uses 45 seconds. Missing data is shown as a dash, never as zero. The optional
expiring-credit feature is off by default. When enabled it can spend real
`codexRateLimits` credits for profiles other than the active one during the
last ten minutes before expiration. Attempts are recorded locally before
sending; the five- and one-minute retries require a previous
`nothingToReset` result, and an unknown result blocks automatic replay.

## Preview and build

Windows font files use shared read-only mappings when available. The glyph atlas grows on demand and keeps the native display scale. If mapping fails, Nivo reads the same font normally.

Run `Nivo.exe --demo` for fictional accounts. It does not sign in, launch
Codex or save profile settings. Add `--empty`, `--dark`, `--solo`, `--dual`,
`--many`, `--long`, `--mint`, `--rose`, `--italian`, `--chinese` or `--english` to preview another state.

Build from this directory with PowerShell 7, Rust stable
x86_64-pc-windows-gnu with rustfmt, and MinGW-w64 with `gcc`, `g++` and `windres` in
PATH:

    .\build.ps1
    .\build.ps1 -Offline

The script checks formatting and tests, builds a release binary, captures
native window previews (920 × 660 logical pixels) into `renders`, and creates
`Nivo.exe`, `Nivo-Windows-x64.zip` and `Nivo-Source.zip`. Third-party notices
are in `THIRD_PARTY.txt`.

## Interface references

- [Material 3 color roles, typography and shape](https://developer.android.com/develop/ui/compose/designsystems/material3)
- [Material motion tokens](https://github.com/material-components/material-components-android/blob/master/docs/theming/Motion.md)

The Windows interface uses Segoe UI and Segoe UI Semibold, with 28-point
corners on the active panel and dialogs, 16 on groups and 4 between rows.
Hover, press and selection transitions take 100–250 ms. Windows animation
preferences and Reduce motion in Settings control the transitions.

