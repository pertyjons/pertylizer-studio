//! Runtime-wide Studio output. Only UI-side message producers write here.
use crate::components::panels::header_action;
use pert_ui::{Icon, SelectableText, StripeGroup, TextStyle, ToolEdge, ToolWindow, prelude::*};

const MAX_LINES: usize = 100;
const MAX_OUTPUT_BYTES: usize = 8192;
const MAX_MESSAGE_BYTES: usize = 4096;

#[derive(Clone, Copy)]
pub(crate) enum Source {
    Settings,
    Project,
    Audio,
    History,
    Recovery,
}

impl Source {
    fn label(self) -> &'static str {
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
    output: Signal<String>,
}

impl Console {
    pub(crate) fn new(ui: &Runtime) -> Self {
        Self {
            output: ui.signal(String::new()),
        }
    }

    pub(crate) fn status(&self, ui: &Runtime, source: Source) -> Status {
        Status {
            value: ui.signal(String::new()),
            console: self.clone(),
            source,
        }
    }

    pub(crate) fn print(&self, source: Source, message: &str) {
        if message.is_empty() {
            return;
        }
        let source = source.label();
        if let Err(error) = self.output.update(|output| {
            // Keep the most recent lines visible at the top without moving the viewport.
            let mut next = format!("[{source}] ");
            for ch in message.chars() {
                if next.len() + ch.len_utf8() > MAX_MESSAGE_BYTES {
                    next.truncate(next.floor_char_boundary(MAX_MESSAGE_BYTES - '…'.len_utf8()));
                    next.push('…');
                    break;
                }
                next.push(if ch.is_control() && ch != '\n' {
                    ' '
                } else {
                    ch
                });
            }
            if !output.is_empty() {
                next.push('\n');
                next.push_str(output);
            }
            let end = next
                .match_indices('\n')
                .nth(MAX_LINES - 1)
                .map_or(next.len(), |(i, _)| i);
            next.truncate(end.min(next.floor_char_boundary(MAX_OUTPUT_BYTES)));
            *output = next;
        }) {
            // Console history is secondary to the already delivered footer message.
            eprintln!("Studio console failed to record [{source}] {message}: {error}");
        }
    }

    pub(crate) fn panel(&self, ui: &Runtime) -> Result<ToolWindow, RuntimeError> {
        let frozen = ui.signal(None::<String>);
        let shown = ReadSignal::combine((&self.output, &frozen), |(live, paused)| {
            paused.as_ref().unwrap_or(live).clone()
        })?;
        let text = SelectableText::new(shown.clone()).style(TextStyle::MonospaceCaption);
        let output = self.output.clone();
        let resume = frozen.clone();
        let clear = self.output.clone();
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
            pause.key("console-playback"),
            header_action(
                "copy-console",
                Icon::Copy,
                "Copy all console text",
                move |cx| cx.set_clipboard_text(&shown.get()?),
            ),
            header_action("clear-console", Icon::Delete, "Clear console", move |_| {
                clear.set(String::new())?;
                resume.set(None)
            }),
        ])
        .gap(0);
        Ok(ToolWindow::new(
            "console",
            "Console",
            ScrollArea::new(text.key("console-text")).key("console-scroll"),
        )
        .actions(actions.key("console-actions"))
        .edge(ToolEdge::Bottom)
        .group(StripeGroup::End)
        .movable(false)
        .expanded(false)
        .extent(Length::new(141.)?))
    }
}

/// A footer message that also leaves a copy in the console.
#[derive(Clone)]
pub(crate) struct Status {
    value: Signal<String>,
    console: Console,
    source: Source,
}

impl Status {
    pub(crate) fn set(&self, message: String) -> Result<(), RuntimeError> {
        if self.value.set_changed(message.clone())? {
            self.console.print(self.source, &message);
        }
        Ok(())
    }

    /// Explicit actions still produce output when the footer already shows the result.
    pub(crate) fn announce(&self, message: String) -> Result<(), RuntimeError> {
        self.value.set(message.clone())?;
        self.console.print(self.source, &message);
        Ok(())
    }

    pub(crate) fn binding(&self) -> ReadSignal<String> {
        self.value.read_only()
    }

    pub(crate) fn get(&self) -> Result<String, RuntimeError> {
        self.value.get()
    }
}

#[cfg(test)]
mod tests;
