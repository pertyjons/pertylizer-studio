use super::*;
use crate::components::status::Message;

pub(super) fn field(
    ui: &Runtime,
    rows: &mut Vec<Element>,
    key: &str,
    label: &str,
    value: impl ToString,
) -> Signal<String> {
    let signal = ui.signal(value.to_string());
    rows.push(Label::new(label.to_owned()).key(format!("{key}-title")));
    rows.push(
        TextField::new(signal.clone())
            .key(key.to_owned())
            .with_label(label),
    );
    signal
}
pub(super) fn key(value: &Signal<String>) -> Result<MidiNote, Error> {
    Ok(MidiNote::new(value.get()?.parse()?)?)
}
pub(super) fn velocity(value: &Signal<String>) -> Result<SampleVelocity, Error> {
    Ok(SampleVelocity::new(UnitValue::try_from(
        value.get()?.parse::<f32>()?,
    )?))
}
pub(super) fn level(v: SampleVelocity) -> f32 {
    v.as_unit().as_normalized().as_f32()
}

use loops::LoopFields;
impl Editor {
    fn edit(
        &self,
        snap: &ProjectSnapshot,
        map: SampleMapId,
        action: SampleMapAction,
    ) -> Result<(), Error> {
        self.check_draft()?;
        self.commit_zone(snap, map, action)
    }

    fn commit_zone(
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

    fn begin_slice_edit(
        &self,
        snap: &ProjectSnapshot,
        map: SampleMapId,
        zone: SampleZone,
        first_key: MidiNote,
        regions: Vec<SampleRegion>,
    ) -> Result<(), Error> {
        let view = SampleMapEditor::default().view(snap, map)?;
        let sample_pcm = view.sample(zone.sample())?.pcm();
        let markers =
            process::beat_grid::SliceMarkers::from_regions(zone.settings().region(), &regions)?;
        self.slice_draft.set(Some(SliceDraft {
            map,
            original_zone: zone,
            sample_pcm,
            first_key,
            markers,
            selected: Some(0),
        }))?;
        self.selection.set(Selection {
            sample: Some(zone.sample()),
            mapping: false,
            ..self.selection.get()
        });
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
        let cursor = self.cursor(ui, snap, id, zone, tools, rows)?;
        let note = cursor.note.clone();
        let chart = self.map_view(ui, snap, map, cursor.clone())?;
        if let Some(selected) = zone {
            let first = note.clone();
            rows.push(self.button(
                "slice-transients",
                "Slice at transients",
                "Replace the saved zone with one-shot slices starting at the audition key",
                move |e, snap| {
                    e.check_draft()?;
                    let edit = distribute::slice(snap, id, selected.id(), key(&first)?)?;
                    e.owner.borrow_mut().apply_all(edit)
                },
            ));
            let active_div = self.slice_division.get();
            let bpm = snap.document().data().transport.default_tempo.as_f64();
            let div_buttons: Vec<Element> = process::beat_grid::BeatDivision::ALL
                .into_iter()
                .map(|div| {
                    let label = if div == active_div {
                        format!("[{}]", div.label())
                    } else {
                        div.label().to_owned()
                    };
                    self.button(
                        &format!("beat-div-{}", div.label()),
                        label,
                        format!("Set beat-grid slice division to {}", div.label()),
                        move |e, _| {
                            e.slice_division.set(div);
                            Ok(())
                        },
                    )
                })
                .collect();
            rows.push(Row::new(div_buttons).gap(2).key("beat-divisions"));
            let first_grid = note.clone();
            rows.push(self.button(
                "slice-beat-grid",
                format!(
                    "Slice on beat grid ({} @ {:.1} BPM)",
                    active_div.label(),
                    bpm
                ),
                "Replace the saved zone with beat-grid slices at the project tempo",
                move |e, snap| {
                    e.check_draft()?;
                    let edit = distribute::slice_beat_grid(
                        snap,
                        id,
                        selected.id(),
                        key(&first_grid)?,
                        e.slice_division.get(),
                    )?;
                    e.owner.borrow_mut().apply_all(edit)
                },
            ));
            let first_edit_tr = note.clone();
            rows.push(self.button(
                "edit-transient-slices",
                "Edit transient markers",
                "Detect transients and adjust slice boundaries on the waveform before committing",
                move |e, snap| {
                    e.check_draft()?;
                    let regions = distribute::transient_regions(snap, id, selected.id())?;
                    e.begin_slice_edit(snap, id, selected, key(&first_edit_tr)?, regions)
                },
            ));
            let first_edit_bg = note.clone();
            rows.push(self.button(
                "edit-beat-grid-slices",
                "Edit beat-grid markers",
                "Seed beat-grid markers and adjust boundaries on the waveform before committing",
                move |e, snap| {
                    e.check_draft()?;
                    let regions = distribute::beat_grid_regions(
                        snap,
                        id,
                        selected.id(),
                        e.slice_division.get(),
                    )?;
                    e.begin_slice_edit(snap, id, selected, key(&first_edit_bg)?, regions)
                },
            ));
            let key_field = note.clone();
            tools.analyze = Some(self.analyze(
                "Analyze zone",
                "Open Analyze with the selected zone at the audition key",
                move || Ok(AnalysisSource::Zone(id, selected.id(), key(&key_field)?)),
            ));
        }
        if map.zones().len() > 1 {
            self.distribute_controls(rows, id, note.clone());
        }
        tools.controls.push(toolbar::primary(
            "listen-map",
            Icon::PlayArrow,
            "Audition map",
            "Play the current key and velocity through the selected audition target",
            self.run(move |e, s| cursor.play(e, s)),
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
            let overlaps = map
                .zones()
                .iter()
                .filter(|other| other.id() != z.id() && overlaps(z.settings(), other.settings()))
                .map(|other| other.id().as_u64().to_string())
                .collect::<Vec<_>>();
            if !overlaps.is_empty() {
                rows.push(
                    Label::new(format!(
                        "Overlaps zones {} · first wins",
                        overlaps.join(", ")
                    ))
                    .key("overlaps"),
                );
            }
            self.zone_fields(ui, rows, map, z)?;
        }
        Ok(chart)
    }

    fn zone_fields(
        self: &Rc<Self>,
        ui: &Runtime,
        rows: &mut Vec<Element>,
        map: &SampleMap,
        z: SampleZone,
    ) -> Result<(), Error> {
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
        let range = RangeFields::new(ui, rows, s.region());
        rows.push(self.snap_button(z.sample(), range.clone()));
        self.loop_tools(
            rows,
            z.sample(),
            range.clone(),
            bounds.clone(),
            Some(looping.clone()),
        );
        let tune = field(
            ui,
            rows,
            "tune",
            "Fine tune · cents",
            s.fine_tune().as_cents().as_f32(),
        );
        let gain = field(
            ui,
            rows,
            "gain",
            "Gain · linear",
            s.gain().as_gain().as_f32(),
        );
        let form = draft::Draft::new(
            z,
            [
                low.clone(),
                high.clone(),
                root.clone(),
                soft.clone(),
                loud.clone(),
                bounds.bounds.start.clone(),
                bounds.bounds.end.clone(),
                bounds.fade.clone(),
                range.start.clone(),
                range.end.clone(),
                tune.clone(),
                gain.clone(),
            ],
            looping.clone(),
        )?;
        self.track_draft(form)?;
        let target = gain.clone();
        let region = range.clone();
        rows.push(self.button(
            "auto-gain",
            "Auto gain · −1 dBFS",
            "Calculate gain over the entered range, then use Apply zone to save",
            move |e, snap| {
                let view = SampleMapEditor::default().view(snap, id)?;
                let pcm = asset(snap, view.sample(z.sample())?)?;
                let value = process::auto_gain(pcm, region.read()?)?;
                target.set(value.as_gain().as_f32().to_string())?;
                e.status
                    .set(Message::info("Gain calculated · Apply zone to save"))?;
                Ok(())
            },
        ));
        rows.push(self.button(
            "apply-zone",
            "Apply zone",
            "Save key and velocity ranges, tuning, gain, playback range and loop",
            move |e, snap| {
                e.ensure_current(z)?;
                let region = range.read()?;
                let settings = SampleZoneSettings::new(
                    KeyRange::new(key(&low)?, key(&high)?)
                        .map_err(|_| "The low key is above the high key")?,
                    VelocityRange::new(velocity(&soft)?, velocity(&loud)?)
                        .map_err(|_| "The low velocity is above the high velocity")?,
                    key(&root)?,
                    ZoneFineTune::try_from(perty_core::units::Cents::new(tune.get()?.parse()?)?)?,
                    region,
                    looping.get()?.then(|| bounds.read(region)).transpose()?,
                    ZoneGain::try_from(perty_core::units::Gain::new(gain.get()?.parse()?)?)?,
                )?;
                e.commit_zone(
                    snap,
                    id,
                    SampleMapAction::SetZone {
                        zone,
                        sample: z.sample(),
                        settings,
                    },
                )?;
                e.draft.take();
                Ok(())
            },
        ));
        rows.push(self.button(
            "revert-zone",
            "Revert zone",
            "Discard unapplied changes to the zone",
            |e, _| e.revert_draft(),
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
        Ok(())
    }
}

pub(super) fn overlaps(a: SampleZoneSettings, b: SampleZoneSettings) -> bool {
    (a.keys().holds(b.keys().low()) || b.keys().holds(a.keys().low()))
        && (a.velocities().holds(b.velocities().low())
            || b.velocities().holds(a.velocities().low()))
}

#[derive(Clone)]
pub(super) struct RangeFields {
    pub(super) start: Signal<String>,
    pub(super) end: Signal<String>,
}

impl RangeFields {
    pub(super) fn new(ui: &Runtime, rows: &mut Vec<Element>, region: SampleRegion) -> Self {
        Self {
            start: field(
                ui,
                rows,
                "crop-start",
                "Start · frame",
                region.start().as_u64(),
            ),
            end: field(
                ui,
                rows,
                "crop-end",
                "End · exclusive",
                region.end().as_u64(),
            ),
        }
    }
    pub(super) fn read(&self) -> Result<SampleRegion, Error> {
        Ok(SampleRegion::new(
            SampleFrame::new(self.start.get()?.parse()?),
            SampleFrame::new(self.end.get()?.parse()?),
        )?)
    }

    pub(super) fn show(&self, region: SampleRegion) -> Result<(), Error> {
        self.start.set(region.start().as_u64().to_string())?;
        self.end.set(region.end().as_u64().to_string())?;
        Ok(())
    }
}
