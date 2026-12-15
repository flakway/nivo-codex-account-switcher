//! Real Codex account switching.
//!
//! A profile owns a private Codex home. Switching closes Codex Desktop,
//! saves the current global login back to its profile, copies the target
//! profile's credentials into the global Codex home (`CODEX_HOME` or
//! `%USERPROFILE%\.codex`), verifies them and reopens Desktop when it was
//! running before. The interface can then launch CLI and Desktop with the
//! normal (global) login.
use crate::account::{self, Cancel, Result, Status, err};
use crate::store::{Profile, State, home_in};
use serde_json::Value;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn create_no_window(c: &mut Command) -> &mut Command {
    c.creation_flags(CREATE_NO_WINDOW)
}

fn check(stop: &Cancel) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}
fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(format!("{} is a symbolic link", path.display()));
    }
    if !path.try_exists().map_err(err)? {
        return Ok(None);
    }
    std::fs::read(path).map(Some).map_err(err)
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(format!("{} is a symbolic link", path.display()));
    }
    let parent = path.parent().ok_or("Invalid credential path")?;
    std::fs::create_dir_all(parent).map_err(err)?;
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("Invalid credential path")?;
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = std::fs::File::create(&tmp).map_err(err)?;
        file.write_all(bytes).map_err(err)?;
        file.sync_all().map_err(err)?;
        drop(file);
        std::fs::rename(&tmp, path).map_err(err)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
fn read_identity(path: &Path) -> Option<String> {
    std::fs::read(path).ok().and_then(|b| identity(&b))
}
pub fn identity(bytes: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    value
        .pointer("/tokens/account_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}
fn base64url(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}
pub fn email(bytes: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let token = value.pointer("/tokens/id_token").and_then(Value::as_str)?;
    let payload = base64url(token.split('.').nth(1)?)?;
    let claims: Value = serde_json::from_slice(&payload).ok()?;
    claims
        .get("email")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
}
fn profile_ids(data: &Path) -> Vec<u64> {
    let Ok(entries) = std::fs::read_dir(data.join("profiles")) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u64>().ok())
        .collect()
}
fn next_id(data: &Path, state: &State) -> u64 {
    let mut id = chrono::Utc::now().timestamp_millis().max(1) as u64;
    while id == 0
        || state.profiles.iter().any(|profile| profile.id == id)
        || home_in(data, id).exists()
    {
        id = id.wrapping_add(1).max(1);
    }
    id
}
fn save_global_draft(data: &Path, bytes: &[u8]) -> Result<()> {
    let Some(owner) = identity(bytes) else {
        return Ok(());
    };
    for id in profile_ids(data) {
        let path = home_in(data, id).join("auth.json");
        if read_identity(&path).as_deref() == Some(owner.as_str())
            && std::fs::read(&path).ok().as_deref() != Some(bytes)
        {
            atomic_write(&path, bytes)?;
        }
    }
    Ok(())
}
/// Makes the saved profile list describe the real global login before the
/// window opens. Legacy profile 0 represented the global login; it becomes
/// an ordinary saved profile. Returns whether the state changed.
pub fn prepare(state: &mut State, data: &Path, global: &Path) -> Result<bool> {
    let global_auth = global.join("auth.json");
    let global_bytes = read_optional(&global_auth)?;
    if state.profiles.iter().any(|profile| profile.id == 0)
        && let Some(bytes) = &global_bytes
    {
        let legacy = home_in(data, 0).join("auth.json");
        if !legacy.try_exists().map_err(err)? {
            atomic_write(&legacy, bytes)?;
        }
    }
    let mut changed = false;
    if let Some(owner) = global_bytes.as_deref().and_then(identity) {
        let mut matched = None;
        for profile in &state.profiles {
            if read_identity(&home_in(data, profile.id).join("auth.json")).as_deref()
                == Some(owner.as_str())
            {
                matched = Some(profile.id);
                break;
            }
        }
        if let Some(id) = matched {
            if state.selected != Some(id) {
                state.selected = Some(id);
                changed = true;
            }
        } else if let Some(bytes) = &global_bytes {
            let id = next_id(data, state);
            atomic_write(&home_in(data, id).join("auth.json"), bytes)?;
            state.profiles.push(Profile {
                id,
                name: email(bytes).unwrap_or(owner),
                ..Default::default()
            });
            state.selected = Some(id);
            changed = true;
        }
    }
    changed |= state.normalize();
    Ok(changed)
}
pub enum Imported {
    New(u64),
    Existing(u64),
}
/// Copies the current global Codex login into a saved profile (or refreshes
/// the matching profile) and returns its status. Does not switch anything.
pub fn import_current(
    data: &Path,
    global: &Path,
    state: &State,
    stop: &Cancel,
) -> Result<(Imported, Status)> {
    let global_auth = global.join("auth.json");
    let bytes = read_optional(&global_auth)?.ok_or("ChatGPT login required")?;
    let owner = identity(&bytes).ok_or("Unsupported Codex login format")?;
    if let Some(profile) = state
        .profiles
        .iter()
        .find(|profile| {
            read_identity(&home_in(data, profile.id).join("auth.json")).as_deref()
                == Some(owner.as_str())
        })
        .cloned()
    {
        let home = home_in(data, profile.id);
        atomic_write(&home.join("auth.json"), &bytes)?;
        let status = account::read(&home, stop, false)?;
        return Ok((Imported::Existing(profile.id), status));
    }
    let id = next_id(data, state);
    let home = home_in(data, id);
    atomic_write(&home.join("auth.json"), &bytes)?;
    let status = account::read(&home, stop, false)?;
    Ok((Imported::New(id), status))
}
// ---------------------------------------------------------------------------
// Codex Desktop discovery, shutdown and restart.

const DISCOVER: &str = r#"[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $p = Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1; if ($p) { [xml]$m = Get-Content -LiteralPath (Join-Path $p.InstallLocation 'AppxManifest.xml'); $a = @($m.Package.Applications.Application)[0]; @{ executable = (Join-Path $p.InstallLocation $a.Executable); appId = ($p.PackageFamilyName + '!' + $a.Id) } | ConvertTo-Json -Compress }"#;

struct Installation {
    executable: PathBuf,
    app_id: Option<String>,
}

fn discover() -> Option<Installation> {
    let powershell =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    let mut command = Command::new(powershell);
    command.args(["-NoProfile", "-NonInteractive", "-Command", DISCOVER]);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::null());
    create_no_window(&mut command);
    if let Ok(mut child) = command.spawn() {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
        if let Ok(output) = child.wait_with_output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Ok(value) = serde_json::from_str::<Value>(text.trim())
                && let Some(path) = value.get("executable").and_then(Value::as_str)
            {
                let path = PathBuf::from(path);
                if path.is_file() {
                    return Some(Installation {
                        executable: path,
                        app_id: value
                            .get("appId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    });
                }
            }
        }
    }
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    for relative in [r"Programs\Codex\Codex.exe", r"OpenAI\Codex\Codex.exe"] {
        let path = local.join(relative);
        if path.is_file() {
            return Some(Installation {
                executable: path,
                app_id: None,
            });
        }
    }
    None
}

fn running(exe: &Path) -> Vec<u32> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    };
    let Some(name) = exe.file_name().and_then(|value| value.to_str()) else {
        return Vec::new();
    };
    let mut pids = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snapshot, &mut entry) != 0;
        while ok {
            let length = entry
                .szExeFile
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(entry.szExeFile.len());
            let process_name = String::from_utf16_lossy(&entry.szExeFile[..length]);
            if process_name.eq_ignore_ascii_case(name) {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !handle.is_null() {
                    let mut buffer = [0u16; 1024];
                    let mut size = buffer.len() as u32;
                    if QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) != 0 {
                        let path = String::from_utf16_lossy(&buffer[..size as usize]);
                        if Path::new(&path)
                            .to_string_lossy()
                            .eq_ignore_ascii_case(&exe.to_string_lossy())
                        {
                            pids.push(entry.th32ProcessID);
                        }
                    }
                    CloseHandle(handle);
                }
            }
            ok = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    pids
}

pub(crate) fn close_desktop(stop: &Cancel) -> Result<bool> {
    let Some(installation) = discover() else {
        return Ok(false);
    };
    let pids = running(&installation.executable);
    if pids.is_empty() {
        return Ok(false);
    }
    for pid in pids {
        check(stop)?;
        let mut kill = Command::new("taskkill.exe");
        kill.args(["/PID", &pid.to_string(), "/T", "/F"]);
        create_no_window(&mut kill);
        let _ = kill.status();
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        check(stop)?;
        if running(&installation.executable).is_empty() {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Err("Codex Desktop did not close within 30 seconds. Close it manually before switching; the account was not changed.".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn open_desktop() -> Result<()> {
    let Some(installation) = discover() else {
        return Ok(());
    };
    let mut command = if let Some(app_id) = &installation.app_id {
        let mut command = Command::new("explorer.exe");
        command.arg(format!("shell:AppsFolder\\{app_id}"));
        command
    } else {
        Command::new(&installation.executable)
    };
    create_no_window(&mut command);
    command.spawn().map_err(|e| {
        format!("Codex Desktop could not be reopened ({e}). Open it manually; the selected account remains active.")
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if !running(&installation.executable).is_empty() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }
    Err("Codex Desktop did not reopen within 15 seconds. Open it manually; the selected account remains active.".into())
}

#[derive(Default, Debug)]
pub struct Outcome {
    #[allow(dead_code)]
    pub desktop_restarted: bool,
    pub warning: Option<String>,
}

/// Performs the ordered handoff. On error the global credential is left as
/// it was before the call (or restored if activation verification failed).
pub fn switch_to(
    data: &Path,
    global: &Path,
    target: u64,
    stop: &Cancel,
    manage_desktop: bool,
) -> Result<Outcome> {
    let target_auth = home_in(data, target).join("auth.json");
    let bytes = read_optional(&target_auth)?
        .ok_or("This profile has no saved login. Sign in to it again before switching.")?;
    let target_identity =
        identity(&bytes).ok_or("This profile login cannot be verified. Sign in to it again.")?;
    let global_auth = global.join("auth.json");
    let previous = read_optional(&global_auth)?;
    check(stop)?;
    let desktop_was_running = if manage_desktop {
        close_desktop(stop)?
    } else {
        false
    };
    let abort = |error: String, reopen: bool| -> Result<Outcome> {
        if reopen && manage_desktop {
            let _ = open_desktop();
        }
        Err(error)
    };
    if let Err(e) = check(stop) {
        return abort(e, desktop_was_running);
    }
    if let Some(previous) = &previous {
        if let Err(e) = save_global_draft(data, previous) {
            return abort(e, desktop_was_running);
        }
    }
    if let Err(e) = atomic_write(&global_auth, &bytes) {
        return abort(e, desktop_was_running);
    }
    if read_identity(&global_auth).as_deref() != Some(target_identity.as_str()) {
        let restored = match &previous {
            Some(previous) => atomic_write(&global_auth, previous),
            None => {
                let _ = std::fs::remove_file(&global_auth);
                Ok(())
            }
        };
        if desktop_was_running && manage_desktop {
            let _ = open_desktop();
        }
        return match restored {
            Ok(()) => Err(
                "The selected login could not be verified; the previous login was restored.".into(),
            ),
            Err(e) => Err(format!(
                "The selected login could not be verified and restoring the previous login failed: {e}"
            )),
        };
    }
    let mut outcome = Outcome {
        desktop_restarted: desktop_was_running,
        warning: None,
    };
    if desktop_was_running && manage_desktop {
        if let Err(e) = open_desktop() {
            outcome.warning = Some(e);
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base64url_encode(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let a = chunk[0] as u32;
            let b = chunk.get(1).copied().unwrap_or(0) as u32;
            let c = chunk.get(2).copied().unwrap_or(0) as u32;
            let value = (a << 16) | (b << 8) | c;
            out.push(TABLE[((value >> 18) & 63) as usize] as char);
            out.push(TABLE[((value >> 12) & 63) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((value >> 6) & 63) as usize] as char);
            }
            if chunk.len() > 2 {
                out.push(TABLE[(value & 63) as usize] as char);
            }
        }
        out
    }
    fn auth(account: &str, email: &str, nonce: &str) -> Vec<u8> {
        let payload =
            base64url_encode(format!("{{\"email\":\"{email}\",\"nonce\":\"{nonce}\"}}").as_bytes());
        format!(
            "{{\"tokens\":{{\"account_id\":\"{account}\",\"id_token\":\"x.{payload}.y\",\"access_token\":\"{nonce}\"}}}}"
        )
        .into_bytes()
    }
    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nivo-switch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn write(path: &Path, bytes: &[u8]) {
        atomic_write(path, bytes).unwrap();
    }
    #[test]
    fn reads_identity_and_email_without_secrets() {
        let bytes = auth("account-1", "user@example.test", "token");
        assert_eq!(identity(&bytes).as_deref(), Some("account-1"));
        assert_eq!(email(&bytes).as_deref(), Some("user@example.test"));
        assert_eq!(identity(b"{}"), None);
    }
    #[test]
    fn prepare_materialises_legacy_profile_and_follows_the_real_login() {
        let root = dir("prepare");
        let data = root.join("data");
        let global = root.join("global");
        let a = auth("account-a", "a@example.test", "one");
        write(&global.join("auth.json"), &a);
        let mut state = State {
            profiles: vec![
                Profile {
                    id: 0,
                    name: "legacy".into(),
                    ..Default::default()
                },
                Profile {
                    id: 7,
                    name: "saved".into(),
                    ..Default::default()
                },
            ],
            selected: Some(7),
            ..Default::default()
        };
        write(
            &home_in(&data, 7).join("auth.json"),
            &auth("account-b", "b@example.test", "two"),
        );
        assert!(prepare(&mut state, &data, &global).unwrap());
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.profiles[0].id, 0);
        assert_eq!(
            std::fs::read(home_in(&data, 0).join("auth.json")).unwrap(),
            a
        );
        // The second call changes nothing.
        assert!(!prepare(&mut state, &data, &global).unwrap());

        // A login that no profile owns is registered as its own profile.
        let c = auth("account-c", "c@example.test", "three");
        write(&global.join("auth.json"), &c);
        assert!(prepare(&mut state, &data, &global).unwrap());
        let first = &state.profiles[0];
        assert_ne!(first.id, 0);
        assert_eq!(first.name, "c@example.test");
        assert_eq!(state.selected, Some(first.id));
        assert!(home_in(&data, first.id).join("auth.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn switch_activates_the_target_and_saves_the_current_login() {
        let root = dir("switch");
        let data = root.join("data");
        let global = root.join("global");
        let current = auth("account-a", "a@example.test", "current");
        let stale = auth("account-a", "a@example.test", "stale");
        let target = auth("account-b", "b@example.test", "target");
        write(&global.join("auth.json"), &current);
        write(&home_in(&data, 1).join("auth.json"), &stale);
        write(&home_in(&data, 2).join("auth.json"), &target);
        let outcome = switch_to(&data, &global, 2, &Cancel::default(), false).unwrap();
        assert!(!outcome.desktop_restarted);
        assert_eq!(std::fs::read(global.join("auth.json")).unwrap(), target);
        // The refreshed current credential was written back to its profile.
        assert_eq!(
            std::fs::read(home_in(&data, 1).join("auth.json")).unwrap(),
            current
        );
        assert_eq!(
            std::fs::read(home_in(&data, 2).join("auth.json")).unwrap(),
            target
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn switch_failure_leaves_the_global_login_untouched() {
        let root = dir("failure");
        let data = root.join("data");
        let global = root.join("global");
        let current = auth("account-a", "a@example.test", "current");
        write(&global.join("auth.json"), &current);
        write(&home_in(&data, 1).join("auth.json"), &current);
        let error = switch_to(&data, &global, 3, &Cancel::default(), false).unwrap_err();
        assert!(error.contains("no saved login"));
        assert_eq!(std::fs::read(global.join("auth.json")).unwrap(), current);
        std::fs::remove_dir_all(root).unwrap();
    }
}
