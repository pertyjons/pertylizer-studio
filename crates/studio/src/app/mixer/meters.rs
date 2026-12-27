//! Meter repainting must not rebuild the strip's gesture hosts.
use super::*;
use perty_engine::quantities::Amplitude;
use perty_render::owned_patch::jobs::{ObservationTarget, arrangement_playback::MixerLevels};
use std::sync::Arc;

pub(super) fn display(
    levels: ReadSignal<Option<Arc<MixerLevels>>>,
    id: StripId,
    unbound: bool,
) -> Element {
    let target = match id {
        StripId::Track(track) => ObservationTarget::TrackChannel { track },
        StripId::Return(bus) => ObservationTarget::ReturnBus { bus },
    };
    Dynamic::new(levels, move |_, input| {
        let data = input
            .as_ref()
            .and_then(|levels| levels.sources.get(&target));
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
        let mut rows = vec![
            Label::new(status)
                .style(TextStyle::Caption)
                .key("membership"),
        ];
        let sides = data
            .filter(|_| input.as_ref().is_some_and(|l| l.unavailable.is_none()))
            .map(|r| r.peak.sides());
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
            rows.push(ProgressBar::new(progress).key(format!("level-{side}")));
        }
        Column::new(rows).gap(2).key("readings")
    })
    .key("meter")
}
