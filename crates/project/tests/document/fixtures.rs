//! Shared document fixtures.
use super::*;

pub(super) fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}
pub(super) fn unit(value: f32) -> UnitValue {
    UnitValue::try_from(value).unwrap()
}
pub(super) fn gain(value: f32) -> LinearGain {
    LinearGain::try_from(Gain::new(value).unwrap()).unwrap()
}
pub(super) fn key(value: &str) -> ParameterKey {
    value.to_owned().try_into().unwrap()
}
pub(super) fn port(value: &str) -> PortKey {
    value.to_owned().try_into().unwrap()
}
pub(super) fn color() -> ProjectColor {
    ProjectColor::new([1, 2, 3, 128])
}
pub(super) fn position(value: f32) -> CanvasPosition {
    CanvasPosition {
        x: value.try_into().unwrap(),
        y: (-value).try_into().unwrap(),
    }
}
pub(super) fn metadata() -> TrackMetadata {
    TrackMetadata {
        name: "Same display name".into(),
        description: "Authored track intent".into(),
        color: color(),
    }
}
pub(super) fn amplifier(batch: &mut AllocationBatch) -> GraphNode {
    GraphNode {
        id: mint(batch),
        description: "Instance-local identity".into(),
        definition: NodeDefinition::Amplifier(AmplifierDefinition {
            level: gain(0.8),
            pan: Pan::CENTER,
            cv_bipolar: true,
        }),
    }
}
pub(super) fn graph(batch: &mut AllocationBatch) -> GraphDefinition {
    let id = mint(batch);
    let node = amplifier(batch);
    let output = Some(GraphEndpoint {
        node: node.id,
        port: port("out"),
    });
    GraphDefinition {
        id,
        nodes: vec![node],
        edges: vec![],
        output,
    }
}
pub(super) fn points() -> Vec<AutomationPoint> {
    vec![
        AutomationPoint {
            at: SongTick::new(0),
            value: unit(0.25),
            curve: AutomationCurve::Exponential(CurveStrength::try_from(-64).unwrap()),
        },
        AutomationPoint {
            at: SongTick::new(960),
            value: unit(0.75),
            curve: AutomationCurve::SCurve,
        },
    ]
}
pub(super) fn fixture() -> (ProjectCandidate, CanonicalAssets) {
    fixture_with_allocation(AllocationState::new(ProjectNamespace::from_bytes([7; 16])))
}
pub(super) fn fixture_with_allocation(
    allocation: AllocationState,
) -> (ProjectCandidate, CanonicalAssets) {
    let authority = AllocationAuthority::open(allocation);
    let mut batch = authority.begin();
    let tuning_id = mint(&mut batch);
    let mapping = KeyboardMapping::new(
        mint(&mut batch),
        std::array::from_fn(|key| ScaleDegree::new(i32::try_from(key).unwrap() - 69)),
    );
    let tuning = TuningDefinition::new(
        tuning_id,
        "Explicit 12-TET".into(),
        ScaleDefinition::new(
            ScaleInterval::Ratio {
                numerator: 2.try_into().unwrap(),
                denominator: 1.try_into().unwrap(),
            },
            (0_u8..12)
                .map(|degree| ScaleInterval::Cents {
                    value: ScaleCents::try_from(Cents::new(f32::from(degree) * 100.0).unwrap())
                        .unwrap(),
                })
                .collect(),
        )
        .unwrap(),
        mapping,
        MidiNote::A4,
        ReferenceFrequency::try_from(Hertz::A4).unwrap(),
        None,
    )
    .unwrap();
    let mut assets = CanonicalAssets::default();
    let pcm = assets
        .insert(
            CanonicalAsset::from_pcm(
                PcmShape::new(
                    SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                    SourceChannelCount::try_from(1).unwrap(),
                    SourceFrameCount::try_from(8).unwrap(),
                ),
                &[0.0; 8],
            )
            .unwrap(),
        )
        .unwrap();
    let sample = SampleAsset::new(
        mint(&mut batch),
        "Sample".into(),
        "Retained metadata".into(),
        pcm,
        SampleDefaults::new(None, None, None).unwrap(),
        SampleSource::new(SampleOrigin::Recorded {}, None),
    );
    let map_id = mint(&mut batch);
    let map = SampleMap::new(
        map_id,
        "Reusable map".into(),
        ZoneSelection::FirstMatch,
        vec![SampleZone::new(
            mint(&mut batch),
            sample.id(),
            SampleZoneSettings::new(
                KeyRange::FULL,
                VelocityRange::FULL,
                MidiNote::A4,
                ZoneFineTune::try_from(Cents::ZERO).unwrap(),
                SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap(),
                None,
                ZoneGain::try_from(Gain::UNITY).unwrap(),
            )
            .unwrap(),
        )],
    )
    .unwrap();
    let sampling = SamplingData::new(vec![sample], vec![map]).unwrap();
    let return_id = mint(&mut batch);
    let return_graph = graph(&mut batch);
    let return_order = return_graph.nodes.iter().map(|node| node.id).collect();
    let returns = vec![ReturnBus {
        id: return_id,
        metadata: metadata(),
        mix: TrackPerformanceMix {
            volume: unit(0.5),
            pan: Pan::CENTER,
            mute: false,
        },
        effects: return_graph,
        effect_order: return_order,
        sends: vec![],
    }];
    let master_graph = graph(&mut batch);
    let master_order = master_graph.nodes.iter().map(|node| node.id).collect();
    let master = MasterBus {
        id: mint(&mut batch),
        volume: gain(0.85),
        effects: master_graph,
        effect_order: master_order,
    };
    let instrument_id = mint(&mut batch);
    let patch_id = mint(&mut batch);
    let patch_graph_id = mint(&mut batch);
    let sampler = GraphNode {
        id: mint(&mut batch),
        description: "Full sample assignment".into(),
        definition: NodeDefinition::Sampler(SamplerDefinition {
            map: map_id,
            pitch_tracking: true,
            level: gain(0.6),
            play_mode: SamplerPlayMode::Loop,
            direction: PlayDirection::Reverse,
            velocity_sensitivity: unit(0.75),
            fine_tune: AuthoredCents::try_from(Cents::new(-12.5).unwrap()).unwrap(),
            start_offset: unit(0.125),
        }),
    };
    let sampler_id = sampler.id;
    let amp = amplifier(&mut batch);
    let amp_id = amp.id;
    let oscillator = GraphNode {
        id: mint(&mut batch),
        description: "All authored oscillator fields".into(),
        definition: NodeDefinition::Oscillator(OscillatorDefinition {
            waveform: Waveform::Pulse,
            frequency: Frequency::try_from(Hertz::A4).unwrap(),
            detune: AuthoredCents::try_from(Cents::new(3.5).unwrap()).unwrap(),
            octave: Transpose::try_from(Semitones::new(-12.0).unwrap()).unwrap(),
            pulse_width: unit(0.3),
            level: gain(0.7),
            phase: unit(0.125),
            fm_mode: FmMode::Linear,
            fm_amount: BipolarAmount::try_from(-0.5).unwrap(),
            unison_voices: UnisonVoiceCount::try_from(3).unwrap(),
            unison_detune: AuthoredCents::try_from(Cents::new(7.5).unwrap()).unwrap(),
            unison_spread: unit(0.8),
            unison_phase_random: unit(0.6),
            cross_mod_amount: unit(0.2),
            anti_alias: AntiAliasMode::Raw,
            glide_time: GlideTime::try_from(Seconds::new(0.125).unwrap()).unwrap(),
        }),
    };
    let edge = GraphEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: sampler_id,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: amp_id,
            port: port("in"),
        },
    };
    let patch_graph = GraphDefinition {
        id: patch_graph_id,
        nodes: vec![oscillator, amp, sampler],
        edges: vec![edge],
        output: Some(GraphEndpoint {
            node: amp_id,
            port: port("out"),
        }),
    };
    let channel_graph = graph(&mut batch);
    let insert_order = channel_graph.nodes.iter().map(|node| node.id).collect();
    let channel_id = mint(&mut batch);
    let instrument = InstrumentInstance {
        id: instrument_id,
        name: "Same display name".into(),
        description: "Instrument metadata".into(),
        category: InstrumentCategory::Keys,
        color: Some(color()),
        performance: PerformanceSettings {
            midi_channel: MidiChannelSelection::Channel(MidiChannel::DRUMS),
            key_range: KeyRange::FULL,
            transpose: Transpose::try_from(Semitones::new(2.0).unwrap()).unwrap(),
            max_voices: VoiceLimit::try_from(128).unwrap(),
            allocation_mode: AllocationMode::Legato,
            stealing_strategy: StealingStrategy::SameNote,
            oversampling: Oversampling::Four,
            unison_detune: AuthoredCents::try_from(Cents::new(12.0).unwrap()).unwrap(),
            unison_spread: unit(0.5),
            velocity_amp_sensitivity: unit(1.0),
            velocity_filter_sensitivity: unit(0.4),
            tuning: TuningSelection::Definition { tuning: tuning_id },
            preview_octave: PreviewOctave::new(-2),
            glide_override: Some(GlideTime::try_from(Seconds::new(0.15).unwrap()).unwrap()),
            sidechain: Some(AudioTap {
                owner: AudioTapOwner::Bus(return_id),
                position: TapPosition::PostFader,
            }),
        },
        trim: gain(0.8),
        patch: PatchDefinition {
            id: patch_id,
            metadata: PatchMetadata {
                name: "Patch metadata".into(),
                version: "1.2".into(),
                description: Some("Description".into()),
                notes: Some("Detailed intent".into()),
                author: Some(Author {
                    name: "Patch author".into(),
                    email: "patch@example.test".into(),
                    website: "https://example.test/patch".into(),
                    license: "CC0".into(),
                }),
                color: Some(color()),
                tags: vec!["first".into(), "second".into()],
            },
            graph: patch_graph,
            output_trim: gain(0.7),
        },
        channel: ChannelStrip {
            id: channel_id,
            mix: ChannelMix {
                volume: unit(0.9),
                pan: Pan::try_from(0.2).unwrap(),
                mute: false,
            },
            inserts: channel_graph,
            insert_order,
        },
    };
    let first_track = InstrumentTrack {
        id: mint(&mut batch),
        metadata: metadata(),
        instrument: Some(instrument_id),
        mix: TrackPerformanceMix {
            volume: unit(0.25),
            pan: Pan::try_from(-0.3).unwrap(),
            mute: false,
        },
        sends: vec![TrackSendBinding {
            target: return_id,
            level: unit(0.2),
            pre_fader: true,
            enabled: false,
        }],
        automation: vec![],
    };
    let first_id = first_track.id;
    let second_track = InstrumentTrack {
        id: mint(&mut batch),
        metadata: metadata(),
        instrument: Some(instrument_id),
        mix: TrackPerformanceMix {
            volume: unit(0.75),
            pan: Pan::try_from(0.4).unwrap(),
            mute: true,
        },
        sends: vec![TrackSendBinding {
            target: return_id,
            level: unit(0.6),
            pre_fader: false,
            enabled: true,
        }],
        automation: vec![],
    };
    let control_track = AutomationTrack {
        id: mint(&mut batch),
        metadata: metadata(),
        enabled: true,
        target: Some(TargetOwner::Node(sampler_id)),
        automation: vec![TrackAutomationLane {
            id: mint(&mut batch),
            target: TrackLaneTarget::ThisTarget(key("start_offset").into()),
            points: points(),
        }],
    };
    let automation = [
        TargetOwner::Track(first_id),
        TargetOwner::Channel(channel_id),
        TargetOwner::Instance(instrument_id),
        TargetOwner::Patch(patch_id),
        TargetOwner::Bus(return_id),
        TargetOwner::Node(sampler_id),
    ]
    .into_iter()
    .map(|owner| ProjectAutomationLane {
        id: mint(&mut batch),
        target: AbsoluteTarget {
            owner,
            parameter: key("volume").into(),
        },
        points: points(),
    })
    .collect();
    let mut editor = EditorMetadata {
        row_grid: EditorRowGrid {
            rows: 64.try_into().unwrap(),
            ticks_per_row: 240.try_into().unwrap(),
        },
        note_lanes: vec![],
        focused_instrument: Some(instrument_id),
        layouts: vec![GraphLayout {
            version: perty_project::editor::EditorLayoutVersion,
            id: mint(&mut batch),
            scope: perty_project::editor::EditorLayoutScope::Graph {
                graph: patch_graph_id,
            },
            nodes: vec![
                NodeLayout {
                    node: amp_id,
                    position: position(100.0),
                },
                NodeLayout {
                    node: sampler_id,
                    position: position(-25.0),
                },
            ],
            groups: vec![ModuleGroup {
                id: mint(&mut batch),
                name: "Group intent".into(),
                color: Some(color()),
                position: position(5.0),
                collapsed: true,
                members: vec![amp_id, sampler_id],
                inputs: vec![ExposedPort {
                    label: "CV".into(),
                    node: amp_id,
                    port: port("cv"),
                }],
                outputs: vec![ExposedPort {
                    label: "Audio".into(),
                    node: sampler_id,
                    port: port("out"),
                }],
            }],
            viewport: Some(Viewport {
                origin: position(12.0),
                zoom: ViewZoom::try_from(1.25).unwrap(),
            }),
        }],
    };
    let transport = Transport {
        default_tempo: TempoBpm::try_from(120.0).unwrap(),
        tempo_changes: vec![
            TempoChange {
                at: SongTick::new(0),
                bpm: TempoBpm::try_from(90.0).unwrap(),
                shape: TempoShape::LinearPeriod,
            },
            TempoChange {
                at: SongTick::new(1920),
                bpm: TempoBpm::try_from(180.0).unwrap(),
                shape: TempoShape::Step,
            },
        ],
        default_meter: Meter {
            numerator: 4.try_into().unwrap(),
            denominator: 4.try_into().unwrap(),
        },
        meter_changes: vec![MeterChange {
            at: SongTick::new(0),
            meter: Meter {
                numerator: 7.try_into().unwrap(),
                denominator: 8.try_into().unwrap(),
            },
        }],
        loop_region: Some(TransportLoop {
            start: SongTick::new(0),
            end: SongTick::new(3840),
            enabled: false,
        }),
        sections: vec![Section {
            id: mint(&mut batch),
            name: "Intro".into(),
            kind: SectionKind::Intro,
            start: SongTick::new(0),
            length: SectionLength::try_from(3840).unwrap(),
            color: color(),
        }],
    };
    let first_note = Note {
        id: mint(&mut batch),
        start: ClipTick::new(1920),
        duration: Some(TickSpan::new(0)),
        pitch: MidiNote::C4,
        velocity: NoteVelocity::new(unit(0.75)),
        legato: true,
        glide: None,
        expression: None,
        ornament: None,
        note_graph: None,
    };
    let mut second_note = first_note.clone();
    second_note.id = mint(&mut batch);
    second_note.duration = None;
    editor.note_lanes = vec![
        NoteLaneIntent {
            note: second_note.id,
            lane: VoiceLaneIndex::new(255),
        },
        NoteLaneIntent {
            note: first_note.id,
            lane: VoiceLaneIndex::new(0),
        },
    ];
    let pattern = Pattern {
        id: mint(&mut batch),
        name: "Hidden neutral notes".into(),
        description: "Retained beyond the shortened clip length".into(),
        length: ClipLength::try_from(960).unwrap(),
        note_order: vec![second_note.id, first_note.id],
        notes: vec![second_note, first_note],
        node_slots: vec![],
        automation: vec![],
        note_graph: None,
    };
    (
        ProjectCandidate {
            allocation: batch.candidate_snapshot(&authority).unwrap(),
            seed: Some(ProjectSeed::new(u64::MAX)),
            metadata: ProjectMetadata {
                name: "Canonical root".into(),
                description: "Plain authoring snapshot".into(),
                song_author: "Separate song credit".into(),
                author: Some(Author {
                    name: "Project author".into(),
                    email: "project@example.test".into(),
                    website: "https://example.test/project".into(),
                    license: "CC BY".into(),
                }),
            },
            default_glide: GlideTime::try_from(Seconds::new(0.2).unwrap()).unwrap(),
            default_tuning: tuning_id,
            tunings: vec![tuning],
            sampling,
            patterns: vec![pattern],
            note_graphs: vec![],
            mod_grids: vec![],
            automation_clips: vec![],
            placements: vec![],
            transport,
            instruments: vec![instrument],
            tracks: vec![
                Track::Instrument(first_track),
                Track::Instrument(second_track),
                Track::Automation(control_track),
            ],
            master,
            returns,
            automation,
            editor,
        },
        assets,
    )
}
