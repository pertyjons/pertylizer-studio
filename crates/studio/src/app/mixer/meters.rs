//! Meter repainting must not rebuild the strip's gesture hosts.
use super::*;
use crate::app::playback::MeterWindow;
use perty_engine::quantities::Amplitude;
use perty_render::owned_patch::jobs::ObservationTarget;

impl Mixer {
    pub(in crate::app) fn master_page(
        &self,
        levels: ReadSignal<Option<Rc<MeterWindow>>>,
    ) -> Element {
        Column::new([
            master_display(levels),
            volume(&self.master),
            Label::new("Gain").key("gain"),
        ])
        .gap(6)
        .align(Align::Center)
        .key("master-mix")
    }
}

pub(super) fn master_display(levels: ReadSignal<Option<Rc<MeterWindow>>>) -> Element {
    Dynamic::new(levels, move |_, levels| {
        // Channels can lack readings while the master has them.
        match levels.as_ref().map(|window| window.show()) {
            Some(levels) if levels.master_gap => readings("Meter gap".to_owned(), Some([None; 2])),
            levels => readings(
                "Peak · dBFS".to_owned(),
                levels.map(|levels| levels.master.sides()),
            ),
        }
    })
    .key("master-meter")
}

pub(super) fn display(
    levels: ReadSignal<Option<Rc<MeterWindow>>>,
    id: StripId,
    unbound: bool,
) -> Element {
    let target = match id {
        StripId::Track(track) => ObservationTarget::TrackChannel { track },
        StripId::Return(bus) => ObservationTarget::ReturnBus { bus },
    };
    Dynamic::new(levels, move |_, window| {
        let input = window.as_ref().map(|window| window.show());
        let data = input.and_then(|levels| levels.sources.get(&target));
        let status = match (input, data) {
            (None, _) => "Peak · dBFS".to_owned(),
            (Some(levels), _) if levels.unavailable.is_some() => {
                levels.unavailable.clone().unwrap_or_default()
            }
            (_, None) if unbound => "Unbound".into(),
            (_, None) => "No rendered channel".into(),
            (_, Some(reading)) if reading.tracks.len() > 1 => {
                let ids = reading
                    .tracks
                    .iter()
                    .map(|t| t.as_u64().to_string())
                    .collect::<Vec<_>>();
                format!("Shared · {}", ids.join(", "))
            }
            _ => "Peak · dBFS".into(),
        };
        let sides = data
            .filter(|_| input.is_some_and(|l| l.unavailable.is_none()))
            .map(|r| r.peak.sides());
        readings(status, sides)
    })
    .key("meter")
}

fn readings(status: String, sides: Option<[Option<Amplitude>; 2]>) -> Element {
    let mut rows = vec![
        Label::new(status)
            .style(TextStyle::Caption)
            .key("membership"),
    ];
    for (side, value) in ["L", "R"].into_iter().zip(sides.unwrap_or_default()) {
        let (text, fraction) = match value {
            None => (if sides.is_some() { "N/A" } else { "—" }.to_owned(), 0.),
            Some(Amplitude::SILENT) => ("−∞".to_owned(), 0.),
            Some(peak) => {
                let db = 20. * peak.as_f32().log10();
                let over = if peak.as_f32() > 1. { " OVER" } else { "" };
                (format!("{db:.1}{over}"), (1. + db / 60.).clamp(0., 1.))
            }
        };
        rows.push(
            Label::new(format!("{side}  {text}"))
                .style(TextStyle::Caption)
                .key(format!("peak-{side}")),
        );
        let progress = pert_ui::parameter::NormalizedValue::try_from(fraction)
            .map_or(ProgressStatus::Idle, ProgressStatus::Determinate);
        rows.push(
            ProgressBar::new(progress)
                .key(format!("level-{side}"))
                .with_label(format!("Peak level {side}")),
        );
    }
    Column::new(rows).gap(2).key("readings")
}

/// Live gain-reduction meter for dynamics effects (`Compressor`, `NoiseGate`).
pub(super) fn gain_reduction(
    levels: ReadSignal<Option<Rc<MeterWindow>>>,
    node: perty_project::identity::NodeId,
    max_db: f32,
) -> Element {
    let scale = max_db.max(1.0);
    Dynamic::new(levels, move |_, window| {
        let gr = window
            .as_ref()
            .map(|w| w.show())
            .filter(|levels| levels.unavailable.is_none())
            .and_then(|levels| levels.gain_reduction.get(&node).copied());
        let (text, fraction) = match gr {
            None => ("GR  —".to_owned(), 0.0),
            Some(db) if db <= 0.05 => ("GR  0.0 dB".to_owned(), 0.0),
            Some(db) => (format!("GR  −{db:.1} dB"), (db / scale).clamp(0.0, 1.0)),
        };
        let progress = pert_ui::parameter::NormalizedValue::try_from(fraction)
            .map_or(ProgressStatus::Idle, ProgressStatus::Determinate);
        Column::new([
            Label::new(text)
                .style(TextStyle::Caption)
                .key("gr-readout"),
            ProgressBar::new(progress)
                .key("gr-bar")
                .with_label("Gain reduction"),
        ])
        .gap(2)
        .key("gr-meter")
    })
    .key(format!("gr-{}", node.as_u64()))
}
