//! Which notes play, and how they sound.
use super::*;

pub(super) struct Playing {
    pub(super) transpose: Number<f32>,
    pub(super) low: Number<i64>,
    pub(super) high: Number<i64>,
    pub(super) tuning: Setting<TuningSelection>,
    pub(super) velocity_amp: Number<f32>,
    pub(super) velocity_filter: Number<f32>,
    pub(super) midi: Setting<MidiChannelSelection>,
    pub(super) preview_octave: Number<i64>,
}

impl Playing {
    pub(super) fn new(
        ui: &mut Runtime,
        e: &Rc<Edit>,
        i: &InstrumentInstance,
    ) -> Result<Self, Error> {
        Ok(Self {
            transpose: Number::new(
                ui,
                e,
                i,
                control("Transpose", TRANSPOSE, 0.0),
                |i| i.performance.transpose.as_semitones().as_f32(),
                |_, i, v| {
                    let transpose = Transpose::try_from(Semitones::new(v)?)?;
                    Ok(set(i, P::Transpose(transpose)))
                },
            )?,
            low: Number::new(
                ui,
                e,
                i,
                control("Lowest key", KEYS, 0),
                |i| i64::from(i.performance.key_range.low().as_u8()),
                |_, i, v| {
                    let range = KeyRange::new(key(v)?, i.performance.key_range.high())
                        .map_err(|_| "The lowest key is above the highest key")?;
                    Ok(set(i, P::KeyRange(range)))
                },
            )?,
            high: Number::new(
                ui,
                e,
                i,
                control("Highest key", KEYS, 127),
                |i| i64::from(i.performance.key_range.high().as_u8()),
                |_, i, v| {
                    let range = KeyRange::new(i.performance.key_range.low(), key(v)?)
                        .map_err(|_| "The highest key is below the lowest key")?;
                    Ok(set(i, P::KeyRange(range)))
                },
            )?,
            tuning: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.tuning,
                |_, i, v| Ok(set(i, P::Tuning(v))),
            ),
            velocity_amp: Number::new(
                ui,
                e,
                i,
                control("Velocity to volume", UNIT, 1.0),
                |i| {
                    let amount = i.performance.velocity_amp_sensitivity;
                    amount.as_normalized().as_f32()
                },
                |_, i, v| Ok(set(i, P::VelocityAmpSensitivity(UnitValue::try_from(v)?))),
            )?,
            velocity_filter: Number::new(
                ui,
                e,
                i,
                control("Velocity to filter", UNIT, 0.0),
                |i| {
                    let amount = i.performance.velocity_filter_sensitivity;
                    amount.as_normalized().as_f32()
                },
                |_, i, v| {
                    let amount = UnitValue::try_from(v)?;
                    Ok(set(i, P::VelocityFilterSensitivity(amount)))
                },
            )?,
            midi: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.midi_channel,
                |_, i, v| Ok(set(i, P::MidiChannel(v))),
            ),
            preview_octave: Number::new(
                ui,
                e,
                i,
                control("Preview octave", PREVIEW_OCTAVE, 0),
                |i| i64::from(i.performance.preview_octave.as_i32()),
                |_, i, v| {
                    let octave = PreviewOctave::new(i32::try_from(v)?);
                    Ok(set(i, P::PreviewOctave(octave)))
                },
            )?,
        })
    }

    /// The controls in the order they follow the project.
    pub(super) fn controls(&self) -> [&dyn Follow; 8] {
        [
            &self.transpose,
            &self.low,
            &self.high,
            &self.tuning,
            &self.velocity_amp,
            &self.velocity_filter,
            &self.midi,
            &self.preview_octave,
        ]
    }
}
