//! Daily state: which countries were already used today (UTC).
//! Stored in `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json`, compatible with
//! the Python watcher's format. The list resets automatically when the UTC
//! date changes (the OpenCode free limit also resets at 00:00 UTC).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::countries::COUNTRIES;
use crate::log;
use crate::util;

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
}

impl State {
    pub fn fresh() -> Self {
        State {
            date: util::today_utc(),
            used: Vec::new(),
            updated: None,
            opencode_exe: None,
        }
    }
}

/// Loads today's state; returns an empty list when the stored date is stale.
pub fn load_from(path: &Path) -> State {
    let mut st = State::fresh();
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<State>(&text) {
            Ok(mut d) => {
                st.opencode_exe = d.opencode_exe.take();
                if d.date == st.date {
                    let mut used: Vec<String> = Vec::new();
                    for c in d.used.drain(..) {
                        let c = c.trim().to_ascii_uppercase();
                        if !c.is_empty() && !used.contains(&c) {
                            used.push(c);
                        }
                    }
                    st.used = used;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_dedupe_and_rollover() {
        let dir = std::env::temp_dir().join(format!("ocsp_state_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("state.json");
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

        let _ = fs::remove_dir_all(&dir);
    }
}
