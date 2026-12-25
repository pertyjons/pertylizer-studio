//! Tracker display settings and tools.
use super::*;
use crate::components::toolbar;

#[derive(Clone)]
pub(in crate::app::roll) struct Settings {
    pub enabled: Signal<bool>,
    pub(super) record: Signal<bool>,
    pub(super) octave: Signal<MidiNote>,
    pub(super) velocity: Signal<Level>,
    pub(super) length: Signal<TickSpan>,
    pub(super) advance: Signal<TickSpan>,
    pub spacing: Signal<Option<TickSpan>>,
    pub compact: Signal<bool>,
    pub hex: Signal<bool>,
    pub map: Signal<bool>,
}

impl Settings {
    pub fn new(ui: &Runtime, enabled: Signal<bool>) -> Self {
        Self {
            enabled,
            record: ui.signal(false),
            octave: ui.signal(LOW),
            velocity: ui.signal(Level(NoteVelocity::new(UnitValue::MAX))),
            length: ui.signal(STEP),
            advance: ui.signal(STEP),
            spacing: ui.signal(None),
            compact: ui.signal(false),
            hex: ui.signal(true),
            map: ui.signal(true),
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
        toolbar::Tools::default()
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
                    "compact",
                    Toggle::new(self.compact.clone(), "Compact"),
                    "Show only notes, without velocity and length, to fit more voices",
                ),
            ])
            .build(ui, "tracker-actions")
    }
}
