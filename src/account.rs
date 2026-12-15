use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
pub type Cancel = Arc<AtomicBool>;
#[test]
#[ignore]
fn isolated_cli() {
    let dir = std::env::temp_dir().join(format!("takt-cli-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let answer = read(&dir, &Cancel::default(), false);
    assert_eq!(answer.unwrap_err(), "ChatGPT login required");
}
pub type Result<T> = std::result::Result<T, String>;
#[derive(Default, Clone, Debug)]
pub struct Status {
    pub email: String,
    pub plan: String,
    pub week: Option<Window>,
    pub short: Option<Window>,
    pub credits: Option<u64>,
    pub warning: bool,
    pub outcome: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub left: u64,
    pub reset: Option<i64>,
}
pub fn cli() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("NIVO_CODEX")
        .or_else(|| std::env::var_os("TAKT_CODEX"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
    {
        return Ok(p);
    }
    if let Some(p) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join("codex.exe"))
        .find(|p| p.is_file())
    {
        return Ok(p);
    }
    let output = Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation",
        ])
        .creation_flags(0x08000000)
        .output()
        .map_err(err)?;
    let p = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
        .join(r"app\resources\codex.exe");
    if p.is_absolute() && p.is_file() {
        Ok(p)
    } else {
        Err("Codex CLI unavailable. Set NIVO_CODEX or TAKT_CODEX.".into())
    }
}
pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn command(home: &Path) -> Result<Command> {
    let mut c = Command::new(cli()?);
    if !home.as_os_str().is_empty() {
        c.env("CODEX_HOME", home);
    }
    Ok(c)
}
pub fn launch(home: &Path, desktop: bool) -> Result<()> {
    let mut c = command(home)?;
    if desktop {
        c.arg("app").creation_flags(0x08000000);
    } else {
        c.creation_flags(0x10);
    }
    c.current_dir(std::env::var_os("USERPROFILE").ok_or("Missing user directory")?)
        .spawn()
        .map_err(err)?;
    Ok(())
}
struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn check(stop: &Cancel, deadline: Instant) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        Err("Cancelled".into())
    } else if Instant::now() > deadline {
        Err("Timeout".into())
    } else {
        Ok(())
    }
}
pub fn login(home: &Path, stop: &Cancel) -> Result<()> {
    std::fs::create_dir_all(home).map_err(err)?;
    let mut p = Worker(
        command(home)?
            .arg("login")
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?,
    );
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        check(stop, deadline)?;
        if let Some(s) = p.0.try_wait().map_err(err)? {
            return if s.success() {
                Ok(())
            } else {
                Err(format!("Codex login ({s})"))
            };
        }
        thread::sleep(Duration::from_millis(150))
    }
}
/// OAuth through app-server lets the reset flow choose an isolated browser.
pub fn login_clean(home: &Path, data: &Path, stop: &Cancel) -> Result<()> {
    std::fs::create_dir_all(home).map_err(err)?;
    let mut worker = Worker(
        command(home)?
            .arg("app-server")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?,
    );
    let mut input = worker.0.stdin.take().ok_or("Missing app-server input")?;
    let output = worker.0.stdout.take().ok_or("Missing app-server output")?;
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else {
                break;
            };
            if line.len() > 4_194_304 {
                break;
            }
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if tx.send(value).is_err() {
                    break;
                }
            }
        }
    });
    let send = |input: &mut std::process::ChildStdin, value: Value| -> Result<()> {
        writeln!(input, "{value}").map_err(err)
    };
    send(
        &mut input,
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"nivo","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    let mut initialized = false;
    let mut login_id = None;
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        check(stop, deadline)?;
        let value = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(value) => value,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Codex disconnected".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        if value.get("error").is_some() && (value["id"] == 1 || value["id"] == 2) {
            return Err(format!("Codex sign-in ({})", value["error"]["code"]));
        }
        if value["id"] == 1 && value.get("result").is_some() && !initialized {
            send(&mut input, json!({"method":"initialized","params":{}}))?;
            send(
                &mut input,
                json!({"id":2,"method":"account/login/start","params":{"type":"chatgpt"}}),
            )?;
            initialized = true;
        } else if value["id"] == 2 {
            let url = value["result"]["authUrl"]
                .as_str()
                .ok_or("Missing Codex sign-in URL")?;
            let id = value["result"]["loginId"]
                .as_str()
                .ok_or("Missing Codex login ID")?;
            crate::device_reset::open_browser(url, data)?;
            login_id = Some(id.to_owned());
        } else if value["method"] == "account/login/completed"
            && value["params"]["loginId"].as_str() == login_id.as_deref()
            && login_id.is_some()
        {
            return if value["params"]["success"] == true {
                Ok(())
            } else {
                Err("Codex browser sign-in failed".into())
            };
        }
    }
}
fn parse(s: &mut Status, data: &Value) {
    let bucket = data
        .pointer("/rateLimitsByLimitId/codex")
        .filter(|v| v.is_object())
        .unwrap_or(&data["rateLimits"]);
    for key in ["primary", "secondary"] {
        let v = &bucket[key];
        let Some(used) = v["usedPercent"].as_u64().filter(|n| *n <= 100) else {
            continue;
        };
        let w = Some(Window {
            left: 100 - used,
            reset: v["resetsAt"].as_i64(),
        });
        match v["windowDurationMins"].as_i64() {
            Some(300) => s.short = w,
            Some(10080) => s.week = w,
            _ => {}
        }
    }
    s.credits = data
        .pointer("/rateLimitResetCredits/availableCount")
        .and_then(Value::as_u64);
}
pub fn read(home: &Path, stop: &Cancel, redeem: bool) -> Result<Status> {
    let mut worker = Worker(
        command(home)?
            .args(["app-server", "--stdio"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?,
    );
    let mut input = worker.0.stdin.take().unwrap();
    let output = worker.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if line.len() > 4_194_304 {
                break;
            }
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let mut ask = |id: i32, method: &str, params: Value| -> Result<Value> {
        if id == 2 {
            writeln!(input, "{}", json!({"method":"initialized","params":{}})).map_err(err)?
        }
        writeln!(
            input,
            "{}",
            json!({"id":id,"method":method,"params":params})
        )
        .map_err(err)?;
        let deadline = Instant::now() + Duration::from_secs(18);
        loop {
            check(stop, deadline)?;
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) if v["id"] == id && v.get("method").is_none() => {
                    return v
                        .get("result")
                        .cloned()
                        .ok_or_else(|| format!("{method} ({})", v["error"]["code"]));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Codex disconnected".into());
                }
                _ => {}
            }
        }
    };
    ask(
        1,
        "initialize",
        json!({"clientInfo":{"name":"nivo","version":env!("CARGO_PKG_VERSION")}}),
    )?;
    let user = ask(2, "account/read", json!({"refreshToken":false}))?;
    let a = &user["account"];
    if a["type"] != "chatgpt" {
        return Err("ChatGPT login required".into());
    }
    let mut s = Status {
        email: a["email"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| a["workspaceName"].as_str())
            .unwrap_or("ChatGPT")
            .into(),
        plan: a["planType"].as_str().unwrap_or("—").into(),
        ..Default::default()
    };
    match ask(3, "account/rateLimits/read", json!({})) {
        Ok(v) => {
            parse(&mut s, &v);
            if redeem && !home.as_os_str().is_empty() {
                s.outcome =
                    crate::credits::apply(home, &v, chrono::Utc::now().timestamp(), |params| {
                        ask(4, "account/rateLimitResetCredit/consume", params)
                    })?;
                if matches!(s.outcome.as_deref(), Some("reset" | "alreadyRedeemed")) {
                    s.week = None;
                    s.short = None;
                    s.credits = None;
                    match ask(5, "account/rateLimits/read", json!({})) {
                        Ok(updated) => parse(&mut s, &updated),
                        Err(_) => s.warning = true,
                    }
                }
            }
        }
        Err(_) => s.warning = true,
    }
    check(stop, Instant::now() + Duration::from_secs(1))?;
    Ok(s)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weekly() {
        let mut s = Status::default();
        parse(
            &mut s,
            &json!({"rateLimits":{"primary":{"usedPercent":100,"windowDurationMins":10080}},"rateLimitResetCredits":{"availableCount":0}}),
        );
        assert_eq!(s.week.unwrap().left, 0);
        assert!(s.short.is_none());
        assert_eq!(s.credits, Some(0));
    }
    #[test]
    fn dual() {
        let mut s = Status::default();
        parse(
            &mut s,
            &json!({"rateLimitsByLimitId":{"codex":{"secondary":{"usedPercent":20,"windowDurationMins":300},"primary":{"usedPercent":9,"windowDurationMins":10080}}}}),
        );
        assert_eq!(s.week.unwrap().left, 91);
        assert_eq!(s.short.unwrap().left, 80);
        assert_eq!(s.credits, None);
    }
}
#[test]
#[ignore]
fn profile_commands_are_scoped_to_the_child_process() {
    use std::ffi::OsStr;
    let parent = std::env::var_os("CODEX_HOME");
    let isolated = std::env::temp_dir().join("takt-example-home");
    let cmd = command(&isolated).unwrap();
    let env = cmd
        .get_envs()
        .find(|(k, _)| *k == OsStr::new("CODEX_HOME"))
        .unwrap();
    assert_eq!(env.1, Some(isolated.as_os_str()));
    assert!(
        command(Path::new(""))
            .unwrap()
            .get_envs()
            .all(|(k, _)| k != OsStr::new("CODEX_HOME"))
    );
    assert_eq!(parent, std::env::var_os("CODEX_HOME"));
}
