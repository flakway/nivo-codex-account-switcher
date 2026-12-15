use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("nivo-reset-test-{}", unique_id().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn web(&self) -> PathBuf {
        let p = self.0.join("web");
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.starts_with(std::env::temp_dir())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("nivo-reset-test-")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn key(origin: &str, item: &str) -> Vec<u8> {
    [origin.as_bytes(), &[0], &encode(item)].concat()
}
fn seed_level(path: &Path) {
    fs::create_dir_all(path).unwrap();
    let mut db = DB::open(
        path,
        Options {
            create_if_missing: true,
            ..Default::default()
        },
    )
    .unwrap();
    for (key, value) in [
        (key("_https://chatgpt.com", "session"), encode("secret")),
        (key("_https://auth.openai.com", "token"), encode("secret")),
        (b"META:https://chatgpt.com".to_vec(), b"metadata".to_vec()),
        (key("_https://notopenai.com", "keep"), vec![0, 9, 255]),
        (
            key("_app://-", "statsig.stable_id.fixture"),
            encode("old-stable"),
        ),
        (
            key("_app://-", "statsig.session_id.fixture"),
            encode("old-session"),
        ),
        (
            key("_app://-", "codex.chatgpt-conversations.device-id"),
            encode("old-device"),
        ),
        (
            key("_app://-", "conversation-list"),
            encode("keep conversations"),
        ),
    ] {
        db.put(&key, &value).unwrap();
    }
    db.flush().unwrap();
    db.close().unwrap();
}
fn seed_cookies(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = Cookies::fixture(path).unwrap();
    db.exec("CREATE TABLE cookies(host_key TEXT, value TEXT); INSERT INTO cookies VALUES('.chatgpt.com','a'), ('AUTH.OPENAI.COM','b'), ('notopenai.com','keep'), ('openai.com.evil.test','keep-too'); COMMIT;").unwrap();
}
#[test]
fn complete_reset_preserves_unrelated_data_and_backs_up_originals() {
    let fixture = Fixture::new();
    let web = fixture.web();
    let level = web.join("Local Storage/leveldb");
    seed_level(&level);
    let cookies = web.join("Network/Cookies");
    seed_cookies(&cookies);
    let stats = web.join("statsig-state.json");
    fs::write(&stats, br#"{"statsig-stable-id":"old","unrelated":23}"#).unwrap();
    let indexed = web.join("IndexedDB/https_chatgpt.com_0.indexeddb.leveldb");
    fs::create_dir_all(&indexed).unwrap();
    fs::write(indexed.join("data"), b"session").unwrap();
    let other = web.join("IndexedDB/https_other.test_0.indexeddb.leveldb");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("data"), b"unrelated").unwrap();
    fs::write(web.join("auth.json"), b"keep-login").unwrap();
    let backup = reset(&[web.clone()], &fixture.data(), &Cancel::default(), |_| {}).unwrap();
    assert!(backup.join("complete.txt").is_file());
    assert_eq!(
        fs::read(backup.join("0/statsig-state.json")).unwrap(),
        br#"{"statsig-stable-id":"old","unrelated":23}"#
    );
    assert_eq!(fs::read(web.join("auth.json")).unwrap(), b"keep-login");
    assert!(!indexed.exists());
    assert_eq!(fs::read(other.join("data")).unwrap(), b"unrelated");
    let db = Cookies::open(&cookies).unwrap();
    assert_eq!(db.count("SELECT count(*) FROM cookies").unwrap(), 2);
    assert_eq!(
        db.count("SELECT count(*) FROM cookies WHERE value LIKE 'keep%'")
            .unwrap(),
        2
    );
    drop(db);
    let mut db = DB::open(&level, options()).unwrap();
    let actual = rows(&mut db).unwrap();
    assert_eq!(actual.len(), 4);
    assert_eq!(
        actual[&key("_https://notopenai.com", "keep")],
        vec![0, 9, 255]
    );
    assert_eq!(
        decode(&actual[&key("_app://-", "conversation-list")]),
        "keep conversations"
    );
    let stable = decode(&actual[&key("_app://-", "statsig.stable_id.fixture")]);
    let device = decode(&actual[&key("_app://-", "codex.chatgpt-conversations.device-id")]);
    assert_ne!(device, "old-device");
    assert_ne!(stable, "old-stable");
    let stats: Value = serde_json::from_slice(&fs::read(stats).unwrap()).unwrap();
    assert_eq!(stats["unrelated"], 23);
    assert_eq!(
        format!("\"{}\"", stats["statsig-stable-id"].as_str().unwrap()),
        stable
    );
    let original = backup.join("0/Local Storage/leveldb");
    let mut original = DB::open(original, options()).unwrap();
    assert_eq!(rows(&mut original).unwrap().len(), 8);
}
#[test]
fn locked_cookie_store_aborts_without_changing_other_stores() {
    let fixture = Fixture::new();
    let web = fixture.web();
    let cookie_path = web.join("Cookies");
    seed_cookies(&cookie_path);
    let _locked = Cookies::open(&cookie_path).unwrap();
    let stats = web.join("statsig-state.json");
    let bytes = br#"{"statsig-stable-id":"old"}"#;
    fs::write(&stats, bytes).unwrap();
    let error = reset(&[web], &fixture.data(), &Cancel::default(), |_| {}).unwrap_err();
    assert!(error.contains("Backup:"));
    assert_eq!(fs::read(stats).unwrap(), bytes);
}
#[test]
fn locked_level_store_aborts_before_cookie_commit() {
    let fixture = Fixture::new();
    let web = fixture.web();
    let level = web.join("Local Storage/leveldb");
    seed_level(&level);
    let _locked = DB::open(&level, options()).unwrap();
    let cookies = web.join("Cookies");
    seed_cookies(&cookies);
    assert!(reset(&[web], &fixture.data(), &Cancel::default(), |_| {}).is_err());
    let db = Cookies::open(&cookies).unwrap();
    assert_eq!(db.count("SELECT count(*) FROM cookies").unwrap(), 4);
}
#[test]
fn malformed_statsig_and_cancel_leave_files_untouched() {
    let fixture = Fixture::new();
    let web = fixture.web();
    let cookies = web.join("Cookies");
    seed_cookies(&cookies);
    fs::write(web.join("statsig-state.json"), b"[]").unwrap();
    assert!(reset(&[web.clone()], &fixture.data(), &Cancel::default(), |_| {}).is_err());
    assert!(!fixture.data().exists());
    let stop = Cancel::default();
    stop.store(true, Ordering::Release);
    assert_eq!(
        reset(&[web], &fixture.data(), &stop, |_| {}).unwrap_err(),
        "Cancelled"
    );
    let db = Cookies::open(&cookies).unwrap();
    assert_eq!(db.count("SELECT count(*) FROM cookies").unwrap(), 4);
}
#[test]
fn host_boundaries_and_utf16_keys() {
    assert!(is_host(".AUTH.OPENAI.COM"));
    for host in [
        "notopenai.com",
        "openai.com.evil.test",
        "chatgpt.com@evil.test",
    ] {
        assert!(!is_host(host));
    }
    let item = "codex.chatgpt-conversations.device-id";
    let utf16: Vec<u8> = item.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let key = [b"_app://-\0\0".as_slice(), &utf16].concat();
    assert_eq!(
        decode(&changed(&key, b"old", "stable", "new").unwrap()),
        "new"
    );
    assert!(
        open_browser(
            "https://auth.openai.com.evil.test/login",
            Path::new("unused")
        )
        .is_err()
    );
}
