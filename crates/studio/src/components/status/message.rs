//! What a status line says: how serious it is, in words that can link to the project.
use crate::{console::Level, document::Error};
use perty_project::identity::{BusId, GraphId, InstrumentId, PlacementId, SampleMapId, TrackId};
use std::fmt;

/// A part of the project that a message can link to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Track(TrackId),
    Clip(PlacementId),
    Instrument(InstrumentId),
    Return(BusId),
    ModGrid(GraphId),
    SampleMap(SampleMapId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Text(String),
    Link(String, Place),
}

/// A message without parts clears the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Message {
    level: Level,
    parts: Vec<Part>,
}

impl Default for Message {
    fn default() -> Self {
        Self {
            level: Level::Info,
            parts: Vec::new(),
        }
    }
}

impl Message {
    pub(crate) fn at(level: Level, text: String) -> Self {
        let parts = if text.is_empty() {
            Vec::new()
        } else {
            vec![Part::Text(text)]
        };
        Self { level, parts }
    }
    /// Something was done, or can be done.
    pub(crate) fn info(text: impl Into<String>) -> Self {
        Self::at(Level::Info, text.into())
    }
    /// Nothing happened, and the user can do something about it.
    pub(crate) fn warning(text: impl Into<String>) -> Self {
        Self::at(Level::Warning, text.into())
    }
    /// Something failed.
    pub(crate) fn error(error: impl fmt::Display) -> Self {
        Self::at(Level::Error, error.to_string())
    }
    /// Clears the line, or says why an edit failed.
    pub(crate) fn outcome<T, E: fmt::Display>(result: Result<T, E>) -> Self {
        result.map_or_else(Self::error, |_| Self::default())
    }
    /// Several messages in a row, as serious as the most serious of them.
    pub(crate) fn joined<'a>(messages: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut joined = Self::default();
        for message in messages.into_iter().filter(|message| !message.is_empty()) {
            if !joined.is_empty() {
                joined = joined.text("·");
            }
            joined.level = joined.level.max(message.level);
            joined.parts.extend(message.parts.iter().cloned());
        }
        joined
    }
    #[must_use]
    pub(crate) fn text(mut self, text: impl Into<String>) -> Self {
        self.parts.push(Part::Text(text.into()));
        self
    }
    #[must_use]
    pub(crate) fn link(mut self, name: impl Into<String>, place: Place) -> Self {
        self.parts.push(Part::Link(name.into(), place));
        self
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
    pub(crate) fn level(&self) -> Level {
        self.level
    }
    pub(crate) fn parts(&self) -> &[Part] {
        &self.parts
    }
}

/// Fixed text tells what to do first, so it is a warning.
impl From<&str> for Message {
    fn from(text: &str) -> Self {
        Self::warning(text)
    }
}

/// An edit can refuse with a message of its own, which keeps its level and links.
impl std::error::Error for Message {}

impl From<Error> for Message {
    fn from(error: Error) -> Self {
        (error.downcast::<Self>()).map_or_else(Self::error, |message| *message)
    }
}

/// The whole message on one line.
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, part) in self.parts.iter().enumerate() {
            let after_link = index
                .checked_sub(1)
                .and_then(|before| self.parts.get(before))
                .is_some_and(|before| matches!(before, Part::Link(..)));
            match part {
                Part::Link(name, _) if after_link => write!(f, ", {name}")?,
                Part::Link(text, _) | Part::Text(text) if index > 0 => write!(f, " {text}")?,
                Part::Link(text, _) | Part::Text(text) => f.write_str(text)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl Message {
    pub(crate) fn contains(&self, text: &str) -> bool {
        self.to_string().contains(text)
    }
    /// Where the links go, in order.
    pub(crate) fn places(&self) -> Vec<Place> {
        let place = |part: &Part| match part {
            Part::Link(_, place) => Some(*place),
            Part::Text(_) => None,
        };
        self.parts.iter().filter_map(place).collect()
    }
}

#[cfg(test)]
impl PartialEq<&str> for Message {
    fn eq(&self, text: &&str) -> bool {
        let line = self.to_string();
        line == *text
    }
}

#[cfg(test)]
mod tests;
