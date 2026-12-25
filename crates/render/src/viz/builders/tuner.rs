//! Tuner dial.
use super::*;

/// Build a 2D harmonic tuner readout scene (cents gauge `-50..+50` + note name + Hz).
pub fn build_tuner_scene(estimate: Option<PitchEstimate>, scene: &mut VizScene) {
    scene.clear();
    scene.title = "Tuner".to_owned();

    // Center 0-cent target line.
    scene.push(VizPrimitive::MarkerLine {
        horizontal: false,
        pos: 0.5,
        label: Some("0c".to_owned()),
        role: VizRole::GridMajor,
    });
    for &c in &[-50.0_f32, -25.0, 25.0, 50.0] {
        let x = 0.5 + (c / 100.0);
        scene.push(VizPrimitive::GridLine {
            start: VizPoint::new(x, 0.45),
            end: VizPoint::new(x, 0.75),
            role: VizRole::GridMinor,
        });
    }

    match estimate {
        Some(est) => {
            let x = (0.5 + est.cents / 100.0).clamp(0.0, 1.0);
            let role = if est.cents.abs() <= 5.0 {
                VizRole::MeterNominal
            } else if est.cents.abs() <= 15.0 {
                VizRole::MeterWarning
            } else {
                VizRole::MeterClip
            };
            scene.push(VizPrimitive::MarkerLine {
                horizontal: false,
                pos: x,
                label: None,
                role,
            });
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(0.5, 0.30),
                text: format!(
                    "{}  ({:.2} Hz, {:+.1} cents)",
                    est.note_name(),
                    est.frequency.as_f32(),
                    est.cents
                ),
                role,
                align: LabelAlign::Center,
            });
        }
        None => {
            scene.push(VizPrimitive::Label {
                at: VizPoint::new(0.5, 0.30),
                text: "---".to_owned(),
                role: VizRole::AxisLabel,
                align: LabelAlign::Center,
            });
        }
    }
}
