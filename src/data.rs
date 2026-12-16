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

pub fn claude() -> Result<Option<Segment>, String> {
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
    let body = agent()
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", &crate::update::user_agent())
        .call()
        .map_err(|e| format!("claude usage: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("claude usage body: {e}"))?;
    let u: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("claude json: {e}"))?;
    let five = &u["five_hour"];
    let pct = match num(&five["utilization"]) {
        Some(p) => p as f32,
        None => return Err("claude: no five_hour.utilization".into()),
    };
    let resets_in = five["resets_at"].as_str().and_then(parse_iso).map(|t| t - now());
    let week = num(&u["seven_day"]["utilization"]).map(|p| p as f32);
    Ok(Some(Segment { model: Model::Claude, pct, resets_in, week }))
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
        out.push(Segment { model, pct: v, resets_in: Some(2 * 3600 + 14 * 60), week: Some(65.0) });
    }
    Some(out)
}

/// The segments to show: only models at 1% or more, Claude first.
pub fn visible(all: &[Segment]) -> Vec<Segment> {
    let mut v: Vec<Segment> = all.iter().filter(|s| s.pct >= 1.0).cloned().collect();
    v.sort_by_key(|s| s.model as u8);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(pct: f32) -> Segment {
        Segment { model: Model::Claude, pct, resets_in: None, week: None }
    }

    #[test]
    fn hidden_below_one_percent() {
        assert!(visible(&[seg(0.0)]).is_empty());
        assert!(visible(&[seg(0.9)]).is_empty());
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
