//! Reads Claude usage with the login Claude Code already saved. The credential
//! file is only READ: refreshing the token is left to Claude Code, so the widget
//! can never break that login. An expired token = Claude is idle.

use crate::render::{Model, Segment};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn home() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE").map(Into::into).unwrap_or_else(|| ".".into())
}

pub fn data_dir() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(home);
    let d = base.join("usage-pill");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn log(msg: &str) {
    use std::io::Write;
    let p = data_dir().join("log.txt");
    // keep the log small
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {}", now(), msg);
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// "2026-12-17T03:29:59.512538+00:00" -> unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |a: usize, l: usize| s.get(a..a + l)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 2)?, n(8, 2)?, n(11, 2)?, n(14, 2)?, n(17, 2)?);
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut t = days * 86400 + h * 3600 + mi * 60 + se;
    // offset
    let rest = &s[19..];
    let rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let oh: i64 = rest[1..3].parse().ok()?;
        let om: i64 = rest[4..6].parse().ok()?;
        t -= sign * (oh * 3600 + om * 60);
    }
    Some(t)
}

fn num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Why a fetch failed. `retry_after` is set when the server asked us to slow down.
#[derive(Debug)]
pub struct Fail {
    pub msg: String,
    pub rate_limited: bool,
    pub retry_after: Option<u64>,
}

impl From<String> for Fail {
    fn from(msg: String) -> Fail {
        Fail { msg, rate_limited: false, retry_after: None }
    }
}

pub fn claude() -> Result<Option<Segment>, Fail> {
    // USAGE_PILL_FAKE_429=<seconds> pretends the server is rate limiting (for testing).
    if let Ok(v) = std::env::var("USAGE_PILL_FAKE_429") {
        return Err(Fail { msg: "claude usage: rate limited (fake)".into(), rate_limited: true, retry_after: v.parse().ok() });
    }
    let path = home().join(".claude").join(".credentials.json");
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(_) => return Ok(None), // not signed in
    };
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("claude creds: {e}"))?;
    let o = &v["claudeAiOauth"];
    let token = match o["accessToken"].as_str() {
        Some(t) => t.to_string(),
        None => return Ok(None),
    };
    if let Some(exp_ms) = o["expiresAt"].as_i64() {
        if exp_ms / 1000 <= now() {
            return Ok(None); // Claude Code refreshes it next time you use it
        }
    }
    let mut resp = agent()
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", &crate::update::user_agent())
        .call()
        .map_err(|e| format!("claude usage: {e}"))?;
    match resp.status().as_u16() {
        200 => {}
        429 => {
            let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
            return Err(Fail { msg: format!("claude usage: rate limited (retry-after {retry_after:?})"), rate_limited: true, retry_after });
        }
        401 | 403 => return Ok(None), // login no longer valid: Claude Code renews it next time you use it
        c => return Err(format!("claude usage: HTTP {c}").into()),
    }
    let body = resp.body_mut().read_to_string().map_err(|e| format!("claude usage body: {e}"))?;
    let u: serde_json::Value = serde_json::from_str(&body).map_err(|e| Fail::from(format!("claude json: {e}")))?;
    let five = &u["five_hour"];
    let pct = match num(&five["utilization"]) {
        Some(p) => p as f32,
        None => return Err(String::from("claude: no five_hour.utilization").into()),
    };
    let resets_in = five["resets_at"].as_str().and_then(parse_iso).map(|t| t - now());
    let week = num(&u["seven_day"]["utilization"]).map(|p| p as f32);
    Ok(Some(Segment { model: Model::Claude, pct, resets_in, week, age_mins: None }))
}

/// The last good reading, kept on disk so a restart shows it at once instead of
/// asking the server again.
pub fn save_last(seg: &Segment) {
    let v = serde_json::json!({
        "pct": seg.pct, "week": seg.week, "fetched_at": now(),
        "resets_at": seg.resets_in.map(|r| now() + r),
    });
    let _ = std::fs::write(data_dir().join("last.json"), v.to_string());
}

/// The saved reading and its age in seconds, unless its 5-hour window has already reset.
pub fn load_last() -> Option<(Segment, u64)> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(data_dir().join("last.json")).ok()?).ok()?;
    let age = (now() - v["fetched_at"].as_i64()?).max(0) as u64;
    let resets_at = v["resets_at"].as_i64();
    if resets_at.is_some_and(|t| t <= now()) {
        return None;
    }
    let seg = Segment {
        model: Model::Claude,
        pct: v["pct"].as_f64()? as f32,
        resets_in: resets_at.map(|t| t - now()),
        week: v["week"].as_f64().map(|w| w as f32),
        age_mins: None,
    };
    Some((seg, age))
}

/// USAGE_PILL_FAKE="claude=42" skips the network (for testing).
pub fn fake() -> Option<Vec<Segment>> {
    let f = std::env::var("USAGE_PILL_FAKE").ok()?;
    let mut out = Vec::new();
    for part in f.split(',') {
        let mut it = part.split('=');
        let (k, v) = (it.next()?.trim(), it.next()?.trim().parse::<f32>().ok()?);
        let model = match k {
            "claude" => Model::Claude,
            _ => continue,
        };
        out.push(Segment { model, pct: v, resets_in: Some(2 * 3600 + 14 * 60), week: Some(65.0), age_mins: None });
    }
    Some(out)
}

/// The segments to show, Claude first. Claude always shows, 0% included (a
/// fresh 5-hour window is 0%, and a pill that vanishes then looks broken);
/// other models only at 1% or more.
pub fn visible(all: &[Segment]) -> Vec<Segment> {
    let mut v: Vec<Segment> = all.iter().filter(|s| s.model == Model::Claude || s.pct >= 1.0).cloned().collect();
    v.sort_by_key(|s| s.model as u8);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(pct: f32) -> Segment {
        Segment { model: Model::Claude, pct, resets_in: None, week: None, age_mins: None }
    }

    #[test]
    fn claude_shows_at_zero() {
        assert_eq!(visible(&[seg(0.0)]).len(), 1);
        assert_eq!(visible(&[seg(0.9)]).len(), 1);
        assert_eq!(visible(&[seg(1.0)]).len(), 1);
    }

    #[test]
    fn iso_times() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-12-17T03:29:59.512538+00:00"), Some(1_797_478_199));
        assert_eq!(parse_iso("2026-12-17T04:29:59+01:00"), Some(1_797_478_199));
        assert_eq!(parse_iso("nope"), None);
    }
}
