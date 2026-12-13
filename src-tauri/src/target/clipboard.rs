//! Clipboard fallback for Codex versions that expose no local document URL.
//! Snapshot supported formats as opaque blocks. Never read old text as a link.
use super::{local_link, pid, Checked};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, SetLastError, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
            GetClipboardFormatNameW, GetClipboardOwner, GetClipboardSequenceNumber, OpenClipboard,
            SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
    },
    UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};

const UNSUPPORTED: &str =
    "The clipboard holds data that cannot safely be restored. Use a copied chat link.";
const CHANGED: &str = "The clipboard changed during capture. Check it before continuing.";
const RESTORE: &str = "Windows could not fully restore the clipboard. Check its contents.";
const INVALID: &str = "Codex did not copy a valid local chat link. Check the clipboard.";
const UNICODE: u32 = 13;
const MAX_SIZE: usize = 16 * 1024 * 1024;

struct Owner(HWND);

impl Owner {
    fn new() -> Checked<Self> {
        // A message-only window provides a real clipboard owner on restore.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(UNSUPPORTED.into());
        }
        Ok(Self(hwnd))
    }

    fn lock(&self) -> Checked<Lock<'_>> {
        let until = Instant::now() + Duration::from_millis(650);
        while Instant::now() < until {
            if unsafe { OpenClipboard(self.0) } != 0 {
                return Ok(Lock(self));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("Another application is using the clipboard. Try again when it is free.".into())
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

struct Lock<'a>(&'a Owner);

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        let _keep_alive = self.0;
        unsafe { CloseClipboard() };
    }
}

fn supported(format: u32, name: &str) -> bool {
    matches!(format, 1 | 7 | UNICODE | 16)
        || (format >= 0xc000
            && matches!(
                name,
                "HTML Format"
                    | "Rich Text Format"
                    | "Rich Text Format Without Objects"
                    | "UniformResourceLocator"
                    | "UniformResourceLocatorW"
                    | "text/html"
                    | "text/plain"
            ))
}

struct Block(HGLOBAL);

impl Drop for Block {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GlobalFree(self.0) };
        }
    }
}

struct Pinned(HGLOBAL, *mut u8);

impl Pinned {
    // SAFETY: caller provides a valid clipboard HGLOBAL while locked or
    // a block it owns. The pointer is valid until the guard is dropped.
    unsafe fn new(handle: HGLOBAL) -> Checked<Self> {
        let pointer = GlobalLock(handle).cast::<u8>();
        if pointer.is_null() {
            return Err(UNSUPPORTED.into());
        }
        Ok(Self(handle, pointer))
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.0) };
    }
}

impl Lock<'_> {
    fn formats(&self) -> Checked<Vec<u32>> {
        let mut formats = vec![];
        let mut format = 0;
        loop {
            unsafe {
                SetLastError(0);
                format = EnumClipboardFormats(format);
                if format == 0 {
                    if GetLastError() != 0 {
                        return Err(UNSUPPORTED.into());
                    }
                    break;
                }
                let mut name = [0u16; 256];
                let len = GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32);
                if len < 0 || !supported(format, &String::from_utf16_lossy(&name[..len as usize])) {
                    return Err(UNSUPPORTED.into());
                }
            }
            formats.push(format);
        }
        Ok(formats)
    }

    fn snapshot(&self) -> Checked<Vec<(u32, Block)>> {
        let mut remaining = MAX_SIZE;
        let mut items = vec![];
        for format in self.formats()? {
            // SAFETY: only text/locale formats backed by HGLOBAL are accepted.
            // Copy while both handles are pinned under the clipboard lock.
            unsafe {
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    return Err(UNSUPPORTED.into());
                }
                let len = GlobalSize(handle);
                if len == 0 || len > remaining {
                    return Err(UNSUPPORTED.into());
                }
                remaining -= len;
                let copy = Block(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len));
                if copy.0.is_null() {
                    return Err(UNSUPPORTED.into());
                }
                {
                    let source = Pinned::new(handle)?;
                    let dest = Pinned::new(copy.0)?;
                    std::ptr::copy_nonoverlapping(source.1, dest.1, len);
                }
                items.push((format, copy));
            }
        }
        Ok(items)
    }

    fn read_new_link(&self) -> Checked<String> {
        // SAFETY: only read a bounded, fresh UTF-16 block, while pinned.
        unsafe {
            let handle = GetClipboardData(UNICODE);
            if handle.is_null() {
                return Err(INVALID.into());
            }
            let len = GlobalSize(handle);
            if !(2..=1024).contains(&len) || len % 2 != 0 {
                return Err(INVALID.into());
            }
            let pinned = Pinned::new(handle).map_err(|_| INVALID)?;
            let units = std::slice::from_raw_parts(pinned.1.cast::<u16>(), len / 2);
            decode(units).ok_or_else(|| INVALID.into())
        }
    }

    fn restore(&self, blocks: &mut [(u32, Block)]) -> Checked<()> {
        if unsafe { EmptyClipboard() } == 0 {
            return Err(RESTORE.into());
        }
        let mut complete = true;
        for (format, handle) in blocks {
            if unsafe { SetClipboardData(*format, handle.0) }.is_null() {
                complete = false;
            } else {
                // Successful SetClipboardData transfers ownership to Windows.
                handle.0 = null_mut();
            }
        }
        if complete {
            Ok(())
        } else {
            Err(RESTORE.into())
        }
    }
}

fn decode(units: &[u16]) -> Option<String> {
    let end = units.iter().position(|&x| x == 0)?;
    local_link(&String::from_utf16(&units[..end]).ok()?)
}

fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub(super) struct Snapshot {
    owner: Owner,
    saved: Vec<(u32, Block)>,
    start: u32,
}

impl Snapshot {
    pub fn new() -> Checked<Self> {
        let owner = Owner::new()?;
        let lock = owner.lock()?;
        let saved = lock.snapshot()?;
        let start = sequence();
        if start == 0 {
            return Err(UNSUPPORTED.into());
        }
        drop(lock);
        Ok(Self {
            owner,
            saved,
            start,
        })
    }

    pub fn unchanged(&self) -> Checked<()> {
        if sequence() != self.start {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    pub fn finish(mut self, expected_process: u32) -> Checked<String> {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            let fresh = sequence();
            if fresh == self.start {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            let lock = self.owner.lock()?;
            // Never replace another application's clipboard update. Require
            // fresh data from this precise process and a valid deeplink.
            if fresh == 0 || pid(unsafe { GetClipboardOwner() }) != expected_process {
                return Err(CHANGED.into());
            }
            let id = lock.read_new_link()?;
            lock.restore(&mut self.saved)?;
            return Ok(id);
        }
        Err("Copy deeplink was activated but Codex did not return a fresh link.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_clipboard_formats_are_saved() {
        for id in [1, 7, 13, 16] {
            assert!(supported(id, ""));
        }
        for id in [0, 2, 8, 15, 17] {
            assert!(!supported(id, "HTML Format"));
        }
        assert!(supported(0xc041, "HTML Format"));
        assert!(!supported(0xc041, "Unrecognized"));
    }
    #[test]
    fn only_a_complete_unambiguous_utf16_local_link_is_accepted() {
        let id = "00000000-0000-4000-8000-000000000003";
        let encode = |v: String| v.encode_utf16().collect::<Vec<_>>();
        assert_eq!(
            decode(&encode(format!("codex://threads/{id}\0"))).as_deref(),
            Some(id)
        );
        for bad in [
            format!("{id}\0"),
            format!("codex://threads/{id}"),
            format!("codex://threads/{id}?title=x\0"),
        ] {
            assert!(decode(&encode(bad)).is_none());
        }
        assert!(decode(&[0xd800, 0]).is_none());
    }
}
