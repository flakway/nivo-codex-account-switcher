//! Manual local web-device reset. Saved Codex logins are outside its scope.
use crate::{
    account::{Cancel, Result, err},
    device_sqlite::Cookies,
};
use rusty_leveldb::{DB, LdbIterator, Options, WriteBatch};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub const DOMAINS: [&str; 4] = [
    "openai.com",
    "chatgpt.com",
    "oaistatic.com",
    "oaiusercontent.com",
];
const REPARSE_POINT: u32 = 0x400;

pub fn is_host(host: &str) -> bool {
    let host = host.trim_start_matches('.').to_ascii_lowercase();
    DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}
fn is_origin(origin: &str) -> bool {
    ["https://", "http://"].iter().any(|prefix| {
        origin
            .strip_prefix(prefix)
            .is_some_and(|s| is_host(s.split(['/', ':']).next().unwrap_or("")))
    })
}
fn check(stop: &Cancel) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}
fn safe(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if m.file_attributes() & REPARSE_POINT != 0 => {
                return Err(format!("Linked path rejected: {}", ancestor.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", ancestor.display())),
        }
    }
    Ok(())
}
fn walk(path: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) -> Result<()> {
    safe(path)?;
    for entry in fs::read_dir(path).map_err(err)? {
        let path = entry.map_err(err)?.path();
        safe(&path)?;
        if path.is_dir() {
            dirs.push(path.clone());
            walk(&path, files, dirs)?;
        } else if path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}
pub fn discover() -> Result<Vec<PathBuf>> {
    let mut candidates = Vec::new();
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let base = PathBuf::from(roaming);
        candidates.extend([base.join("Codex/web/Codex"), base.join("Codex")]);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let packages = PathBuf::from(local).join("Packages");
        if packages.is_dir() {
            for entry in fs::read_dir(packages).map_err(err)? {
                let entry = entry.map_err(err)?;
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("OpenAI.Codex_")
                {
                    let base = entry.path().join("LocalCache/Roaming/Codex");
                    candidates.extend([base.join("web/Codex"), base]);
                }
            }
        }
    }
    candidates.retain(|p| p.is_dir());
    for p in &candidates {
        safe(p)?;
    }
    candidates.sort();
    candidates.dedup();
    // Narrow web roots take precedence over their enclosing application folder.
    Ok(candidates
        .iter()
        .filter(|p| {
            !candidates
                .iter()
                .any(|other| other != *p && other.starts_with(p))
        })
        .cloned()
        .collect())
}

#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateGuid(guid: *mut Guid) -> i32;
}
pub fn unique_id() -> Result<String> {
    let mut g = Guid {
        a: 0,
        b: 0,
        c: 0,
        d: [0; 8],
    };
    if unsafe { CoCreateGuid(&mut g) } < 0 {
        return Err("Cannot create a device ID".into());
    }
    Ok(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{}",
        g.a,
        g.b,
        g.c,
        g.d[0],
        g.d[1],
        g.d[2..]
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    ))
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        version: u32,
        descriptor: *mut *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
    fn SetFileSecurityW(
        path: *const u16,
        information: u32,
        descriptor: *const std::ffi::c_void,
    ) -> i32;
}
pub fn private_dir(path: &Path) -> Result<()> {
    safe(path)?;
    fs::create_dir_all(path).map_err(err)?;
    private_permissions(path)
}
fn private_permissions(path: &Path) -> Result<()> {
    // Owner and SYSTEM only, inherited by every backup/browser file.
    let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = std::ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(err(std::io::Error::last_os_error()));
        }
        let result = SetFileSecurityW(name.as_ptr(), 0x80000004, descriptor);
        let error = std::io::Error::last_os_error();
        windows_sys::Win32::Foundation::LocalFree(descriptor);
        if result == 0 {
            return Err(err(error));
        }
    }
    Ok(())
}

type Rows = BTreeMap<Vec<u8>, Vec<u8>>;
fn rows(db: &mut DB) -> Result<Rows> {
    let mut iter = db.new_iter().map_err(err)?;
    let mut result = BTreeMap::new();
    while let Some((k, v)) = iter.next() {
        result.insert(k, v);
    }
    Ok(result)
}
fn decode(bytes: &[u8]) -> String {
    match bytes.first() {
        Some(0) => String::from_utf16_lossy(
            &bytes[1..]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        ),
        Some(1) => bytes[1..].iter().map(|b| char::from(*b)).collect(),
        _ => String::new(),
    }
}
fn encode(text: &str) -> Vec<u8> {
    [vec![1], text.as_bytes().to_vec()].concat()
}
fn changed(key: &[u8], value: &[u8], stable: &str, device: &str) -> Option<Vec<u8>> {
    let split = key.iter().position(|v| *v == 0).unwrap_or(key.len());
    let origin = String::from_utf8_lossy(&key[..split]);
    let site = origin
        .strip_prefix('_')
        .or_else(|| origin.strip_prefix("META:"))
        .unwrap_or(&origin);
    if is_origin(site) {
        return None;
    }
    let item = decode(key.get(split + 1..).unwrap_or_default());
    if origin == "_app://-" {
        if item.starts_with("statsig.session_id.") {
            return None;
        }
        if item.starts_with("statsig.stable_id.") {
            return Some(encode(&format!("\"{stable}\"")));
        }
        if item == "codex.chatgpt-conversations.device-id" {
            return Some(encode(device));
        }
    }
    Some(value.to_vec())
}
fn reset_level(db: &mut DB, stable: &str, device: &str) -> Result<()> {
    let before = rows(db)?;
    let mut expected = BTreeMap::new();
    let mut batch = WriteBatch::default();
    for (key, value) in before {
        match changed(&key, &value, stable, device) {
            None => batch.delete(&key),
            Some(updated) => {
                if updated != value {
                    batch.put(&key, &updated);
                }
                expected.insert(key, updated);
            }
        }
    }
    db.write(batch, true).map_err(err)?;
    if rows(db)? != expected {
        return Err("Local Storage verification failed".into());
    }
    Ok(())
}
fn options() -> Options {
    Options {
        create_if_missing: false,
        paranoid_checks: true,
        ..Default::default()
    }
}

#[derive(Default)]
struct Stores {
    cookies: Vec<PathBuf>,
    levels: Vec<PathBuf>,
    stats: Vec<PathBuf>,
    indexed: Vec<PathBuf>,
    files: Vec<PathBuf>,
}
fn scan(roots: &[PathBuf]) -> Result<Stores> {
    if roots.is_empty() {
        return Err("Codex web profile was not found. No data was changed.".into());
    }
    let mut stores = Stores::default();
    let mut all_files = Vec::new();
    let mut dirs = Vec::new();
    for root in roots {
        walk(root, &mut all_files, &mut dirs)?;
    }
    for p in &all_files {
        match p.file_name().and_then(|v| v.to_str()) {
            Some("Cookies") => stores.cookies.push(p.clone()),
            Some("statsig-state.json" | "statsig-state.json.bak") => {
                let data: Value =
                    serde_json::from_slice(&fs::read(p).map_err(err)?).map_err(err)?;
                if !data.is_object() {
                    return Err(format!("Invalid Statsig state: {}", p.display()));
                }
                stores.stats.push(p.clone());
            }
            _ => {}
        }
    }
    for p in dirs {
        let parent = p
            .parent()
            .and_then(Path::file_name)
            .and_then(|v| v.to_str());
        let name = p.file_name().and_then(|v| v.to_str()).unwrap_or_default();
        if name == "leveldb" && parent == Some("Local Storage") {
            stores.levels.push(p);
        } else if parent == Some("IndexedDB")
            && name
                .split_once('_')
                .is_some_and(|(_, tail)| is_host(tail.split('_').next().unwrap_or_default()))
        {
            stores.indexed.push(p);
        }
    }
    for p in all_files {
        let cookie = stores.cookies.iter().any(|c| {
            p == *c
                || ["-wal", "-shm", "-journal"]
                    .iter()
                    .any(|suffix| p.as_os_str() == format!("{}{suffix}", c.display()).as_str())
        });
        if cookie
            || stores.stats.contains(&p)
            || stores
                .levels
                .iter()
                .chain(&stores.indexed)
                .any(|dir| p.starts_with(dir) && p.file_name().is_none_or(|v| v != "LOCK"))
        {
            stores.files.push(p);
        }
    }
    if stores.cookies.is_empty()
        && stores.levels.is_empty()
        && stores.stats.is_empty()
        && stores.indexed.is_empty()
    {
        return Err("No supported Codex web stores were found. No data was changed.".into());
    }
    Ok(stores)
}

pub fn run(data: &Path, stop: &Cancel, progress: impl Fn(&str)) -> Result<PathBuf> {
    check(stop)?;
    crate::account::cli()?;
    browser().ok_or("No Chromium browser was found for isolated sign-in. Install Chrome, Edge, Brave, Vivaldi or Yandex.")?;
    // Probe before closing Desktop; this app never runs the reset at startup.
    let roots = discover()?;
    if roots.is_empty() {
        return Err("Codex web profile was not found. No data was changed.".into());
    }
    progress("Closing Codex Desktop…");
    crate::switch::close_desktop(stop)?;
    reset(&roots, data, stop, progress)
}
fn reset(
    roots: &[PathBuf],
    data: &Path,
    stop: &Cancel,
    progress: impl Fn(&str),
) -> Result<PathBuf> {
    check(stop)?;
    let stores = scan(roots)?;
    let backup_root = data.join("device-reset-backups");
    let backup = backup_root.join(format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%d-%H%M%S"),
        unique_id()?
    ));
    let result = (|| {
        // Hold writer locks while copying, so a backup includes a consistent
        // cookie database + WAL and a stable LevelDB manifest + journal.
        let mut cookies = Vec::new();
        for path in &stores.cookies {
            safe(path)?;
            cookies.push(Cookies::open(path)?);
        }
        let mut level_locks = Vec::new();
        for path in &stores.levels {
            safe(path)?;
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.join("LOCK"))
                .map_err(err)?;
            lock.try_lock().map_err(err)?;
            level_locks.push(lock);
        }
        let stores = scan(roots)?;
        progress("Backing up local device data…");
        private_dir(&backup_root)?;
        private_dir(&backup)?;
        let mut manifest = Vec::new();
        for source in &stores.files {
            check(stop)?;
            safe(source)?;
            let (index, root) = roots
                .iter()
                .enumerate()
                .find(|(_, r)| source.starts_with(r))
                .ok_or("File is outside the Codex web profile")?;
            let relative =
                PathBuf::from(index.to_string()).join(source.strip_prefix(root).map_err(err)?);
            let destination = backup.join(&relative);
            fs::create_dir_all(destination.parent().ok_or("Invalid backup path")?).map_err(err)?;
            fs::copy(source, &destination).map_err(err)?;
            private_permissions(&destination)?;
            manifest.push(json!({"source":source,"backup":relative}));
        }
        fs::write(
            backup.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).map_err(err)?,
        )
        .map_err(err)?;
        let mut levels = Vec::new();
        for (path, lock) in stores.levels.iter().zip(level_locks) {
            // DB::open acquires the native LevelDB lock again. If another
            // process wins that handoff, abort before writing any user data.
            drop(lock);
            safe(path)?;
            levels.push(DB::open(path, options()).map_err(err)?);
        }
        check(stop)?;
        let stable = unique_id()?;
        let device = unique_id()?;
        progress("Resetting local device data…");
        // Once mutation starts, finish verification even if Cancel is pressed.
        for db in &mut levels {
            reset_level(db, &stable, &device)?;
        }
        for path in &stores.stats {
            safe(path)?;
            let mut value: Value =
                serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
            value["statsig-stable-id"] = json!(stable);
            crate::switch::atomic_write(path, &serde_json::to_vec(&value).map_err(err)?)?;
            let actual: Value =
                serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
            if actual["statsig-stable-id"] != stable {
                return Err("Statsig verification failed".into());
            }
        }
        for db in &cookies {
            db.reset()?;
        }
        for path in &stores.indexed {
            safe(path)?;
            if !roots.iter().any(|r| path != r && path.starts_with(r)) {
                return Err("IndexedDB path is outside the Codex web profile".into());
            }
            fs::remove_dir_all(path).map_err(err)?;
        }
        for mut db in levels {
            db.close().map_err(err)?;
        }
        fs::write(
            backup.join("complete.txt"),
            "Local reset verified. Server acceptance requires a real sign-in.",
        )
        .map_err(err)?;
        Ok(backup.clone())
    })();
    result.map_err(|error: String| format!("{error}\nBackup: {}", backup.display()))
}

fn browser() -> Option<PathBuf> {
    use winreg::{
        RegKey,
        enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    };
    if let Ok(choice) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
    ) {
        if let Ok(id) = choice.get_value::<String, _>("ProgId") {
            if ["chrome", "msedge", "brave", "vivaldi", "yandex"]
                .iter()
                .any(|name| id.to_ascii_lowercase().contains(name))
            {
                if let Ok(key) = RegKey::predef(HKEY_CLASSES_ROOT)
                    .open_subkey(format!(r"{id}\shell\open\command"))
                {
                    if let Ok(command) = key.get_value::<String, _>("") {
                        if let Some(path) = command
                            .strip_prefix('"')
                            .and_then(|s| s.split('"').next())
                            .map(PathBuf::from)
                            .filter(|p| p.is_file())
                        {
                            return Some(path);
                        }
                    }
                }
            }
        }
    }
    for (name, relative) in [
        ("msedge.exe", r"Microsoft\Edge\Application\msedge.exe"),
        ("chrome.exe", r"Google\Chrome\Application\chrome.exe"),
        (
            "brave.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
        ),
        ("vivaldi.exe", r"Vivaldi\Application\vivaldi.exe"),
        (
            "browser.exe",
            r"Yandex\YandexBrowser\Application\browser.exe",
        ),
    ] {
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if let Ok(key) = RegKey::predef(hive).open_subkey(format!(
                r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"
            )) {
                if let Ok(path) = key.get_value::<String, _>("") {
                    let path = PathBuf::from(path.trim_matches('"'));
                    if path.is_file() {
                        return Some(path);
                    }
                }
            }
        }
        for env in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env) {
                let path = PathBuf::from(base).join(relative);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}
pub fn open_browser(url: &str, data: &Path) -> Result<()> {
    // The local app-server supplies an OAuth URL, never shell commands or files.
    if !url.starts_with("https://auth.openai.com/") || url.chars().any(char::is_control) {
        return Err("Invalid Codex sign-in URL".into());
    }
    let executable = browser().ok_or("No Chromium browser was found for isolated sign-in. Install Chrome, Edge, Brave, Vivaldi or Yandex.")?;
    let root = data.join("browser-profiles");
    private_dir(&root)?;
    let profile = root.join(unique_id()?);
    private_dir(&profile)?;
    fs::write(
        profile.join(".nivo-browser.json"),
        serde_json::to_vec(&json!({"executable":executable})).map_err(err)?,
    )
    .map_err(err)?;
    std::process::Command::new(executable)
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--new-window",
            url,
        ])
        .spawn()
        .map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests;
