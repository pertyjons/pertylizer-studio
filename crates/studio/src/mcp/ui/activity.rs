//! One bounded snapshot per client. Paging never reads a moving console.
use super::{Code, RESULT, Refusal, Reply, encoded};
use crate::console::Entry;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Snapshot(Vec<Value>);

impl Snapshot {
    pub(super) fn new(entries: Vec<Entry>) -> Self {
        let mut rows = Vec::new();
        for entry in entries {
            let mut message = entry.message.as_str();
            loop {
                // A quote or backslash can take four bytes inside an MCP text block.
                let end = message.floor_char_boundary(RESULT / 5);
                let (part, rest) = message.split_at(end);
                rows.push(json!({
                    "elapsed_ms": entry.elapsed.as_millis(),
                    "source": entry.source.label(),
                    "level": entry.level.label(),
                    "message": part,
                    "continued": !rest.is_empty(),
                }));
                if rest.is_empty() {
                    break;
                }
                message = rest;
            }
        }
        Self(rows)
    }

    pub(super) fn page(&self, offset: usize) -> Reply {
        if offset != 0 && offset >= self.0.len() {
            return Err(Refusal::new(
                Code::InvalidRequest,
                "Invalid activity offset",
            ));
        }
        let mut end = self.0.len();
        loop {
            let mut page =
                json!({"entries": &self.0[offset..end], "truncated": end < self.0.len()});
            if end < self.0.len() {
                page["next_offset"] = json!(end);
            }
            if encoded(&page) <= RESULT {
                return Ok(page);
            }
            if end - offset <= 1 {
                return Err(Refusal::new(
                    Code::Unavailable,
                    "Activity entry exceeds reply limit",
                ));
            }
            end = offset.midpoint(end);
        }
    }
}
