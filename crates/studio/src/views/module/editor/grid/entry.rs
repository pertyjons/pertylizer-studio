//! Exact editors compare the displayed field with the current document on every save.
use super::*;
use crate::components::status::Message;
use perty_core::midi::MidiChannel;
use perty_project::{
    document::MidiChannelSelection as Channel,
    note_grid::{ChordPrefixCount, ChordSelection},
};

pub(super) struct Draft {
    target: Target,
    base: String,
}
impl Draft {
    pub(super) fn new(target: &Target, base: &str) -> Self {
        Self {
            target: target.clone(),
            base: base.to_owned(),
        }
    }
    pub(super) fn publish(&self, token: String) -> Result<(), Error> {
        let target = &self.target;
        let values = target.owner.borrow().module_values(target.node)?;
        let current = values
            .get(&target.path)
            .ok_or("Field removed during editing.")?;
        if serde_json::to_string(current)? != self.base {
            return Err("Field changed during editing. Reload before saving.".into());
        }
        Commit::publish(target, &[(target.path.clone(), token)], target.revision())
    }
    pub(super) fn token(&self, token: String) -> Result<(), RuntimeError> {
        self.target
            .status
            .set(Message::outcome(self.publish(token)))
    }
    fn typed(&self, value: impl serde::Serialize) -> Result<(), RuntimeError> {
        match serde_json::to_string(&value) {
            Ok(token) => self.token(token),
            Err(error) => self.target.status.set(Message::error(error)),
        }
    }
    pub(super) fn save(&self, value: Value) -> Result<(), RuntimeError> {
        self.token(value.to_string())
    }
}

pub(in crate::views::module) fn row(
    domain: Exact,
    label: &str,
    token: &Signal<String>,
    target: &Target,
    expanded: bool,
) -> Element {
    let widget = Widget::exact(domain, target.path.trim_start_matches('/'));
    if let Some(widget @ (Widget::Target | Widget::Tap | Widget::Detector)) = widget {
        return reference::element(widget, token, target)
            .unwrap_or_else(|e| Label::new(e.to_string()).key("error"));
    }
    let target = target.clone();
    let label = label.to_owned();
    Dynamic::new(token.read_only(), move |ui, token| {
        if domain == Exact::Rate && !expanded {
            return rate(ui, token, target.clone(), false)
                .unwrap_or_else(|e| Label::new(e.to_string()).key("error"));
        }
        if let Some(widget) = widget
            && (expanded || widget == Widget::Name)
        {
            return structured(ui, widget, token, target.clone())
                .unwrap_or_else(|e| Label::new(e.to_string()).key("error"));
        }
        let draft = Draft::new(&target, token);
        let mut key = "value";
        let text = match serde_json::from_str::<Value>(token) {
            Ok(value) => match domain {
                Exact::Steps | Exact::Intervals | Exact::Offsets => {
                    key = "sequence";
                    value
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(Value::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default()
                }
                Exact::ChordSelection => match serde_json::from_value(value) {
                    Ok(ChordSelection::All) => "All".into(),
                    Ok(ChordSelection::Prefix(count)) => count.get().to_string(),
                    Err(error) => return Label::new(error.to_string()).key("error"),
                },
                Exact::Channel => match serde_json::from_value(value) {
                    Ok(Channel::Omni {}) => "Omni".into(),
                    Ok(Channel::Channel(channel)) => channel.as_u8().to_string(),
                    Err(error) => return Label::new(error.to_string()).key("error"),
                },
                Exact::Seed => value.as_str().unwrap_or(token).to_owned(),
                _ => token.clone(),
            },
            Err(error) => return Label::new(error.to_string()).key("error"),
        };
        let unit = (domain == Exact::Ticks).then_some("ticks");
        let entry = InlineText::controlled(text, move |_, text| {
            let text = text.trim();
            let number = || text.parse::<u64>().map(Value::from);
            let value = match domain {
                Exact::ChordSelection => {
                    let selection = if text.eq_ignore_ascii_case("all") {
                        ChordSelection::All
                    } else if let Ok(count) = text.parse() {
                        ChordSelection::Prefix(ChordPrefixCount::new(count))
                    } else {
                        return draft
                            .target
                            .status
                            .set("Enter All or a prefix count.".into());
                    };
                    return draft.typed(selection);
                }
                Exact::Channel => {
                    let channel = if text.eq_ignore_ascii_case("omni") {
                        Channel::Omni {}
                    } else if let Ok(raw) = text.parse::<u8>()
                        && let Ok(channel) = MidiChannel::new(raw)
                    {
                        Channel::Channel(channel)
                    } else {
                        return draft
                            .target
                            .status
                            .set("Enter Omni or a MIDI channel from 1 to 16.".into());
                    };
                    return draft.typed(channel);
                }
                Exact::Steps | Exact::Intervals | Exact::Offsets => {
                    return draft.token(format!("[{text}]"));
                }
                Exact::Ticks => number(),
                Exact::Seed => text
                    .parse::<u64>()
                    .map(|seed| Value::String(seed.to_string())),
                _ => return draft.token(text.to_owned()),
            };
            match value {
                Ok(value) => draft.save(value),
                Err(_) => draft
                    .target
                    .status
                    .set("Enter an unsigned integer or a supported named setting.".into()),
            }
        })
        .key(key);
        let entry = entry.with_label(label.clone());
        if let Some(unit) = unit {
            Row::new([entry, Label::new(unit).key("unit")])
                .gap(4)
                .key("quantity")
        } else {
            entry
        }
    })
    .key(if domain == Exact::Reference {
        "reference"
    } else {
        "grid-entry"
    })
}
