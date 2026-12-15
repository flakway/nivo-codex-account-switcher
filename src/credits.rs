use crate::account::{Result, err};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
fn next(data: &Value, now: i64) -> Option<(&str, i64)> {
    data.pointer("/rateLimitResetCredits/credits")?
        .as_array()?
        .iter()
        .filter_map(|row| {
            if row["status"] != "available" || row["resetType"] != "codexRateLimits" {
                return None;
            }
            let end = row["expiresAt"].as_i64()?;
            let id = row["id"].as_str()?;
            if id.is_empty() || !(1..=600).contains(&end.checked_sub(now)?) {
                return None;
            }
            Some((id, end))
        })
        .min_by_key(|(_, end)| *end)
}
pub fn apply(
    dir: &Path,
    data: &Value,
    now: i64,
    mut send: impl FnMut(Value) -> Result<Value>,
) -> Result<Option<String>> {
    let Some((id, end)) = next(data, now) else {
        return Ok(None);
    };
    let stage = match end - now {
        1..=60 => 1,
        61..=300 => 5,
        _ => 10,
    };
    let path = dir.join("credits.json");
    let mut log: Vec<Value> = if path.try_exists().map_err(err)? {
        serde_json::from_slice(&std::fs::read(&path).map_err(err)?).map_err(err)?
    } else {
        vec![]
    };
    log.retain(|v| v["end"].as_i64().unwrap_or(i64::MAX) > now - 86400);
    for entry in &log {
        if entry["id"] == id && (entry["stage"] == stage || entry["result"] != "nothingToReset") {
            return Ok(Some(entry["result"].as_str().unwrap_or("unknown").into()));
        }
    }
    let key = format!(
        "takt-{}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().ok_or("Clock")?,
        stage
    );
    log.push(json!({"id":id,"stage":stage,"end":end,"key":key,"result":"unknown"}));
    let save = |items: &[Value]| -> Result<()> {
        let tmp = dir.join("credits.tmp");
        let mut f = std::fs::File::create(&tmp).map_err(err)?;
        f.write_all(&serde_json::to_vec(items).map_err(err)?)
            .map_err(err)?;
        f.sync_all().map_err(err)?;
        drop(f);
        std::fs::rename(tmp, &path).map_err(err)
    };
    save(&log)?;
    let answer = send(json!({"idempotencyKey":key,"creditId":id}))?;
    let result = answer["outcome"].as_str().ok_or("Missing reset result")?;
    log.last_mut().unwrap()["result"] = json!(result);
    save(&log)?;
    Ok(Some(result.into()))
}
#[test]
fn no_replay() {
    let d = std::env::temp_dir().join(format!("takt-credit-{}", std::process::id()));
    std::fs::create_dir(&d).unwrap();
    let data = json!({"rateLimitResetCredits":{"credits":[{"status":"available","id":"fixture","resetType":"codexRateLimits","expiresAt":1000}]}});
    assert!(next(&data, 399).is_none());
    assert!(next(&data, 1000).is_none());
    apply(&d, &data, 500, |_| Ok(json!({"outcome":"nothingToReset"}))).unwrap();
    apply(&d, &data, 510, |_| panic!()).unwrap();
    assert!(apply(&d, &data, 800, |_| Err("timeout".into())).is_err());
    assert_eq!(
        apply(&d, &data, 960, |_| panic!()).unwrap().as_deref(),
        Some("unknown")
    );
    std::fs::remove_file(d.join("credits.json")).unwrap();
    std::fs::remove_dir(d).unwrap();
}
