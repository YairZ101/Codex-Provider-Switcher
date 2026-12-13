//! Minimal WebView command surface. Window selection and focus are native-only.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Preferences,
    Catalog,
    Status,
    Identify,
    Switch,
}

impl Action {
    pub(crate) fn verifies_chat(self) -> bool {
        matches!(self, Self::Identify | Self::Switch)
    }
}
pub(crate) fn prepare(request: &mut Value) -> Option<Action> {
    let fields = request.as_object_mut()?;
    fields.remove("hwnd");
    fields.remove("menuHandshake");
    match fields.get("action")?.as_str()? {
        "preferences" => Some(Action::Preferences),
        "catalog" => Some(Action::Catalog),
        "status" => Some(Action::Status),
        "identify" => Some(Action::Identify),
        "switch" => Some(Action::Switch),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_unknown_actions_and_untrusted_handles() {
        for name in ["preferences", "catalog", "status", "identify", "switch"] {
            let mut req = json!({"action":name,"hwnd":12,"menuHandshake":true});
            assert_eq!(
                prepare(&mut req).unwrap().verifies_chat(),
                matches!(name, "identify" | "switch")
            );
            assert_eq!(req, json!({"action":name}));
        }
        assert!(prepare(&mut json!({"action":"other"})).is_none());
        assert!(prepare(&mut Value::Null).is_none());
    }
}
