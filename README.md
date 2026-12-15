<p align="center"><img src="docs/assets/hero.svg" alt="NIVO Codex Account Switcher" width="100%"></p>

<p align="center">
  <a href="https://github.com/jgchkcu-maker/nivo-codex-account-switcher/actions/workflows/ci.yml"><img src="https://github.com/jgchkcu-maker/nivo-codex-account-switcher/actions/workflows/ci.yml/badge.svg" alt="Windows build"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-6447BC?style=flat-square" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/Windows-x64-225B49?style=flat-square" alt="Windows x64">
  <img src="https://img.shields.io/badge/UI-Material_You-9C335E?style=flat-square" alt="Material You inspired">
</p>

<p align="center"><b>English</b> · <a href="docs/README.ru.md">Русский</a> · <a href="docs/README.it.md">Italiano</a> · <a href="docs/README.zh-CN.md">简体中文</a></p>

<p align="center">Your Codex accounts, with a little breathing room.<br>Switch profiles, see remaining limits, and keep building.</p>

<p align="center"><a href="https://github.com/jgchkcu-maker/nivo-codex-account-switcher/releases/latest"><b>Download for Windows</b></a> · <a href="#get-started">Get started</a> · <a href="docs/REFERENCE.md">Full guide</a> · <a href="https://github.com/jgchkcu-maker/nivo-codex-account-switcher/discussions">Discussions</a></p>

## A calmer place for your accounts

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/accounts-dark.png">
  <img src="docs/assets/accounts-light.png" alt="NIVO account dashboard with fictional demo profiles" width="100%">
</picture>

Every account shown here is fictional. Screenshots use the built-in demo mode.

| Your workflow | NIVO takes care of |
| :--- | :--- |
| Pick up another account | Saved profiles, a switch confirmation and rollback on failure |
| See what is left | Weekly and five-hour quota windows, reset times and tray percentage |
| Make it yours | Iris, Mint and Rose palettes; light, dark and system themes |
| Work in your language | English, Russian, Italian and Simplified Chinese |
| Keep the desktop quiet | Tray mode, optional startup and reduced motion |

## Get started

1. Install the Codex CLI and sign in to your account.
2. Download `Nivo-Windows-x64.zip` from [Releases](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/releases/latest), extract it, and run `Nivo.exe`.
3. Import your current login, or choose **Add account** for the browser sign-in flow.
4. Choose **Switch** on a saved account and confirm the change.

If the CLI is not discovered, set `NIVO_CODEX` to the absolute path of `codex.exe`.

> [!IMPORTANT]
> Switching stops Codex Desktop and restarts it if it was running. Save your work first. Existing CLI sessions keep their previous login.

## A palette for every mood

<details>
<summary><b>Explore appearance, languages and quota settings</b></summary>

<br>
<img src="docs/assets/settings-ru.png" alt="NIVO settings: Iris, Mint and Rose; themes; four languages; quota settings" width="100%">

`Ctrl+1` opens Accounts. `Ctrl+2` opens Settings. `Escape` closes a dialog or returns to Accounts. Start with `--settings` to go straight to preferences.

</details>

## Your data stays out of this repository

NIVO stores account profiles on your machine. Profile folders contain Codex authentication data; they are sensitive and are not encrypted by NIVO. They are never part of a source or release package. The repository contains source code, documentation and fictional previews.

- No bundled accounts, sessions, tokens or personal settings.
- No NIVO analytics or NIVO-operated backend. Sign-in and quota requests use the Codex CLI and its services.
- Runtime profiles, browser stores, backups, logs and local builds are excluded from Git.
- A publication guard checks tracked files before packaging and in CI.

See [privacy and storage](docs/PRIVACY.md) for exact locations and [the full guide](docs/REFERENCE.md) for optional reset-credit and local device-reset behavior.

## Build it yourself

Use Windows x64, PowerShell 7, Rust stable **GNU** with rustfmt, and MinGW-w64 (`gcc` and `windres` on `PATH`).

```powershell
git clone https://github.com/jgchkcu-maker/nivo-codex-account-switcher.git
cd nivo-codex-account-switcher
./build.ps1
```

The script checks formatting, runs tests, builds the executable, renders demo previews, and packages the release. `-Offline` uses cached dependencies. [CI](.github/workflows/ci.yml) builds and tests without opening the GUI. Tagging `v*` runs the [release workflow](.github/workflows/release.yml).

Try the interface without signing in:

```powershell
./Nivo.exe --demo --english
./Nivo.exe --demo --dark --mint
```

## Build with us

[Report a bug](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/issues/new/choose), [suggest an idea](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/discussions), or help with [translations](CONTRIBUTING.md). The [design notes](docs/DESIGN.md) describe NIVO's Material 3 inspired shape and color choices.

Independent project; not affiliated with OpenAI or Google. [MIT](LICENSE); dependency notices are in [THIRD_PARTY.txt](THIRD_PARTY.txt).
