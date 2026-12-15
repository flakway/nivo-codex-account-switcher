# Contributing to NIVO

For a bug, use the issue form with reproduction steps and expected behavior. Discuss larger changes in Discussions first. Never attach credentials, account folders, browser stores or unredacted personal screenshots.

## Development

Use Windows, PowerShell 7, Rust stable GNU with rustfmt and MinGW-w64. Run `cargo fmt --check`, `cargo test --release --locked` and `cargo build --release --locked`. `./build.ps1` also renders fictional previews. Run `./scripts/check-publication.ps1` after staging files.

## Translations

The interface uses four-entry string arrays in this order: Russian, English, Italian, Simplified Chinese. `Paint::tr` in `src/design.rs` selects an entry. Search `rg -n 'tr\(' src` to find labels, preserve array order and keep button text short. Run the tests and preview the target language with `--demo --english`, `--italian` or `--chinese`.

Documentation translations live in `docs/README.ru.md`, `docs/README.it.md` and `docs/README.zh-CN.md`. Update the same behavior in each language when changing a feature. New UI languages require updating the selector and every translation array together.

## Design

Keep the palette roles, shape hierarchy, focus behavior and reduced motion support described in [design notes](docs/DESIGN.md). Use demo mode for all screenshots. Keep generated binaries and runtime data out of commits.
