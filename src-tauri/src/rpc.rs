//! A short-lived, profile-bound app-server connection. Never log JSON payloads.
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
    System::Threading::CREATE_NO_WINDOW,
};

const CLOSED: &str = "The Codex app server stopped responding. Check the sidebar before retrying.";
const PROFILE: &str = "Codex did not confirm the main profile. Check the active installation.";
const MISSING: &str = "Could not find the installed Codex desktop app.";
const TIMEOUT: &str = "Codex timed out. Check the sidebar before retrying.";
const REROUTE: &str = "Codex reported a model change. Review the chat before continuing.";

pub trait Rpc {
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String>;
    fn wait_turn(&mut self, thread_id: &str) -> Result<Value, String>;
}

pub fn home() -> Result<PathBuf, String> {
    let path = PathBuf::from(env::var_os("USERPROFILE").ok_or(PROFILE)?).join(".codex");
    if path.is_absolute() && path.is_dir() {
        Ok(path)
    } else {
        Err(PROFILE.into())
    }
}

// Package registration, never a path supplied by the UI or a PATH search.
fn desktop_exe() -> Result<PathBuf, String> {
    let family: Vec<u16> = "OpenAI.Codex_2p2nqsd0c76g0\0".encode_utf16().collect();
    let mut count = 0;
    let mut len = 0;
    // SAFETY: size query, then caller-owned UTF-16 storage. The returned pointers
    // are valid only while the names buffer lives. Windows rechecks both sizes.
    unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
        );
        if count == 0 || count > 128 || len > 65536 || len == 0 {
            return Err(MISSING.into());
        }
        let mut names = vec![0u16; len as usize];
        let mut ptrs = vec![std::ptr::null_mut(); count as usize];
        if GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            ptrs.as_mut_ptr(),
            &mut len,
            names.as_mut_ptr(),
        ) != 0
        {
            return Err(MISSING.into());
        }
        let mut found = Vec::new();
        for name in ptrs
            .into_iter()
            .take(count as usize)
            .filter(|p| !p.is_null())
        {
            let mut buf = vec![0u16; 32768];
            let mut cap = buf.len() as u32;
            if GetPackagePathByFullName(name, &mut cap, buf.as_mut_ptr()) != 0 || cap < 2 {
                continue;
            }
            let location = PathBuf::from(String::from_utf16_lossy(&buf[..cap as usize - 1]));
            let version = location
                .file_name()
                .and_then(|x| x.to_str())
                .and_then(|s| s.split('_').nth(1))
                .map(|s| {
                    s.split('.')
                        .filter_map(|x| x.parse::<u32>().ok())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let exe = location.join(r"app\resources\codex.exe");
            if exe.is_absolute() && exe.is_file() {
                found.push((version, exe))
            }
        }
        found
            .into_iter()
            .max()
            .map(|(_, exe)| exe)
            .ok_or_else(|| MISSING.into())
    }
}

fn server_request(msg: &Value) -> Value {
    let id = &msg["id"];
    match msg["method"].as_str() {
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => {
            json!({"id":id,"result":{"decision":"decline"}})
        }
        _ => {
            json!({"id":id,"error":{"code":-32601,"message":"Interactive requests are disabled."}})
        }
    }
}
fn failure(err: &Value) -> String {
    let msg = err["message"].as_str().unwrap_or("").to_ascii_lowercase();
    for (needle, text) in [
        (
            "already",
            "The chat is already in use. Wait for it to be idle.",
        ),
        ("not found", "Codex could not find the saved chat or model."),
        (
            "rate limit",
            "The model provider is rate limiting requests.",
        ),
        (
            "context window",
            "The conversation exceeds the selected context window.",
        ),
        ("timeout", TIMEOUT),
        ("timed out", TIMEOUT),
        ("unauthorized", "Check the provider sign-in."),
        ("forbidden", "The provider denied this request."),
    ] {
        if msg.contains(needle) {
            return text.into();
        }
    }
    "Codex rejected the request. Review the chat before retrying.".into()
}
fn same_home(expected: &Path, answer: &Value) -> bool {
    let Some(path) = answer["codexHome"]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
    else {
        return false;
    };
    matches!((fs::canonicalize(expected),fs::canonicalize(path)),(Ok(a),Ok(b)) if a==b)
}

pub struct Server {
    child: Child,
    input: Option<ChildStdin>,
    inbox: Receiver<Value>,
    pending: Vec<Value>,
    serial: u64,
}

impl Server {
    pub fn connect() -> Result<Self, String> {
        let dir = home()?;
        let exe = desktop_exe()?;
        let cwd = env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned))
            .ok_or(MISSING)?;
        let mut command = Command::new(exe);
        for var in [
            "CODEX_THREAD_ID",
            "CODEX_SQLITE_HOME",
            "CODEX_ELECTRON_USER_DATA_PATH",
            "CODEX_CHROME_USER_DATA_DIR",
            "CODEX_SWITCH_EXE",
        ] {
            command.env_remove(var);
        }
        let mut child = command
            .current_dir(cwd)
            .env("CODEX_HOME", &dir)
            .args(["app-server", "--listen", "stdio://"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Could not start the Codex app server.")?;
        let input = child.stdin.take();
        let output = child.stdout.take().expect("piped output");
        let (tx, inbox) = mpsc::sync_channel(64);
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(m) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if (m.get("id").is_some()
                    || matches!(
                        m["method"].as_str(),
                        Some("turn/completed" | "model/rerouted")
                    ))
                    && tx.send(m).is_err()
                {
                    break;
                }
            }
        });
        let mut conn = Self {
            child,
            input,
            inbox,
            pending: Vec::new(),
            serial: 0,
        };
        let answer=conn.rpc("initialize",json!({"clientInfo":{"name":"codex_provider_switch","title":"Codex Provider Switcher","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}))?;
        if !same_home(&dir, &answer) {
            return Err(PROFILE.into());
        }
        conn.send(json!({"method":"initialized","params":{}}))?;
        Ok(conn)
    }
    fn send(&mut self, value: Value) -> Result<(), String> {
        let input = self.input.as_mut().ok_or(CLOSED)?;
        let mut bytes = serde_json::to_vec(&value).map_err(|_| CLOSED)?;
        bytes.push(b'\n');
        input
            .write_all(&bytes)
            .and_then(|_| input.flush())
            .map_err(|_| CLOSED.into())
    }
    fn receive(&mut self, deadline: Instant) -> Result<Option<Value>, String> {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or(TIMEOUT)?;
        let msg = self.inbox.recv_timeout(left).map_err(|err| match err {
            mpsc::RecvTimeoutError::Disconnected => CLOSED,
            _ => TIMEOUT,
        })?;
        if msg.get("method").is_none() {
            return Ok(Some(msg));
        }
        if msg.get("id").is_some() {
            self.send(server_request(&msg))?;
        } else if msg["method"] == "model/rerouted" {
            return Err(REROUTE.into());
        } else if self.pending.len() < 128 {
            self.pending.push(msg)
        } else {
            return Err(CLOSED.into());
        }
        Ok(None)
    }
}

impl Rpc for Server {
    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.serial += 1;
        let deadline = Instant::now() + Duration::from_secs(120);
        self.send(json!({"id":self.serial,"method":method,"params":params}))?;
        loop {
            if let Some(mut response) = self.receive(deadline)? {
                if response["id"] != self.serial {
                    continue;
                }
                if let Some(err) = response.get("error") {
                    return Err(failure(err));
                }
                return response
                    .get_mut("result")
                    .map(Value::take)
                    .ok_or_else(|| CLOSED.into());
            }
        }
    }
    fn wait_turn(&mut self, thread_id: &str) -> Result<Value, String> {
        let deadline = Instant::now() + Duration::from_secs(420);
        loop {
            if let Some(idx) = self.pending.iter().position(|event| {
                event["method"] == "turn/completed"
                    && event["params"]["threadId"] == thread_id
                    && event["params"]["turn"]["id"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
            }) {
                return Ok(self.pending.remove(idx)["params"]["turn"].take());
            }
            self.receive(deadline)?;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.input.take());
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Err(_) => break,
                _ => thread::sleep(Duration::from_millis(30)),
            }
        }
        // Only our own stdio worker can be terminated here.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_declines_or_reports_unsupported_requests() {
        for method in [
            "item/commandExecution/requestApproval",
            "item/fileChange/requestApproval",
        ] {
            assert_eq!(
                server_request(&json!({"id":"r","method":method})),
                json!({"id":"r","result":{"decision":"decline"}})
            )
        }
        assert_eq!(
            server_request(&json!({"id":1,"method":"other"}))["error"]["code"],
            -32601
        );
    }
    #[test]
    fn never_echoes_server_payloads() {
        for raw in [
            "unauthorized",
            "already",
            "rate limit",
            "timed out",
            "unknown",
        ] {
            let msg = failure(&json!({"message":format!("{raw} PRIVATE_CONTENT")}));
            assert!(!msg.contains("PRIVATE_CONTENT"));
        }
    }
    #[test]
    fn missing_profile_rejected() {
        assert!(!same_home(Path::new("."), &json!({})))
    }
    #[test]
    fn verify_desktop_registration() {
        assert!(desktop_exe().is_ok())
    }
}
