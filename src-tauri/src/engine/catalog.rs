use super::{next_cursor, require, HashSet, Provider, Result, Rpc, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Model {
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

pub(super) struct Selection {
    pub model: String,
    pub effort: String,
}

fn field(value: &Value, limit: usize) -> Option<&str> {
    value.as_str().filter(|s| {
        !s.trim().is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control)
    })
}

fn decode(row: &Value, provider: Provider) -> Option<Model> {
    if !matches!(&row["hidden"], Value::Null | Value::Bool(false)) {
        return None;
    }
    let id = field(&row["model"], 400).or_else(|| field(&row["id"], 400))?;
    // The local app server can return a fallback native catalog on timeout.
    if id.contains('/') != (provider == Provider::OpenRouter) {
        return None;
    }
    let name = field(&row["displayName"], 400).unwrap_or(id);
    let mut efforts: Vec<String> = Vec::new();
    if let Some(options) = row["supportedReasoningEfforts"].as_array() {
        for option in options {
            if let Some(level) = field(&option["reasoningEffort"], 40) {
                if !efforts.iter().any(|e| e == level) {
                    efforts.push(level.to_owned());
                }
            }
        }
    }
    let default_effort = row["defaultReasoningEffort"]
        .as_str()
        .filter(|level| efforts.iter().any(|e| e.as_str() == *level))
        .or_else(|| efforts.first().map(String::as_str))
        .unwrap_or("")
        .to_owned();
    Some(Model {
        id: id.into(),
        name: name.into(),
        efforts,
        default_effort,
    })
}

pub(super) fn models(s: &mut dyn Rpc, provider: Provider) -> Result<Vec<Model>> {
    const FAILED: &str =
        "The model catalog is unavailable. Check your connection and refresh Settings.";
    for attempt in 0..2 {
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        let mut models = Vec::new();
        let mut index = HashMap::new();
        loop {
            let Ok(page) = s.rpc(
                "model/list",
                json!({
                    "modelProvider":provider,"includeHidden":false,"limit":100,"cursor":cursor
                }),
            ) else {
                // Retry a transient read from page one. Never use a partial list.
                break;
            };
            for row in page["data"].as_array().ok_or(FAILED)? {
                if let Some(model) = decode(row, provider) {
                    if let Some(&i) = index.get(&model.id) {
                        models[i] = model;
                    } else {
                        index.insert(model.id.clone(), models.len());
                        models.push(model);
                    }
                }
            }
            cursor = next_cursor(&page, &mut seen)?;
            if cursor.is_none() {
                if !models.is_empty() {
                    return Ok(models);
                }
                break;
            }
        }
        if attempt == 0 {
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
    }
    Err(FAILED.into())
}

pub(super) fn select(
    rows: &[Model],
    model: String,
    effort: String,
    summary: bool,
) -> Result<Selection> {
    let message = if summary {
        "Refresh models in Settings and choose an available summary model and reasoning level."
    } else {
        "Refresh models in Settings and choose an available destination model and reasoning level."
    };
    let entry = rows.iter().find(|row| row.id == model).ok_or(message)?;
    let effort = if effort.is_empty() {
        entry.default_effort.clone()
    } else {
        effort
    };
    require(
        entry.efforts.contains(&effort) || (entry.efforts.is_empty() && effort.is_empty()),
        message,
    )?;
    Ok(Selection { model, effort })
}
