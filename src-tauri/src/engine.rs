//! Native switching logic. All navigation belongs to the calling dock, which
//! receives a destination only after a second, independent server verifies it.
use crate::rpc::{self, Rpc, Server};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod catalog;
mod history;
#[cfg(test)]
mod tests;

use catalog::{models, select, Selection};
use history::{history, History};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "Check the selected chat, provider and model.";
const PROFILE: &str =
    "Check that the main profile uses native OpenAI and the configured OpenRouter endpoint.";
const ACCOUNT: &str = "Sign in with ChatGPT in the main profile before switching.";
const READ: &str = "Could not verify the saved chat in the main profile.";
const BUSY: &str = "Wait for the current response to finish.";
const CHANGED: &str = "The source chat changed. Review it again before switching.";
const VERIFY: &str =
    "The saved branch did not match the requested destination. Review the chats before retrying.";
const PARTIAL: &str = "Could not verify the new branch. Check the sidebar before retrying.";
const SUMMARY: &str =
    "The temporary summary could not be verified. Check the chats before retrying.";
const CLEANUP: &str = "The new chat was verified, but the final source or cleanup check failed. Review the chats before retrying.";

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Provider {
    OpenAI,
    OpenRouter,
}

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

pub fn chat_id(s: &str) -> Result<String> {
    let id = Uuid::parse_str(s).map_err(|_| INVALID)?.to_string();
    require(s.eq_ignore_ascii_case(&id), INVALID)?;
    Ok(id)
}

fn next_cursor(page: &Value, seen: &mut HashSet<String>) -> Result<Option<String>> {
    match &page["nextCursor"] {
        Value::Null => Ok(None),
        Value::String(cursor) if cursor.is_empty() => Ok(None),
        Value::String(cursor) if seen.insert(cursor.clone()) => Ok(Some(cursor.clone())),
        _ => Err("Codex returned an invalid or repeated page. Refresh and retry.".into()),
    }
}

#[derive(Deserialize)]
struct Profile {
    model_provider: Option<Provider>,
    openai_base_url: Option<String>,
    model_providers: Providers,
}

#[derive(Deserialize)]
struct Providers {
    openrouter: Gateway,
}

#[derive(Deserialize)]
struct Gateway {
    base_url: String,
    requires_openai_auth: Option<bool>,
}

impl Profile {
    fn load() -> Result<Self> {
        let config =
            std::fs::read_to_string(rpc::home()?.join("config.toml")).map_err(|_| PROFILE)?;
        toml::from_str(config.trim_start_matches('\u{feff}')).map_err(|_| PROFILE.into())
    }

    fn validate(&self) -> Result<()> {
        let gateway = &self.model_providers.openrouter;
        require(
            self.model_provider.unwrap_or(Provider::OpenAI) == Provider::OpenAI
                && self.openai_base_url.as_deref().unwrap_or("").is_empty()
                && gateway.base_url.trim_end_matches('/') == "https://openrouter.ai/api/v1"
                && !gateway.requires_openai_auth.unwrap_or(false),
            PROFILE,
        )
    }
}

fn check_config(s: &mut dyn Rpc, local: Profile, cwd: Option<&Path>) -> Result<()> {
    local.validate()?;
    let account = s
        .rpc("account/read", json!({"refreshToken":false}))
        .map_err(|_| ACCOUNT)?;
    require(account["account"]["type"] == "chatgpt", ACCOUNT)?;
    if let Some(cwd) = cwd {
        let mut result = s
            .rpc("config/read", json!({"cwd":cwd,"includeLayers":false}))
            .map_err(|_| PROFILE)?;
        let config = result.get_mut("config").ok_or(PROFILE)?.take();
        let effective: Profile = serde_json::from_value(config).map_err(|_| PROFILE)?;
        effective.validate()?;
    }
    Ok(())
}

pub fn catalog(provider: &str) -> Result<Value> {
    let provider = serde_json::from_value(json!(provider)).map_err(|_| INVALID)?;
    let mut server = Server::connect()?;
    check_config(&mut server, Profile::load()?, None)?;
    Ok(json!({"ok":true,"models":models(&mut server, provider)?}))
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    id: String,
    model_provider: Provider,
    cwd: PathBuf,
    forked_from_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    #[serde(flatten)]
    identity: Identity,
    name: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    #[serde(default)]
    ephemeral: bool,
    status: Status,
}

impl Thread {
    fn parse(mut reply: Value) -> Result<Self> {
        let thread = reply.get_mut("thread").ok_or(READ)?.take();
        let row: Self = serde_json::from_value(thread).map_err(|_| READ)?;
        let id = &row.identity.id;
        require(
            chat_id(id)? == *id && !row.identity.cwd.as_os_str().is_empty() && !row.ephemeral,
            READ,
        )?;
        Ok(row)
    }

    fn read(s: &mut dyn Rpc, id: &str) -> Result<Self> {
        let reply = s
            .rpc("thread/read", json!({"threadId":id,"includeTurns":false}))
            .map_err(|_| READ)?;
        let row = Self::parse(reply)?;
        require(row.identity.id == id, READ)?;
        Ok(row)
    }

    fn idle(&self) -> bool {
        matches!(self.status.kind.as_str(), "idle" | "notLoaded")
    }

    // Some releases expose the model and reasoning only on the fork/resume
    // envelope. Any additional read-back fields must agree with that envelope.
    fn check_model(&self, selected: &Selection) -> Result<()> {
        require(
            self.model
                .as_ref()
                .is_none_or(|model| model == &selected.model)
                && self
                    .reasoning_effort
                    .as_ref()
                    .is_none_or(|effort| selected.effort.is_empty() || effort == &selected.effort),
            VERIFY,
        )
    }
}

pub fn inspect(id: &str) -> Result<Value> {
    let id = chat_id(id)?;
    inspect_saved(&mut Server::connect()?, &id)
}

fn inspect_saved(s: &mut dyn Rpc, id: &str) -> Result<Value> {
    let row = Thread::read(s, id)?;
    let busy = if row.idle() {
        let page = s
            .rpc("thread/turns/list", json!({"threadId":id,"limit":1}))
            .map_err(|_| READ)?;
        page["data"]
            .as_array()
            .ok_or(READ)?
            .iter()
            .any(|turn| !history::finished(turn))
    } else {
        true
    };
    Ok(json!({
        "ok": true, "id": id, "title": row.name.unwrap_or_default(),
        "provider": row.identity.model_provider, "model": row.model.unwrap_or_default(),
        "effort": row.reasoning_effort.unwrap_or_default(), "busy": busy,
    }))
}

fn branch_name(name: Option<&str>, destination: Provider) -> String {
    let tag = match destination {
        Provider::OpenAI => "[GPT]",
        Provider::OpenRouter => "[OR]",
    };
    let normalized = name
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut title = normalized.as_str();
    while let Some(rest) = title
        .strip_prefix("[GPT]")
        .or_else(|| title.strip_prefix("[OR]"))
    {
        title = rest.trim_start();
    }
    let (base, count) = title
        .rsplit_once(" · branch ")
        .and_then(|(base, n)| Some((base, n.parse::<u64>().ok()?.checked_add(1)?)))
        .unwrap_or((title, 1));
    let base = if base.is_empty() { "Codex chat" } else { base };
    format!(
        "{tag} {} · branch {count}",
        base.chars().take(95).collect::<String>()
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    id: String,
    source: Provider,
    target: Provider,
    model: String,
    #[serde(default)]
    effort: String,
    #[serde(default)]
    compact_model: String,
    #[serde(default)]
    compact_effort: String,
}

/// A destination identity pinned at fork time, independent of later replies.
struct Branch {
    identity: Identity,
    title: String,
    selected: Selection,
}

impl Branch {
    fn check_saved(&self, s: &mut dyn Rpc) -> Result<()> {
        let saved = Thread::read(s, &self.identity.id)?;
        require(
            saved.idle()
                && saved.identity == self.identity
                && saved.name.as_deref() == Some(self.title.as_str()),
            VERIFY,
        )?;
        saved.check_model(&self.selected)
    }

    fn resume(&self, s: &mut dyn Rpc) -> Result<String> {
        let result = s
            .rpc(
                "thread/resume",
                json!({"threadId":self.identity.id,"excludeTurns":true}),
            )
            .map_err(|_| PARTIAL)?;
        // A matching route alone does not establish which chat was resumed.
        let (row, effort) = routed_thread(result, self.identity.model_provider, &self.selected)?;
        require(row.identity == self.identity && row.idle(), VERIFY)?;
        Ok(effort)
    }
}

fn routed_thread(
    reply: Value,
    provider: Provider,
    selected: &Selection,
) -> Result<(Thread, String)> {
    let effort = reply["reasoningEffort"].as_str().unwrap_or("").to_owned();
    require(
        reply
            .get("modelProvider")
            .is_none_or(|p| p == &json!(provider))
            && reply["model"].as_str() == Some(selected.model.as_str())
            && (selected.effort.is_empty() || effort == selected.effort),
        VERIFY,
    )?;
    let row = Thread::parse(reply)?;
    require(row.identity.model_provider == provider, VERIFY)?;
    row.check_model(selected)?;
    Ok((row, effort))
}

struct Source {
    thread: Thread,
    messages: History,
}

impl Source {
    fn load(s: &mut dyn Rpc, req: &Request) -> Result<Self> {
        let thread = Thread::read(s, &req.id)?;
        require(thread.idle(), BUSY)?;
        require(thread.identity.model_provider == req.source, CHANGED)?;
        let messages = history(s, &req.id)?;
        require(
            !messages.is_empty(),
            "Send a message before switching providers.",
        )?;
        Ok(Self { thread, messages })
    }

    fn verify(&self, s: &mut dyn Rpc) -> Result<()> {
        let id = &self.thread.identity.id;
        let row = Thread::read(s, id)?;
        require(
            row.idle()
                && row.identity == self.thread.identity
                && row.name == self.thread.name
                && history(s, id)? == self.messages,
            CHANGED,
        )
    }

    fn fork(
        &self,
        s: &mut dyn Rpc,
        parent: &Identity,
        provider: Provider,
        selected: Selection,
        title: String,
    ) -> Result<Branch> {
        let mut params = json!({
            "threadId": parent.id, "cwd": parent.cwd, "excludeTurns":true,
            "modelProvider": provider, "model": selected.model,
        });
        if !selected.effort.is_empty() {
            params["config"] = json!({"model_reasoning_effort":selected.effort});
        }
        let reply = s.rpc("thread/fork", params).map_err(|_| PARTIAL)?;
        let (child, _) = routed_thread(reply, provider, &selected)?;
        let id = &child.identity.id;
        require(
            id != &self.thread.identity.id
                && id != &parent.id
                && self.thread.identity.forked_from_id.as_ref() != Some(id)
                && child.identity.forked_from_id.as_ref() == Some(&parent.id)
                && child.identity.cwd == self.thread.identity.cwd,
            VERIFY,
        )?;
        // Confirm that the persisted ID belongs to this new branch before
        // issuing any write against it, including an otherwise benign rename.
        let persisted = Thread::read(s, id)?;
        require(
            persisted.idle() && persisted.identity == child.identity,
            VERIFY,
        )?;
        persisted.check_model(&selected)?;
        history::verify_copy(s, id, &self.messages)?;
        s.rpc("thread/name/set", json!({"threadId":id,"name":title}))
            .map_err(|_| PARTIAL)?;
        let branch = Branch {
            identity: child.identity,
            title,
            selected,
        };
        branch.check_saved(s)?;
        Ok(branch)
    }
}

pub fn perform(req: &Value, progress: &mut dyn FnMut(&str)) -> Result<Value> {
    switch_with(req, progress, Server::connect, Profile::load)
}

fn switch_with<S: Rpc>(
    req: &Value,
    progress: &mut dyn FnMut(&str),
    mut connect: impl FnMut() -> Result<S>,
    mut config: impl FnMut() -> Result<Profile>,
) -> Result<Value> {
    let mut req: Request = serde_json::from_value(req.clone()).map_err(|_| INVALID)?;
    req.id = chat_id(&req.id)?;
    require(req.source != req.target, INVALID)?;
    progress("Checking the source chat…");
    let mut server = connect()?;
    let source = Source::load(&mut server, &req)?;
    let cwd = &source.thread.identity.cwd;
    check_config(&mut server, config()?, Some(cwd))?;

    progress("Checking available models…");
    let destination = select(
        &models(&mut server, req.target)?,
        req.model,
        req.effort,
        false,
    )?;
    let compact = if req.source == Provider::OpenRouter {
        Some(select(
            &models(&mut server, Provider::OpenRouter)?,
            req.compact_model,
            req.compact_effort,
            true,
        )?)
    } else {
        None
    };

    // Model discovery can take time. Revalidate before creating any branch.
    check_config(&mut server, config()?, Some(cwd))?;
    source.verify(&mut server)?;
    let summary = if let Some(selection) = compact {
        progress("Preparing a separate copy for summarization…");
        let title = format!(
            "[OR] Temporary summary {:.8}",
            Uuid::new_v4().simple().to_string()
        );
        let stage = source.fork(
            &mut server,
            &source.thread.identity,
            Provider::OpenRouter,
            selection,
            title,
        )?;
        source.verify(&mut server)?;
        progress("Summarizing the temporary copy…");
        server
            .rpc(
                "thread/compact/start",
                json!({"threadId":stage.identity.id}),
            )
            .map_err(|_| SUMMARY)?;
        let done = server.wait_turn(&stage.identity.id).map_err(|_| SUMMARY)?;
        require(done["status"] == "completed", SUMMARY)?;
        history::verify_copy(&mut server, &stage.identity.id, &source.messages)?;
        check_config(&mut server, config()?, Some(cwd))?;
        stage.check_saved(&mut server)?;
        source.verify(&mut server)?;
        Some(stage)
    } else {
        None
    };

    progress("Creating the new chat…");
    let parent = summary
        .as_ref()
        .map_or(&source.thread.identity, |stage| &stage.identity);
    let branch = source.fork(
        &mut server,
        parent,
        req.target,
        destination,
        branch_name(source.thread.name.as_deref(), req.target),
    )?;
    source.verify(&mut server)?;
    drop(server);

    progress("Verifying the saved chat and its history…");
    let mut fresh = connect().map_err(|_| PARTIAL)?;
    let effort = branch.resume(&mut fresh)?;
    history::verify_copy(&mut fresh, &branch.identity.id, &source.messages)?;
    source.verify(&mut fresh).map_err(|_| CLEANUP)?;
    if let Some(stage) = &summary {
        require(
            history(&mut fresh, &stage.identity.id)? == source.messages,
            CLEANUP,
        )?;
        stage.check_saved(&mut fresh).map_err(|_| CLEANUP)?;
    }
    // A matching resume is insufficient. Verify persisted provider, ID, exact
    // parent, workspace, title and route in BOTH directions before cleanup.
    branch.check_saved(&mut fresh)?;
    if let Some(stage) = &summary {
        fresh
            .rpc("thread/archive", json!({"threadId":stage.identity.id}))
            .map_err(|_| CLEANUP)?;
    }
    Ok(json!({
        "ok": true, "id":branch.identity.id, "title":branch.title,
        "provider":req.target, "model":branch.selected.model, "effort":effort, "busy":false,
    }))
}
