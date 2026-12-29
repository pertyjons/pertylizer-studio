//! One bounded snapshot per client. Paging never reads a moving console.
use super::tools::INVALID;
use crate::console::Entry;
use pert_ui_mcp::ToolFailure;
use serde_json::{Value, json};

/// The largest page as text inside a JSON frame.
pub(super) const RESULT: usize = 15 * 1024;

/// The bytes a page needs as text inside a JSON frame, with its escapes.
pub(super) fn encoded(value: &Value) -> usize {
    Value::String(value.to_string()).to_string().len()
}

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

    pub(super) fn page(&self, offset: usize) -> Result<Value, ToolFailure> {
        if offset != 0 && offset >= self.0.len() {
            return Err(ToolFailure::new(
                INVALID,
                "Invalid activity offset. Omit it to start again",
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
                return Err(ToolFailure::new(
                    "too_large",
                    "Activity entry exceeds reply limit",
                ));
            }
            end = offset.midpoint(end);
        }
    }
}
