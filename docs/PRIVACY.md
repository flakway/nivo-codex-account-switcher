# Privacy and local storage

## What is published

Source code, build scripts, dependency notices, documentation and demo images. Demo accounts use the reserved `example.test` domain. Existing executables and archives were excluded; release executables are built from the published source.

## What the app stores

The data directory is `%LOCALAPPDATA%\Takt`, or an existing `%LOCALAPPDATA%\NivoRust` when the compatibility rules in `src/store.rs` select it. Settings and profile notes live in `state.json`. Saved Codex homes live in `profiles\<id>` and contain authentication data. These files are not encrypted by NIVO.

The global Codex home is selected by `CODEX_HOME`, otherwise `%USERPROFILE%\.codex`. Switching copies the chosen authentication file there, preserving and restoring the previous login when activation fails.

Manual device reset creates local backups in `device-reset-backups` and uses an isolated browser profile. These stores can contain sensitive web data. See [the full behavior reference](REFERENCE.md#manual-device-reset).

## Network activity

NIVO uses the installed Codex CLI for browser authentication, account data and quota queries. Optional reset-credit consumption also uses Codex. There is no NIVO-operated backend or NIVO analytics client. Codex and the selected browser may perform their own network activity.

## Publication boundary

`.gitignore` excludes runtime credentials, profiles, browser data, databases, backups, logs and build outputs. `scripts/check-publication.ps1` rejects these file paths, credential-shaped strings and machine-specific user paths in tracked text. It is an additional check, not an encryption mechanism. Demo screenshots must be reviewed before adding them.

Do not upload an app data folder in an issue. Share the NIVO version, Windows version, a minimal reproduction and redacted error text instead.
