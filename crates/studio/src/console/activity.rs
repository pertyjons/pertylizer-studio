//! Bounded console history and optional activity filters.
use super::*;
use pert_ui::{Choice, Grid, Select, Track, View};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Entry {
    timestamp: String,
    pub(crate) elapsed: Duration,
    pub(crate) source: Source,
    pub(crate) level: Level,
    pub(crate) message: String,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct History(Vec<Entry>);

#[derive(Clone, Default, PartialEq)]
pub(super) struct Output {
    pub(super) text: String,
    pub(super) starts: Vec<(usize, Level)>,
}

impl History {
    fn push(&mut self, entry: Entry) {
        self.0.insert(0, entry);
        let mut bytes = MAX_OUTPUT_BYTES;
        let mut lines = MAX_LINES;
        let mut keep = 0;
        for item in &mut self.0 {
            let prefix = prefix_len(&item.timestamp, item.source);
            if bytes <= prefix || lines == 0 {
                break;
            }
            bytes -= prefix;
            let end = item
                .message
                .match_indices('\n')
                .nth(lines - 1)
                .map_or(item.message.len(), |(i, _)| i);
            item.message
                .truncate(end.min(item.message.floor_char_boundary(bytes)));
            keep += 1;
            bytes = bytes.saturating_sub(item.message.len() + 1);
            lines -= 1 + item.message.matches('\n').count();
        }
        self.0.truncate(keep);
    }

    pub(super) fn output(
        &self,
        detailed: bool,
        source: Option<Source>,
        level: Option<Level>,
        query: &str,
    ) -> Output {
        let query = query.trim().to_lowercase();
        let mut output = Output::default();
        for entry in &self.0 {
            if detailed
                && (source.is_some_and(|s| s != entry.source)
                    || level.is_some_and(|l| l != entry.level)
                    || (!query.is_empty()
                        && !entry.source.label().to_lowercase().contains(&query)
                        && !entry.message.to_lowercase().contains(&query)))
            {
                continue;
            }
            if !output.text.is_empty() {
                output.text.push('\n');
            }
            output.starts.push((output.text.len(), entry.level));
            output.text.push_str(&entry.timestamp);
            output.text.push(' ');
            if detailed {
                let time = entry.elapsed.as_secs();
                output.text.push_str(&format!(
                    "+{:02}:{:02}:{:02} [{}] ",
                    time / 3600,
                    time / 60 % 60,
                    time % 60,
                    entry.level.label()
                ));
            }
            output.text.push('[');
            output.text.push_str(entry.source.label());
            output.text.push_str("] ");
            output.text.push_str(&entry.message);
        }
        output
    }
}

impl Console {
    #[cfg(any(test, target_os = "linux"))]
    pub(crate) fn entries(&self) -> Result<Vec<Entry>, RuntimeError> {
        Ok(self.history.get()?.0)
    }

    pub(crate) fn record(&self, source: Source, level: Level, message: &str) {
        self.record_messages(source, level, &[message]);
    }

    pub(super) fn record_messages(
        &self,
        source: Source,
        level: Level,
        messages: &[impl AsRef<str>],
    ) {
        let mut nonempty = messages
            .iter()
            .map(AsRef::as_ref)
            .filter(|text| !text.is_empty())
            .peekable();
        if nonempty.peek().is_none() {
            return;
        }
        let elapsed = self.started.elapsed();
        let timestamp = utc_time(SystemTime::now());
        let limit = MAX_MESSAGE_BYTES - prefix_len(&timestamp, source);
        if let Err(error) = self.history.update(|history| {
            for message in nonempty {
                history.push(Entry {
                    timestamp: timestamp.clone(),
                    elapsed,
                    source,
                    level,
                    message: bounded_text(message, limit),
                });
            }
        }) {
            for message in messages {
                eprintln!(
                    "Studio console failed to record [{}] {}: {error}",
                    source.label(),
                    message.as_ref()
                );
            }
        }
    }
}

fn utc_time(now: SystemTime) -> String {
    let Ok(since_epoch) = now.duration_since(UNIX_EPOCH) else {
        return "--:--:-- UTC".into();
    };
    let seconds = since_epoch.as_secs();
    format!(
        "{:02}:{:02}:{:02} UTC",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn prefix_len(timestamp: &str, source: Source) -> usize {
    timestamp.len() + source.label().len() + " [] ".len()
}

fn bounded_text(message: &str, limit: usize) -> String {
    let mut text = String::new();
    for ch in message.chars() {
        if text.len() + ch.len_utf8() > limit {
            text.truncate(text.floor_char_boundary(limit - '…'.len_utf8()));
            text.push('…');
            break;
        }
        text.push(if ch.is_control() && ch != '\n' {
            ' '
        } else {
            ch
        });
    }
    text
}

pub(super) struct Activity {
    pub(super) toggle: Element,
    pub(super) filters: Element,
    pub(super) shown: ReadSignal<Output>,
}

impl Activity {
    pub(super) fn new(ui: &Runtime, history: &ReadSignal<History>) -> Result<Self, RuntimeError> {
        let expanded = ui.signal(false);
        let source = ui.signal(None);
        let level = ui.signal(None);
        let query = ui.signal(String::new());
        let shown = ReadSignal::combine(
            (history, &source, &level, &query, &expanded),
            |(history, source, level, query, expanded)| {
                history.output(*expanded, *source, *level, query)
            },
        )?;
        let sources = [
            Source::Project,
            Source::Audio,
            Source::History,
            Source::Recovery,
            Source::Settings,
        ];
        let levels = [Level::Info, Level::Warning, Level::Error];
        let by_source = Select::new(
            ui,
            source.clone(),
            std::iter::once(Choice::new(None, "All sources"))
                .chain(sources.map(|s| Choice::new(Some(s), s.label()))),
        )
        .map_err(pert_ui::ApplicationError::new)?;
        let by_level = Select::new(
            ui,
            level.clone(),
            std::iter::once(Choice::new(None, "All levels"))
                .chain(levels.map(|l| Choice::new(Some(l), l.label()))),
        )
        .map_err(pert_ui::ApplicationError::new)?;
        let search = TextField::new(query.clone())
            .placeholder("Search activity")
            .key("activity-search");
        let search = search.with_label("Search activity");
        let reset = header_action(
            "reset-activity",
            Icon::Refresh,
            "Reset activity filters",
            move |_| {
                source.set(None)?;
                level.set(None)?;
                query.set(String::new())
            },
        );
        let row = Grid::new(
            [
                Track::weighted(1.)?,
                Track::fixed(112.into()),
                Track::fixed(104.into()),
                Track::fixed(28.into()),
            ],
            [
                search,
                by_source.key("activity-source").with_label("Source"),
                by_level.key("activity-level").with_label("Level"),
                reset,
            ],
        )?
        .align(pert_ui::Align::Stretch);
        let filters = View::new(row.key("activity-controls"))
            .visible_signal(expanded.read_only())
            .key("activity-view");
        let toggle = header_action(
            "toggle-activity",
            Icon::Search,
            "Show or hide activity filters",
            move |_| expanded.update(|open| *open = !*open),
        );
        Ok(Self {
            toggle,
            filters,
            shown,
        })
    }
}
