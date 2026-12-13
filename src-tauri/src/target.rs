//! Windows targeting. COM objects and clipboard handles stay on the calling
//! worker. The only process data cached are a PID, creation time and one bit.
mod automation;
mod clipboard;
mod menu;

use automation::Desktop;
use std::sync::Mutex;
use windows::{
    core::{BSTR, PCWSTR},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Wmi::{IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY},
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HWND},
    System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        GA_ROOT,
    },
};

type Checked<T> = Result<T, String>;
const MAIN: &str = "Select a saved chat in the main Codex window. Codex 2 is excluded.";
const CHANGED: &str =
    "The active chat, window or draft changed. Select the intended idle chat again.";
const FOCUS: &str = "Keep the main Codex window in front while checking the chat.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct View {
    pub title: String,
    pub busy: bool,
    pub draft: bool,
    /// Available only when Chromium exposes the selected document's local route.
    pub id: Option<String>,
}

impl View {
    fn verify(&self, id: &str) -> Checked<()> {
        if self.busy
            || self.draft
            || self.title.is_empty()
            || self.id.as_deref().is_some_and(|x| x != id)
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

struct Apartment(bool);

impl Apartment {
    fn enter() -> Checked<Self> {
        // A worker that already belongs to an STA can use UIA, but this call
        // does not acquire a COM reference and must not uninitialize the STA.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self(true))
        } else if hr.0 as u32 == 0x80010106 {
            // RPC_E_CHANGED_MODE
            Ok(Self(false))
        } else {
            Err("Windows accessibility is unavailable.".into())
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn pid(window: HWND) -> u32 {
    let mut result = 0;
    unsafe { GetWindowThreadProcessId(window, &mut result) };
    result
}

fn created(process_id: u32) -> Option<u64> {
    // SAFETY: handles are query-only, output slots have the declared sizes.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if handle.is_null() {
            return None;
        }
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
        CloseHandle(handle);
        (ok != 0).then_some((creation.dwHighDateTime as u64) << 32 | creation.dwLowDateTime as u64)
    }
}

// The query is restricted to the already verified Store app. Request only
// ProcessId so launch arguments never enter the switcher or its logs.
fn primary_process(id: u32) -> windows::core::Result<Option<bool>> {
    let filter = format!(
        "SELECT ProcessId FROM Win32_Process WHERE ProcessId = {id} \
         AND CommandLine IS NOT NULL AND CommandLine <> '' \
         AND NOT (CommandLine LIKE '%--user-data-dir%' OR CommandLine LIKE '%--type=%')"
    );
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let blank = BSTR::new();
        let service = locator.ConnectServer(
            &BSTR::from("ROOT\\CIMV2"),
            &blank,
            &blank,
            &blank,
            0,
            &blank,
            None,
        )?;
        // Set only this local WMI proxy, without altering COM security for
        // the rest of the running desktop shell.
        CoSetProxyBlanket(
            &service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let results = service.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(filter.as_str()),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let mut rows = [None];
        let mut count = 0;
        let status = results.Next(3000, &mut rows, &mut count);
        status.ok()?;
        // A timeout also returns a non-negative HRESULT. Only cache S_OK
        // (one result) or S_FALSE (the query finished with no match).
        Ok(match (status.0, count, rows[0].is_some()) {
            (0, 1, true) => Some(true),
            (1, 0, false) => Some(false),
            _ => None,
        })
    }
}

#[derive(Clone, Copy)]
struct Host {
    hwnd: HWND,
    process: u32,
    start: u64,
}

impl Host {
    fn main(hwnd: isize) -> Checked<Self> {
        static PRIMARY: Mutex<Option<(u32, u64, bool)>> = Mutex::new(None);
        let hwnd = hwnd as HWND;
        let process = pid(hwnd);
        if hwnd.is_null() || process == 0 || !crate::foreground::codex_process(process) {
            return Err(MAIN.into());
        }
        let start = created(process).ok_or(MAIN)?;
        let host = Self {
            hwnd,
            process,
            start,
        };
        if !host.valid() {
            return Err(MAIN.into());
        }
        let mut cached = PRIMARY.lock().map_err(|_| MAIN)?;
        if cached.is_none_or(|(pid, time, _)| (pid, time) != (process, start)) {
            let primary = primary_process(process).ok().flatten().ok_or(MAIN)?;
            *cached = Some((process, start, primary));
        }
        if *cached != Some((process, start, true)) || !host.valid() {
            return Err(MAIN.into());
        }
        Ok(host)
    }

    fn valid(self) -> bool {
        unsafe {
            GetAncestor(self.hwnd, GA_ROOT) == self.hwnd
                && IsWindowVisible(self.hwnd) != 0
                && IsIconic(self.hwnd) == 0
                && pid(self.hwnd) == self.process
                && created(self.process) == Some(self.start)
        }
    }

    fn focused(self) -> Checked<()> {
        if self.valid() && unsafe { GetForegroundWindow() } == self.hwnd {
            Ok(())
        } else {
            Err(FOCUS.into())
        }
    }
}

pub fn active(hwnd: isize) -> bool {
    let Ok(_apartment) = Apartment::enter() else {
        return false;
    };
    Host::main(hwnd).and_then(Host::focused).is_ok()
}

pub fn inspect(hwnd: isize) -> Checked<View> {
    let _apartment = Apartment::enter()?;
    let host = Host::main(hwnd)?;
    let view = Desktop::new(host)?.view()?;
    if !host.valid() {
        return Err(CHANGED.into());
    }
    Ok(view)
}

pub fn capture(hwnd: isize) -> Checked<String> {
    let _apartment = Apartment::enter()?;
    let host = Host::main(hwnd)?;
    host.focused()?;
    let desktop = Desktop::new(host)?;
    let before = desktop.view()?;
    verify_capture(
        before,
        |title| menu::copy_id(&desktop, title),
        || {
            host.focused()?;
            let view = desktop.view()?;
            host.focused()?;
            Ok(view)
        },
    )
}

fn verify_capture(
    before: View,
    copy: impl FnOnce(&str) -> Checked<String>,
    reread: impl FnOnce() -> Checked<View>,
) -> Checked<String> {
    if before.busy || before.draft || before.title.is_empty() {
        return Err(CHANGED.into());
    }
    // A selected local document route is independent of the title, even when
    // two chats have identical names. Never inspect a link inside a message.
    let id = match &before.id {
        Some(id) => id.clone(),
        None => copy(&before.title)?,
    };
    let after = reread()?;
    if before.title != after.title || (before.id.is_some() && before.id != after.id) {
        return Err(CHANGED.into());
    }
    after.verify(&id)?;
    Ok(id)
}

fn parse_uuid(value: &str) -> Option<String> {
    let value = value.strip_suffix('/').unwrap_or(value);
    let id = uuid::Uuid::parse_str(value).ok()?;
    let normalized = id.hyphenated().to_string();
    (normalized.eq_ignore_ascii_case(value) && !id.is_nil()).then_some(normalized)
}

fn local_link(value: &str) -> Option<String> {
    parse_uuid(value.strip_prefix("codex://threads/")?)
}

// Only an entire, recognized local UI route from the top-level document.
// No suffix matching, URL decoding, web origins, query parameters or fragments.
fn document_id(value: &str) -> Option<String> {
    local_link(value).or_else(|| {
        let path = value.strip_prefix("app://-/")?;
        let path = path
            .strip_prefix("index.html#/")
            .or_else(|| path.strip_prefix("#/"))
            .unwrap_or(path);
        parse_uuid(
            path.strip_prefix("local/")
                .or_else(|| path.strip_prefix("threads/"))?,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "00000000-0000-4000-8000-0000000000ab";

    fn sample(id: Option<&str>) -> View {
        View {
            title: "Repeated title".into(),
            draft: false,
            busy: false,
            id: id.map(str::to_owned),
        }
    }

    #[test]
    fn title_duplicates_do_not_require_the_clipboard_when_the_route_is_stable() {
        let view = sample(Some(ID));
        let result = verify_capture(view.clone(), |_| panic!("unexpected Copy"), || Ok(view));
        assert_eq!(result.unwrap(), ID);
    }

    #[test]
    fn changing_regions_must_not_reuse_the_previous_document_id() {
        for after in [
            sample(Some("00000000-0000-4000-8000-0000000000aa")),
            sample(None),
        ] {
            assert!(verify_capture(
                sample(Some(ID)),
                |_| panic!("unexpected Copy"),
                || Ok(after)
            )
            .is_err());
        }
    }

    #[test]
    fn menu_fallback_requires_the_same_idle_chat_after_capture() {
        let before = sample(None);
        for after in [
            View {
                draft: true,
                ..before.clone()
            },
            View {
                busy: true,
                ..before.clone()
            },
            View {
                title: "Different".into(),
                ..before.clone()
            },
            sample(Some("00000000-0000-4000-8000-0000000000aa")),
        ] {
            assert!(verify_capture(before.clone(), |_| Ok(ID.into()), || Ok(after)).is_err());
        }
        assert_eq!(
            verify_capture(before.clone(), |_| Ok(ID.into()), || Ok(before)).unwrap(),
            ID
        );
    }

    #[test]
    fn menu_error_is_propagated_without_attempting_another_capture() {
        let result = verify_capture(
            sample(None),
            |_| Err("Copy submenu missing".into()),
            || panic!("unexpected reread"),
        );
        assert_eq!(result.unwrap_err(), "Copy submenu missing");
    }

    #[test]
    fn exact_document_routes_only() {
        for route in [
            "app://-/local/",
            "app://-/index.html#/local/",
            "app://-/#/threads/",
            "codex://threads/",
        ] {
            let input = format!("{}{}/", route, ID.to_uppercase());
            assert_eq!(document_id(&input).as_deref(), Some(ID));
        }
        for route in [
            "https://example.org/local/",
            "app://-/cloud/",
            "app://-/parent/local/",
            "app://-/remote/",
            "app://other/local/",
            "app://-/?redirect=codex://threads/",
            "",
        ] {
            assert_eq!(document_id(&format!("{route}{ID}")), None);
        }
        for suffix in ["?x", "#other", "//", "/child", "\n", " "] {
            assert_eq!(document_id(&format!("app://-/local/{ID}{suffix}")), None);
        }
        assert!(local_link(&format!("app://-/local/{ID}")).is_none());
        assert!(local_link(&format!("codex://threads/{}", ID.replace('-', ""))).is_none());
        assert!(local_link("codex://threads/00000000-0000-0000-0000-000000000000").is_none());
    }

    #[test]
    fn changed_draft_or_conflicting_id_is_never_accepted() {
        let mut view = View {
            title: "Test".into(),
            draft: false,
            busy: false,
            id: Some(ID.into()),
        };
        assert!(view.verify(ID).is_ok());
        assert!(view.verify("00000000-0000-4000-8000-0000000000aa").is_err());
        view.id = None;
        view.draft = true;
        assert!(view.verify(ID).is_err());
        view.draft = false;
        view.busy = true;
        assert!(view.verify(ID).is_err());
    }
}
