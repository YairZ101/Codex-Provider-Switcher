//! Offline app-server doubles. No subprocess, profile, or model is used.
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

const A: &str = "00000000-0000-4000-8000-000000000001";
const B: &str = "00000000-0000-4000-8000-000000000002";
const C: &str = "00000000-0000-4000-8000-000000000003";
const D: &str = "00000000-0000-4000-8000-000000000004";
const URL: &str = "https://openrouter.ai/api/v1";

fn profile() -> Result<Profile> {
    Ok(toml::from_str(&format!(
        "[model_providers.openrouter]\nbase_url = '{URL}/'"
    ))
    .unwrap())
}

fn request(inbound: bool) -> Value {
    if inbound {
        json!({"source":"openrouter","target":"openai","id":A,
            "model":"gpt-test","effort":"low","compactModel":"vendor/summary","compactEffort":"high"})
    } else {
        json!({"source":"openai","target":"openrouter","id":A,
            "model":"vendor/main","effort":"high"})
    }
}

fn model(name: &str) -> Value {
    json!({"model":name, "displayName":name, "defaultReasoningEffort":"high",
        "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"},{"reasoningEffort":"low"}]})
}

fn messages(n: usize) -> Value {
    json!({"status":"completed","items":[
        {"type":"userMessage","content":[{"type":"text","text":format!("Ω {n}"),"metadata":{"a":1,"b":2}}]},
        {"type":"reasoning"},
        {"type":"agentMessage","text":"repeat"},
        {"type":"agentMessage","text":"repeat"}
    ]})
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    BadAccount,
    ChangedProfile,
    BusyDuringModels,
    LostDuplicate,
    WrongForkParent,
    Alias,
    OtherWorkspace,
    StoredForkParent,
    SummaryFailed,
    StageRenamed,
    DamagedSource,
    LostHistory,
    ResumeId,
    ResumeProvider,
    ResumeModel,
    ResumeEffort,
    FinalProvider,
    FinalWorkspace,
    FinalParent,
    FinalModel,
    FinalEffort,
    FinalTitle,
    ArchiveFailure,
}

struct State {
    rows: HashMap<String, Value>,
    turns: HashMap<String, Vec<Value>>,
    fault: Fault,
    opens: usize,
    configs: usize,
    events: Vec<(&'static str, String)>,
    forks: Vec<Value>,
}

impl State {
    fn new(inbound: bool, fault: Fault) -> Self {
        let row = json!({"id":A,"cwd":".","status":{"type":"notLoaded"},
            "name":"Test","modelProvider":request(inbound)["source"]});
        Self {
            rows: HashMap::from([(A.to_owned(), row)]),
            turns: HashMap::from([(A.to_owned(), vec![messages(1)])]),
            fault,
            opens: 0,
            configs: 0,
            events: vec![],
            forks: vec![],
        }
    }

    fn call(&mut self, method: &str, p: Value) -> Result<Value> {
        use Fault::*;
        let id = p["threadId"].as_str().unwrap_or_default();
        let reply = match method {
            "account/read" => {
                let kind = if self.fault == BadAccount {
                    "apiKey"
                } else {
                    "chatgpt"
                };
                json!({"account":{"type":kind}})
            }
            "config/read" => {
                self.configs += 1;
                let wrong = self.fault == ChangedProfile && self.configs > 1;
                json!({"config":{"model_providers":{"openrouter":{"base_url":URL,"requires_openai_auth":wrong}}}})
            }
            "model/list" => {
                if self.fault == BusyDuringModels {
                    self.rows.get_mut(A).unwrap()["status"]["type"] = json!("active");
                }
                if self.fault == LostDuplicate {
                    self.turns.get_mut(A).unwrap()[0]["items"]
                        .as_array_mut()
                        .unwrap()
                        .pop();
                }
                json!({"data":[model("gpt-test"),model("vendor/main"),model("vendor/summary"),{"model":"vendor/simple"}]})
            }
            "thread/read" => json!({"thread":self.rows[id]}),
            "thread/turns/list" => json!({"data":self.turns[id]}),
            "thread/name/set" => {
                assert_ne!(id, A);
                assert!(
                    self.fault != StoredForkParent,
                    "never rename an unrelated chat"
                );
                self.rows.get_mut(id).unwrap()["name"] = p["name"].clone();
                json!({})
            }
            "thread/fork" => {
                let child = if id == A { B } else { C };
                self.events.push(("fork", child.to_string()));
                self.forks.push(p.clone());
                let mut row = self.rows[id].clone();
                row["id"] = json!(if self.fault == Alias { A } else { child });
                row["forkedFromId"] = json!(if self.fault == WrongForkParent { D } else { id });
                if self.fault == OtherWorkspace {
                    row["cwd"] = json!("other");
                }
                row["modelProvider"] = p["modelProvider"].clone();
                row["model"] = p["model"].clone();
                row["reasoningEffort"] = p["config"]["model_reasoning_effort"].clone();
                self.rows.insert(child.to_string(), row.clone());
                if self.fault == StoredForkParent {
                    self.rows.get_mut(child).unwrap()["forkedFromId"] = json!(D);
                }
                self.turns.insert(child.to_string(), self.turns[id].clone());
                json!({"thread":row,"model":row["model"],"reasoningEffort":row["reasoningEffort"]})
            }
            "thread/compact/start" => {
                assert_eq!(id, B);
                self.events.push(("compact", id.to_owned()));
                json!({})
            }
            "thread/resume" => {
                assert_eq!(self.opens, 2, "Reopen must use a fresh server");
                self.events.push(("resume", id.to_owned()));
                let row = &self.rows[id];
                let mut r = json!({"thread":row,"model":row["model"],"reasoningEffort":row["reasoningEffort"]});
                let other = if row["modelProvider"] == "openai" {
                    "openrouter"
                } else {
                    "openai"
                };
                match self.fault {
                    ResumeId => r["thread"]["id"] = json!(D),
                    ResumeProvider => r["thread"]["modelProvider"] = json!(other),
                    ResumeModel => r["model"] = json!("wrong"),
                    ResumeEffort => r["reasoningEffort"] = json!("wrong"),
                    FinalProvider => self.rows.get_mut(id).unwrap()["modelProvider"] = json!(other),
                    FinalWorkspace => self.rows.get_mut(id).unwrap()["cwd"] = json!("wrong"),
                    FinalParent => self.rows.get_mut(id).unwrap()["forkedFromId"] = json!(D),
                    FinalTitle => self.rows.get_mut(id).unwrap()["name"] = json!("renamed"),
                    FinalModel => self.rows.get_mut(id).unwrap()["model"] = json!("other"),
                    FinalEffort => {
                        self.rows.get_mut(id).unwrap()["reasoningEffort"] = json!("other")
                    }
                    DamagedSource => self.turns.get_mut(A).unwrap().clear(),
                    StageRenamed => {
                        let before = self.rows[B]["name"].as_str().unwrap();
                        // Another valid-looking temporary name must still fail.
                        let suffix = if before.ends_with("00000000") {
                            "ffffffff"
                        } else {
                            "00000000"
                        };
                        self.rows.get_mut(B).unwrap()["name"] =
                            json!(format!("[OR] Temporary summary {suffix}"));
                    }
                    LostHistory => self.turns.get_mut(id).unwrap().clear(),
                    _ => {}
                }
                r
            }
            "thread/archive" => {
                assert_eq!(id, B);
                self.events.push(("archive", id.to_owned()));
                if self.fault == ArchiveFailure {
                    return Err("synthetic private data".into());
                }
                json!({})
            }
            _ => panic!("unexpected call {method}"),
        };
        Ok(reply)
    }
}

#[derive(Clone)]
struct Mock(Rc<RefCell<State>>);
impl Rpc for Mock {
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.0.borrow_mut().call(method, params)
    }
    fn wait_turn(&mut self, id: &str) -> Result<Value> {
        assert_eq!(id, B);
        let status = if self.0.borrow().fault == Fault::SummaryFailed {
            "failed"
        } else {
            "completed"
        };
        Ok(json!({"status":status}))
    }
}

fn run(input: Value, fault: Fault) -> (Result<Value>, State) {
    let mock = Mock(Rc::new(RefCell::new(State::new(
        input["source"] == "openrouter",
        fault,
    ))));
    let result = switch_with(
        &input,
        &mut |_| {},
        || {
            mock.0.borrow_mut().opens += 1;
            Ok(mock.clone())
        },
        profile,
    );
    let state = Rc::try_unwrap(mock.0).ok().unwrap().into_inner();
    (result, state)
}

#[test]
fn outbound_preserves_source_and_never_compacts() {
    let (result, state) = run(request(false), Fault::None);
    let r = result.unwrap();
    assert_eq!(r["provider"], "openrouter");
    assert_eq!(r["id"], B);
    assert_eq!(r["model"], "vendor/main");
    assert_eq!(state.turns[A], vec![messages(1)]);
    assert_eq!(state.turns[A], state.turns[B]);
    assert_eq!(state.events, vec![("fork", B.into()), ("resume", B.into())]);
}

#[test]
fn inbound_only_compacts_and_archives_the_verified_copy() {
    let (result, state) = run(request(true), Fault::None);
    let r = result.unwrap();
    assert_eq!(r["provider"], "openai");
    assert_eq!(r["id"], C);
    assert_eq!(state.rows[B]["model"], "vendor/summary");
    assert_eq!(state.rows[C]["model"], "gpt-test");
    assert_eq!(state.rows[C]["reasoningEffort"], "low");
    assert_eq!(state.turns[A], state.turns[C]);
    assert_eq!(
        state.events,
        vec![
            ("fork", B.into()),
            ("compact", B.into()),
            ("fork", C.into()),
            ("resume", C.into()),
            ("archive", B.into())
        ]
    );
}

#[test]
fn no_effort_model_omits_override() {
    let mut req = request(false);
    req["model"] = json!("vendor/simple");
    req["effort"] = json!("");
    let (result, state) = run(req, Fault::None);
    assert!(result.is_ok());
    assert!(state.forks[0].get("config").is_none());
}

#[test]
fn invalid_options_never_fork() {
    for (field, value) in [
        ("model", "missing"),
        ("effort", "invalid"),
        ("compactModel", "missing"),
        ("compactEffort", "invalid"),
        ("target", "openrouter"),
        ("target", "other"),
        ("id", "bad"),
    ] {
        let mut req = request(true);
        req[field] = json!(value);
        let (result, state) = run(req, Fault::None);
        assert!(result.is_err());
        assert!(state.events.is_empty());
    }
}

fn refused(inbound: bool, fault: Fault) -> State {
    let (result, state) = run(request(inbound), fault);
    assert!(!result.unwrap_err().contains("synthetic private data"));
    assert!(!state.events.iter().any(|e| e.0 == "archive"));
    state
}

macro_rules! rejects_in_both_directions {
    ($($name:ident => $fault:ident),* $(,)?) => {$(
        #[test]
        fn $name() {
            for inbound in [true,false] { refused(inbound, Fault::$fault); }
        }
    )*}
}

rejects_in_both_directions! {
    rejects_wrong_parent_at_fork => WrongForkParent,
    rejects_different_stored_parent_before_rename => StoredForkParent,
    rejects_source_alias => Alias,
    rejects_changed_workspace_at_fork => OtherWorkspace,
    rejects_wrong_provider_on_resume => ResumeProvider,
    rejects_wrong_model_on_resume => ResumeModel,
    rejects_wrong_effort_on_resume => ResumeEffort,
    rejects_changed_parent_on_final_read => FinalParent,
    rejects_changed_workspace_on_final_read => FinalWorkspace,
    rejects_changed_title_on_final_read => FinalTitle,
    rejects_changed_model_on_final_read => FinalModel,
    rejects_changed_effort_on_final_read => FinalEffort,
    rejects_damaged_source => DamagedSource,
    rejects_history_loss_on_resume => LostHistory,
}

#[test]
fn outbound_rejects_mismatched_resume_id() {
    assert_eq!(
        refused(false, Fault::ResumeId).events.last().unwrap().0,
        "resume"
    );
}
#[test]
fn inbound_rejects_mismatched_resume_id_before_cleanup() {
    assert_eq!(
        refused(true, Fault::ResumeId).events.last().unwrap().0,
        "resume"
    );
}
#[test]
fn outbound_rejects_saved_provider_change_after_matching_resume() {
    assert_eq!(
        refused(false, Fault::FinalProvider)
            .events
            .last()
            .unwrap()
            .0,
        "resume"
    );
}
#[test]
fn inbound_rejects_saved_provider_change_before_cleanup() {
    assert_eq!(
        refused(true, Fault::FinalProvider).events.last().unwrap().0,
        "resume"
    );
}
#[test]
fn account_config_busy_and_message_changes_abort_before_creation() {
    for fault in [
        Fault::BadAccount,
        Fault::ChangedProfile,
        Fault::BusyDuringModels,
        Fault::LostDuplicate,
    ] {
        assert!(refused(false, fault).events.is_empty());
    }
}
#[test]
fn failed_summary_keeps_both_chats_without_creating_a_destination() {
    assert_eq!(
        refused(true, Fault::SummaryFailed).events,
        vec![("fork", B.into()), ("compact", B.into())]
    );
}
#[test]
fn renamed_temporary_copy_is_preserved() {
    assert_eq!(
        refused(true, Fault::StageRenamed).events.last().unwrap().0,
        "resume"
    );
}
#[test]
fn failed_archive_is_not_replayed_or_reported_as_success() {
    let (result, state) = run(request(true), Fault::ArchiveFailure);
    assert_eq!(result.unwrap_err(), CLEANUP);
    assert_eq!(state.events.iter().filter(|e| e.0 == "archive").count(), 1);
}

#[test]
fn inspection_uses_read_and_turns_without_resuming() {
    let mut mock = Mock(Rc::new(RefCell::new(State::new(false, Fault::None))));
    mock.0.borrow_mut().turns.get_mut(A).unwrap()[0]["status"] = json!("inProgress");
    let r = inspect_saved(&mut mock, A).unwrap();
    assert_eq!(r["busy"], true);
    assert_eq!(r["title"], "Test");
    assert!(mock.0.borrow().events.is_empty());
}

#[test]
fn canonical_ids_and_branch_titles() {
    assert_eq!(chat_id(A).unwrap(), A);
    for id in [
        "",
        &format!("codex://threads/{A}"),
        &format!(" {A}"),
        &A.replace('-', ""),
        &format!("{A}/"),
    ] {
        assert!(chat_id(id).is_err());
    }
    assert_eq!(
        branch_name(None, Provider::OpenRouter),
        "[OR] Codex chat · branch 1"
    );
    assert_eq!(
        branch_name(Some(" [OR] [GPT] Ω    · branch 8"), Provider::OpenAI),
        "[GPT] Ω · branch 9"
    );
}

struct Pages(VecDeque<Value>);
impl Rpc for Pages {
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        assert!(matches!(method, "thread/turns/list" | "model/list"));
        if method == "thread/turns/list" {
            assert_eq!(params["itemsView"], "full");
            assert_eq!(params["limit"], 20);
        }
        let page = self.0.pop_front().unwrap();
        if page.is_null() {
            return Err("transient failure".into());
        }
        Ok(page)
    }
    fn wait_turn(&mut self, _: &str) -> Result<Value> {
        unreachable!()
    }
}

#[test]
fn catalog_retries_transient_reads_and_filters_provider_and_hidden_rows() {
    let mut s = Pages(VecDeque::from([
        Value::Null,
        json!({"data":[model("gpt-local"),model("test/one")],"nextCursor":"p"}),
        json!({"data":[model("test/one"),{"model":"test/two"},{"model":"test/hidden","hidden":true}]}),
    ]));
    let rows = models(&mut s, Provider::OpenRouter).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "test/one");
    assert_eq!(rows[0].efforts, ["low", "high"]);
    assert_eq!(rows[1].default_effort, "");
    assert_eq!(
        select(&rows, "test/one".into(), "".into(), false)
            .unwrap()
            .effort,
        "high"
    );
    assert!(select(&rows, "test/two".into(), "high".into(), false).is_err());
}

#[test]
fn native_model_fallback_never_appears_in_router() {
    let page = json!({"data":[model("gpt-test")]});
    let mut s = Pages(VecDeque::from([page.clone(), page]));
    assert!(models(&mut s, Provider::OpenRouter).is_err());
}

#[test]
fn detects_repeated_cursors_for_history_and_catalog() {
    let page = json!({"data":[],"nextCursor":"repeated"});
    for is_catalog in [false, true] {
        let mut s = Pages(VecDeque::from([page.clone(), page.clone()]));
        if is_catalog {
            assert!(models(&mut s, Provider::OpenAI).is_err());
        } else {
            assert!(history(&mut s, A).is_err());
        }
    }
}

fn digest(rows: &[Value]) -> Result<History> {
    let newest = rows.iter().rev().collect::<Vec<_>>();
    let pages = newest
        .chunks(20)
        .enumerate()
        .map(|(i, chunk)| {
            let next = ((i + 1) * 20 < rows.len()).then(|| format!("page-{}", i + 1));
            json!({"data":chunk,"nextCursor":next})
        })
        .collect();
    history(&mut Pages(pages), A)
}

#[test]
fn forty_five_turns_three_pages_keep_message_order_and_duplicates() {
    let rows = (0..45).map(messages).collect::<Vec<_>>();
    let actual = digest(&rows).unwrap();
    assert_eq!(actual.len(), 135);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(actual[i * 3 + 1], actual[i * 3 + 2]);
        assert_eq!(
            &actual[i * 3..i * 3 + 3],
            digest(std::slice::from_ref(row)).unwrap()
        );
    }
    for i in [4, 24] {
        let mut copy = rows.clone();
        copy.swap(i, i + 1);
        assert_ne!(digest(&copy).unwrap(), actual);
        copy.remove(i);
        assert_ne!(digest(&copy).unwrap(), actual);
    }
}

#[test]
fn empty_user_content_and_agent_text_preserve_message_type_and_order() {
    let mut row = messages(0);
    row["items"][0]["content"] = json!([]);
    row["items"][2]["text"] = json!("");
    row["items"][3]["text"] = json!("");
    let before = digest(&[row.clone()]).unwrap();
    assert_eq!(before.len(), 3);
    assert_ne!(before[0], before[1]);
    assert_eq!(before[1], before[2]);
    row["items"].as_array_mut().unwrap().swap(0, 2);
    assert_ne!(before, digest(&[row]).unwrap());
}

#[test]
fn unicode_changes_count_but_json_key_order_does_not() {
    let mut row = messages(0);
    row["items"][0]["content"][0]["text"] = json!("é");
    let before = digest(&[row.clone()]).unwrap();
    row["items"][0]["content"][0]["metadata"] = json!({"b":2,"a":1});
    assert_eq!(before, digest(&[row.clone()]).unwrap());
    row["items"][0]["content"][0]["text"] = json!("e\u{301}");
    assert_ne!(before, digest(&[row]).unwrap());
}

#[test]
fn incomplete_or_active_turns_fail_closed() {
    for row in [
        json!({"status":"inProgress","items":[]}),
        json!({"status":"completed","items":[],"itemsBackwardsCursor":"more"}),
        json!({"status":"completed","items":[{"type":"agentMessage"}]}),
        json!({"status":"completed","items":[{"type":"userMessage"}]}),
        json!({"status":"completed"}),
    ] {
        assert!(digest(&[row]).is_err());
    }
}

#[test]
fn unexpected_provider_overrides_fail_closed() {
    let mut local = profile().unwrap();
    assert!(local.validate().is_ok());
    local.model_provider = Some(Provider::OpenRouter);
    assert!(local.validate().is_err());
    local.model_provider = Some(Provider::OpenAI);
    local.openai_base_url = Some("https://example.invalid".into());
    assert!(local.validate().is_err());
    local.openai_base_url = None;
    local
        .model_providers
        .openrouter
        .base_url
        .push_str("different");
    assert!(local.validate().is_err());
}

#[test]
fn malformed_thread_and_history_replies_return_fixed_errors() {
    for bad in [
        json!("untrusted information"),
        json!([]),
        json!(false),
        json!({"thread":{}}),
    ] {
        assert!(matches!(Thread::parse(bad.clone()),Err(e) if e==READ));
        assert_eq!(
            history(&mut Pages(VecDeque::from([bad])), A).unwrap_err(),
            READ
        );
    }
}

#[test]
fn identity_is_required_even_with_a_matching_provider_and_title() {
    let mut mock = Mock(Rc::new(RefCell::new(State::new(true, Fault::None))));
    mock.0.borrow_mut().rows.get_mut(A).unwrap()["id"] = json!(D);
    assert!(inspect_saved(&mut mock, A).is_err());
    assert!(mock.0.borrow().events.is_empty());
}

#[test]
fn saved_chats_only() {
    let mut mock = Mock(Rc::new(RefCell::new(State::new(false, Fault::None))));
    mock.0.borrow_mut().rows.get_mut(A).unwrap()["ephemeral"] = json!(true);
    assert!(inspect_saved(&mut mock, A).is_err());
}

#[test]
fn visible_refusal_text_survives_an_interrupted_or_failed_turn() {
    let mut row = messages(2);
    row["status"] = json!("interrupted");
    row["items"][2]["text"] = json!("Unable to help.");
    let original = digest(&[row.clone()]).unwrap();
    row["status"] = json!("failed");
    assert_eq!(original, digest(&[row.clone()]).unwrap());
    row["items"][2]["text"] = json!("");
    assert_ne!(original, digest(&[row]).unwrap());
}

#[test]
fn a_catalog_transport_failure_discards_partial_rows() {
    let mut rows = Pages(VecDeque::from([
        json!({"data":[model("test/one")],"nextCursor":"p"}),
        Value::Null,
        json!({"data":[model("test/two")]}),
    ]));
    let found = models(&mut rows, Provider::OpenRouter).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "test/two");
}
