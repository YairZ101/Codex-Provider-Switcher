//! Hash only complete, ordered user content and assistant text. Tool events,
//! hidden reasoning and compaction metadata are deliberately outside this check.
use super::{next_cursor, require, HashSet, Result, Rpc, BUSY, READ};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) type History = Vec<[u8; 32]>;

pub(super) fn finished(turn: &Value) -> bool {
    matches!(
        turn["status"].as_str(),
        Some("completed" | "interrupted" | "failed")
    )
}

pub(super) fn history(s: &mut dyn Rpc, id: &str) -> Result<History> {
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    let mut hashes = Vec::new();
    loop {
        let mut page = s
            .rpc(
                "thread/turns/list",
                json!({
                    "threadId": id, "cursor": cursor, "itemsView":"full", "limit":20
                }),
            )
            .map_err(|_| READ)?;
        for turn in page
            .get_mut("data")
            .and_then(Value::as_array_mut)
            .ok_or(READ)?
        {
            require(finished(turn), BUSY)?;
            require(
                turn["itemsBackwardsCursor"].is_null() || turn["itemsBackwardsCursor"] == "",
                "The full turn could not be verified. No switch was confirmed.",
            )?;
            // Turns are newest first across pages. Items within each turn are
            // oldest first, so collect backwards and reverse exactly once below.
            for item in turn["items"].as_array_mut().ok_or(READ)?.iter_mut().rev() {
                let (kind, payload) = match item["type"].as_str().ok_or(READ)? {
                    "userMessage" => {
                        require(item["content"].is_array(), READ)?;
                        ("userMessage", &mut item["content"])
                    }
                    "agentMessage" => {
                        require(item["text"].is_string(), READ)?;
                        ("agentMessage", &mut item["text"])
                    }
                    _ => continue,
                };
                payload.sort_all_objects();
                let bytes = serde_json::to_vec(&(kind, payload)).map_err(|_| READ)?;
                hashes.push(Sha256::digest(bytes).into());
            }
        }
        cursor = next_cursor(&page, &mut seen)?;
        if cursor.is_none() {
            break;
        }
    }
    hashes.reverse();
    Ok(hashes)
}

pub(super) fn verify_copy(s: &mut dyn Rpc, id: &str, expected: &History) -> Result<()> {
    // Allow time for a newly forked history to appear. Only reads are retried.
    for attempt in 0..6 {
        if attempt != 0 {
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
        if &history(s, id)? == expected {
            return Ok(());
        }
    }
    Err("The visible message history differs. Check the branch before retrying.".into())
}
