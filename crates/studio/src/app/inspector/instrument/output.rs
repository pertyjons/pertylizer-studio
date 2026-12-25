//! The instrument's channel and its taps.
use super::*;

pub(super) struct Output {
    pub(super) volume: Number<f32>,
    pub(super) pan: Number<f32>,
    pub(super) mute: Setting<bool>,
    pub(super) trim: Number<f32>,
    pub(super) patch_trim: Number<f32>,
    pub(super) oversampling: Setting<Oversampling>,
    pub(super) sidechain: Setting<Option<AudioTapOwner>>,
    pub(super) tap: Setting<TapPosition>,
}

impl Output {
    pub(super) fn new(
        ui: &mut Runtime,
        e: &Rc<Edit>,
        i: &InstrumentInstance,
    ) -> Result<Self, Error> {
        Ok(Self {
            volume: Number::new_live(
                ui,
                e,
                i,
                control("volume", UNIT, 1.0),
                |i| i.channel.mix.volume.as_normalized().as_f32(),
                |_, i, v| {
                    let volume = UnitValue::try_from(v)?;
                    Ok(mix(i, |mix| mix.volume = volume))
                },
                perty_render::owned_patch::jobs::LiveParameterTarget::ChannelMix {
                    channel: i.channel.id,
                    parameter: perty_project::timeline::MixParameter::Volume,
                },
            )?,
            pan: Number::new_live(
                ui,
                e,
                i,
                control("pan", BIPOLAR, 0.0),
                |i| i.channel.mix.pan.as_f32(),
                |_, i, v| {
                    let pan = Pan::try_from(v)?;
                    Ok(mix(i, |mix| mix.pan = pan))
                },
                perty_render::owned_patch::jobs::LiveParameterTarget::ChannelMix {
                    channel: i.channel.id,
                    parameter: perty_project::timeline::MixParameter::Pan,
                },
            )?,
            mute: Setting::new(
                ui,
                e,
                i,
                |i| i.channel.mix.mute,
                |_, i, v| Ok(mix(i, |mix| mix.mute = v)),
            ),
            trim: Number::new_live(
                ui,
                e,
                i,
                control("trim", TRIM, 1.0),
                |i| i.trim.as_gain().as_f32(),
                |_, i, v| {
                    Ok(Op::Routing(RoutingEdit::SetInstanceTrim {
                        instrument: i.id,
                        trim: gain(v)?,
                    }))
                },
                perty_render::owned_patch::jobs::LiveParameterTarget::InstanceTrim {
                    instrument: i.id,
                },
            )?,
            patch_trim: Number::new_live(
                ui,
                e,
                i,
                control("patch-trim", TRIM, 1.0),
                |i| i.patch.output_trim.as_gain().as_f32(),
                |_, i, v| {
                    Ok(Op::Routing(RoutingEdit::SetPatchTrim {
                        instrument: i.id,
                        patch: i.patch.id,
                        trim: gain(v)?,
                    }))
                },
                perty_render::owned_patch::jobs::LiveParameterTarget::PatchTrim {
                    patch: i.patch.id,
                },
            )?,
            oversampling: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.oversampling,
                |_, i, v| Ok(set(i, P::Oversampling(v))),
            ),
            sidechain: Setting::new(
                ui,
                e,
                i,
                |i| i.performance.sidechain.map(|tap| tap.owner),
                |_, i, owner| {
                    let position = i
                        .performance
                        .sidechain
                        .map_or(TapPosition::PostFader, |tap| tap.position);
                    Ok(Op::Routing(RoutingEdit::SetSidechain {
                        instrument: i.id,
                        tap: owner.map(|owner| AudioTap { owner, position }),
                    }))
                },
            ),
            tap: Setting::new(
                ui,
                e,
                i,
                |i| {
                    let tap = i.performance.sidechain;
                    tap.map_or(TapPosition::PostFader, |tap| tap.position)
                },
                |_, i, position| {
                    let tap = i.performance.sidechain.ok_or("Choose a sidechain source")?;
                    Ok(Op::Routing(RoutingEdit::SetSidechain {
                        instrument: i.id,
                        tap: Some(AudioTap { position, ..tap }),
                    }))
                },
            ),
        })
    }

    /// The controls in the order they follow the project.
    pub(super) fn controls(&self) -> [&dyn Follow; 8] {
        [
            &self.volume,
            &self.pan,
            &self.mute,
            &self.trim,
            &self.patch_trim,
            &self.oversampling,
            &self.sidechain,
            &self.tap,
        ]
    }
}
