//! Native menu fallback. Explicit UIA patterns come first. Electron menus
//! sometimes require pointer-down/hover, so keep a guarded pointer fallback.
use super::automation::{collapse, expand, invoke, Desktop, Element};
use super::clipboard::Snapshot;
use super::{pid, Checked};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEINPUT,
        },
        WindowsAndMessaging::{
            GetAncestor, GetCursorPos, SetCursorPos, WindowFromPoint, GA_ROOTOWNER,
        },
    },
};

const MOVED: &str =
    "The pointer moved while checking the Copy menu. Keep the mouse still and try again.";
const COVERED: &str = "The expected Codex menu was covered or moved. Use a copied chat link.";
const POLL: Duration = Duration::from_millis(70);
const OPEN: Duration = Duration::from_millis(1450);
const FALLBACK: Duration = Duration::from_millis(2000);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Actions,
    Copy,
    Link,
}

impl Stage {
    pub fn matches(self, label: &str) -> bool {
        // Exact localized UI labels only. Strip presentation and accelerator
        // text so "Copy" cannot match "Copy path", code or arbitrary links.
        let name = label
            .split('\t')
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches(['…', '.', '›', '▸', '▶', '>'])
            .trim();
        let lower = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        match self {
            Self::Actions => matches!(
                lower.as_str(),
                "chat actions"
                    | "thread actions"
                    | "conversation actions"
                    | "more chat actions"
                    | "chat options"
            ),
            Self::Copy => lower == "copy",
            Self::Link => matches!(
                lower.as_str(),
                "copy deeplink"
                    | "copy deep link"
                    | "copy chat link"
                    | "copy thread link"
                    | "copy link to chat"
                    | "copy link to thread"
            ),
        }
    }

    pub fn missing(self) -> &'static str {
        match self {
            Self::Actions => "Chat actions was not available in the active Codex window.",
            Self::Copy => "Chat actions opened without an accessible Copy submenu.",
            Self::Link => "The Copy submenu did not expose Copy deeplink.",
        }
    }

    pub fn ambiguous(self) -> &'static str {
        match self {
            Self::Actions => {
                "Codex exposed more than one Chat actions button. Use a copied chat link."
            }
            Self::Copy => "Codex exposed more than one Copy submenu. Use a copied chat link.",
            Self::Link => {
                "Codex exposed more than one Copy deeplink command. Use a copied chat link."
            }
        }
    }
}

fn wait_for(desktop: &Desktop, stage: Stage, timeout: Duration) -> Checked<Option<Element>> {
    let end = Instant::now() + timeout;
    loop {
        match desktop.find(stage) {
            Ok(Some(element)) => return Ok(Some(element)),
            // A disappearing menu sometimes makes the provider rebuild its
            // accessibility nodes. Retry only a missing, never an ambiguous, target.
            Err(reason) if reason != stage.missing() => return Err(reason),
            _ => {}
        }
        if Instant::now() >= end {
            return Ok(None);
        }
        sleep(POLL);
    }
}

fn ready(desktop: &Desktop, stage: Stage) -> Checked<Element> {
    wait_for(desktop, stage, FALLBACK)?.ok_or_else(|| stage.missing().into())
}

fn still_named(element: &Element, stage: Stage) -> bool {
    unsafe {
        element
            .CurrentName()
            .is_ok_and(|v| stage.matches(&v.to_string()))
            && element.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool())
            && element.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
    }
}

fn position() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    (unsafe { GetCursorPos(&mut pt) } != 0).then_some((pt.x, pt.y))
}

fn buttons_up() -> bool {
    [1, 2, 4, 5, 6]
        .into_iter()
        .all(|vk| unsafe { GetAsyncKeyState(vk) } >= 0)
}

struct Pointer<'a> {
    desktop: &'a Desktop,
    origin: Option<(i32, i32)>,
    placed: Option<(i32, i32)>,
}

impl Drop for Pointer<'_> {
    fn drop(&mut self) {
        if let (Some((x, y)), Some(last)) = (self.origin, self.placed) {
            if self.desktop.host.focused().is_ok() && buttons_up() && position() == Some(last) {
                unsafe { SetCursorPos(x, y) };
            }
        }
    }
}

impl Pointer<'_> {
    fn unchanged(&self) -> Checked<()> {
        if !buttons_up() || self.origin.is_none() || self.placed.or(self.origin) != position() {
            return Err(MOVED.into());
        }
        Ok(())
    }

    fn verify_hit(&self, item: &Element, stage: Stage, x: i32, y: i32) -> Checked<()> {
        let until = Instant::now() + Duration::from_millis(450);
        loop {
            self.unchanged()?;
            self.desktop.host.focused()?;
            let window = unsafe { WindowFromPoint(POINT { x, y }) };
            if unsafe { GetAncestor(window, GA_ROOTOWNER) } == self.desktop.host.hwnd
                && pid(window) == self.desktop.host.process
                && still_named(item, stage)
                && self.desktop.hit(item, x, y).unwrap_or(false)
            {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(COVERED.into());
            }
            sleep(POLL);
        }
    }

    fn point(
        &mut self,
        item: &Element,
        stage: Stage,
        click: bool,
        snapshot: &Snapshot,
    ) -> Checked<()> {
        let r = unsafe { item.CurrentBoundingRectangle() }.map_err(|_| stage.missing())?;
        if r.right <= r.left || r.bottom <= r.top {
            return Err(stage.missing().into());
        }
        let x = r.left.midpoint(r.right);
        let y = r.top.midpoint(r.bottom);
        self.verify_hit(item, stage, x, y)?;
        self.unchanged()?;
        snapshot.unchanged()?;
        if unsafe { SetCursorPos(x, y) } == 0 {
            return Err(COVERED.into());
        }
        self.placed = Some((x, y));
        sleep(Duration::from_millis(90));
        self.verify_hit(item, stage, x, y)?;
        if click {
            self.desktop.host.focused()?;
            self.unchanged()?;
            snapshot.unchanged()?;
            let events = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            });
            // SAFETY: two fixed-size mouse records, no keyboard input. If Windows
            // accepted only the press, release the button immediately.
            let size = std::mem::size_of::<INPUT>() as i32;
            let sent = unsafe { SendInput(2, events.as_ptr(), size) };
            if sent == 1 {
                unsafe { SendInput(1, &events[1], size) };
            }
            if sent != 2 {
                return Err("Windows could not activate the selected Codex command.".into());
            }
        }
        Ok(())
    }
}

fn open_link(
    desktop: &Desktop,
    trigger: &Element,
    pointer: &mut Pointer<'_>,
    snapshot: &Snapshot,
) -> Checked<Element> {
    desktop.host.focused()?;
    if !still_named(trigger, Stage::Actions) {
        return Err(Stage::Actions.missing().into());
    }
    let started = expand(trigger) || invoke(trigger);
    let menu = if started {
        wait_for(desktop, Stage::Copy, OPEN)?
    } else {
        None
    };
    let copy = match menu {
        Some(copy) => copy,
        None => {
            // Re-find before falling back. Do not toggle a slow menu closed.
            if let Some(link) = desktop.find(Stage::Link)? {
                return Ok(link);
            }
            if let Some(copy) = desktop.find(Stage::Copy)? {
                copy
            } else {
                let fresh = ready(desktop, Stage::Actions)?;
                pointer.point(&fresh, Stage::Actions, true, snapshot)?;
                ready(desktop, Stage::Copy)?
            }
        }
    };
    desktop.host.focused()?;
    if !still_named(&copy, Stage::Copy) {
        return Err(Stage::Copy.missing().into());
    }
    if let Some(link) = desktop.find(Stage::Link)? {
        return Ok(link);
    }
    if expand(&copy) {
        if let Some(link) = wait_for(desktop, Stage::Link, OPEN)? {
            return Ok(link);
        }
    }
    let copy = ready(desktop, Stage::Copy)?;
    pointer.point(&copy, Stage::Copy, false, snapshot)?;
    if let Some(link) = wait_for(desktop, Stage::Link, OPEN)? {
        return Ok(link);
    }
    let copy = ready(desktop, Stage::Copy)?;
    // A standalone Copy item could overwrite the clipboard. Only click if
    // accessibility still identifies the control as a submenu trigger.
    let popup = unsafe { copy.CurrentAriaProperties() }
        .ok()
        .is_some_and(|s| {
            let flags = s.to_string().to_ascii_lowercase();
            flags.contains("haspopup=menu")
                || flags.contains("haspopup=true")
                || flags.contains("expanded=")
        });
    if popup {
        pointer.point(&copy, Stage::Copy, true, snapshot)?;
        return ready(desktop, Stage::Link);
    }
    Err(Stage::Link.missing().into())
}

// An installed Codex command, never a registered system hotkey. Some desktop
// layouts render no accessible Chat actions button. Use the factory binding
// only if no custom bindings exist and the exact idle chat still owns focus.
fn factory_binding_available() -> bool {
    let Ok(home) = crate::rpc::home() else {
        return false;
    };
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return false;
    };
    [home, std::path::PathBuf::from(appdata).join("Codex")]
        .iter()
        .all(|dir| matches!(dir.join("keybindings.json").try_exists(), Ok(false)))
}

fn copy_command(desktop: &Desktop, title: &str, snapshot: Snapshot) -> Checked<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_L, VK_LWIN, VK_MENU, VK_RWIN,
        VK_SHIFT,
    };
    if !factory_binding_available() {
        return Err("Chat actions is unavailable and the default Copy deeplink binding could not be verified.".into());
    }
    let view = desktop.view()?;
    if view.title != title || view.busy || view.draft {
        return Err(super::CHANGED.into());
    }
    if let Some(id) = view.id {
        return Ok(id);
    }
    let key = |code, up| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                ..Default::default()
            },
        },
    };
    let events = [
        key(VK_CONTROL, false),
        key(VK_MENU, false),
        key(VK_L, false),
        key(VK_L, true),
        key(VK_MENU, true),
        key(VK_CONTROL, true),
    ];
    if !buttons_up()
        || [VK_CONTROL, VK_MENU, VK_L, VK_SHIFT, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(|k| unsafe { GetAsyncKeyState(k as i32) < 0 })
    {
        return Err("Release the mouse and modifier keys before checking the chat.".into());
    }
    snapshot.unchanged()?;
    desktop.host.focused()?;
    // One batch prevents interleaved keystrokes. Release only keys recorded
    // as pressed if Windows accepted an incomplete batch. Never retry.
    let size = std::mem::size_of::<INPUT>() as i32;
    let sent = unsafe { SendInput(events.len() as u32, events.as_ptr(), size) } as usize;
    if sent != events.len() {
        if let Some((from, n)) = partial_release(sent) {
            unsafe {
                SendInput(n, events[from..].as_ptr(), size);
            }
        }
        return Err("Windows could not invoke Copy deeplink. Use the copied link instead.".into());
    }
    snapshot.finish(desktop.host.process)
}

fn partial_release(sent: usize) -> Option<(usize, u32)> {
    match sent {
        1 | 5 => Some((5, 1)),
        2 | 4 => Some((4, 2)),
        3 => Some((3, 3)),
        _ => None,
    }
}

pub(super) fn copy_id(desktop: &Desktop, title: &str) -> Checked<String> {
    let mut pointer = Pointer {
        desktop,
        origin: position(),
        placed: None,
    };
    let snapshot = Snapshot::new()?;

    if desktop.find(Stage::Copy)?.is_some() || desktop.find(Stage::Link)?.is_some() {
        return Err("Close the existing Codex menu and try again.".into());
    }
    desktop.check_title(title)?;
    let Some(trigger) = wait_for(desktop, Stage::Actions, Duration::from_millis(650))? else {
        return copy_command(desktop, title, snapshot);
    };
    let result = (|| {
        let link = open_link(desktop, &trigger, &mut pointer, &snapshot)?;
        desktop.check_title(title)?;
        if !still_named(&link, Stage::Link) {
            return Err(Stage::Link.missing().into());
        }
        desktop.host.focused()?;
        snapshot.unchanged()?;
        if !invoke(&link) {
            pointer.point(&link, Stage::Link, true, &snapshot)?;
        }
        snapshot.finish(desktop.host.process)
    })();
    // Never dismiss another application's dialog or send synthetic Escape.
    if desktop.check_title(title).is_ok() {
        collapse(&trigger);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_input_only_releases_held_keys() {
        assert_eq!(partial_release(0), None);
        assert_eq!(partial_release(1), Some((5, 1)));
        assert_eq!(partial_release(2), Some((4, 2)));
        assert_eq!(partial_release(3), Some((3, 3)));
        assert_eq!(partial_release(4), Some((4, 2)));
        assert_eq!(partial_release(5), Some((5, 1)));
        assert_eq!(partial_release(6), None);
    }
    #[test]
    fn recognize_the_two_deeplink_spellings_and_accelerators() {
        for name in [
            "Copy deeplink",
            "Copy deep link",
            "Copy   deep link\tCtrl+Shift+C",
            "Copy chat link…",
        ] {
            assert!(Stage::Link.matches(name));
            assert!(!Stage::Copy.matches(name));
        }
        assert!(Stage::Actions.matches("Chat actions…"));
        assert!(Stage::Copy.matches("Copy ›"));
        assert!(Stage::Copy.matches("COPY"));
    }
    #[test]
    fn avoid_message_copy_and_unrelated_actions() {
        for name in [
            "Copy path",
            "Copy code",
            "Copy link",
            "Copy message",
            "More",
            "Copy link to file",
            "Copy deeplink now",
        ] {
            for stage in [Stage::Actions, Stage::Copy, Stage::Link] {
                assert!(!stage.matches(name));
            }
        }
    }
    #[test]
    fn failures_are_distinct_and_actionable() {
        assert_ne!(Stage::Actions.missing(), Stage::Copy.missing());
        assert_ne!(Stage::Copy.missing(), Stage::Link.missing());
        for stage in [Stage::Actions, Stage::Copy, Stage::Link] {
            assert_ne!(stage.ambiguous(), stage.missing());
        }
    }
}
