//! Native Tauri command boundary. Chat operations run on a blocking worker.
//! Only the rail controller can invoke it. No provider credentials cross this IPC.
use crate::{
    engine, metadata,
    protocol::{prepare, Action},
    target::{self, View},
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{menu::MenuItem, AppHandle, Manager, WebviewWindow};

pub struct ExitItem(pub MenuItem<tauri::Wry>);

// Tray exit, explicit chat identification and switches compete for the same slot.
// The worker owns the slot until verification finishes, even if its caller disconnects.
static RESERVED: AtomicBool = AtomicBool::new(false);

fn reserve() -> bool {
    RESERVED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

pub fn exit_if_idle(app: &AppHandle) {
    if reserve() {
        app.exit(0);
    }
}

struct ChatGuard {
    app: AppHandle,
    verifying: bool,
}

impl ChatGuard {
    fn acquire(app: &AppHandle) -> Option<Self> {
        if !reserve() {
            return None;
        }
        let guard = Self {
            app: app.clone(),
            verifying: false,
        };
        guard.enable_exit(false);
        Some(guard)
    }

    fn enable_exit(&self, enabled: bool) {
        if let Some(item) = self.app.try_state::<ExitItem>() {
            let _ = item.inner().0.set_enabled(enabled);
        }
    }

    #[cfg(windows)]
    fn hide_for_verification(&mut self, host: crate::foreground::Window) -> bool {
        // Focus may have changed during the query. Do not steal it back.
        // Suppress normal reveal paths before dispatching the native hide.
        self.verifying = crate::gate(&self.app, |v, target| {
            if target != crate::Target::Codex || !v.permits(target) {
                return false;
            }
            v.set_verifying(true);
            true
        });
        if !self.verifying {
            return false;
        }
        let app = self.app.clone();
        let (send, ack) = std::sync::mpsc::channel();
        let scheduled = self.app.run_on_main_thread(move || {
            crate::reconcile(&app);
            let hidden = ["rail", "flyout"].into_iter().all(|label| {
                app.get_webview_window(label)
                    .is_some_and(|w| matches!(w.is_visible(), Ok(false)))
            });
            // Ordinary target() rejects hidden windows. Here we specifically
            // need to verify the original Codex host survived the focus handoff.
            let state = app.state::<std::sync::Mutex<crate::MonitorState>>();
            let same_host = state.lock().is_ok_and(|mut m| {
                !m.visibility.paused()
                    && m.foreground.read() == crate::Target::Codex
                    && m.foreground.codex_window() == Some(host)
            });
            let _ = send.send(hidden && same_host);
        });
        scheduled.is_ok()
            && ack
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap_or(false)
    }

    fn restore(&mut self) {
        if self.verifying {
            self.verifying = false;
            crate::gate(&self.app, |v, _| v.set_verifying(false));
            let app = self.app.clone();
            let _ = self.app.run_on_main_thread(move || crate::reconcile(&app));
        }
    }
}

impl Drop for ChatGuard {
    fn drop(&mut self) {
        self.restore();
        self.enable_exit(true);
        RESERVED.store(false, Ordering::Release);
    }
}

fn failure(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

fn unavailable() -> Value {
    json!({ "ok": false, "hidden": true, "error": "Bring the main Codex window to the foreground." })
}

#[cfg(windows)]
fn target(window: &WebviewWindow) -> Option<crate::foreground::Window> {
    if !window.is_visible().ok()? {
        return None;
    }
    let monitor = window.state::<std::sync::Mutex<crate::MonitorState>>();
    let mut monitor = monitor.lock().ok()?;
    let front = monitor.foreground.read();
    if !monitor.visibility.permits(front) {
        return None;
    }
    monitor.foreground.codex_window()
}

#[tauri::command]
pub async fn engine(window: WebviewWindow, mut request: Value) -> Value {
    if window.label() != "rail" {
        return failure("Only the dock controller can contact the switching engine.");
    }
    let Some(action) = prepare(&mut request) else {
        return failure("Unknown engine request.");
    };
    #[cfg(not(windows))]
    return failure("The switching engine requires Windows.");

    #[cfg(windows)]
    {
        let guard = if action.verifies_chat() {
            match ChatGuard::acquire(window.app_handle()) {
                Some(guard) => Some(guard),
                None => return failure("A chat check or provider switch is already in progress."),
            }
        } else {
            None
        };
        // Capture the active target now. If the user changes windows while the
        // worker is queued we must not silently retarget to a different chat.
        let host = if action == Action::Status || action.verifies_chat() {
            let Some(host) = target(&window) else {
                return unavailable();
            };
            Some(host)
        } else {
            None
        };
        tauri::async_runtime::spawn_blocking(move || {
            let mut guard = guard;
            if let Some(host) = host {
                if action == Action::Status {
                    return status(&window, host);
                }
                if target(&window) != Some(host) {
                    return unavailable();
                }
                if !host.return_focus() {
                    return failure("Could not return focus to Codex. Check the active chat.");
                }
            }
            let mut run = || -> Result<Value, String> {
                match action {
                    Action::Preferences => metadata::preferences(),
                    Action::Catalog => {
                        engine::catalog(request["provider"].as_str().ok_or(CHANGED)?)
                    }
                    Action::Status => unreachable!(),
                    Action::Identify | Action::Switch => {
                        let host = host.ok_or(CHANGED)?;
                        let guard = guard.as_mut().ok_or(CHANGED)?;
                        let mut progress = |message: &str| {
                            use tauri::Emitter;
                            let _ = window.emit_to("rail", "engine-progress", message);
                        };
                        let mut capture = || {
                            if !guard.hide_for_verification(host) {
                                guard.restore();
                                return Err(
                                    "Keep Codex in front while opening the Copy menu.".into()
                                );
                            }
                            let result = target::capture(host.handle());
                            guard.restore();
                            result
                        };
                        submit(&request, action, host.handle(), &mut capture, &mut progress)
                    }
                }
            };
            run().unwrap_or_else(|message| failure(&message))
        })
        .await
        .unwrap_or_else(|_| failure("The engine worker stopped. Check Codex before trying again."))
    }
}

const CHANGED: &str = "The selected chat or provider changed. Select the intended idle chat again.";

fn status(window: &WebviewWindow, host: crate::foreground::Window) -> Value {
    if target(window) != Some(host) {
        return unavailable();
    }
    let result = match target::inspect(host.handle()) {
        Ok(view) => match metadata::hint(&view) {
            Some(h) => {
                json!({"ok":true,"id":h.id,"provider":h.provider,"model":h.model,"effort":h.effort,"busy":view.busy,"draft":view.draft})
            }
            None => {
                json!({"ok":false,"canIdentify":true,"busy":view.busy,"draft":view.draft,"error":"Check this chat to identify its provider."})
            }
        },
        Err(message) => failure(&message),
    };
    if target(window) != Some(host) {
        return unavailable();
    }
    result
}

fn idle(hwnd: isize) -> Result<View, String> {
    if !target::active(hwnd) {
        return Err(CHANGED.into());
    }
    let view = target::inspect(hwnd)?;
    if view.busy {
        return Err("Wait for the current response to finish.".into());
    }
    if view.draft {
        return Err("Send or clear drafts and attachments before switching.".into());
    }
    if !target::active(hwnd) || view.title.trim().is_empty() {
        return Err(CHANGED.into());
    }
    Ok(view)
}

fn manual_id(req: &Value) -> Result<Option<String>, String> {
    let Some(raw) = req.get("manualLink") else {
        return Ok(None);
    };
    let invalid = "Use the local link from Copy deeplink in Codex.";
    let bare = raw
        .as_str()
        .and_then(|s| s.strip_prefix("codex://threads/"))
        .ok_or(invalid)?;
    let id = engine::chat_id(bare.strip_suffix('/').unwrap_or(bare)).map_err(|_| invalid)?;
    if id == uuid::Uuid::nil().to_string() {
        return Err(invalid.into());
    }
    Ok(Some(id))
}

fn selected(
    view: &View,
    hint: Option<&metadata::Hint>,
    id: &str,
    provider: &str,
    identified: bool,
) -> bool {
    if view.busy || view.draft || view.id.as_deref().is_some_and(|doc| doc != id) {
        return false;
    }
    match hint {
        Some(h) => h.id == id && h.provider == provider,
        None => identified,
    }
}

fn compatible(source: &View, current: &View, id: &str) -> bool {
    source.title == current.title
        && !current.busy
        && !current.draft
        && current.id.as_deref().is_none_or(|x| x == id)
        && source
            .id
            .as_deref()
            .is_none_or(|x| x == id && current.id.is_some())
}

// Manual and automatic paths both inspect the exact chat again on confirmation.
// A failed capture never reaches perform(). No automatic retry after mutation.
fn submit(
    request: &Value,
    action: Action,
    hwnd: isize,
    capture: &mut dyn FnMut() -> Result<String, String>,
    progress: &mut dyn FnMut(&str),
) -> Result<Value, String> {
    let view = idle(hwnd)?;
    let manual = manual_id(request)?;
    let expected = if action == Action::Switch {
        let id = engine::chat_id(request["id"].as_str().ok_or(CHANGED)?)?;
        let source = request["source"].as_str().ok_or(CHANGED)?;
        let identified = request["identified"] == true;
        if manual
            .as_ref()
            .is_some_and(|link| !identified || link != &id)
            || !selected(
                &view,
                metadata::hint(&view).as_ref(),
                &id,
                source,
                identified,
            )
        {
            return Err(CHANGED.into());
        }
        Some(id)
    } else {
        None
    };
    progress("Verifying the selected chat…");
    let id = match manual.as_ref().or(view.id.as_ref()) {
        Some(value) => engine::chat_id(value)?,
        None => {
            progress("Opening the Copy menu…");
            let result = capture();
            progress("Checking the saved chat…");
            match result {
                Ok(id) => engine::chat_id(&id)?,
                Err(message) => {
                    let current = idle(hwnd)?;
                    if current.title != view.title || current.id != view.id {
                        return Err(CHANGED.into());
                    }
                    return Ok(json!({"ok":false,"linkRequired":true,"error":message}));
                }
            }
        }
    };
    if expected.as_ref().is_some_and(|v| v != &id) {
        return Err(CHANGED.into());
    }
    let mut info = engine::inspect(&id)?;
    metadata::complete(&mut info);
    if info["ok"] != true || info["busy"] != false || info["id"] != id {
        return Err(CHANGED.into());
    }
    let provider = info["provider"].as_str().ok_or(CHANGED)?;
    let verify = || -> Result<(), String> {
        let current = idle(hwnd)?;
        let hint = metadata::hint(&current);
        if !compatible(&view, &current, &id)
            || !selected(&current, hint.as_ref(), &id, provider, true)
        {
            return Err(CHANGED.into());
        }
        if info["title"] != view.title && (manual.is_some() || info["title"] != "") {
            return Err(CHANGED.into());
        }
        if !target::active(hwnd) {
            return Err(CHANGED.into());
        }
        Ok(())
    };
    verify()?;
    if action == Action::Identify {
        let mut result = json!({"ok":true,"id":id,"provider":provider,"model":info["model"],"effort":info["effort"],"busy":false,"draft":false});
        if manual.is_some() {
            result["manual"] = json!(true);
            result["sourceTitle"] = json!(view.title.chars().take(150).collect::<String>())
        }
        return Ok(result);
    }
    if request["source"] != provider {
        return Err(CHANGED.into());
    }
    let mut result = engine::perform(request, progress)?;
    let branch = engine::chat_id(result["id"].as_str().ok_or(CHANGED)?)?;
    if branch == id
        || result["provider"] != request["target"]
        || result["model"] != request["model"]
        || result["ok"] != true
        || result["busy"] != false
        || (request["effort"] != "" && result["effort"] != request["effort"])
    {
        return Err("The branch could not be verified. Check the sidebar before retrying.".into());
    }
    // A verified branch survives a focus change. Do not steal focus or retry.
    result["opened"] = json!(verify().is_ok() && open_branch(&branch));
    Ok(result)
}

fn open_branch(id: &str) -> bool {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let uri: Vec<u16> = format!("codex://threads/{id}\0").encode_utf16().collect();
    // SAFETY: URI is built only from the verified canonical UUID. No shell command.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            uri.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "00000000-0000-4000-8000-000000000001";
    const B: &str = "00000000-0000-4000-8000-000000000002";
    fn view() -> View {
        View {
            title: "chat".into(),
            id: Some(A.into()),
            busy: false,
            draft: false,
        }
    }
    #[test]
    fn only_full_local_links() {
        for value in [
            json!(A),
            json!(null),
            json!(format!("https://example.org/{A}")),
            json!(format!("codex://threads/{A}?x")),
            json!(format!("codex://threads/{A}//")),
            json!(false),
        ] {
            assert!(manual_id(&json!({"manualLink":value})).is_err())
        }
        assert_eq!(
            manual_id(&json!({"manualLink":format!("codex://threads/{A}/")}))
                .unwrap()
                .as_deref(),
            Some(A)
        )
    }
    #[test]
    fn same_title_wrong_document_is_rejected() {
        let mut other = view();
        other.id = Some(B.into());
        assert!(!compatible(&view(), &other, A));
        assert!(!selected(&other, None, A, "openai", true));
        other.id = None;
        assert!(!compatible(&view(), &other, A));
        assert!(!selected(&other, None, A, "openai", false))
    }
    #[test]
    fn explicit_id_cannot_override_conflicting_hint() {
        let hint = metadata::Hint {
            id: B.into(),
            provider: "openai".into(),
            model: String::new(),
            effort: String::new(),
        };
        assert!(!selected(&view(), Some(&hint), A, "openai", true));
    }
    #[test]
    fn draft_busy_title_and_document_must_stay_stable() {
        let v = view();
        for changed in [
            View {
                busy: true,
                ..view()
            },
            View {
                draft: true,
                ..view()
            },
            View {
                title: "changed".into(),
                ..view()
            },
        ] {
            assert!(!compatible(&v, &changed, A));
        }
        assert!(compatible(&v, &v, A));
    }
}
