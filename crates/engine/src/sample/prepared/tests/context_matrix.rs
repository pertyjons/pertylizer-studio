//! Finite equivalence-class products exercise the actual shared player.
use super::*;

struct Fixture {
    plan: PlanId,
    foreign: PlanId,
    maps: [PreparedSamplerMap; 2],
    samples: [PreparedSample; 2],
    prepared: PreparedNode,
    prefix: SamplerContext,
    prefix_value: f32,
}
impl Fixture {
    fn new() -> Self {
        let plan = owner();
        let foreign = owner();
        let key = |raw| MidiNote::new(raw).unwrap();
        let first = authored().selected_by_keys(KeyRange::new(key(60), key(61)).unwrap());
        let second = SampleZone::new(SampleRef::new(1), key(60), first.region())
            .selected_by_keys(KeyRange::new(key(62), key(64)).unwrap());
        let authored = SampleMap::first_match(vec![first, second]);
        let make = || {
            PreparedSamplerMap::first_match(
                authored
                    .zones()
                    .iter()
                    .enumerate()
                    .map(|(index, zone)| {
                        PreparedSamplerZone::prepare(
                            SampleSlot::new(plan, index),
                            zone,
                            Hertz::new(440.0).unwrap(),
                        )
                    })
                    .collect(),
                &authored,
            )
            .unwrap()
        };
        let maps = [make(), make()];
        let map = SamplerMapSlot::new(plan, 0);
        let prefix = SamplerMapResources::new(plan, &maps)
            .select_context(map, key(62), Velocity::FULL)
            .unwrap();
        Self {
            plan,
            foreign,
            maps,
            samples: [audio(0.25), audio(0.75)],
            prepared: prepared(map),
            prefix,
            prefix_value: 0.75,
        }
    }
    fn controls(&self) -> [TimedControl; 3] {
        let scalar = controls();
        [
            TimedControl::sampler(QuantumOffset::ZERO, self.prefix),
            scalar[0],
            scalar[1],
        ]
    }
    fn run(&self, state: &mut NodeState, out: &mut [f32], controls: &[TimedControl]) {
        kernels::sampler(
            &self.prepared,
            state,
            &mut NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out,
                channels: ChannelLayout::Mono,
                inputs: [InputBuffer::Unpatched; MAX_INPUTS],
                timeline: QuantumTimeline::linear(None),
                controls,
                slots: &[],
                history: &mut [],
                table: &[],
                samples: &self.samples,
                sampler_maps: SamplerMapResources::new(self.plan, &self.maps),
                scripts: Default::default(),
            },
        );
    }
    fn check(&self, context: SamplerContext, valid: bool, selected_value: f32) {
        let controls = self.controls();
        let mut prior = NodeState::initial(&self.prepared);
        let mut prefix = [0.0; 3];
        self.run(&mut prior, &mut prefix, &controls);
        assert_eq!(prefix, [self.prefix_value; 3]);
        let timed = [
            controls[0],
            controls[1],
            controls[2],
            TimedControl::sampler(QuantumOffset::new(3).unwrap(), context),
        ];
        let mut actual = NodeState::initial(&self.prepared);
        let mut guarded = [0.125; QUANTUM_FRAMES as usize + 2];
        self.run(
            &mut actual,
            &mut guarded[1..1 + QUANTUM_FRAMES as usize],
            &timed,
        );
        assert_eq!(guarded[0], 0.125);
        assert_eq!(guarded[1 + QUANTUM_FRAMES as usize], 0.125);
        assert_eq!(&guarded[1..4], &prefix);
        let rest = &guarded[4..1 + QUANTUM_FRAMES as usize];
        if !valid {
            assert!(rest.iter().all(|sample| *sample == 0.0));
            assert_eq!(
                actual, prior,
                "invalid context must retain the full prior player state"
            );
        } else {
            let (cursor, pitch, glide, position, rate, playback, held) = match context.kind {
                SamplerContextKind::Selected(cursor) => {
                    assert!(rest.iter().all(|sample| *sample == selected_value));
                    let NodeState::Sampler { glide, .. } = prior else {
                        panic!("sampler");
                    };
                    (
                        cursor,
                        Hertz::new(440.0).unwrap(),
                        glide,
                        f64::from(QUANTUM_FRAMES),
                        1.0,
                        Playback::Playing,
                        true,
                    )
                }
                SamplerContextKind::Miss | SamplerContextKind::Cut => {
                    assert!(rest.iter().all(|sample| *sample == 0.0));
                    let NodeState::Sampler { cursor, .. } = prior else {
                        panic!("sampler");
                    };
                    (
                        cursor,
                        Hertz::ZERO,
                        crate::voice::PitchGlideState::default(),
                        0.0,
                        0.0,
                        Playback::Idle,
                        false,
                    )
                }
            };
            assert_eq!(
                actual,
                NodeState::Sampler {
                    descending: false,
                    seam_l: 0.0,
                    seam_r: 0.0,
                    seam_remaining: 0.0,
                    cursor,
                    pitch,
                    glide,
                    position,
                    rate,
                    velocity: Velocity::FULL,
                    playback,
                    fade_remaining: 0,
                    held
                }
            );
        }
    }
}
#[test]
fn selected_context_owner_map_and_zone_product_retains_the_valid_prefix() {
    let fixture = Fixture::new();
    let mut cases = 0;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        for owner in [fixture.plan, fixture.foreign] {
            for map in [0, 1, fixture.maps.len(), usize::MAX] {
                for cursor_owner in [fixture.plan, fixture.foreign] {
                    for cursor_map in [0, 1, fixture.maps.len(), usize::MAX] {
                        for zone in [0, 1, fixture.maps[0].zones.len(), usize::MAX] {
                            let cursor = SamplerCursor {
                                map: SamplerMapSlot::new(cursor_owner, cursor_map),
                                zone: ZoneOrdinal(zone),
                            };
                            let context = SamplerContext {
                                map: SamplerMapSlot::new(owner, map),
                                kind: SamplerContextKind::Selected(cursor),
                            };
                            let valid = owner == fixture.plan
                                && map == 0
                                && cursor_owner == fixture.plan
                                && cursor_map == 0
                                && zone < 2;
                            fixture.check(context, valid, if zone == 0 { 0.25 } else { 0.75 });
                            cases += 1;
                        }
                    }
                }
            }
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(cases, 256);
}
#[test]
fn miss_and_cut_owner_map_product_rejects_foreign_and_unknown_stops() {
    let fixture = Fixture::new();
    let mut cases = 0;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        for owner in [fixture.plan, fixture.foreign] {
            for map in [0, 1, fixture.maps.len(), usize::MAX] {
                for kind in [SamplerContextKind::Miss, SamplerContextKind::Cut] {
                    fixture.check(
                        SamplerContext {
                            map: SamplerMapSlot::new(owner, map),
                            kind,
                        },
                        owner == fixture.plan && map == 0,
                        0.0,
                    );
                    cases += 1;
                }
            }
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(cases, 16);
}
#[test]
fn selected_pcm_owner_slot_product_preserves_an_existing_first_zone() {
    let mut cases = 0;
    for foreign_owner in [false, true] {
        for sample in [0, 1, 2, usize::MAX] {
            let mut fixture = Fixture::new();
            let cursor = SamplerCursor {
                map: SamplerMapSlot::new(fixture.plan, 0),
                zone: ZoneOrdinal(0),
            };
            fixture.prefix = SamplerContext {
                map: cursor.map,
                kind: SamplerContextKind::Selected(cursor),
            };
            fixture.prefix_value = 0.25;
            fixture.maps[0].zones[1].sample = SampleSlot::new(
                if foreign_owner {
                    fixture.foreign
                } else {
                    fixture.plan
                },
                sample,
            );
            let context = SamplerContext {
                map: cursor.map,
                kind: SamplerContextKind::Selected(SamplerCursor {
                    zone: ZoneOrdinal(1),
                    ..cursor
                }),
            };
            let allocations = crate::tests::render_allocation::count_allocs(|| {
                fixture.check(
                    context,
                    !foreign_owner && sample < 2,
                    if sample == 0 { 0.25 } else { 0.75 },
                )
            });
            assert_eq!(allocations, 0);
            cases += 1;
        }
    }
    assert_eq!(cases, 8);
}
