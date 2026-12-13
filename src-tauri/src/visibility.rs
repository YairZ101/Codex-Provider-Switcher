//! Visibility is independent of the model, selected chat and manual tray preference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Codex,
    Dock,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Show,
    Hide,
    None,
}

#[derive(Default)]
pub struct Visibility {
    paused: bool,
    verifying: bool,
    shown: bool,
}

impl Visibility {
    pub fn pause(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_verifying(&mut self, verifying: bool) {
        self.verifying = verifying;
    }

    pub fn permits(&self, target: Target) -> bool {
        !self.paused
            && !self.verifying
            && (target == Target::Codex || (self.shown && target == Target::Dock))
    }

    pub fn needs_update(&self, target: Target) -> bool {
        self.shown != self.permits(target)
    }

    pub fn update(&mut self, target: Target) -> Change {
        let visible = self.permits(target);
        match (self.shown, visible) {
            (false, true) => {
                self.shown = true;
                Change::Show
            }
            (true, false) => {
                self.shown = false;
                Change::Hide
            }
            _ => Change::None,
        }
    }

    pub fn retry(&mut self) {
        self.shown = !self.shown;
    }
}

pub fn is_codex(family: &str, image: &str) -> bool {
    family.eq_ignore_ascii_case("OpenAI.Codex_2p2nqsd0c76g0")
        && (image.eq_ignore_ascii_case("ChatGPT.exe") || image.eq_ignore_ascii_case("Codex.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Target::*;

    #[test]
    fn only_the_codex_desktop_package_matches() {
        let family = "OpenAI.Codex_2p2nqsd0c76g0";
        assert!(is_codex(family, "CHATGPT.EXE"));
        assert!(is_codex(family, "Codex.exe"));
        assert!(!is_codex(family, "helper.exe"));
        assert!(!is_codex("OpenAI.ChatGPT_2p2nqsd0c76g0", "ChatGPT.exe"));
        assert!(!is_codex("", "codex.exe"));
    }

    #[test]
    fn start_hidden_then_follow_focus_both_ways() {
        let mut v = Visibility::default();
        assert_eq!(v.update(Other), Change::None);
        assert_eq!(v.update(Codex), Change::Show);
        assert_eq!(v.update(Codex), Change::None);
        assert_eq!(v.update(Other), Change::Hide);
        assert_eq!(v.update(Other), Change::None);
        assert_eq!(v.update(Codex), Change::Show);
    }

    #[test]
    fn dock_and_popups_only_extend_an_active_codex_session() {
        let mut v = Visibility::default();
        assert_eq!(v.update(Dock), Change::None);
        assert_eq!(v.update(Codex), Change::Show);
        assert_eq!(v.update(Dock), Change::None);
        assert!(v.permits(Dock));
        assert_eq!(v.update(Codex), Change::None);
        assert_eq!(v.update(Dock), Change::None);
        assert_eq!(v.update(Other), Change::Hide);
        assert!(!v.permits(Dock));
    }

    #[test]
    fn tray_pause_survives_focus_changes_and_resume_waits_for_codex() {
        let mut v = Visibility::default();
        assert_eq!(v.update(Codex), Change::Show);
        v.pause(true);
        assert!(v.paused());
        assert_eq!(v.update(Dock), Change::Hide);
        assert_eq!(v.update(Other), Change::None);
        assert_eq!(v.update(Codex), Change::None);
        v.pause(false);
        assert_eq!(v.update(Other), Change::None);
        assert_eq!(v.update(Codex), Change::Show);
    }

    #[test]
    fn delayed_panel_events_cannot_reveal_or_refocus_the_dock() {
        let mut v = Visibility::default();
        v.update(Codex);
        assert!(!v.permits(Other));
        v.pause(true);
        assert!(!v.permits(Codex));
        assert!(!v.permits(Dock));
    }

    #[test]
    fn verification_suppresses_monitor_and_panel_events_until_released() {
        let mut v = Visibility::default();
        assert_eq!(v.update(Codex), Change::Show);
        v.set_verifying(true);
        assert_eq!(v.update(Codex), Change::Hide);
        for target in [Codex, Other, Dock, Codex] {
            assert!(!v.permits(target));
            assert!(!v.needs_update(target));
            assert_eq!(v.update(target), Change::None);
        }
        v.set_verifying(false);
        assert_eq!(v.update(Codex), Change::Show);
    }

    #[test]
    fn end_of_verification_respects_manual_pause_and_focus_loss() {
        let mut v = Visibility::default();
        v.update(Codex);
        v.set_verifying(true);
        v.update(Codex);
        v.pause(true);
        v.set_verifying(false);
        assert!(v.paused());
        assert_eq!(v.update(Codex), Change::None);
        v.pause(false);
        assert_eq!(v.update(Codex), Change::Show);
        v.set_verifying(true);
        assert_eq!(v.update(Codex), Change::Hide);
        v.set_verifying(false);
        assert_eq!(v.update(Other), Change::None);
        assert_eq!(v.update(Codex), Change::Show);
    }
}
