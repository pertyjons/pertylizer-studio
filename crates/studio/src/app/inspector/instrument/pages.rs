//! The property pages of an instrument.
use super::*;
use crate::components::toolbar;

impl Settings {
    pub(in crate::app::inspector) fn element(
        &self,
        ui: &impl StateOwner,
        data: &ProjectCandidate,
        id: InstrumentId,
    ) -> Result<Element, Error> {
        let instance = data
            .instruments
            .iter()
            .find(|i| i.id == id)
            .ok_or("Instrument removed")?;
        let tabs = Tabs::new([
            page("general", "General", self.general(ui, instance)?),
            page("voice", "Voice", self.voice(ui, instance)?),
            page("play", "Play", self.play(ui, data)?),
            page("output", "Output", self.output(ui, data, instance)?),
        ])
        .selected("general");
        let title = format!("{} · Instrument {}", instance.name, id.as_u64());
        Ok(titled(
            title,
            tabs.key("inspect-tabs"),
            format!("inspect-instrument-{}", id.as_u64()),
        ))
    }

    fn general(
        &self,
        ui: &impl StateOwner,
        instance: &InstrumentInstance,
    ) -> Result<Vec<Element>, Error> {
        let clear = self.identity.uncolored.clone();
        let color = self.identity.color.clone();
        let picker = ColorPicker::new(self.identity.color.value.clone())
            .name("Instrument color")
            .on_change(move |_, value| color.save(value));
        let color = Row::new([
            toolbar::explained(
                "color-picker",
                picker.into_popover(),
                "Choose the instrument's color",
            ),
            toolbar::explained(
                "clear-color",
                Button::new("No color", move |_| clear.save(true))
                    .enabled(instance.color.is_some()),
                "Remove the instrument's own color",
            ),
        ])
        .gap(6);
        let patch = PropertyGrid::new([
            text("patch-name", "Name", &self.credits.patch_name),
            text("patch-version", "Version", &self.credits.patch_version),
            text("patch-author", "Author", &self.credits.patch_author),
            text("patch-tags", "Tags", &self.credits.patch_tags).help("Separate tags with commas."),
            area(
                "patch-description",
                "Description",
                &self.credits.patch_description,
            ),
            area("patch-notes", "Notes", &self.credits.patch_notes),
        ]);
        Ok(vec![
            PropertyGrid::new([
                name(&self.identity.name),
                choice(
                    ui,
                    "category",
                    "Category",
                    "Group that lists the instrument in the browsers",
                    &self.identity.category,
                    categories(),
                )?,
                Property::new("color", "Color", color.key("value")),
                area("description", "Description", &self.identity.description),
            ])
            .key("instrument-identity"),
            Collapsible::new("Patch info", patch.key("patch-fields"))
                .expanded(false)
                .key("patch-info"),
        ])
    }

    fn voice(
        &self,
        ui: &impl StateOwner,
        instance: &InstrumentInstance,
    ) -> Result<Vec<Element>, Error> {
        use AllocationMode::{Legato, Mono, Polyphonic, Unison};
        use StealingStrategy as S;
        let performance = &instance.performance;
        let modes = [
            (Polyphonic, "Polyphonic"),
            (Mono, "Mono"),
            (Legato, "Legato"),
            (Unison, "Unison"),
        ];
        let strategies = [
            (S::None, "None"),
            (S::Oldest, "Oldest"),
            (S::Quietest, "Quietest"),
            (S::LowestPriority, "Lowest priority"),
            (S::SameNote, "Same note"),
        ];
        let mut stealing = choice(
            ui,
            "stealing",
            "Voice stealing",
            "Which note stops when all voices are in use",
            &self.voices.stealing,
            strategies,
        )?;
        if matches!(
            performance.stealing_strategy,
            S::Quietest | S::LowestPriority
        ) {
            stealing = stealing.help("Plays as Oldest for now.");
        }
        let mut rows = vec![
            choice(
                ui,
                "allocation",
                "Allocation",
                "How notes share the instrument's voices",
                &self.voices.allocation,
                modes,
            )?,
            Property::new(
                "voices",
                "Voices",
                InlineInteger::for_parameter(self.voices.voices.parameter.clone()).key("value"),
            ),
            stealing,
        ];
        if performance.allocation_mode == Unison {
            rows.push(Property::new(
                "detune",
                "Unison detune",
                InlineDecimal::for_parameter(self.voices.detune.parameter.clone())
                    .step(1.0)?
                    .unit("ct")
                    .key("value"),
            ));
            rows.push(self.percent("spread", "Unison spread", &self.voices.spread)?);
        }
        rows.push(
            switch(
                "own-glide",
                "Own glide",
                "Use a glide time of its own instead of the project's",
                &self.voices.own_glide,
            )
            .help(if performance.glide_override.is_some() {
                "Replaces the project's glide."
            } else {
                "Follows the project's glide."
            }),
        );
        if performance.glide_override.is_some() {
            rows.push(Property::new(
                "glide",
                "Glide time",
                InlineDecimal::for_parameter(self.voices.glide.parameter.clone())
                    .step(0.01)?
                    .unit("s")
                    .key("value"),
            ));
        }
        Ok(vec![PropertyGrid::new(rows).key("instrument-voice")])
    }

    fn play(&self, ui: &impl StateOwner, data: &ProjectCandidate) -> Result<Vec<Element>, Error> {
        let key = |row: &str, label: &str, number: &Number<i64>| {
            Property::new(
                row,
                label.to_owned(),
                InlineInteger::for_parameter(number.parameter.clone())
                    .format(self.formats.key.clone())
                    .key("value"),
            )
        };
        let standard = data.tunings.iter().find(|t| t.id() == data.default_tuning);
        let mut tunings = vec![(
            TuningSelection::ProjectDefault {},
            "Project default".to_owned(),
        )];
        tunings.extend(data.tunings.iter().map(|t| {
            let tuning = TuningSelection::Definition { tuning: t.id() };
            (tuning, t.name().to_owned())
        }));
        let mut tuning = choice(
            ui,
            "tuning",
            "Tuning",
            "Tuning that the instrument's keys play",
            &self.playing.tuning,
            tunings,
        )?;
        if let (TuningSelection::ProjectDefault {}, Some(standard)) =
            (self.playing.tuning.value.get()?, standard)
        {
            tuning = tuning.help(format!("Plays {}.", standard.name()));
        }
        let mut channels = vec![(MidiChannelSelection::Omni {}, "All channels".to_owned())];
        for number in 1..=16 {
            channels.push((
                MidiChannelSelection::Channel(MidiChannel::new(number)?),
                format!("Channel {number}"),
            ));
        }
        Ok(vec![
            PropertyGrid::new([
                Property::new(
                    "transpose",
                    "Transpose",
                    InlineDecimal::for_parameter(self.playing.transpose.parameter.clone())
                        .step(1.0)?
                        .unit("st")
                        .key("value"),
                ),
                Property::new("range", "Key range", {
                    let edit = Rc::clone(&self.edit);
                    super::super::key_range::slider(
                        ui,
                        self.pair.clone(),
                        self.formats.key.clone(),
                        move |keys| {
                            edit.save(
                                |i| i.performance.key_range,
                                |_, i, range| Ok(set(i, P::KeyRange(range))),
                                keys,
                            )
                        },
                    )?
                }),
                key("lowest-key", "Lowest key", &self.playing.low),
                key("highest-key", "Highest key", &self.playing.high),
                tuning,
                self.percent(
                    "velocity-amp",
                    "Velocity to volume",
                    &self.playing.velocity_amp,
                )?,
                self.percent(
                    "velocity-filter",
                    "Velocity to filter",
                    &self.playing.velocity_filter,
                )?
                .help("Affects Multimode Filter modules only."),
                choice(
                    ui,
                    "midi-channel",
                    "MIDI channel",
                    "MIDI channel that the instrument listens to",
                    &self.playing.midi,
                    channels,
                )?
                .help(UNUSED),
                Property::new(
                    "preview-octave",
                    "Preview octave",
                    InlineInteger::for_parameter(self.playing.preview_octave.parameter.clone())
                        .key("value"),
                )
                .help(UNUSED),
            ])
            .key("instrument-play"),
        ])
    }

    fn output(
        &self,
        ui: &impl StateOwner,
        data: &ProjectCandidate,
        instance: &InstrumentInstance,
    ) -> Result<Vec<Element>, Error> {
        use TapPosition::{PostEffects, PostFader, PreEffects, PreFader};
        let trim = |row: &str, label: &str, number: &Number<f32>| -> Result<Property, Error> {
            Ok(Property::new(
                row,
                label.to_owned(),
                InlineDecimal::for_parameter(number.parameter.clone())
                    .step(0.01)?
                    .format(self.formats.decibels.clone())
                    .key("value"),
            ))
        };
        let sources = std::iter::once((None, "None".to_owned()))
            .chain(
                data.instruments
                    .iter()
                    .filter(|other| other.id != instance.id)
                    .map(|other| {
                        (
                            Some(AudioTapOwner::Channel(other.channel.id)),
                            other.name.clone(),
                        )
                    }),
            )
            .chain(data.returns.iter().map(|bus| {
                (
                    Some(AudioTapOwner::Bus(bus.id)),
                    format!("Return · {}", bus.metadata.name),
                )
            }));
        let mut rows = vec![
            self.percent("volume", "Volume", &self.output.volume)?,
            Property::new(
                "pan",
                "Pan",
                InlineDecimal::for_parameter(self.output.pan.parameter.clone())
                    .step(0.01)?
                    .format(self.formats.pan.clone())
                    .key("value"),
            ),
            switch("mute", "Mute", "Silence the instrument", &self.output.mute),
            trim("trim", "Trim", &self.output.trim)?,
            trim("patch-trim", "Patch trim", &self.output.patch_trim)?,
            choice(
                ui,
                "oversampling",
                "Oversampling",
                "Run at a higher rate to reduce aliasing, at more CPU cost",
                &self.output.oversampling,
                [
                    (Oversampling::One, "Off"),
                    (Oversampling::Two, "2×"),
                    (Oversampling::Four, "4×"),
                ],
            )?,
            choice(
                ui,
                "sidechain",
                "Sidechain",
                "Audio that modules can use as a sidechain",
                &self.output.sidechain,
                sources,
            )?,
        ];
        if instance.performance.sidechain.is_some() {
            let positions = [
                (PreEffects, "Before effects"),
                (PostEffects, "After effects"),
                (PreFader, "Before fader"),
                (PostFader, "After fader"),
            ];
            rows.push(choice(
                ui,
                "sidechain-tap",
                "Sidechain tap",
                "Where in the source's channel the sidechain is taken",
                &self.output.tap,
                positions,
            )?);
        }
        Ok(vec![PropertyGrid::new(rows).key("instrument-output")])
    }

    pub(super) fn percent(
        &self,
        row: &str,
        label: &str,
        number: &Number<f32>,
    ) -> Result<Property, Error> {
        Ok(Property::new(
            row,
            label.to_owned(),
            InlineDecimal::for_parameter(number.parameter.clone())
                .step(0.01)?
                .format(self.formats.percent.clone())
                .key("value"),
        ))
    }
}
