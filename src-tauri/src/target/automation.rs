//! Windows UI Automation. Queries are restricted to the verified app and its
//! owned menus. Use cached fields for repeated controls in long conversations.
use super::{document_id, menu::Stage, pid, Checked, Host, View, CHANGED, MAIN};
use windows::{
    core::{Interface, Result as Win, BSTR},
    Win32::{
        Foundation::{HWND, POINT, RECT},
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Variant::VARIANT,
        },
        UI::Accessibility::*,
    },
};
use windows_sys::Win32::{
    Foundation::{HWND as RawHwnd, LPARAM},
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GetAncestor, GetWindowThreadProcessId, IsWindowVisible, GA_ROOTOWNER,
    },
};

pub(super) type Element = IUIAutomationElement;

pub(super) struct Desktop {
    pub host: Host,
    ui: IUIAutomation,
}

const ACCESS: &str = "Windows could not read the Codex chat controls. Try again in the saved chat.";

fn has_draft(value: Option<&str>) -> bool {
    value.is_none_or(|v| !v.trim_matches(['\r', '\n', '\u{200b}']).is_empty())
}

fn composer_state(label: &str) -> (bool, bool) {
    let lower = label.trim().to_ascii_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty());
    let first = words.next();
    let second = words.next();
    let busy = match first {
        Some("stop" | "interrupt") => {
            second.is_none()
                || lower.contains('(')
                || matches!(
                    second,
                    Some(
                        "generating"
                            | "response"
                            | "turn"
                            | "running"
                            | "task"
                            | "agent"
                            | "generation"
                            | "chat"
                    )
                )
        }
        Some("cancel") => second == Some("turn"),
        _ => false,
    };
    let attachment = first == Some("remove")
        && matches!(
            second,
            Some("attachment" | "file" | "image" | "mention" | "context")
        );
    (busy, attachment)
}

fn value(element: &Element) -> Option<String> {
    unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .ok()
            .map(|text| text.to_string())
    }
}

fn draft(element: &Element) -> bool {
    let contents = value(element).or_else(|| unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .and_then(|p| p.DocumentRange())
            .and_then(|range| range.GetText(-1))
            .ok()
            .map(|text| text.to_string())
    });
    has_draft(contents.as_deref())
}

fn route(document: &Element) -> Checked<Option<String>> {
    let url = value(document).as_deref().and_then(document_id);
    let legacy = unsafe {
        document
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .and_then(|p| p.CurrentValue())
            .ok()
            .and_then(|v| document_id(&v.to_string()))
    };
    if url.is_some() && legacy.is_some() && url != legacy {
        return Err(CHANGED.into());
    }
    Ok(url.or(legacy))
}

fn title(doc: &Element) -> Checked<String> {
    let title = unsafe { doc.CurrentName() }
        .map_err(|_| ACCESS)?
        .to_string();
    let title = title.trim();
    if title.is_empty() || title.len() > 4096 {
        return Err(MAIN.into());
    }
    Ok(title.to_owned())
}

struct Record {
    item: Element,
    name: String,
    rect: RECT,
}

impl Desktop {
    pub fn new(host: Host) -> Checked<Self> {
        unsafe {
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| ACCESS)?;
            if let Ok(v2) = ui.cast::<IUIAutomation2>() {
                let _ = v2.SetConnectionTimeout(1500);
                let _ = v2.SetTransactionTimeout(2000);
            }
            Ok(Self { host, ui })
        }
    }

    fn condition(&self, kind: UIA_CONTROLTYPE_ID) -> Win<IUIAutomationCondition> {
        unsafe {
            self.ui
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
        }
    }

    fn named(&self, kind: UIA_CONTROLTYPE_ID, name: &str) -> Win<IUIAutomationCondition> {
        unsafe {
            let text = self
                .ui
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))?;
            self.ui.CreateAndCondition(&self.condition(kind)?, &text)
        }
    }

    fn records(&self, container: &Element, kinds: &[UIA_CONTROLTYPE_ID]) -> Win<Vec<Record>> {
        unsafe {
            let mut query = self.condition(kinds[0])?;
            for &kind in &kinds[1..] {
                query = self.ui.CreateOrCondition(&query, &self.condition(kind)?)?;
            }
            let cache = self.ui.CreateCacheRequest()?;
            for prop in [
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
            ] {
                cache.AddProperty(prop)?;
            }
            let set = container.FindAllBuildCache(TreeScope_Descendants, &query, &cache)?;
            let mut found = vec![];
            for index in 0..set.Length()? {
                let item = set.GetElement(index)?;
                if item.CachedIsOffscreen()?.as_bool() {
                    continue;
                }
                let rect = item.CachedBoundingRectangle()?;
                if rect.left >= rect.right || rect.top >= rect.bottom {
                    continue;
                }
                found.push(Record {
                    name: item.CachedName()?.to_string(),
                    rect,
                    item,
                });
            }
            Ok(found)
        }
    }

    fn document(&self) -> Win<Element> {
        unsafe {
            self.ui.ElementFromHandle(HWND(self.host.hwnd))?.FindFirst(
                TreeScope_Descendants,
                &self.condition(UIA_DocumentControlTypeId)?,
            )
        }
    }

    fn composer_region(&self, doc: &Element, editor: &Element) -> Win<Element> {
        unsafe {
            let walker = self.ui.RawViewWalker()?;
            let permissions = self.named(UIA_ButtonControlTypeId, "Change permissions")?;
            let mut region = editor.clone();
            for _ in 0..12 {
                region = walker.GetParentElement(&region)?;
                if self.ui.CompareElements(&region, doc)?.as_bool() {
                    break;
                }
                if region
                    .FindFirst(TreeScope_Descendants, &permissions)
                    .is_ok()
                {
                    return Ok(region);
                }
            }
            Ok(doc.clone())
        }
    }

    pub fn view(&self) -> Checked<View> {
        let doc = self.document().map_err(|_| MAIN)?;
        let name = title(&doc)?;
        let id = route(&doc)?;
        let mut editors = self
            .records(&doc, &[UIA_EditControlTypeId])
            .map_err(|_| ACCESS)?
            .into_iter()
            .filter(|e| e.name.eq_ignore_ascii_case("Work with Codex"));
        let Some(editor) = editors.next() else {
            return Err(MAIN.into());
        };
        if editors.next().is_some() {
            return Err(MAIN.into());
        }
        let mut draft = draft(&editor.item);
        let mut busy = false;
        let bounds = editor.rect;
        let region = self
            .composer_region(&doc, &editor.item)
            .map_err(|_| ACCESS)?;
        for button in self
            .records(&region, &[UIA_ButtonControlTypeId])
            .map_err(|_| ACCESS)?
        {
            let rect = button.rect;
            if rect.right < bounds.left.saturating_sub(75)
                || rect.left > bounds.right.saturating_add(175)
                || rect.bottom < bounds.top.saturating_sub(125)
            {
                continue;
            }
            let (stop, file) = composer_state(&button.name);
            busy |= stop;
            draft |= file;
        }
        if name != title(&doc)? || id != route(&doc)? {
            return Err(CHANGED.into());
        }
        Ok(View {
            title: name,
            id,
            busy,
            draft,
        })
    }

    pub fn check_title(&self, expected: &str) -> Checked<()> {
        self.host.focused()?;
        if title(&self.document().map_err(|_| CHANGED)?)? != expected {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn menu_records(&self, root: &Element) -> Win<Vec<Record>> {
        // Never walk all the code-block Copy buttons in a long chat. Fallback
        // controls are scoped to a native or ARIA menu, even for popup HWNDs.
        let mut items = self.records(root, &[UIA_MenuItemControlTypeId])?;
        let mut menus = vec![];
        unsafe {
            if root.CurrentControlType()? == UIA_MenuControlTypeId {
                menus.push(root.clone());
            }
            let menu = self.condition(UIA_MenuControlTypeId)?;
            let role = self.ui.CreatePropertyCondition(
                UIA_AriaRolePropertyId,
                &VARIANT::from(BSTR::from("menu")),
            )?;
            let set = root.FindAll(
                TreeScope_Descendants,
                &self.ui.CreateOrCondition(&menu, &role)?,
            )?;
            for i in 0..set.Length()? {
                let element = set.GetElement(i)?;
                if !element.CurrentIsOffscreen()?.as_bool() {
                    menus.push(element);
                }
            }
        }
        for menu in menus {
            items.extend(self.records(
                &menu,
                &[
                    UIA_ButtonControlTypeId,
                    UIA_CustomControlTypeId,
                    UIA_ListItemControlTypeId,
                ],
            )?);
        }
        Ok(items)
    }

    pub fn find(&self, stage: Stage) -> Checked<Option<Element>> {
        self.host.focused()?;
        let mut matches: Vec<Element> = vec![];
        let mut roots = vec![self.host.hwnd];
        if stage != Stage::Actions {
            roots.extend(popups(self.host));
        }
        for window in roots {
            let Ok(root) = (unsafe { self.ui.ElementFromHandle(HWND(window)) }) else {
                if window == self.host.hwnd {
                    return Err(ACCESS.into());
                }
                continue;
            };
            let rows = if stage == Stage::Actions {
                self.records(
                    &root,
                    &[UIA_ButtonControlTypeId, UIA_SplitButtonControlTypeId],
                )
            } else {
                self.menu_records(&root)
            };
            for row in rows.map_err(|_| stage.missing())? {
                if !stage.matches(&row.name) {
                    continue;
                }
                if !unsafe { row.item.CurrentIsEnabled() }.is_ok_and(|v| v.as_bool()) {
                    continue;
                }
                if !matches.iter().any(|other| {
                    unsafe { self.ui.CompareElements(other, &row.item) }.is_ok_and(|v| v.as_bool())
                }) {
                    matches.push(row.item);
                }
            }
        }
        match matches.len() {
            0 => Ok(None),
            1 => Ok(matches.pop()),
            _ => Err(stage.ambiguous().into()),
        }
    }

    pub fn hit(&self, element: &Element, x: i32, y: i32) -> Win<bool> {
        unsafe {
            let walker = self.ui.RawViewWalker()?;
            let mut hit = self.ui.ElementFromPoint(POINT { x, y })?;
            for _ in 0..12 {
                if self.ui.CompareElements(&hit, element)?.as_bool() {
                    return Ok(true);
                }
                hit = walker.GetParentElement(&hit)?;
            }
            Ok(false)
        }
    }
}

fn popups(host: Host) -> Vec<RawHwnd> {
    // Limit discovery to the active UI thread and verified owner chain.
    struct Owned {
        host: Host,
        found: Vec<RawHwnd>,
    }
    unsafe extern "system" fn collect(hwnd: RawHwnd, data: LPARAM) -> i32 {
        // EnumThreadWindows is synchronous and data points to a live Owned.
        let owned = &mut *(data as *mut Owned);
        if hwnd != owned.host.hwnd
            && IsWindowVisible(hwnd) != 0
            && GetAncestor(hwnd, GA_ROOTOWNER) == owned.host.hwnd
            && pid(hwnd) == owned.host.process
        {
            owned.found.push(hwnd);
        }
        1
    }
    let mut list = Owned {
        host,
        found: Vec::new(),
    };
    unsafe {
        let thread = GetWindowThreadProcessId(host.hwnd, std::ptr::null_mut());
        if thread != 0 {
            EnumThreadWindows(thread, Some(collect), &mut list as *mut Owned as LPARAM);
        }
    }
    list.found
}

pub(super) fn expand(item: &Element) -> bool {
    unsafe {
        let Ok(pattern) = item
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
        else {
            return false;
        };
        match pattern.CurrentExpandCollapseState() {
            Ok(state) if state == ExpandCollapseState_Expanded => true,
            Ok(state) if state == ExpandCollapseState_Collapsed => pattern.Expand().is_ok(),
            _ => false,
        }
    }
}

pub(super) fn collapse(item: &Element) {
    unsafe {
        if let Ok(pattern) = item
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
        {
            if pattern
                .CurrentExpandCollapseState()
                .is_ok_and(|s| s == ExpandCollapseState_Expanded)
            {
                let _ = pattern.Collapse();
            }
        }
    }
}

/// A disappearing menu may invalidate the element during a successful Invoke.
/// Do not invoke a second action in that case. Wait for the expected evidence.
pub(super) fn invoke(item: &Element) -> bool {
    unsafe {
        if let Ok(pattern) =
            item.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
        {
            let _ = pattern.Invoke();
            return true;
        }
        if let Ok(pattern) = item.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
            UIA_LegacyIAccessiblePatternId,
        ) {
            let _ = pattern.DoDefaultAction();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_composer_can_have_chromium_line_endings() {
        for empty in ["", "\r\n", "\n\u{200b}"] {
            assert!(!has_draft(Some(empty)));
        }
        for content in [" ", "\r\nabc", "\n\n\n\n\nx", "Ω"] {
            assert!(has_draft(Some(content)));
        }
        assert!(has_draft(None));
    }
    #[test]
    fn stop_and_attachment_controls_are_distinguished() {
        for stop in [
            "Stop",
            "Interrupt",
            "Stop generating",
            "Cancel turn",
            "Stop (Esc)",
        ] {
            assert_eq!(composer_state(stop), (true, false));
        }
        for file in [
            "Remove file abc",
            "Remove context",
            "Remove mention",
            "Remove image 1",
        ] {
            assert_eq!(composer_state(file), (false, true));
        }
        for other in ["Remove project", "Stopwatch", "Copy"] {
            assert_eq!(composer_state(other), (false, false));
        }
    }
}
