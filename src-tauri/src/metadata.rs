//! Read-only advisory metadata. A title never authorizes switching by itself.
use crate::{engine, rpc, target::View};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(alias = "name")]
    thread_name: String,
}

fn names(home: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    if let Ok(index) = fs::File::open(home.join("session_index.jsonl")) {
        for line in BufReader::new(index).lines().map_while(Result::ok) {
            if let Ok(row) = serde_json::from_str::<Entry>(&line) {
                names.insert(row.id, row.thread_name);
            }
        }
    }
    names
}

fn database(home: &Path) -> Option<Connection> {
    let (_, path) = fs::read_dir(home)
        .ok()?
        .filter_map(|e| {
            let p = e.ok()?.path();
            let version = p
                .file_name()?
                .to_str()?
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse::<u64>()
                .ok()?;
            Some((version, p))
        })
        .max_by_key(|x| x.0)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(Duration::from_millis(250)).ok()?;
    Some(db)
}

#[derive(Debug)]
pub struct Hint {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub effort: String,
}

fn lookup(db: &Connection, index: &HashMap<String, String>, view: &View) -> Option<Hint> {
    // Query only rows that can match. A newer title from the session index
    // supersedes the older database title. Duplicates deliberately yield CHECK.
    let mut rows = HashMap::new();
    let mut scan = |filter: &str, arg: &str| -> Option<()> {
        let mut stmt=db.prepare(&format!("SELECT id,model_provider,coalesce(model,''),coalesce(reasoning_effort,''),title FROM threads WHERE archived=0 AND {filter}=?1")).ok()?;
        let mut result = stmt.query([arg]).ok()?;
        while let Some(row) = result.next().ok()? {
            let id: String = row.get(0).ok()?;
            let title: String = row.get(4).ok()?;
            let title = index.get(&id).filter(|x| !x.is_empty()).unwrap_or(&title);
            if title != &view.title {
                continue;
            }
            let hint = Hint {
                id: engine::chat_id(&id).ok()?,
                provider: row.get(1).ok()?,
                model: row.get(2).ok()?,
                effort: row.get(3).ok()?,
            };
            rows.insert(id, hint);
            if rows.len() > 1 {
                return None;
            }
        }
        Some(())
    };
    // Even a direct route should not skip explicit review when two display
    // names coincide. The document ID is still mandatory when available.
    scan("title", &view.title)?;
    for (id, title) in index {
        if *title == view.title {
            scan("id", id)?;
        }
    }
    rows.into_values().next().filter(|h| {
        view.id.as_ref().is_none_or(|x| x == &h.id)
            && matches!(h.provider.as_str(), "openai" | "openrouter")
    })
}

pub fn hint(view: &View) -> Option<Hint> {
    let home = rpc::home().ok()?;
    lookup(&database(&home)?, &names(&home), view)
}

pub fn complete(info: &mut Value) {
    let Ok(home) = rpc::home() else { return };
    let Some(id) = info["id"].as_str().map(str::to_owned) else {
        return;
    };
    if info["title"] == "" {
        if let Some(name) = names(&home).get(&id) {
            info["title"] = json!(name)
        }
    }
    if let Some(db) = database(&home) {
        let meta=db.query_row("SELECT coalesce(model,''),coalesce(reasoning_effort,'') FROM threads WHERE id=?1 AND model_provider=?2 AND archived=0",
            [id.as_str(),info["provider"].as_str().unwrap_or("")],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)));
        if let Ok((model, effort)) = meta {
            if info["model"] == "" {
                info["model"] = json!(model)
            }
            if info["effort"] == "" {
                info["effort"] = json!(effort)
            }
        }
    }
}

fn clean(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| {
        !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
    })
}

fn import(data: &Value) -> Value {
    let mut prefs = json!({"gpt":"gpt-6.2-astra","gpt_effort":"ultra","router":"moonshotai/kimi-k3.1-pro","router_effort":"high","compact":"moonshotai/kimi-k3.1-pro","compact_effort":"high","favorites":[]});
    for name in ["gpt", "router", "compact"] {
        if clean(&data[name], 400) && data[name].as_str().unwrap().contains('/') == (name != "gpt")
        {
            prefs[name] = data[name].clone();
            let key = format!("{name}_effort");
            if clean(&data[&key], 40) {
                prefs[&key] = data[&key].clone()
            }
        }
    }
    if let Some(items) = data["favorites"].as_array() {
        prefs["favorites"] = Value::Array(
            items
                .iter()
                .filter(|item| clean(item, 420))
                .cloned()
                .collect(),
        );
    }
    json!({"ok":true,"preferences":prefs})
}

pub fn preferences() -> Result<Value, String> {
    const MSG: &str = "Could not read the original switcher preferences.";
    let dir = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or(MSG)?);
    let data = match fs::read_to_string(dir.join(r"CodexSwitcher\preferences.json")) {
        Ok(raw) => {
            serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).map_err(|_| MSG)?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        _ => return Err(MSG.into()),
    };
    if !data.is_object() {
        return Err(MSG.into());
    }
    Ok(import(&data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_and_ambiguous_names() {
        let db = Connection::open_in_memory().unwrap();
        let a = "00000000-0000-4000-8000-000000000001";
        let b = "00000000-0000-4000-8000-000000000002";
        db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY, title TEXT,model_provider TEXT,model TEXT,reasoning_effort TEXT,archived INTEGER)").unwrap();
        for id in [a, b] {
            db.execute(
                "INSERT INTO threads VALUES(?1,'same','openai',NULL,NULL,0)",
                [id],
            )
            .unwrap();
        }
        let mut view = View {
            title: "same".into(),
            id: None,
            busy: false,
            draft: false,
        };
        let mut index = HashMap::new();
        assert!(lookup(&db, &index, &view).is_none());
        view.id = Some(b.into());
        assert!(lookup(&db, &index, &view).is_none());
        view.id = None;
        index.insert(b.into(), "different".into());
        assert_eq!(lookup(&db, &index, &view).unwrap().id, a);
        db.execute("UPDATE threads SET archived=1 WHERE id=?1", [a])
            .unwrap();
        assert!(lookup(&db, &index, &view).is_none());
    }
    #[test]
    fn import_only_model_fields() {
        let p = import(
            &json!({"gpt":"gpt-z","gpt_effort":"high","router":"gpt-x","oneClick":["openai"],"private":"omit","favorites":["x",4,"bad\nkey"]}),
        );
        assert_eq!(p["preferences"]["router"], "moonshotai/kimi-k3.1-pro");
        assert_eq!(p["preferences"]["gpt"], "gpt-z");
        assert_eq!(p["preferences"]["favorites"], json!(["x"]));
        assert!(p["preferences"].get("oneClick").is_none());
        assert!(!p.to_string().contains("omit"));
    }
}
