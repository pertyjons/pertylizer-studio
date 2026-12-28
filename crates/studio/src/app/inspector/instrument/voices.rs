//! How notes share voices.
use super::*;

pub(super) struct Voices {
    pub(super) allocation: Setting<AllocationMode>,
    pub(super) stealing: Setting<StealingStrategy>,
    pub(super) voices: Number<i64>,
    pub(super) detune: Number<f32>,
    pub(super) spread: Number<f32>,
    pub(super) own_glide: Setting<bool>,
    pub(super) glide: Number<f32>,
}

impl Voices {
    pub(super) fn new(
        ui: &mut Runtime,
        e: &Rc<Edit>,
        i: &InstrumentInstance,
    ) -> Result<Self, Error> {
        Ok(Self {
            allocation: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.allocation_mode,
                |_, i, v| Ok(set(i, P::AllocationMode(v))),
            ),
            stealing: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.stealing_strategy,
                |_, i, v| Ok(set(i, P::StealingStrategy(v))),
            ),
            voices: Number::new(
                ui,
                e,
                i,
                control("Voices", MAX_VOICES, 8),
                |i| i64::from(i.performance.max_voices.as_u32()),
                |_, i, v| {
                    let voices = VoiceLimit::try_from(u32::try_from(v)?)?;
                    Ok(set(i, P::MaxVoices(voices)))
                },
            )?,
            detune: Number::new(
                ui,
                e,
                i,
                control("Unison detune", UNISON_DETUNE, 0.0),
                |i| i.performance.unison_detune.as_cents().as_f32(),
                |_, i, v| {
                    let detune = AuthoredCents::try_from(Cents::new(v)?)?;
                    Ok(set(i, P::UnisonDetune(detune)))
                },
            )?,
            spread: Number::new(
                ui,
                e,
                i,
                control("Unison spread", UNIT, 0.0),
                |i| i.performance.unison_spread.as_normalized().as_f32(),
                |_, i, v| Ok(set(i, P::UnisonSpread(UnitValue::try_from(v)?))),
            )?,
            own_glide: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.glide_override.is_some(),
                |data, i, own| {
                    // Starting from the project's glide leaves the sound unchanged.
                    Ok(set(i, P::GlideOverride(own.then_some(data.default_glide))))
                },
            ),
            glide: Number::new(
                ui,
                e,
                i,
                control("Glide time", GLIDE, 0.0),
                |i| {
                    let glide = i.performance.glide_override;
                    glide.map_or(0.0, |glide| glide.as_seconds().as_f32())
                },
                |_, i, v| {
                    let glide = GlideTime::try_from(Seconds::new(v)?)?;
                    Ok(set(i, P::GlideOverride(Some(glide))))
                },
            )?,
        })
    }

    /// The controls in the order they follow the project.
    pub(super) fn controls(&self) -> [&dyn Follow; 7] {
        [
            &self.allocation,
            &self.stealing,
            &self.voices,
            &self.detune,
            &self.spread,
            &self.own_glide,
            &self.glide,
        ]
    }
}
