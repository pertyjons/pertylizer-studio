//! Everything a Mod Grid may point at, by the names that the rest of Studio shows.
//! The renderer decides which of it plays.
use crate::{
    document::Error,
    views::{module::addressable, patch::PatchNames},
};
use perty_core::{
    effects::ImpulseResponse,
    midi::MidiNote,
    oscillator::{GrainSource, WavetableSelect},
};
use perty_project::{
    assets::AssetEncoding,
    authoring::revision::ProjectSnapshot,
    automation::{AbsoluteTarget, TargetOwner},
    document::{AudioTap, AudioTapOwner, DetectorSource, TapPosition, Track},
    graph::{EffectChain, GraphNode},
    identity::NodeId,
    mod_grid::{ModGridAudioTap, ModGridDefinition, ModGridTarget},
    native::{GranularSource, IrSource, WavetableFrameSize, WavetableSource},
    timeline::{MixParameter, RelativeTarget},
    values::ParameterKey,
};
use perty_render::owned_patch::{ModGridReach, ModGridRefusal, jobs::mod_grid_reach};

/// One target, audio tap, or module source.
pub(crate) struct Choice {
    pub key: String,
    pub label: String,
    /// The field's native token.
    pub token: String,
    /// Why the arrangement cannot play it.
    pub refusal: Option<String>,
    offered: bool,
}

impl Choice {
    fn row(
        key: impl Into<String>,
        label: impl Into<String>,
        value: &impl serde::Serialize,
        refusal: Option<ModGridRefusal>,
    ) -> Result<Row, Error> {
        let offered = !matches!(
            refusal,
            Some(ModGridRefusal::Parameter(_) | ModGridRefusal::TrackPitch)
        );
        Ok(Row::Choice(Self {
            key: key.into(),
            label: label.into(),
            token: serde_json::to_string(value)?,
            refusal: refusal.map(|r| r.to_string()),
            offered,
        }))
    }

    fn source_row(
        key: impl Into<String>,
        label: impl Into<String>,
        value: &impl serde::Serialize,
        refusal: Option<String>,
    ) -> Result<Row, Error> {
        Ok(Row::Choice(Self {
            key: key.into(),
            label: label.into(),
            token: serde_json::to_string(value)?,
            refusal,
            offered: true,
        }))
    }

    /// Whether the picker lists it. No edit elsewhere makes the others play.
    pub(crate) fn offered(&self) -> bool {
        self.offered
    }
}

pub(crate) enum Row {
    Choice(Choice),
    Group(Group),
}

pub(crate) struct Group {
    pub key: String,
    pub label: String,
    /// The group's part of a chosen path.
    pub caption: String,
    pub rows: Vec<Row>,
}

impl Group {
    /// One of several objects of a kind, such as a track.
    fn object(id: u64, kind: &str, name: &str, rows: Vec<Row>) -> Row {
        Row::Group(Self {
            key: format!("id-{id}"),
            label: name.to_owned(),
            caption: format!("{kind} {name}"),
            rows,
        })
    }

    /// All objects of a kind. Only the object appears in a chosen path.
    fn kind(key: &str, label: &str, rows: Vec<Row>) -> Row {
        Row::Group(Self {
            key: key.to_owned(),
            label: label.to_owned(),
            caption: String::new(),
            rows,
        })
    }

    fn named(key: impl Into<String>, name: &str, rows: Vec<Row>) -> Row {
        Row::Group(Self {
            key: key.into(),
            label: name.to_owned(),
            caption: name.to_owned(),
            rows,
        })
    }
}

/// The choice that `token` stands for, with the path that leads to it.
pub(crate) fn find<'a>(rows: &'a [Row], token: &str) -> Option<(String, &'a Choice)> {
    rows.iter().find_map(|row| match row {
        Row::Choice(choice) => (choice.token == token).then(|| (choice.label.clone(), choice)),
        Row::Group(group) => {
            let (path, choice) = find(&group.rows, token)?;
            if group.caption.is_empty() {
                return Some((path, choice));
            }
            Some((format!("{} → {path}", group.caption), choice))
        }
    })
}

struct Targets<'a> {
    grid: &'a ModGridDefinition,
    reach: ModGridReach<'a>,
}

impl Targets<'_> {
    fn choice(&self, key: &str, label: &str, target: &ModGridTarget) -> Result<Row, Error> {
        Choice::row(key, label, target, self.reach.target(self.grid, target))
    }

    fn native(&self, owner: &TargetOwner, key: &str, label: &str) -> Result<Row, Error> {
        let target = ModGridTarget::Absolute(AbsoluteTarget {
            owner: owner.clone(),
            parameter: ParameterKey::try_from(key.to_owned())?.into(),
        });
        self.choice(key, label, &target)
    }

    fn mix(&self, owner: &TargetOwner) -> Result<Vec<Row>, Error> {
        [("volume", "Volume"), ("pan", "Pan"), ("mute", "Mute")]
            .into_iter()
            .map(|(key, label)| self.native(owner, key, label))
            .collect()
    }

    fn modules<'a>(
        &self,
        nodes: impl IntoIterator<Item = &'a GraphNode>,
        names: &PatchNames,
    ) -> Result<Vec<Row>, Error> {
        let mut rows = Vec::new();
        for node in nodes {
            let owner = TargetOwner::Node(node.id);
            let mut parameters = Vec::new();
            for parameter in addressable(&node.definition)? {
                let target = ModGridTarget::Absolute(AbsoluteTarget {
                    owner: owner.clone(),
                    parameter: parameter.selector,
                });
                let choice = self.choice(&parameter.key, &parameter.label, &target)?;
                match (parameter.group, parameters.last_mut()) {
                    (None, _) => parameters.push(choice),
                    (Some(name), Some(Row::Group(group))) if group.label == name => {
                        group.rows.push(choice);
                    }
                    (Some(name), _) => {
                        parameters.push(Group::named(&name, &name, vec![choice]));
                    }
                }
            }
            if !parameters.is_empty() {
                let key = format!("node-{}", node.id.as_u64());
                rows.push(Group::named(key, names.module(node.id)?, parameters));
            }
        }
        Ok(rows)
    }
}

/// Everything the grid of a target module can be pointed at.
pub(crate) fn targets(
    snapshot: &ProjectSnapshot,
    grid: &ModGridDefinition,
) -> Result<Vec<Row>, Error> {
    let data = snapshot.document().data();
    let all = Targets {
        grid,
        reach: mod_grid_reach(snapshot)?,
    };
    let relative =
        |key: &str, label: &str, target| all.choice(key, label, &ModGridTarget::Relative(target));
    let mix = RelativeTarget::ThisTrackPerformanceMix;
    let own = vec![
        relative("volume", "Volume", mix(MixParameter::Volume))?,
        relative("pan", "Pan", mix(MixParameter::Pan))?,
        relative("mute", "Mute", mix(MixParameter::Mute))?,
        relative("pitch", "Pitch", RelativeTarget::ThisTrackPitch)?,
    ];
    let effects = |owner: TargetOwner, chain: &EffectChain| -> Result<_, Error> {
        let nodes: Vec<_> = chain.nodes().collect();
        let mut rows = all.mix(&owner)?;
        rows.extend(all.modules(
            nodes.iter().copied(),
            &PatchNames::new(nodes.iter().copied())?,
        )?);
        Ok(rows)
    };
    let master = &data.master;
    let mut rows = vec![
        Group::named("this-track", "This track", own),
        Group::named(
            "master",
            "Master",
            effects(TargetOwner::Bus(master.id), &master.effects)?,
        ),
    ];
    let mut tracks = Vec::new();
    for track in &data.tracks {
        if let Track::Instrument(track) = track {
            let mix = all.mix(&TargetOwner::Track(track.id))?;
            let name = &track.metadata.name;
            tracks.push(Group::object(track.id.as_u64(), "Track", name, mix));
        }
    }
    rows.push(Group::kind("tracks", "Tracks", tracks));
    let mut instruments = Vec::new();
    for instrument in &data.instruments {
        let (graph, channel) = (&instrument.patch.graph, &instrument.channel);
        let inserts: Vec<_> = channel.inserts.nodes().collect();
        let names = PatchNames::for_patch(graph, inserts.iter().copied())?;
        let mut rows = all.mix(&TargetOwner::Channel(channel.id))?;
        for (key, label, owner) in [
            ("trim", "Trim", TargetOwner::Instance(instrument.id)),
            (
                "patch-trim",
                "Patch trim",
                TargetOwner::Patch(instrument.patch.id),
            ),
        ] {
            let target = ModGridTarget::Absolute(AbsoluteTarget {
                owner,
                parameter: ParameterKey::try_from("trim".to_owned())?.into(),
            });
            rows.push(all.choice(key, label, &target)?);
        }
        rows.extend(all.modules(graph.nodes.iter().chain(inserts), &names)?);
        let id = instrument.id.as_u64();
        instruments.push(Group::object(id, "Instrument", &instrument.name, rows));
    }
    rows.push(Group::kind("instruments", "Instruments", instruments));
    let mut returns = Vec::new();
    for bus in &data.returns {
        let owner = TargetOwner::Bus(bus.id);
        let rows = effects(owner, &bus.effects)?;
        returns.push(Group::object(
            bus.id.as_u64(),
            "Return",
            &bus.metadata.name,
            rows,
        ));
    }
    rows.push(Group::kind("returns", "Returns", returns));
    Ok(rows)
}

const TAP_POSITIONS: [(&str, &str, TapPosition); 3] = [
    ("pre-effects", "Before effects", TapPosition::PreEffects),
    ("post-effects", "After effects", TapPosition::PostEffects),
    ("post-fader", "After fader", TapPosition::PostFader),
];

/// Every point that an audio tap can listen at.
pub(crate) fn taps(snapshot: &ProjectSnapshot) -> Result<Vec<Row>, Error> {
    let data = snapshot.document().data();
    let reach = mod_grid_reach(snapshot)?;
    let positions = |tap: &dyn Fn(TapPosition) -> ModGridAudioTap| -> Result<Vec<Row>, Error> {
        TAP_POSITIONS
            .into_iter()
            .map(|(key, label, position)| {
                let tap = tap(position);
                Choice::row(key, label, &tap, reach.tap(&tap))
            })
            .collect()
    };
    let point =
        |owner| positions(&move |position| ModGridAudioTap::Point(AudioTap { owner, position }));
    let mut tracks = Vec::new();
    for track in &data.tracks {
        if let Track::Instrument(track) = track {
            let id = track.id;
            let rows = positions(&move |position| ModGridAudioTap::TrackSourceChannel {
                track: id,
                position,
            })?;
            tracks.push(Group::object(
                id.as_u64(),
                "Track",
                &track.metadata.name,
                rows,
            ));
        }
    }
    let mut instruments = Vec::new();
    for instrument in &data.instruments {
        let rows = point(AudioTapOwner::Channel(instrument.channel.id))?;
        let id = instrument.id.as_u64();
        instruments.push(Group::object(id, "Instrument", &instrument.name, rows));
    }
    let mut returns = Vec::new();
    for bus in &data.returns {
        let rows = point(AudioTapOwner::Bus(bus.id))?;
        returns.push(Group::object(
            bus.id.as_u64(),
            "Return",
            &bus.metadata.name,
            rows,
        ));
    }
    Ok(vec![
        Group::named(
            "master",
            "Master",
            point(AudioTapOwner::Bus(data.master.id))?,
        ),
        Group::kind("tracks", "Tracks", tracks),
        Group::kind("instruments", "Instruments", instruments),
        Group::kind("returns", "Returns", returns),
    ])
}

/// Every signal an effect's sidechain detector can listen to.
pub(crate) fn detectors(snapshot: &ProjectSnapshot, node: NodeId) -> Result<Vec<Row>, Error> {
    let data = snapshot.document().data();
    let own = data
        .instruments
        .iter()
        .find(|inst| inst.channel.inserts.node(node).is_some())
        .map(|inst| AudioTapOwner::Channel(inst.channel.id))
        .or_else(|| {
            data.returns
                .iter()
                .find(|bus| bus.effects.node(node).is_some())
                .map(|bus| AudioTapOwner::Bus(bus.id))
        });
    let positions = |owner: AudioTapOwner| -> Result<Vec<Row>, Error> {
        let is_own = own == Some(owner);
        TAP_POSITIONS
            .into_iter()
            .filter(|(_, _, pos)| !is_own || *pos == TapPosition::PreEffects)
            .map(|(key, label, position)| {
                let source = DetectorSource::External(AudioTap { owner, position });
                Choice::row(key, label, &source, None)
            })
            .collect()
    };
    let mut instruments = Vec::new();
    for instrument in &data.instruments {
        let rows = positions(AudioTapOwner::Channel(instrument.channel.id))?;
        let id = instrument.id.as_u64();
        instruments.push(Group::object(id, "Instrument", &instrument.name, rows));
    }
    let mut returns = Vec::new();
    for bus in &data.returns {
        let rows = positions(AudioTapOwner::Bus(bus.id))?;
        returns.push(Group::object(
            bus.id.as_u64(),
            "Return",
            &bus.metadata.name,
            rows,
        ));
    }
    let mut rows = vec![Choice::row(
        "internal",
        "Internal",
        &DetectorSource::Internal,
        None,
    )?];
    if !instruments.is_empty() {
        rows.push(Group::kind("instruments", "Instruments", instruments));
    }
    if !returns.is_empty() {
        rows.push(Group::kind("returns", "Returns", returns));
    }
    Ok(rows)
}

/// Built-in waveforms and project samples for `GranularOsc`.
pub(crate) fn granular_sources(
    snapshot: &ProjectSnapshot,
    current: Option<GranularSource>,
) -> Result<Vec<Row>, Error> {
    let mut rows: Vec<Row> = GrainSource::ALL
        .into_iter()
        .map(|wf| Choice::source_row(wf.name(), wf.name(), &GranularSource::Waveform(wf), None))
        .collect::<Result<_, _>>()?;
    let samples = snapshot.document().data().sampling.samples();
    if !samples.is_empty() {
        let default_root = MidiNote::new(60).map_err(|e| Error::from(e.to_string()))?;
        let mut sample_rows = Vec::with_capacity(samples.len());
        for sample in samples {
            // Preserve existing custom sample settings when the node already targets this sample;
            // otherwise adopt the sample library's root key and crop defaults.
            let source = match current {
                Some(existing @ GranularSource::Sample { sample: id, .. }) if id == sample.id() => {
                    existing
                }
                _ => GranularSource::Sample {
                    sample: sample.id(),
                    region: sample.defaults().crop(),
                    root_key: sample.defaults().root_key().unwrap_or(default_root),
                },
            };
            let shape = snapshot
                .assets()
                .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
                .ok()
                .and_then(|asset| asset.pcm_shape());
            let refusal = shape.and_then(|shape| {
                let count = match source {
                    GranularSource::Sample {
                        region: Some(crop), ..
                    } => crop.length().as_u64(),
                    _ => shape.frames().as_u64(),
                };
                let src_rate = f64::from(shape.rate().as_device_rate().as_u32());
                let max_frames = perty_core::sampler::granular_max_frames(src_rate) as u64;
                // Check minimum frames both at source rate and resampled to 48 kHz so downsampled
                // short files cannot fail compilation after selection.
                let min_at_48k = ((count as f64) * 48_000.0 / src_rate).floor() as u64;
                let min = perty_core::sampler::GRANULAR_MIN_FRAMES as u64;
                if count < min || min_at_48k < min {
                    Some(format!("is shorter than the {min}-frame granular minimum"))
                } else if count > max_frames {
                    Some(format!(
                        "exceeds the {:.0}-second granular sample limit",
                        perty_core::sampler::GRANULAR_MAX_SECONDS
                    ))
                } else {
                    None
                }
            });
            sample_rows.push(Choice::source_row(
                format!("sample-{}", sample.id().as_u64()),
                sample.name(),
                &source,
                refusal,
            )?);
        }
        rows.push(Group::kind("samples", "Samples", sample_rows));
    }
    Ok(rows)
}

/// Built-in generated impulse responses and project WAV samples for `Convolver`.
pub(crate) fn ir_sources(
    snapshot: &ProjectSnapshot,
    current: Option<IrSource>,
) -> Result<Vec<Row>, Error> {
    let mut rows: Vec<Row> = ImpulseResponse::ALL
        .into_iter()
        .map(|ir| Choice::source_row(ir.name(), ir.name(), &IrSource::Generated(ir), None))
        .collect::<Result<_, _>>()?;
    let samples = snapshot.document().data().sampling.samples();
    if !samples.is_empty() {
        let mut sample_rows = Vec::with_capacity(samples.len());
        for sample in samples {
            let source = match current {
                Some(existing @ IrSource::Sample { sample: id, .. }) if id == sample.id() => {
                    existing
                }
                _ => IrSource::Sample {
                    sample: sample.id(),
                    region: sample.defaults().crop(),
                    normalize: true,
                },
            };
            let refusal = snapshot
                .assets()
                .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
                .ok()
                .and_then(|asset| asset.pcm_shape())
                .and_then(|shape| {
                    let frames = match source {
                        IrSource::Sample {
                            region: Some(crop), ..
                        } => crop.length().as_u64(),
                        _ => shape.frames().as_u64(),
                    };
                    let max_frames = perty_core::sampler::convolver_max_ir_frames(f64::from(
                        shape.rate().as_device_rate().as_u32(),
                    )) as u64;
                    (frames > max_frames).then(|| {
                        format!(
                            "exceeds the {:.0}-second impulse response limit",
                            perty_core::sampler::CONVOLVER_MAX_IR_SECONDS
                        )
                    })
                });
            sample_rows.push(Choice::source_row(
                format!("sample-{}", sample.id().as_u64()),
                sample.name(),
                &source,
                refusal,
            )?);
        }
        rows.push(Group::kind("samples", "Samples", sample_rows));
    }
    Ok(rows)
}

/// Built-in wavetable banks and project PCM samples for `WavetableOscillator`.
pub(crate) fn wavetable_sources(snapshot: &ProjectSnapshot) -> Result<Vec<Row>, Error> {
    let mut rows: Vec<Row> = WavetableSelect::ALL
        .into_iter()
        .map(|bank| {
            Choice::source_row(bank.name(), bank.name(), &WavetableSource::Bank(bank), None)
        })
        .collect::<Result<_, _>>()?;
    let samples = snapshot.document().data().sampling.samples();
    if !samples.is_empty() {
        let mut sample_groups = Vec::new();
        for sample in samples {
            let max_frames = snapshot
                .assets()
                .get(sample.pcm(), AssetEncoding::PcmF32LeV1)
                .ok()
                .and_then(|asset| asset.pcm_shape())
                .map_or(u64::MAX, |shape| shape.frames().as_u64());
            let mut size_rows = Vec::new();
            for fs in [64_u16, 128, 256, 512, 1024, 2048] {
                let waves = max_frames / u64::from(fs);
                if waves == 0 || waves > perty_core::sampler::WAVETABLE_MAX_WAVES as u64 {
                    continue;
                }
                let frame_size =
                    WavetableFrameSize::try_from(fs).map_err(|e| Error::from(e.to_string()))?;
                let source = WavetableSource::Sample {
                    sample: sample.id(),
                    frame_size,
                };
                size_rows.push(Choice::source_row(
                    format!("fs-{fs}"),
                    format!("{fs} samples/cycle ({waves} waves)"),
                    &source,
                    None,
                )?);
            }
            if !size_rows.is_empty() {
                sample_groups.push(Group::object(
                    sample.id().as_u64(),
                    "Sample",
                    sample.name(),
                    size_rows,
                ));
            }
        }
        if !sample_groups.is_empty() {
            rows.push(Group::kind("samples", "Samples", sample_groups));
        }
    }
    Ok(rows)
}
