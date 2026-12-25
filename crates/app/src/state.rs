//! Persistent helper state:
//!   - which countries were already used today (UTC) — resets when the UTC date
//!     changes (the OpenCode free limit also resets at 00:00 UTC),
//!   - countries remembered as "not working" (failed to connect or could not
//!     bypass the free limit) — kept across days and tried last when picking
//!     the next country,
//!   - the last country we switched to for a limit reset and when its
//!     `continue` was sent (to recognise a country that did not bypass).
//!
//! Stored in `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json`, compatible with
//! the Python watcher's format.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::countries::{Country, COUNTRIES};
use crate::log;
use crate::util;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LastSwitch {
    pub code: String,
    /// Unix time in milliseconds when `continue` was sent in that country.
    pub at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub date: String,
    #[serde(default)]
    pub used: Vec<String>,
    #[serde(default)]
    pub updated: Option<String>,
    /// Path of OpenCode.exe remembered from a previous run (used to relaunch
    /// OpenCode after the free limit flow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode_exe: Option<String>,
    /// Countries that did not work (failed to connect, or the free limit came
    /// right back after switching to them). Kept across days; when choosing
    /// the next country these are placed last in the sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bad: Vec<String>,
    /// Country selected by the last limit reset, if its `continue` was sent
    /// and the next limit has not been evaluated yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_switch: Option<LastSwitch>,
}

impl State {
    pub fn fresh() -> Self {
        State {
            date: util::today_utc(),
            used: Vec::new(),
            updated: None,
            opencode_exe: None,
            bad: Vec::new(),
            last_switch: None,
        }
    }
}

fn normalize_codes<I: IntoIterator<Item = String>>(items: I) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in items {
        let c = c.trim().to_ascii_uppercase();
        if !c.is_empty() && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Loads state; the `used` list resets when the stored date is stale, while
/// `bad` (not working countries) and `opencode_exe` are kept.
pub fn load_from(path: &Path) -> State {
    let mut st = State::fresh();
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<State>(&text) {
            Ok(mut d) => {
                st.opencode_exe = d.opencode_exe.take();
                st.bad = normalize_codes(d.bad.drain(..));
                if let Some(mut ls) = d.last_switch.take() {
                    let code = ls.code.trim().to_ascii_uppercase();
                    if !code.is_empty() {
                        ls.code = code;
                        st.last_switch = Some(ls);
                    }
                }
                if d.date == st.date {
                    st.used = normalize_codes(d.used.drain(..));
                    st.updated = d.updated;
                }
            }
            Err(e) => log::warning!("state oxunmadı: {}", e),
        },
        Err(_) => {}
    }
    st
}

pub fn load() -> State {
    load_from(&util::state_file())
}

pub fn save_to(path: &Path, st: &mut State) {
    st.updated = Some(util::iso_utc(util::now_ms()));
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    match serde_json::to_string_pretty(st) {
        Ok(text) => {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, text.as_bytes()).is_ok() {
                if fs::rename(&tmp, path).is_err() {
                    // Windows: rename over an existing file can fail; fall back.
                    let _ = fs::remove_file(path);
                    let _ = fs::rename(&tmp, path);
                }
            }
        }
        Err(e) => log::warning!("state yazılmadı: {}", e),
    }
}

pub fn save(st: &mut State) {
    save_to(&util::state_file(), st);
}

/// Marks `code` as used for today. Returns true when it was newly added.
pub fn mark_used(code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    if code.is_empty() {
        return false;
    }
    let mut st = load();
    if st.used.contains(&code) {
        return false;
    }
    st.used.push(code.clone());
    save(&mut st);
    log::info!(
        "istifadə olunmuş kimi qeyd edildi: {} (bu gün: {}/{})",
        code,
        st.used.len(),
        COUNTRIES.len()
    );
    true
}

pub fn used_list() -> Vec<String> {
    load().used
}

pub fn opencode_exe() -> Option<String> {
    load().opencode_exe
}

pub fn set_opencode_exe(path: &str) {
    let mut st = load();
    if st.opencode_exe.as_deref() == Some(path) {
        return;
    }
    st.opencode_exe = Some(path.to_string());
    save(&mut st);
}

// ------------------------------------------------------------------ not-working countries

/// Remembers `code` as a country that does not work and moves it to the end
/// of the not-working list (so it is tried last in future sequences).
/// Returns true when it was not already remembered.
pub fn mark_bad(code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    if code.is_empty() {
        return false;
    }
    let mut st = load();
    let existed = st.bad.iter().any(|b| b == &code);
    st.bad.retain(|b| b != &code);
    st.bad.push(code.clone());
    save(&mut st);
    log::info!(
        "işləməyən ölkə yadda saxlanıldı: {} (növbəti sıralamada ən sonda; işləməyən: {})",
        code,
        st.bad.len()
    );
    !existed
}

/// Removes `code` from the not-working list (it bypassed the limit again).
/// Returns true when it was removed.
pub fn unmark_bad(code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    let mut st = load();
    let before = st.bad.len();
    st.bad.retain(|b| b != &code);
    if st.bad.len() == before {
        return false;
    }
    save(&mut st);
    log::info!(
        "işləyən ölkə kimi təsdiqləndi, işləməyənlərdən çıxarıldı: {} (qalan: {})",
        code,
        st.bad.len()
    );
    true
}

pub fn bad_list() -> Vec<String> {
    load().bad
}

pub fn clear_bad() -> usize {
    let mut st = load();
    let n = st.bad.len();
    if n > 0 {
        st.bad.clear();
        save(&mut st);
    }
    n
}

/// Returns the countries to try, in order, excluding today's used ones.
/// Countries remembered as not working are placed at the end of the sequence
/// (in the order they were remembered: the most recently failed one last).
pub fn sequence(used: &[String], bad: &[String]) -> Vec<Country> {
    let is_used = |code: &str| used.iter().any(|u| u.eq_ignore_ascii_case(code));
    let is_bad = |code: &str| bad.iter().any(|b| b.eq_ignore_ascii_case(code));
    let mut out: Vec<Country> = COUNTRIES
        .iter()
        .copied()
        .filter(|c| !is_used(c.code) && !is_bad(c.code))
        .collect();
    for b in bad {
        if is_used(b) {
            continue;
        }
        if let Some(c) = COUNTRIES.iter().find(|c| c.code.eq_ignore_ascii_case(b)) {
            if !out.iter().any(|x| x.code == c.code) {
                out.push(*c);
            }
        }
    }
    out
}

// ------------------------------------------------------------------ last switched country

pub fn set_last_switch(code: &str, at: i64) {
    let code = code.trim().to_ascii_uppercase();
    if code.is_empty() {
        return;
    }
    let mut st = load();
    st.last_switch = Some(LastSwitch { code, at });
    save(&mut st);
}

/// Returns and clears the last-switch record.
pub fn take_last_switch() -> Option<LastSwitch> {
    let mut st = load();
    let ls = st.last_switch.take();
    if ls.is_some() {
        save(&mut st);
    }
    ls
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state_path(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ocsp_state_test_{}_{}", tag, std::process::id()));
        let _ = fs::create_dir_all(&dir);
        dir.join("state.json")
    }

    #[test]
    fn roundtrip_dedupe_and_rollover() {
        let path = temp_state_path("roll");
        let _ = fs::remove_file(&path);

        let mut st = load_from(&path);
        assert!(st.used.is_empty());
        assert_eq!(st.date, util::today_utc());

        st.used = vec!["CN".into(), "JP".into()];
        save_to(&path, &mut st);
        let st2 = load_from(&path);
        assert_eq!(st2.used, vec!["CN".to_string(), "JP".to_string()]);
        assert_eq!(st2.date, util::today_utc());

        // stale date resets the list
        let mut old = st2.clone();
        old.date = "2000-01-01".into();
        fs::write(&path, serde_json::to_string(&old).unwrap()).unwrap();
        let st3 = load_from(&path);
        assert!(st3.used.is_empty());
        assert_eq!(st3.date, util::today_utc());

        // duplicates and lowercase are normalised on load
        fs::write(
            &path,
            format!(
                "{{\"date\":\"{}\",\"used\":[\"cn\",\"CN\",\" jp \",\"\"]}}",
                util::today_utc()
            ),
        )
        .unwrap();
        let st4 = load_from(&path);
        assert_eq!(st4.used, vec!["CN".to_string(), "JP".to_string()]);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn bad_countries_persist_across_days() {
        let path = temp_state_path("bad");
        let _ = fs::remove_file(&path);

        let mut st = State::fresh();
        st.bad = vec!["DE".into(), "AL".into()];
        st.used = vec!["AF".into()];
        st.last_switch = Some(LastSwitch {
            code: "de".into(),
            at: 123,
        });
        save_to(&path, &mut st);
        let saved = fs::read_to_string(&path).unwrap();
        // last_switch keeps its case in the raw file; loading normalises it
        assert!(saved.contains("\"last_switch\""));

        // Next day: used resets, but bad countries stay remembered.
        let mut raw: serde_json::Value = serde_json::from_str(&saved).unwrap();
        raw["date"] = serde_json::Value::String("2000-01-01".into());
        fs::write(&path, raw.to_string()).unwrap();
        let fresh = load_from(&path);
        assert!(fresh.used.is_empty());
        assert_eq!(fresh.bad, vec!["DE".to_string(), "AL".to_string()]);
        assert_eq!(fresh.last_switch.unwrap().code, "DE");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn sequence_puts_bad_countries_last() {
        let used = vec!["AF".to_string()];
        let bad = vec!["DE".to_string(), "AL".to_string()];
        let seq = sequence(&used, &bad);
        assert_eq!(seq.len(), COUNTRIES.len() - 1);
        // AF is used, AL and DE are remembered as bad -> first good one is DZ.
        assert_eq!(seq[0].code, "DZ");
        let pos = |code: &str| seq.iter().position(|c| c.code == code).unwrap();
        assert_eq!(seq[seq.len() - 3].code, "VN"); // good countries keep list order
        assert_eq!(seq[seq.len() - 2].code, "DE"); // earlier failure
        assert_eq!(seq[seq.len() - 1].code, "AL"); // most recent failure goes last
        assert!(pos("VN") < pos("DE"));

        // Unknown bad codes are ignored and duplicates are not repeated.
        let seq2 = sequence(&[], &["XX".to_string(), "VN".to_string(), "VN".to_string()]);
        assert_eq!(seq2.len(), COUNTRIES.len());
        assert_eq!(seq2[0].code, "AF");
        assert_eq!(seq2.last().unwrap().code, "VN");
        assert_eq!(seq2.iter().filter(|c| c.code == "VN").count(), 1);

        // All used -> nothing left.
        let all: Vec<String> = COUNTRIES.iter().map(|c| c.code.to_string()).collect();
        assert!(sequence(&all, &[]).is_empty());
    }
}
