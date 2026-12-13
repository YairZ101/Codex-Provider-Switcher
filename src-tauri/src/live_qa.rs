//! Explicit, one-step-at-a-time integration checks for disposable chats.
//!
//! Use a new canonical UUID in CPS_QA_RUN once per authorized round trip.
//! Set CPS_QA_STEP to the exact test name, then run that single ignored test
//! with --exact --nocapture. The sequence is seed, outbound, kimi, inbound,
//! recall, verify. The inventory test lists only this run's IDs for cleanup.
//! Each submission has an exclusive on-disk attempt marker. Never delete or
//! bypass an attempt marker to retry an ambiguous operation. The only archive
//! action in these tests is the engine's normal temporary-summary cleanup.
use crate::{
    engine,
    rpc::{self, Rpc, Server},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

type R<T> = Result<T, String>;
type Route = (&'static str, &'static str, &'static str);
const GPT: Route = ("openai", "gpt-6.2-astra", "ultra");
const KIMI: Route = ("openrouter", "moonshotai/kimi-k3.1-pro", "high");
const ARRAY: &str = r#"["Iris","iris","","42"]"#;
const SCOPE: &str = "The disposable run or its working directory could not be verified.";
const ROUTE: &str = "The disposable thread identity or provider did not match.";
const HISTORY: &str = "The synthetic conversation did not match the expected history.";
const INDEX: &str = "Could not verify the disposable chats in the local read-only index.";

fn require(pass: bool, message: &'static str) -> R<()> {
    pass.then_some(()).ok_or_else(|| message.to_owned())
}

struct Run {
    root: PathBuf,
    work: PathBuf,
    title: String,
    first: String,
    second: String,
}

impl Run {
    fn open(step: &str) -> R<Self> {
        require(
            std::env::var("CPS_QA_STEP").as_deref() == Ok(step),
            "Set CPS_QA_STEP to this single test name after explicit approval.",
        )?;
        let key = std::env::var("CPS_QA_RUN").map_err(|_| "Set a fresh CPS_QA_RUN UUID.")?;
        require(engine::chat_id(&key)? == key, SCOPE)?;
        let root = std::env::temp_dir().join(format!("cps-native-qa-{key}"));
        let work = root.join("work");
        require(root.is_absolute(), SCOPE)?;
        if step == "seed" {
            fs::create_dir(&root).map_err(|_| "Run already exists or could not be created.")?;
            fs::create_dir(&work).map_err(|_| SCOPE)?;
        }
        let temp = std::env::temp_dir().canonicalize().map_err(|_| SCOPE)?;
        require(
            root.canonicalize().map_err(|_| SCOPE)? == temp.join(root.file_name().ok_or(SCOPE)?)
                && work.canonicalize().map_err(|_| SCOPE)?
                    == root.canonicalize().map_err(|_| SCOPE)?.join("work"),
            SCOPE,
        )?;
        if step != "inventory" {
            require(
                fs::read_dir(&work).map_err(|_| SCOPE)?.next().is_none(),
                SCOPE,
            )?;
        }
        Ok(Self {
            root,
            work,
            title: format!("CPS Rust QA {}", &key[..8]),
            first: format!("Birch-{}", &key[24..30]),
            second: format!("Amber-{}", &key[30..].to_uppercase()),
        })
    }

    fn record(&self, file: &str, data: &str) -> R<()> {
        let mut marker = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.root.join(file))
            .map_err(|_| "Run marker already exists or is inaccessible. Do not retry.")?;
        marker
            .write_all(data.as_bytes())
            .and_then(|_| marker.sync_all())
            .map_err(|_| "Run marker could not be persisted. Do not retry.".into())
    }

    fn id(&self, key: &str) -> R<String> {
        engine::chat_id(&fs::read_to_string(self.root.join(key)).map_err(|_| SCOPE)?)
    }

    fn prompt(&self, index: usize) -> String {
        match index {
            0 => format!(
                "Synthetic QA. No tools or files. Reply with exactly these two lines, preserving case and empty strings.\n{}\n{ARRAY}",
                self.first
            ),
            1 => format!(
                "Synthetic QA. No tools or files. Recall the first checkpoint and the exact JSON array from the first reply. Add the second checkpoint {}. Reply with just the first checkpoint, the second checkpoint and the array, one per line.",
                self.second
            ),
            _ => "Synthetic QA. No tools or files. Recall both checkpoints and the original JSON array from this chat. Reply with only those three lines in order, preserving case, duplicates and empty strings.".into(),
        }
    }

    fn profile(&self, s: &mut Server) -> R<()> {
        let account = s.rpc("account/read", json!({"refreshToken":false}))?;
        let cfg = s.rpc(
            "config/read",
            json!({"cwd":self.work, "includeLayers":false}),
        )?;
        let cfg = &cfg["config"];
        let or = &cfg["model_providers"]["openrouter"];
        require(
            account["account"]["type"] == "chatgpt"
                && (cfg["model_provider"].is_null() || cfg["model_provider"] == GPT.0)
                && (cfg["openai_base_url"].is_null() || cfg["openai_base_url"] == "")
                && or["base_url"].as_str().unwrap_or("").trim_end_matches('/')
                    == "https://openrouter.ai/api/v1"
                && or["requires_openai_auth"] != true,
            "The main profile did not pass the live QA preflight.",
        )
    }

    fn identity(&self, t: &Value, id: &str, parent: Option<&str>, route: Route) -> R<()> {
        let cwd = Path::new(t["cwd"].as_str().ok_or(SCOPE)?);
        require(
            t["id"] == id
                && t["forkedFromId"].as_str() == parent
                && t["modelProvider"] == route.0
                && t["ephemeral"] != true
                && cwd.canonicalize().map_err(|_| SCOPE)?
                    == self.work.canonicalize().map_err(|_| SCOPE)?,
            ROUTE,
        )
    }

    fn validate_route(&self, reply: &Value, id: &str, parent: Option<&str>, route: Route) -> R<()> {
        self.identity(&reply["thread"], id, parent, route)?;
        require(
            reply["model"] == route.1
                && reply["reasoningEffort"] == route.2
                && (reply["modelProvider"].is_null() || reply["modelProvider"] == route.0),
            ROUTE,
        )
    }

    fn submit(&self, s: &mut Server, id: &str, index: usize) -> R<()> {
        let marker = ["seed.attempt", "kimi.attempt", "recall.attempt"][index];
        self.record(marker, id)?;
        let start = s.rpc(
            "turn/start",
            json!({
                "threadId": id, "input":[{"type":"text","text":self.prompt(index),"text_elements":[]}]
            }),
        )?;
        let turn = start["turn"]["id"]
            .as_str()
            .ok_or("Missing turn ID. Do not retry.")?;
        let done = s.wait_turn(id)?;
        require(
            done["id"] == turn && done["status"] == "completed",
            "QA turn did not finish. Do not retry.",
        )?;
        println!("QA turn completed for {id}");
        Ok(())
    }

    fn reply(&self, file: &str, parent_file: &str, route: Route, index: usize) -> R<()> {
        let id = self.id(file)?;
        let parent = self.id(parent_file)?;
        let mut s = Server::connect()?;
        self.profile(&mut s)?;
        let reply = s.rpc(
            "thread/resume",
            json!({
                "threadId":id, "excludeTurns":true, "approvalPolicy":"never", "sandbox":"read-only"
            }),
        )?;
        self.validate_route(&reply, &id, Some(&parent), route)?;
        self.history(&mut s, &id, index, index == 2)?;
        self.submit(&mut s, &id, index)
    }

    fn switch(&self, outbound: bool) -> R<()> {
        let (source, target, from, to, marker) = if outbound {
            (GPT, KIMI, "source.id", "router.id", "outbound.attempt")
        } else {
            (KIMI, GPT, "router.id", "return.id", "inbound.attempt")
        };
        let id = self.id(from)?;
        self.record(marker, &id)?;
        let dest = engine::perform(
            &json!({
                "action":"switch", "source":source.0, "target":target.0, "id":id,
                "model":target.1, "effort":target.2,
                "compactModel":KIMI.1, "compactEffort":KIMI.2,
            }),
            &mut |_| {},
        )?;
        let child = engine::chat_id(dest["id"].as_str().ok_or(ROUTE)?)?;
        require(
            id != child
                && dest["ok"] == true
                && dest["provider"] == target.0
                && dest["model"] == target.1
                && dest["effort"] == target.2,
            ROUTE,
        )?;
        self.record(to, &child)?;
        println!("QA branch verified {child}");
        if !outbound {
            let row = Server::connect()?.rpc(
                "thread/read",
                json!({"threadId":child,"includeTurns":false}),
            )?;
            let stage = engine::chat_id(row["thread"]["forkedFromId"].as_str().ok_or(ROUTE)?)?;
            self.identity(&row["thread"], &child, Some(&stage), GPT)?;
            self.record("summary.id", &stage)?;
        }
        Ok(())
    }

    // Independently check all visible payloads and ordering, including the
    // case-sensitive recall checks. No transcript is logged or written to disk.
    fn history(&self, s: &mut Server, id: &str, pairs: usize, compacted: bool) -> R<Vec<Value>> {
        let page = s.rpc(
            "thread/turns/list",
            json!({
                "threadId":id, "itemsView":"full", "limit":20
            }),
        )?;
        let turns = page["data"].as_array().ok_or(HISTORY)?;
        require(
            page["nextCursor"].is_null() && turns.len() == pairs + usize::from(compacted),
            HISTORY,
        )?;
        let mut messages = Vec::new();
        let mut compactions = 0;
        for turn in turns.iter().rev() {
            require(
                turn["status"] == "completed" && turn["itemsBackwardsCursor"].is_null(),
                HISTORY,
            )?;
            for item in turn["items"].as_array().ok_or(HISTORY)? {
                let index = messages.len() / 2;
                match item["type"].as_str() {
                    Some("userMessage") => {
                        let input = item["content"].as_array().ok_or(HISTORY)?;
                        require(
                            messages.len() % 2 == 0
                                && input.len() == 1
                                && input[0]["type"] == "text"
                                && input[0]["text"] == self.prompt(index),
                            HISTORY,
                        )?;
                        messages.push(item["content"].clone());
                    }
                    Some("agentMessage") => {
                        let text = item["text"].as_str().ok_or(HISTORY)?;
                        // Ignore whitespace between JSON tokens only, preserving
                        // empty strings, case and whitespace inside each value.
                        let array = text
                            .find('[')
                            .zip(text.rfind(']'))
                            .and_then(|(first, last)| text.get(first..=last))
                            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
                        require(
                            messages.len() % 2 == 1
                                && text.contains(&self.first)
                                && (index == 0 || text.contains(&self.second))
                                && array.as_ref().is_some_and(|a| a.to_string() == ARRAY),
                            "Synthetic checkpoints or array were not recalled exactly.",
                        )?;
                        messages.push(item["text"].clone());
                    }
                    Some("contextCompaction") => {
                        require(messages.len() == 4, HISTORY)?;
                        compactions += 1;
                    }
                    Some("reasoning") => {}
                    _ => {
                        return Err(
                            "Unexpected tool or event in the synthetic no-tools conversation."
                                .into(),
                        )
                    }
                }
            }
        }
        require(
            messages.len() == pairs * 2 && compactions == usize::from(compacted),
            HISTORY,
        )?;
        Ok(messages)
    }

    fn rows(&self) -> R<Vec<Row>> {
        let db_path = fs::read_dir(rpc::home()?)
            .map_err(|_| INDEX)?
            .filter_map(|file| {
                let path = file.ok()?.path();
                let version = path
                    .file_name()?
                    .to_str()?
                    .strip_prefix("state_")?
                    .strip_suffix(".sqlite")?
                    .parse::<u64>()
                    .ok()?;
                Some((version, path))
            })
            .max_by_key(|(v, _)| *v)
            .ok_or(INDEX)?
            .1;
        let db = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| INDEX)?;
        let mut stmt = db.prepare(
            "SELECT id, archived, model_provider, model, reasoning_effort FROM threads WHERE cwd COLLATE NOCASE IN (?1,?2,?3,?4)"
        ).map_err(|_| INDEX)?;
        let canon = self.work.canonicalize().map_err(|_| SCOPE)?;
        let canon = canon.to_str().ok_or(SCOPE)?;
        let work = self.work.to_str().ok_or(SCOPE)?;
        let extended = format!(r"\\?\{work}");
        let paths = [work, canon, canon.trim_start_matches(r"\\?\"), &extended];
        let result = stmt
            .query_map(paths, |row| {
                Ok(Row {
                    id: row.get(0)?,
                    archived: row.get(1)?,
                    provider: row.get(2)?,
                    model: row.get(3)?,
                    effort: row.get(4)?,
                })
            })
            .map_err(|_| INDEX)?;
        result
            .collect::<rusqlite::Result<_>>()
            .map_err(|_| INDEX.into())
    }

    fn audit(&self, step: Stage) -> R<()> {
        let rows = self.rows()?;
        let count = if step >= Stage::Inbound {
            4
        } else if step >= Stage::Outbound {
            2
        } else {
            1
        };
        require(
            rows.len() == count,
            "Unexpected number of chats in this isolated run. Check inventory.",
        )?;
        let mut s = Server::connect()?;
        let mut parent: Option<String> = None;
        let mut previous = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let source = self.title.as_str();
        for (file, route, pairs, compacted, archived) in [
            ("source.id", GPT, 1, false, false),
            (
                "router.id",
                KIMI,
                if step >= Stage::Kimi { 2 } else { 1 },
                false,
                false,
            ),
            ("summary.id", KIMI, 2, true, true),
            (
                "return.id",
                GPT,
                if step >= Stage::Recall { 3 } else { 2 },
                true,
                false,
            ),
        ]
        .into_iter()
        .take(count)
        {
            let id = self.id(file)?;
            require(seen.insert(id.clone()), ROUTE)?;
            let row = rows.iter().find(|r| r.id == id).ok_or(INDEX)?;
            require(row.archived == archived && row.matches(route), ROUTE)?;
            let reply = s.rpc("thread/read", json!({"threadId":id,"includeTurns":false}))?;
            let thread = &reply["thread"];
            self.identity(thread, &id, parent.as_deref(), route)?;
            let title = thread["name"].as_str().ok_or(ROUTE)?;
            require(
                match file {
                    "source.id" => title == source,
                    "router.id" => title == format!("[OR] {source} · branch 1"),
                    "return.id" => title == format!("[GPT] {source} · branch 2"),
                    _ => title.starts_with("[OR] Temporary summary "),
                },
                ROUTE,
            )?;
            let current = self.history(&mut s, &id, pairs, compacted)?;
            require(current.starts_with(&previous), HISTORY)?;
            println!(
                "QA {file} {id} route and parent match, archived={archived}, {} messages match",
                current.len()
            );
            previous = current;
            parent = Some(id);
        }
        drop(s);
        let id = parent.ok_or(ROUTE)?;
        let checked = engine::inspect(&id)?;
        let dest = if step == Stage::Outbound || step == Stage::Kimi {
            KIMI
        } else {
            GPT
        };
        require(
            checked["ok"] == true
                && checked["id"] == id
                && checked["provider"] == dest.0
                && checked["busy"] == false,
            ROUTE,
        )
    }
}

struct Row {
    id: String,
    archived: bool,
    provider: String,
    model: Option<String>,
    effort: Option<String>,
}

impl Row {
    fn matches(&self, route: Route) -> bool {
        self.provider == route.0
            && self.model.as_deref() == Some(route.1)
            && self.effort.as_deref() == Some(route.2)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Seed,
    Outbound,
    Kimi,
    Inbound,
    Recall,
}

#[test]
#[ignore = "Live disposable GPT turn using the ChatGPT subscription"]
fn seed() -> R<()> {
    let run = Run::open("seed")?;
    let mut s = Server::connect()?;
    run.profile(&mut s)?;
    require(run.rows()?.is_empty(), SCOPE)?;
    let start = s.rpc("thread/start", json!({
        "cwd":run.work, "modelProvider":GPT.0, "model":GPT.1, "ephemeral":false,
        "config":{"model_reasoning_effort":GPT.2}, "approvalPolicy":"never", "sandbox":"read-only"
    }))?;
    let id = engine::chat_id(start["thread"]["id"].as_str().ok_or(ROUTE)?)?;
    run.validate_route(&start, &id, None, GPT)?;
    run.record("source.id", &id)?;
    println!("QA source {id}");
    run.submit(&mut s, &id, 0)?;
    s.rpc("thread/name/set", json!({"threadId":id,"name":run.title}))?;
    drop(s);
    run.audit(Stage::Seed)
}

#[test]
#[ignore = "Live native GPT to Kimi fork, no model prompt"]
fn outbound() -> R<()> {
    let run = Run::open("outbound")?;
    run.audit(Stage::Seed)?;
    run.switch(true)?;
    run.audit(Stage::Outbound)
}

#[test]
#[ignore = "One live Kimi reply billed to OpenRouter"]
fn kimi() -> R<()> {
    let run = Run::open("kimi")?;
    run.audit(Stage::Outbound)?;
    run.reply("router.id", "source.id", KIMI, 1)?;
    run.audit(Stage::Kimi)
}

#[test]
#[ignore = "Native return switch includes one OpenRouter summary on a temporary copy"]
fn inbound() -> R<()> {
    let run = Run::open("inbound")?;
    run.audit(Stage::Kimi)?;
    run.switch(false)?;
    run.audit(Stage::Inbound)
}

#[test]
#[ignore = "Live GPT recall turn using the ChatGPT subscription"]
fn recall() -> R<()> {
    let run = Run::open("recall")?;
    run.audit(Stage::Inbound)?;
    run.reply("return.id", "summary.id", GPT, 2)?;
    run.audit(Stage::Recall)
}

#[test]
#[ignore = "Read-only verification of the full disposable conversation"]
fn verify() -> R<()> {
    Run::open("verify")?.audit(Stage::Recall)
}

#[test]
#[ignore = "Read-only index of this specific test run for cleanup or partial failure"]
fn inventory() -> R<()> {
    let run = Run::open("inventory")?;
    for row in run.rows()? {
        let id = engine::chat_id(&row.id)?;
        println!(
            "QA {id} archived={} route_matches={}",
            row.archived,
            row.matches(GPT) || row.matches(KIMI)
        );
    }
    Ok(())
}
