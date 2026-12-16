//! Update check and self-update from GitHub Releases.
//!
//! The poller calls [`check_if_due`], which asks GitHub for the latest release at
//! most once a day and remembers the answer in `%LOCALAPPDATA%\usage-pill\update.json`.
//! When it is newer than this exe, the right-click menu offers "Update to vX.Y.Z",
//! which calls [`apply`]: download, check the SHA-256, swap the exe, restart.
//!
//! Release contract (do not rename): tags like `v1.0.1`, with two assets,
//! `usage-pill-windows-x64.exe` and `usage-pill-windows-x64.exe.sha256` (the
//! lowercase hex SHA-256 of the exe).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const REPO: &str = "DiogoSalvador09/usage-pill";
const EXE_ASSET: &str = "usage-pill-windows-x64.exe";
const SHA_ASSET: &str = "usage-pill-windows-x64.exe.sha256";
const OLD_EXE: &str = "usage-pill.old.exe";
const PART_EXE: &str = "usage-pill.new.exe.part";
const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;

/// Set on the new process after an update: the old one's process id to wait for.
pub const WAIT_PID_ENV: &str = "USAGE_PILL_WAIT_PID";

/// The version of this exe. `USAGE_PILL_VERSION` overrides it, to test updates.
pub fn current() -> String {
    std::env::var("USAGE_PILL_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string())
}

pub fn user_agent() -> String {
    format!("usage-pill/{}", env!("CARGO_PKG_VERSION"))
}

// ------------------------------------------------------------ update.json --

#[derive(Default, Clone, Debug, PartialEq)]
struct State {
    checked_at: u64,
    version: String,
    exe_url: String,
    sha_url: String,
    etag: String,
}

fn state_path() -> PathBuf {
    crate::data::data_dir().join("update.json")
}

fn load() -> State {
    let Some(v) = std::fs::read_to_string(state_path()).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else {
        return State::default();
    };
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    State { checked_at: v["checked_at"].as_u64().unwrap_or(0), version: s("version"), exe_url: s("exe_url"), sha_url: s("sha_url"), etag: s("etag") }
}

fn save(s: &State) {
    let v = serde_json::json!({
        "checked_at": s.checked_at, "version": s.version, "exe_url": s.exe_url, "sha_url": s.sha_url, "etag": s.etag,
    });
    let path = state_path();
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, v.to_string()).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ------------------------------------------------------------- versions --

/// "v1.2.3" / "1.2" / "1.2.3-beta.1" -> ([1, 2, 3], is_prerelease).
fn parse_version(v: &str) -> Option<([u64; 3], bool)> {
    let v = v.trim();
    let v = v.strip_prefix('v').or_else(|| v.strip_prefix('V')).unwrap_or(v);
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let mut out = [0u64; 3];
    let mut n = 0;
    for part in core.split('.') {
        if n == 3 {
            return None;
        }
        out[n] = part.parse().ok()?;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    Some((out, pre))
}

/// True when `candidate` is newer than `base`. Pre-releases are never offered.
fn is_newer(candidate: &str, base: &str) -> bool {
    let (Some((c, c_pre)), Some((b, b_pre))) = (parse_version(candidate), parse_version(base)) else {
        return false;
    };
    !c_pre && (c > b || (c == b && b_pre))
}

fn strip_v(tag: &str) -> String {
    let t = tag.trim();
    t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t).to_string()
}

// ---------------------------------------------------------------- public --

/// A newer version from the last check ("1.0.1"), if any. Never touches the network.
pub fn available() -> Option<String> {
    let s = load();
    (!s.version.is_empty() && is_newer(&s.version, &current())).then_some(s.version)
}

/// Blocking. Asks GitHub at most once a day; failures are only logged.
pub fn check_if_due() {
    let s = load();
    let now = now_secs();
    if s.checked_at != 0 && now >= s.checked_at && now - s.checked_at < CHECK_EVERY_SECS {
        return;
    }
    if let Err(e) = check(&s.etag) {
        crate::data::log(&format!("update check: {e}"));
    }
}

fn check(etag: &str) -> Result<(), String> {
    let fetched = fetch_latest(etag);
    let mut s = load();
    s.checked_at = now_secs();
    let r = match fetched {
        Ok(Fetched::NotModified) => Ok(()),
        Ok(Fetched::NoRelease) => {
            s = State { checked_at: s.checked_at, ..State::default() };
            Ok(())
        }
        Ok(Fetched::Release(r, etag)) => {
            s.etag = etag;
            s.version = strip_v(&r.tag);
            s.exe_url = r.exe_url.unwrap_or_default();
            s.sha_url = r.sha_url.unwrap_or_default();
            Ok(())
        }
        Err(e) => Err(e),
    };
    save(&s);
    r
}

// ---------------------------------------------------------------- GitHub --

#[derive(Debug, PartialEq)]
struct Release {
    tag: String,
    exe_url: Option<String>,
    sha_url: Option<String>,
}

/// Parses the JSON of GET /repos/{owner}/{repo}/releases/latest.
fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Err("latest release is a draft or pre-release".into());
    }
    let tag = v["tag_name"].as_str().ok_or("release has no tag")?.to_string();
    let url_of = |name: &str| {
        v["assets"].as_array()?.iter().find(|a| a["name"] == name).and_then(|a| a["browser_download_url"].as_str()).map(String::from)
    };
    Ok(Release { exe_url: url_of(EXE_ASSET), sha_url: url_of(SHA_ASSET), tag })
}

fn agent(global_timeout: Option<Duration>) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(user_agent())
        .timeout_global(global_timeout)
        .timeout_connect(Some(Duration::from_secs(10)))
        .build()
        .into()
}

enum Fetched {
    Release(Release, String),
    NotModified,
    NoRelease,
}

fn fetch_latest(etag: &str) -> Result<Fetched, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut req = agent(Some(Duration::from_secs(15)))
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if !etag.is_empty() {
        req = req.header("If-None-Match", etag);
    }
    match req.call() {
        Ok(r) if r.status().as_u16() == 304 => Ok(Fetched::NotModified),
        Ok(mut r) => {
            let tag = r.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
            let body = r.body_mut().read_to_string().map_err(|e| format!("couldn't read GitHub's answer: {e}"))?;
            parse_release(&body).map(|rel| Fetched::Release(rel, tag))
        }
        Err(ureq::Error::StatusCode(304)) => Ok(Fetched::NotModified),
        Err(ureq::Error::StatusCode(404)) => Ok(Fetched::NoRelease),
        Err(ureq::Error::StatusCode(c)) => Err(format!("GitHub answered HTTP {c}")),
        Err(e) => Err(format!("couldn't reach GitHub ({e})")),
    }
}

// ----------------------------------------------------------------- apply --

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The hash in a .sha256 file: the first word that is exactly 64 hex characters.
fn parse_sha_file(text: &str) -> Result<String, String> {
    text.split(|c: char| c.is_whitespace() || c == ':' || c == '*' || c == '\u{feff}')
        .find(|w| w.len() == 64 && w.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|w| w.to_ascii_lowercase())
        .ok_or_else(|| "the checksum file on GitHub is not a SHA-256".into())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).map_err(|e| format!("can't read the download: {e}"))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("can't read the download: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn download_to(url: &str, dest: &Path) -> Result<(), String> {
    let resp = agent(Some(Duration::from_secs(300))).get(url).call().map_err(|e| format!("download failed: {e}"))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let mut reader = resp.into_body().into_reader();
    let mut file = std::io::BufWriter::new(std::fs::File::create(dest).map_err(|e| format!("can't write the download: {e}"))?);
    let done = std::io::copy(&mut reader, &mut file).map_err(|e| format!("download interrupted: {e}"))?;
    file.flush().map_err(|e| format!("disk write failed: {e}"))?;
    match total {
        Some(t) if t != done => Err(format!("download incomplete ({done} of {t} bytes)")),
        _ => Ok(()),
    }
}

fn fetch_text(url: &str) -> Result<String, String> {
    let mut r = agent(Some(Duration::from_secs(20))).get(url).call().map_err(|e| format!("download failed: {e}"))?;
    r.body_mut().read_to_string().map_err(|e| format!("download failed: {e}"))
}

/// Downloads the latest release, checks its SHA-256, swaps it in for the running
/// exe and starts it. The caller should quit right after this returns Ok.
pub fn apply() -> Result<(), String> {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("an update is already in progress".into());
    }
    let r = apply_inner();
    RUNNING.store(false, Ordering::SeqCst);
    r
}

fn apply_inner() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("can't find own file: {e}"))?;
    if crate::install::is_dev_build(&exe) {
        return Err("development build; updates only apply to the installed app".into());
    }
    let dir = exe.parent().ok_or("can't find own folder")?.to_path_buf();
    let mut s = load();
    if s.exe_url.is_empty() || s.sha_url.is_empty() || !is_newer(&s.version, &current()) {
        check("")?;
        s = load();
    }
    if !is_newer(&s.version, &current()) {
        return Err("already up to date".into());
    }
    if s.exe_url.is_empty() || s.sha_url.is_empty() {
        return Err(format!("release {} has no Windows download", s.version));
    }
    let part = dir.join(PART_EXE);
    let _ = std::fs::remove_file(&part);
    let result = (|| {
        let want = parse_sha_file(&fetch_text(&s.sha_url)?)?;
        download_to(&s.exe_url, &part)?;
        if sha256_file(&part)? != want {
            return Err("the download is damaged (checksum mismatch); nothing was changed".to_string());
        }
        let mut head = [0u8; 2];
        std::fs::File::open(&part).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| e.to_string())?;
        if &head != b"MZ" {
            return Err("the download is not a Windows program; nothing was changed".to_string());
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    // Windows lets a running exe be renamed, just not overwritten.
    let old = dir.join(OLD_EXE);
    let _ = std::fs::remove_file(&old);
    let old = if old.exists() { dir.join(format!("usage-pill.old.{}.exe", now_secs())) } else { old };
    std::fs::rename(&exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("can't move the current version aside: {e}")
    })?;
    if let Err(e) = std::fs::rename(&part, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&part);
        return Err(format!("can't put the new version in place: {e}"));
    }
    std::process::Command::new(&exe)
        .current_dir(&dir)
        .env(WAIT_PID_ENV, std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("updated, but couldn't start the new version: {e}"))?;
    Ok(())
}

/// First thing in main: after an update, wait for the old process to exit.
pub fn wait_for_previous() {
    let Some(pid) = std::env::var(WAIT_PID_ENV).ok().and_then(|v| v.parse::<u32>().ok()) else { return };
    // SAFETY: called at the top of main before any other thread exists.
    unsafe { std::env::remove_var(WAIT_PID_ENV) };
    crate::install::wait_for_pid(pid, Duration::from_secs(10));
}

/// Deletes what an update left next to the exe (old version, half download).
pub fn cleanup_old() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return };
    std::thread::spawn(move || {
        for _ in 0..20 {
            let Ok(rd) = std::fs::read_dir(&dir) else { return };
            let left: Vec<PathBuf> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                    (n.starts_with("usage-pill.old") && n.ends_with(".exe")) || n == PART_EXE
                })
                .filter(|p| std::fs::remove_file(p).is_err())
                .collect();
            if left.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v1.1", "1.0.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
        assert!(!is_newer("1.0.1-beta", "1.0.0"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn sha_file() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha_file(&h).unwrap(), h);
        assert_eq!(parse_sha_file(&format!("{}  usage-pill.exe\n", h.to_uppercase())).unwrap(), h);
        assert!(parse_sha_file("not a hash").is_err());
    }

    #[test]
    fn release_json() {
        let j = r#"{"tag_name":"v1.0.1","draft":false,"prerelease":false,"assets":[
            {"name":"usage-pill-windows-x64.exe","browser_download_url":"https://x/e"},
            {"name":"usage-pill-windows-x64.exe.sha256","browser_download_url":"https://x/s"}]}"#;
        let r = parse_release(j).unwrap();
        assert_eq!(r, Release { tag: "v1.0.1".into(), exe_url: Some("https://x/e".into()), sha_url: Some("https://x/s".into()) });
        assert!(parse_release(r#"{"tag_name":"v2","prerelease":true}"#).is_err());
    }
}
