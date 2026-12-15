use crate::account::{Result, Status, err};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Profile {
    pub id: u64,
    pub name: String,
    pub note: String,
    #[serde(skip)]
    pub data: Option<Status>,
    #[serde(skip)]
    pub error: String,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct State {
    /// The active profile is always first. `selected` mirrors its id and is
    /// kept in the file for compatibility with earlier builds.
    pub profiles: Vec<Profile>,
    pub selected: Option<u64>,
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
impl Default for State {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            selected: None,
            reduce_motion: false,
            theme: 0,
            color: 0,
            lang: 0,
            short: false,
            threshold: 0,
            redeem: false,
            tray_percent: false,
            close_exit: false,
            five_tray: false,
        }
    }
}
pub fn root() -> PathBuf {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"));
    root_in(&local)
}
pub fn root_in(local: &Path) -> PathBuf {
    // Keep previously registered isolated profiles in place on upgrades.
    let previous = local.join("NivoRust");
    if !local.join("Takt").join("state.json").exists() && previous.join("state.json").exists() {
        previous
    } else {
        local.join("Takt")
    }
}
/// The Codex home that CLI and Desktop use when no `CODEX_HOME` is forced.
pub fn global_home() -> PathBuf {
    if let Some(value) = std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty()) {
        PathBuf::from(value)
    } else if let Some(value) = std::env::var_os("USERPROFILE") {
        PathBuf::from(value).join(".codex")
    } else {
        PathBuf::from(".codex")
    }
}
pub fn home_in(dir: &Path, id: u64) -> PathBuf {
    dir.join("profiles").join(id.to_string())
}
pub fn home(id: u64) -> PathBuf {
    home_in(&root(), id)
}
impl State {
    pub fn active(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|p| Some(p.id) == self.selected)
            .or_else(|| self.profiles.first())
    }
    pub fn select(&mut self, id: u64) -> Result<()> {
        let Some(index) = self.profiles.iter().position(|p| p.id == id) else {
            return Err("Unknown profile".into());
        };
        if index != 0 {
            let profile = self.profiles.remove(index);
            self.profiles.insert(0, profile);
        }
        self.selected = Some(id);
        Ok(())
    }
    /// Keeps the invariant the interface draws from: the active profile is
    /// the first row and `selected` names it.
    pub fn normalize(&mut self) -> bool {
        let before = serde_json::to_vec(&self.selected).unwrap_or_default();
        let before_order: Vec<u64> = self.profiles.iter().map(|p| p.id).collect();
        if let Some(index) = self
            .selected
            .and_then(|id| self.profiles.iter().position(|p| p.id == id))
            .filter(|index| *index != 0)
        {
            let profile = self.profiles.remove(index);
            self.profiles.insert(0, profile);
        }
        self.selected = self.profiles.first().map(|p| p.id);
        before != serde_json::to_vec(&self.selected).unwrap_or_default()
            || before_order != self.profiles.iter().map(|p| p.id).collect::<Vec<_>>()
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let file = dir.join("state.json");
        if !file.try_exists().map_err(err)? {
            return Ok(Self::default());
        }
        let mut s: Self = serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)?;
        if s.color > 2
            || s.theme > 2
            || s.lang > 3
            || s.threshold > 99
            || s.profiles
                .iter()
                .enumerate()
                .any(|(i, p)| s.profiles[..i].iter().any(|q| q.id == p.id))
        {
            return Err("Invalid state.json".into());
        }
        s.normalize();
        Ok(s)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        use std::io::Write;
        fs::create_dir_all(dir).map_err(err)?;
        let tmp = dir.join("state.tmp");
        let mut file = fs::File::create(&tmp).map_err(err)?;
        file.write_all(&serde_json::to_vec_pretty(self).map_err(err)?)
            .map_err(err)?;
        file.sync_all().map_err(err)?;
        drop(file);
        fs::rename(tmp, dir.join("state.json")).map_err(err)
    }
}
pub fn startup(enabled: Option<bool>) -> Result<bool> {
    use winreg::{RegKey, enums::*};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            KEY_READ | if enabled.is_some() { KEY_WRITE } else { 0 },
        )
        .map_err(err)?;
    let name = "Nivo";
    let old = key.get_value::<String, _>("Takt").ok();
    let current = std::env::current_exe().map_err(err)?;
    let belongs = |value: &str| {
        let value = value.trim();
        let path = if let Some(rest) = value.strip_prefix('"') {
            rest.split('"').next().unwrap_or("")
        } else {
            value.split_whitespace().next().unwrap_or("")
        };
        let path = PathBuf::from(path);
        let same_dir = path.parent().zip(current.parent()).is_some_and(|(a, b)| {
            a.to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy())
        });
        let old_name = path.file_name().and_then(|v| v.to_str()).is_some_and(|v| {
            v.eq_ignore_ascii_case("Takt.exe") || v.eq_ignore_ascii_case("Nivo.exe")
        });
        same_dir && old_name
    };
    let mine = old.as_deref().is_some_and(belongs);
    match enabled {
        Some(true) => key
            .set_value(name, &format!("\"{}\" --background", current.display()))
            .map_err(err)?,
        Some(false) => {
            let _ = key.delete_value(name);
            if mine {
                let _ = key.delete_value("Takt");
            }
        }
        _ => {}
    }
    if enabled == Some(true) && mine {
        let _ = key.delete_value("Takt");
    }
    Ok(key.get_value::<String, _>(name).is_ok()
        || key
            .get_value::<String, _>("Takt")
            .ok()
            .as_deref()
            .is_some_and(belongs))
}
#[test]
fn persistence() {
    let dir = std::env::temp_dir().join(format!("takt-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut s = State::default();
    s.profiles.push(Profile {
        id: 1,
        note: "пример".into(),
        ..Default::default()
    });
    s.save(&dir).unwrap();
    assert_eq!(State::load(&dir).unwrap().profiles[0].note, "пример");
    s.profiles.push(s.profiles[0].clone());
    s.save(&dir).unwrap();
    assert!(State::load(&dir).is_err());
    fs::remove_file(dir.join("state.json")).unwrap();
    fs::remove_dir(dir).unwrap();
}
#[test]
fn old_state_with_scheme_keeps_its_palette_and_active_profile_first() {
    let dir = std::env::temp_dir().join(format!("nivo-scheme-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let old = br#"{"profiles":[{"id":0,"name":"a@example.test","note":""},{"id":7,"name":"b@example.test","note":""}],"selected":7,"color":2,"theme":1,"lang":0,"short":false,"threshold":0,"redeem":false,"tray_percent":false,"close_exit":false,"five_tray":false,"scheme":"slate"}"#;
    fs::write(dir.join("state.json"), old).unwrap();
    let loaded = State::load(&dir).unwrap();
    assert_eq!(loaded.color, 2);
    assert_eq!(loaded.selected, Some(7));
    assert_eq!(loaded.profiles[0].id, 7);
    let mut s = State::default();
    s.profiles.push(Profile {
        id: 1,
        ..Default::default()
    });
    s.selected = Some(1);
    s.save(&dir).unwrap();
    let text = fs::read_to_string(dir.join("state.json")).unwrap();
    assert!(!text.contains("scheme"));
    fs::remove_file(dir.join("state.json")).unwrap();
    fs::remove_dir(dir).unwrap();
}
#[test]
fn data_directory_keeps_the_existing_choice() {
    let base = std::env::temp_dir().join(format!("nivo-root-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("Takt")).unwrap();
    fs::create_dir_all(base.join("NivoRust")).unwrap();
    assert!(root_in(&base).ends_with("Takt"));
    // Only NivoRust owning state.json wins when Takt has no state file.
    fs::create_dir_all(base.join("Takt")).unwrap();
    fs::write(base.join("NivoRust").join("state.json"), b"{}").unwrap();
    assert!(root_in(&base).ends_with("NivoRust"));
    fs::write(base.join("Takt").join("state.json"), b"{}").unwrap();
    assert!(root_in(&base).ends_with("Takt"));
    fs::remove_dir_all(&base).unwrap();
}
