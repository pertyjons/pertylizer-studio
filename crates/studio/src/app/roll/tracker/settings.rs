//! Tracker display settings and tools.
use super::*;
use crate::{app::curves, components::toolbar};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::roll) enum ColumnMode {
    Full,
    Notes,
    Compact,
}

#[derive(Clone)]
pub(in crate::app::roll) struct Settings {
    pub enabled: Signal<bool>,
    pub(super) record: Signal<bool>,
    pub(super) octave: Signal<MidiNote>,
    pub(super) velocity: Signal<Level>,
    pub(super) length: Signal<TickSpan>,
    pub(super) advance: Signal<TickSpan>,
    pub spacing: Signal<Option<TickSpan>>,
    compact: Signal<bool>,
    automation: Signal<bool>,
    pub hex: Signal<bool>,
    pub map: Signal<bool>,
    /// Every track of the arrangement instead of one pattern.
    pub song: Signal<bool>,
    /// How often the song has been left for a pattern. It then forgets its selection.
    pub(in crate::app::roll) visits: Signal<u32>,
    pub(super) copied: std::rc::Rc<std::cell::RefCell<Option<copied::Copied>>>,
    pub(super) copied_rows: std::rc::Rc<std::cell::RefCell<Option<curves::CopiedRows>>>,
}

/// The length of a row while Tracker is shown, for edits that keep notes in their voices.
pub(in crate::app::roll) fn rows(
    shown: &Signal<bool>,
    spacing: &Signal<Option<TickSpan>>,
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
) -> Result<Option<TickSpan>, RuntimeError> {
    let grid = snapshot.document().data().editor.row_grid;
    let project = TickSpan::new(grid.ticks_per_row.as_u64());
    let spacing = spacing.get()?.unwrap_or(project);
    Ok(shown.get()?.then_some(spacing))
}

impl Settings {
    pub fn new(ui: &Runtime, enabled: Signal<bool>, spacing: Signal<Option<TickSpan>>) -> Self {
        Self {
            enabled,
            record: ui.signal(false),
            octave: ui.signal(LOW),
            velocity: ui.signal(Level(NoteVelocity::new(UnitValue::MAX))),
            length: ui.signal(STEP),
            advance: ui.signal(STEP),
            spacing,
            compact: ui.signal(false),
            automation: ui.signal(true),
            hex: ui.signal(true),
            map: ui.signal(true),
            song: ui.signal(false),
            visits: ui.signal(0),
            copied: Default::default(),
            copied_rows: Default::default(),
        }
    }
    pub fn column_mode(&self, cx: &mut UpdateContext) -> Result<ColumnMode, RuntimeError> {
        if cx.read(&self.compact.read_only())? {
            Ok(ColumnMode::Compact)
        } else if cx.read(&self.automation.read_only())? {
            Ok(ColumnMode::Full)
        } else {
            Ok(ColumnMode::Notes)
        }
    }

    /// Whether keys are written into the pattern at the cursor.
    pub fn step_entry(&self) -> ReadSignal<bool> {
        self.record.read_only()
    }
    pub fn tools(
        &self,
        ui: &impl pert_ui::StateOwner,
        icons: &crate::icons::Icons,
        prefix: &str,
        arranging: bool,
    ) -> Result<Element, RuntimeError> {
        use pert_ui::{Choice, InlineSelect, Toggle};
        let lengths = || {
            [
                ("1/32", 120),
                ("1/16", 240),
                ("1/8", 480),
                ("1/4", 960),
                ("1/2", 1920),
            ]
        };
        let ticks = || lengths().map(|(name, n)| Choice::new(TickSpan::new(n), name));
        let pitches = (1..=8)
            .map(|octave| MidiNote::new((octave + 1) * 12).map(|n| Choice::new(n, note_name(n))))
            .collect::<Result<Vec<_>, _>>()
            .map_err(pert_ui::ApplicationError::new)?;
        let levels = [32u8, 64, 80, 96, 112, 127]
            .into_iter()
            .map(|v| {
                UnitValue::try_from(f32::from(v) / 127.)
                    .map(|u| Choice::new(Level(NoteVelocity::new(u)), v.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(pert_ui::ApplicationError::new)?;
        let select =
            |select: InlineSelect<_>, key: &str, label: &'static str, help: &'static str| {
                toolbar::explained(key, select.label(label), help)
            };
        let icons = &icons.tools;
        let tracks = arranging.then(|| {
            toolbar::explained(
                &format!("{prefix}-all-tracks"),
                Toggle::new(self.song.clone(), "All tracks"),
                "Show the notes of every track as the arrangement plays them",
            )
        });
        toolbar::Tools::default()
            .group(tracks)
            .group([
                toolbar::toggle(
                    &format!("{prefix}-step-record"),
                    &self.record,
                    icons.step_record.clone(),
                    "Step record: played keys write notes at the cursor",
                ),
                toolbar::explained(
                    "octave",
                    InlineSelect::new(ui, self.octave.clone(), pitches)
                        .map_err(pert_ui::ApplicationError::new)?
                        .label("Base"),
                    "Octave of the lowest computer key",
                ),
                toolbar::explained(
                    "velocity",
                    InlineSelect::new(ui, self.velocity.clone(), levels)
                        .map_err(pert_ui::ApplicationError::new)?
                        .label("Vel"),
                    "Velocity of new notes",
                ),
                select(
                    InlineSelect::new(ui, self.length.clone(), ticks())
                        .map_err(pert_ui::ApplicationError::new)?,
                    "length",
                    "Length",
                    "Length of new notes",
                ),
                select(
                    InlineSelect::new(
                        ui,
                        self.advance.clone(),
                        std::iter::once(Choice::new(TickSpan::new(0), "Stay")).chain(ticks()),
                    )
                    .map_err(pert_ui::ApplicationError::new)?,
                    "advance",
                    "Advance",
                    "How far the cursor moves after each new note",
                ),
            ])
            .group([
                toolbar::explained(
                    "spacing",
                    InlineSelect::new(
                        ui,
                        self.spacing.clone(),
                        std::iter::once(Choice::new(None, "Project")).chain(
                            lengths().map(|(name, n)| Choice::new(Some(TickSpan::new(n)), name)),
                        ),
                    )
                    .map_err(pert_ui::ApplicationError::new)?
                    .label("Rows"),
                    "Time between tracker rows",
                ),
                toolbar::explained(
                    &format!("{prefix}-hex"),
                    Toggle::new(self.hex.clone(), "Hex"),
                    "Show row numbers and velocities in hexadecimal",
                ),
                toolbar::explained(
                    &format!("{prefix}-automation"),
                    Toggle::new(self.automation.clone(), "Automation")
                        .enabled(self.compact.map(|compact| !compact)?),
                    "Show automation columns alongside notes. Compact hides them.",
                ),
                toolbar::explained(
                    "compact",
                    Toggle::new(self.compact.clone(), "Compact"),
                    "Show only notes, without their other columns and lanes, to fit more voices",
                ),
            ])
            .build(ui, "tracker-actions")
    }
}
