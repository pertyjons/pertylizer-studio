//! Runtime-wide Studio output. Only UI-side message producers write here.
mod activity;
mod gutter;
use crate::components::panels::header_action;
use crate::components::status::Message;
#[cfg(target_os = "linux")]
pub(crate) use activity::Entry;
use activity::History;
pub(crate) use activity::Level;
use pert_ui::{Icon, StripeGroup, ToolEdge, ToolWindow, prelude::*};

const MAX_LINES: usize = 100;
const MAX_OUTPUT_BYTES: usize = 8192;
const MAX_MESSAGE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Settings,
    Project,
    Audio,
    History,
    Recovery,
}

impl Source {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Settings => "Settings",
            Self::Project => "Project",
            Self::Audio => "Audio",
            Self::History => "History",
            Self::Recovery => "Recovery",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Console {
    history: Signal<History>,
    started: std::time::Instant,
}

impl Console {
    pub(crate) fn new(ui: &Runtime) -> Self {
        Self {
            history: ui.signal(History::default()),
            started: std::time::Instant::now(),
        }
    }

    pub(crate) fn status(&self, ui: &Runtime, source: Source) -> Status {
        Status {
            line: EditorStatus::new(ui, Some(self), source),
            level: Level::Info,
        }
    }

    pub(crate) fn panel(&self, ui: &Runtime) -> Result<ToolWindow, RuntimeError> {
        let output = self.history.clone();
        let frozen = ui.signal(None::<History>);
        let history = ReadSignal::combine((&output, &frozen), |(live, paused)| {
            paused.as_ref().unwrap_or(live).clone()
        })?;
        let activity = activity::Activity::new(ui, &history)?;
        let shown = activity.shown;
        let text = gutter::Gutter::new(shown.clone())?;
        // Hidden filters take no room above the output.
        let lines = ScrollArea::new(text.key("console-gutter")).key("console-scroll");
        let body = Column::new([activity.filters, lines.with_grow(1)])
            .gap(0)
            .align(pert_ui::Align::Stretch);
        let resume = frozen.clone();
        let clear = self.history.clone();
        let paused = frozen.map(Option::is_some)?;
        let pause = Dynamic::new(paused, move |_, &paused| {
            let (icon, name) = if paused {
                (Icon::PlayArrow, "Resume console output")
            } else {
                (Icon::Pause, "Pause console output")
            };
            let frozen = frozen.clone();
            let output = output.clone();
            header_action("pause-console", icon, name, move |_| {
                frozen.set(if frozen.get()?.is_some() {
                    None
                } else {
                    Some(output.get()?)
                })
            })
        });
        let actions = Row::new([
            activity.toggle,
            pause.key("console-playback"),
            header_action(
                "copy-console",
                Icon::Copy,
                "Copy all console text",
                move |cx| cx.set_clipboard_text(&shown.get()?.text),
            ),
            header_action("clear-console", Icon::Delete, "Clear console", move |_| {
                clear.set(History::default())?;
                resume.set(None)
            }),
        ])
        .gap(0);
        Ok(
            ToolWindow::new("console", "Console", body.key("console-body"))
                .actions(actions.key("console-actions"))
                .edge(ToolEdge::Bottom)
                .group(StripeGroup::End)
                .movable(false)
                .expanded(false)
                .extent(Length::new(141.)?)
                .maximizable(true),
        )
    }
}

/// Record at the write site, before another action can replace the visible text.
/// Editors built without a mounted document have no session history.
#[derive(Clone)]
pub(crate) struct EditorStatus {
    value: Signal<Message>,
    console: Option<Console>,
    source: Source,
}

impl EditorStatus {
    pub(crate) fn new(ui: &Runtime, console: Option<&Console>, source: Source) -> Self {
        Self {
            value: ui.signal(Message::default()),
            console: console.cloned(),
            source,
        }
    }

    pub(crate) fn sibling(&self, ui: &Runtime) -> Self {
        Self::new(ui, self.console.as_ref(), self.source)
    }

    pub(crate) fn set(&self, message: Message) -> Result<(), RuntimeError> {
        if self.value.set_changed(message.clone())? {
            self.record(&message);
        }
        Ok(())
    }

    pub(crate) fn record(&self, message: &Message) {
        if let Some(console) = &self.console
            && !message.is_empty()
        {
            console.record(self.source, message.level(), &message.to_string());
        }
    }

    pub(crate) fn read_only(&self) -> ReadSignal<Message> {
        self.value.read_only()
    }

    /// The caller already logged the individual messages.
    pub(crate) fn show(&self, message: Message) -> Result<(), RuntimeError> {
        self.value.set(message)
    }
}

impl std::ops::Deref for EditorStatus {
    type Target = ReadSignal<Message>;
    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

/// A plain-text status with a default severity.
#[derive(Clone)]
pub(crate) struct Status {
    line: EditorStatus,
    level: Level,
}

impl Status {
    pub(crate) fn set(&self, message: String) -> Result<(), RuntimeError> {
        self.at(self.level, message)
    }

    /// Keep a single footer line while giving each diagnostic its own history entry.
    pub(crate) fn set_messages(&self, messages: &[String]) -> Result<(), RuntimeError> {
        // Preserve boundaries for equality even when a message contains the separator.
        let parts: Vec<_> = messages
            .iter()
            .map(|text| Message::at(self.level, text.clone()))
            .collect();
        let shown = Message::joined(&parts);
        if self.line.value.set_changed(shown)?
            && let Some(console) = &self.line.console
        {
            console.record_messages(self.line.source, self.level, messages);
        }
        Ok(())
    }

    #[must_use]
    pub(crate) fn with_level(mut self, level: Level) -> Self {
        self.level = level;
        self
    }

    pub(crate) fn error(&self, message: String) -> Result<(), RuntimeError> {
        self.at(Level::Error, message)
    }

    pub(crate) fn at(&self, level: Level, message: String) -> Result<(), RuntimeError> {
        self.line.set(Message::at(level, message))
    }

    pub(crate) fn editor(&self, ui: &Runtime) -> EditorStatus {
        self.line.sibling(ui)
    }

    /// Explicit actions still produce output when the footer already shows the result.
    pub(crate) fn announce(&self, level: Level, message: String) -> Result<(), RuntimeError> {
        let message = Message::at(level, message);
        self.line.show(message.clone())?;
        self.line.record(&message);
        Ok(())
    }

    /// Update the display between rate-limited log entries.
    pub(crate) fn refresh(&self, text: String) -> Result<(), RuntimeError> {
        self.line.show(Message::at(self.level, text))
    }

    /// Moves a running message on without another console line. A message that has
    /// come since stays.
    pub(crate) fn advance(&self, shown: &str, next: String) -> Result<bool, RuntimeError> {
        let now = self.line.get()?;
        let text = now.to_string();
        if text != shown {
            return Ok(false);
        }
        self.line
            .value
            .set_changed(Message::at(now.level(), next))?;
        Ok(true)
    }

    pub(crate) fn binding(&self) -> ReadSignal<Message> {
        self.line.read_only()
    }

    pub(crate) fn get(&self) -> Result<String, RuntimeError> {
        Ok(self.line.get()?.to_string())
    }
}

#[cfg(test)]
mod tests;
