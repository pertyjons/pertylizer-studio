use super::*;

fn field(
    ui: &Runtime,
    rows: &mut Vec<Element>,
    key: &str,
    label: &str,
    value: impl ToString,
) -> Signal<String> {
    let signal = ui.signal(value.to_string());
    rows.push(Label::new(label.to_owned()).key(format!("{key}-title")));
    rows.push(TextField::new(signal.clone()).key(key.to_owned()));
    signal
}
fn key(value: &Signal<String>) -> Result<MidiNote, Error> {
    Ok(MidiNote::new(value.get()?.parse()?)?)
}
fn velocity(value: &Signal<String>) -> Result<SampleVelocity, Error> {
    Ok(SampleVelocity::new(UnitValue::try_from(
        value.get()?.parse::<f32>()?,
    )?))
}
pub(super) fn level(v: SampleVelocity) -> f32 {
    v.as_unit().as_normalized().as_f32()
}

struct LoopFields {
    start: Signal<String>,
    end: Signal<String>,
    fade: SampleFrameLength,
}
impl LoopFields {
    fn new(
        ui: &Runtime,
        rows: &mut Vec<Element>,
        current: Option<SampleLoop>,
        region: SampleRegion,
    ) -> Self {
        let bounds = current.map_or(region, SampleLoop::region);
        Self {
            start: field(
                ui,
                rows,
                "start",
                "Loop start · frame",
                bounds.start().as_u64(),
            ),
            end: field(
                ui,
                rows,
                "end",
                "Loop end · exclusive",
                bounds.end().as_u64(),
            ),
            fade: current.map_or(SampleFrameLength::new(0), SampleLoop::crossfade),
        }
    }
    fn read(&self) -> Result<SampleLoop, Error> {
        Ok(SampleLoop::new(
            SampleRegion::new(
                SampleFrame::new(self.start.get()?.parse()?),
                SampleFrame::new(self.end.get()?.parse()?),
            )?,
            self.fade,
        ))
    }
}
impl Editor {
    pub(super) fn waveform(
        self: &Rc<Self>,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        s: &SampleAsset,
        rows: &mut Vec<Element>,
        tools: &mut Actions,
    ) -> Result<Element, Error> {
        let pcm = asset(snap, s)?;
        let shape = pcm.pcm_shape().ok_or("Missing PCM")?;
        let defaults = s.defaults();
        let settings = library::settings(defaults, shape)?;
        let id = s.id();
        rows.push(
            Label::new(format!(
                "{} Hz · {} ch\n{} frames",
                shape.rate().as_device_rate().as_u32(),
                shape.channels().as_u32(),
                shape.frames().as_u64()
            ))
            .key("format"),
        );
        let root = field(
            ui,
            rows,
            "root",
            "Default root · MIDI",
            defaults
                .root_key()
                .map(|n| n.as_u8().to_string())
                .unwrap_or_default(),
        );
        let fields = LoopFields::new(ui, rows, defaults.loop_region(), settings.region());
        let save = move |e: &Self, enabled: bool| -> Result<(), Error> {
            let note = if root.get()?.is_empty() {
                None
            } else {
                Some(key(&root)?)
            };
            let looping = enabled.then(|| fields.read()).transpose()?;
            if let Some(l) = looping {
                l.region().validate_source(shape.frames())?;
            }
            e.owner
                .borrow_mut()
                .apply(ProjectOperation::SetSampleDefaults {
                    sample: id,
                    defaults: SampleDefaults::new(note, defaults.crop(), looping)?,
                })
        };
        let save = Rc::new(save);
        let enable = save.clone();
        rows.push(self.button(
            "apply-loop",
            "Apply root + loop",
            "Save the root key and loop as this sample's defaults",
            move |e, _| enable(e, true),
        ));
        rows.push(self.button(
            "disable-loop",
            "Apply root · no loop",
            "Save the root key and turn the default loop off",
            move |e, _| save(e, false),
        ));
        rows.push(Label::new("Defaults apply to new zones.").key("hint"));
        for m in snap
            .document()
            .data()
            .sampling
            .maps()
            .iter()
            .filter(|m| m.zones().iter().any(|z| z.sample() == id))
        {
            let zones = || m.zones().iter().filter(|z| z.sample() == id);
            let zone = zones()
                .find(|z| Some(z.id()) == self.selection.get().zone)
                .or_else(|| zones().next())
                .map(|z| z.id());
            rows.push(self.select(
                &format!("used-{}", m.id().as_u64()),
                format!("Open {}", m.name()),
                "Open this sample map at the zone that uses the sample",
                Selection {
                    mapping: true,
                    map: Some(m.id()),
                    zone,
                    ..self.selection.get()
                },
            ));
        }
        tools.analyze = Some(self.analyze(
            "Analyze sample",
            "Open Analyze with the whole unprocessed sample",
            move || Ok(AnalysisSource::Raw(id)),
        ));
        tools.controls.push(toolbar::primary(
            "listen",
            Icon::PlayArrow,
            "Audition",
            "Play the sample at its root key",
            self.run(move |e, _| e.listen(Preview::new(id, settings, settings.root_key()))),
        ));
        chart::wave(s, pcm)
    }

    fn edit(
        &self,
        snap: &ProjectSnapshot,
        map: SampleMapId,
        action: SampleMapAction,
    ) -> Result<(), Error> {
        let intent = SampleMapEditor::default().view(snap, map)?.intent(action)?;
        let mut song = self.owner.borrow_mut();
        if song.core.snapshot().revision().expected() != intent.expected() {
            return Err("Map changed. Select the zone again.".into());
        }
        song.apply(ProjectOperation::EditSampleMap {
            map,
            action: intent.action(),
        })?;
        if matches!(action, SampleMapAction::Append { .. }) {
            let next = song.core.snapshot();
            let zone = next
                .document()
                .data()
                .sampling
                .maps()
                .iter()
                .find(|m| m.id() == map)
                .and_then(|m| m.zones().last())
                .map(|z| z.id());
            self.selection.set(Selection {
                zone,
                ..self.selection.get()
            });
        }
        Ok(())
    }

    pub(super) fn mapping(
        self: &Rc<Self>,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        map: &SampleMap,
        zone: Option<SampleZone>,
        rows: &mut Vec<Element>,
        tools: &mut Actions,
    ) -> Result<Element, Error> {
        let state = self.selection.get();
        let id = map.id();
        let view = SampleMapEditor::default().view(snap, id)?;
        let note = field(
            ui,
            rows,
            "test-key",
            "Audition key · MIDI",
            zone.map_or(60, |z| {
                z.settings().keys().low().as_u8().max(
                    z.settings()
                        .root_key()
                        .as_u8()
                        .min(z.settings().keys().high().as_u8()),
                )
            }),
        );
        let vel = field(
            ui,
            rows,
            "test-velocity",
            "Audition velocity · 0–1",
            zone.map_or(0.8, |z| level(z.settings().velocities().high())),
        );
        let chart = chart::map(map, state.zone, note.clone(), vel.clone());
        if let Some(selected) = zone {
            let key_field = note.clone();
            tools.analyze = Some(self.analyze(
                "Analyze zone",
                "Open Analyze with the selected zone at the audition key",
                move || Ok(AnalysisSource::Zone(id, selected.id(), key(&key_field)?)),
            ));
        }
        let help = "Play the zone that matches the audition key and velocity";
        tools.controls.push(toolbar::primary(
            "listen-map",
            Icon::PlayArrow,
            "Audition map",
            help,
            self.run(move |e, s| {
                let pitch = key(&note)?;
                let strength = velocity(&vel)?;
                let z = s
                    .document()
                    .data()
                    .sampling
                    .maps()
                    .iter()
                    .find(|m| m.id() == id)
                    .and_then(|m| m.select_zone(pitch, strength))
                    .ok_or("No matching zone")?;
                e.listen(Preview::new(z.sample(), z.settings(), pitch))?;
                e.status.set(format!("Matched zone {}", z.id().as_u64()))?;
                Ok(())
            }),
        ));
        if let Some(sample) = state.sample {
            let s = view.sample(sample)?;
            let settings = library::settings(
                s.defaults(),
                asset(snap, s)?.pcm_shape().ok_or("Missing PCM")?,
            )?;
            rows.push(self.button(
                "append",
                format!("Add zone · {}", s.name()),
                "Add a zone that plays the selected sample",
                move |e, s| e.edit(s, id, SampleMapAction::Append { sample, settings }),
            ));
        }
        rows.push(Label::new("Zones · first match wins").key("order"));
        for z in view.rows() {
            let mark = if Some(z.id()) == state.zone {
                "▸ "
            } else {
                ""
            };
            rows.push(self.select(
                &format!("zone-{}", z.id().as_u64()),
                format!(
                    "{mark}{} · {}",
                    z.id().as_u64(),
                    view.sample(z.sample())?.name()
                ),
                "Select this zone",
                Selection {
                    zone: Some(z.id()),
                    ..state
                },
            ));
        }
        if let Some(z) = zone {
            rows.push(self.select(
                "show-source",
                "Open zone waveform",
                "Show the waveform of the zone's sample",
                Selection {
                    sample: Some(z.sample()),
                    mapping: false,
                    ..state
                },
            ));
            if let Some(sample) = state.sample.filter(|sample| *sample != z.sample()) {
                rows.push(self.button(
                    "replace-source",
                    format!("Use {}", view.sample(sample)?.name()),
                    "Play the selected sample in this zone instead",
                    move |e, snap| {
                        e.edit(
                            snap,
                            id,
                            SampleMapAction::SetZone {
                                zone: z.id(),
                                sample,
                                settings: z.settings(),
                            },
                        )
                    },
                ));
            }
            self.zone_fields(ui, rows, map, z);
        }
        Ok(chart)
    }

    fn zone_fields(
        self: &Rc<Self>,
        ui: &Runtime,
        rows: &mut Vec<Element>,
        map: &SampleMap,
        z: SampleZone,
    ) {
        let s = z.settings();
        let id = map.id();
        let zone = z.id();
        let low = field(ui, rows, "low", "Low key · MIDI", s.keys().low().as_u8());
        let high = field(ui, rows, "high", "High key · MIDI", s.keys().high().as_u8());
        let root = field(ui, rows, "root", "Root key · MIDI", s.root_key().as_u8());
        let soft = field(
            ui,
            rows,
            "soft",
            "Low velocity · 0–1",
            level(s.velocities().low()),
        );
        let loud = field(
            ui,
            rows,
            "loud",
            "High velocity · 0–1",
            level(s.velocities().high()),
        );
        let bounds = LoopFields::new(ui, rows, s.loop_region(), s.region());
        let looping = ui.signal(s.loop_region().is_some());
        rows.push(toolbar::explained(
            "loop",
            pert_ui::Toggle::new(looping.clone(), "Zone loop"),
            "Loop this zone between Loop start and Loop end",
        ));
        rows.push(self.button(
            "apply-zone",
            "Apply zone",
            "Save the zone's range, root key and loop",
            move |e, snap| {
                let settings = SampleZoneSettings::new(
                    KeyRange::new(key(&low)?, key(&high)?)?,
                    VelocityRange::new(velocity(&soft)?, velocity(&loud)?)?,
                    key(&root)?,
                    s.fine_tune(),
                    s.region(),
                    looping.get()?.then(|| bounds.read()).transpose()?,
                    s.gain(),
                )?;
                e.edit(
                    snap,
                    id,
                    SampleMapAction::SetZone {
                        zone,
                        sample: z.sample(),
                        settings,
                    },
                )
            },
        ));
        if let Some(first) = map
            .zones()
            .first()
            .map(|z| z.id())
            .filter(|first| *first != zone)
        {
            rows.push(self.button(
                "first",
                "Move to first",
                "Try this zone before all others",
                move |e, s| {
                    e.edit(
                        s,
                        id,
                        SampleMapAction::MoveBefore {
                            zone,
                            before: Some(first),
                        },
                    )
                },
            ));
        }
        rows.push(self.button(
            "remove",
            "Remove zone",
            "Remove this zone. Its sample stays in the project",
            move |e, s| e.edit(s, id, SampleMapAction::Remove { zone }),
        ));
    }
}
