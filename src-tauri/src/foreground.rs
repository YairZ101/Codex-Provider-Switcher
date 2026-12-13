//! Only the foreground window's package identity is needed. No titles or chat data.
use crate::visibility::{self, Target};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    Storage::Packaging::Appx::GetPackageFamilyName,
    System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SetForegroundWindow, ShowWindow, GA_ROOTOWNER, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Window {
    handle: isize,
    pid: u32,
}

impl Window {
    fn identify(hwnd: HWND) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0;
        // SAFETY: the OS validates the HWND and writes a single DWORD.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        (pid != 0).then_some(Self {
            handle: hwnd as isize,
            pid,
        })
    }

    fn visible(self) -> bool {
        let hwnd = self.handle as HWND;
        // A saved window may have disappeared or its handle may have been reused.
        Self::identify(hwnd) == Some(self)
            && unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 }
    }

    pub(super) fn handle(self) -> isize {
        self.handle
    }

    // Called off the monitor lock. The native bridge rechecks the exact foreground
    // HWND and verifies the main profile before it reads or switches a chat.
    pub(super) fn return_focus(self) -> bool {
        if !self.visible() || !codex_process(self.pid) {
            return false;
        }
        let host = self.handle as HWND;
        // SAFETY: all handles are borrowed, and their owner is rechecked here.
        let front = unsafe { GetForegroundWindow() };
        if front == host {
            return true;
        }
        let root = unsafe { GetAncestor(front, GA_ROOTOWNER) };
        let owns = |hwnd| Self::identify(hwnd).is_some_and(|w| w.pid == std::process::id());
        if !owns(front) && !owns(root) {
            return false;
        }
        // Only a switch initiated on our own active dock may return focus to
        // Codex. Never try to steal it back from another app or dismiss a dialog.
        if unsafe { SetForegroundWindow(host) } == 0 {
            return false;
        }
        // Cross-thread activation may post a message. Wait briefly for that
        // single request, without ever issuing another focus or switch request.
        for _ in 0..10 {
            let front = unsafe { GetForegroundWindow() };
            if front == host {
                return self.visible();
            }
            if !front.is_null()
                && !owns(front)
                && !owns(unsafe { GetAncestor(front, GA_ROOTOWNER) })
            {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }
}

pub(crate) fn codex_process(pid: u32) -> bool {
    // SAFETY: request query access only. Both lengths are UTF-16 buffer capacities.
    // The acquired process handle is closed before the buffers are inspected.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut package = [0u16; 128];
        let mut image = [0u16; 2048];
        let mut family_len = package.len() as u32;
        let mut image_len = image.len() as u32;
        let ok = GetPackageFamilyName(process, &mut family_len, package.as_mut_ptr()) == 0
            && QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut image_len) != 0;
        CloseHandle(process);
        if !ok {
            return false;
        }
        let family = String::from_utf16_lossy(&package[..family_len.saturating_sub(1) as usize]);
        let path = String::from_utf16_lossy(&image[..image_len as usize]);
        visibility::is_codex(&family, path.rsplit('\\').next().unwrap_or(""))
    }
}

#[derive(Default)]
pub struct Foreground {
    // Cache only the current window so staying in any one app costs no process queries.
    current: Option<(Window, Target)>,
    codex: Option<Window>,
}

impl Foreground {
    pub(super) fn codex_window(&self) -> Option<Window> {
        self.codex.filter(|window| window.visible())
    }

    pub fn read(&mut self) -> Target {
        // SAFETY: the returned handles are borrowed, and may be null mid-transition.
        let hwnd = unsafe { GetForegroundWindow() };
        let Some(front) = Window::identify(hwnd) else {
            self.current = None;
            self.codex = None;
            return Target::Other;
        };
        let root = Window::identify(unsafe { GetAncestor(hwnd, GA_ROOTOWNER) })
            .filter(|window| window.visible())
            .unwrap_or(front);
        if !root.visible() {
            self.current = None;
            self.codex = None;
            return Target::Other;
        }
        if root.pid == std::process::id() || front.pid == std::process::id() {
            self.current = None;
            return if self.codex.is_some_and(Window::visible) {
                Target::Dock
            } else {
                Target::Other
            };
        }
        if let Some((cached, target)) = self.current {
            if cached == root {
                return target;
            }
        }
        let target = if codex_process(root.pid) {
            Target::Codex
        } else {
            Target::Other
        };
        self.current = Some((root, target));
        self.codex = (target == Target::Codex).then_some(root);
        target
    }
}

pub fn display(window: &tauri::WebviewWindow, show: bool, activate: bool) -> tauri::Result<()> {
    // Use the same native API for both directions. Mixing ShowWindow with
    // Tauri's cached visibility flag can cause a later hide to be skipped.
    let mode = if !show {
        SW_HIDE
    } else if activate {
        SW_SHOW
    } else {
        SW_SHOWNOACTIVATE
    };
    // SAFETY: the HWND belongs to this Tauri window on the event loop thread.
    unsafe {
        ShowWindow(window.hwnd()?.0 as HWND, mode);
    }
    Ok(())
}
