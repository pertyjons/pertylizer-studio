use super::*;
use crate::quantities::Velocity;
use crate::sample::{KeyRange, PlaybackRegion, SampleFrame, SampleRef, VelocityRange};
fn zone(number: u32, low_key: u8, high_key: u8, low: f32, high: f32) -> SampleZone {
    SampleZone::new(
        SampleRef::new(number),
        MidiNote::new(69).unwrap(),
        PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(8)).unwrap(),
    )
    .selected_by_keys(
        KeyRange::new(
            MidiNote::new(low_key).unwrap(),
            MidiNote::new(high_key).unwrap(),
        )
        .unwrap(),
    )
    .selected_by_velocities(
        VelocityRange::new(Velocity::new(low).unwrap(), Velocity::new(high).unwrap()).unwrap(),
    )
}
fn limits(map: &SampleMap) -> SelectionLimits {
    let req = SelectionRequirements::for_map(map).unwrap();
    SelectionLimits::new(
        SamplerZoneCount::limit(req.zones().get().max(1)).unwrap(),
        SamplerSelectionWork::limit(req.work().get()).unwrap(),
        PreparedBytes::limit(req.scratch().get()).unwrap(),
        PreparedBytes::limit(req.prepared().get()).unwrap(),
    )
    .unwrap()
}
fn choose(selector: &FirstMatchSelector, key: u8, velocity: f32) -> Option<SampleRef> {
    selector
        .select(
            MidiNote::new(key).unwrap(),
            Velocity::new(velocity).unwrap(),
        )
        .unwrap()
        .map(|choice| selector.resolve(choice).unwrap().sample())
}
fn oracle(map: &SampleMap, key: u8, velocity: f32) -> Option<SampleRef> {
    let key = MidiNote::new(key).unwrap();
    let velocity = Velocity::new(velocity).unwrap();
    map.zones()
        .iter()
        .find(|zone| zone.keys().holds(key) && zone.velocities().holds(velocity))
        .map(SampleZone::sample)
}
#[test]
fn single_multiple_empty_and_reordered_maps_use_the_same_selector_type() {
    for zones in [
        vec![],
        vec![zone(0, 0, 127, 0.0, 1.0)],
        vec![zone(0, 0, 63, 0.0, 1.0), zone(1, 64, 127, 0.0, 1.0)],
        vec![zone(0, 0, 127, 0.0, 0.5), zone(1, 0, 127, 0.5, 1.0)],
    ] {
        let map = SampleMap::new(zones);
        let selector = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
        for key in 0..128 {
            for velocity in [
                0.0,
                -0.0,
                f32::from_bits(1),
                0.5,
                f32::from_bits(0.5_f32.to_bits() + 1),
                1.0,
            ] {
                assert_eq!(
                    choose(&selector, key, velocity),
                    oracle(&map, key, velocity)
                );
            }
        }
        assert!(
            selector.preparation_work() <= SelectionRequirements::for_map(&map).unwrap().work()
        );
    }
    let map = SampleMap::new(vec![zone(0, 0, 127, 0.0, 0.5), zone(1, 0, 127, 0.5, 1.0)]);
    let forward = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
    let reverse = SampleMap::new(map.zones().iter().rev().copied().collect());
    let backward = FirstMatchSelector::prepare(&reverse, limits(&reverse)).unwrap();
    assert_eq!(choose(&forward, 69, 0.5), Some(SampleRef::new(0)));
    assert_eq!(choose(&backward, 69, 0.5), Some(SampleRef::new(1)));
}
#[test]
fn signed_zero_endpoints_gaps_neighbors_and_single_point_ranges_match_float_oracle() {
    let map = SampleMap::new(vec![
        zone(0, 12, 24, 0.0, -0.0),
        zone(1, 0, 127, 0.25, 0.5),
        zone(2, 64, 96, 0.75, 0.75),
        zone(3, 0, 127, 1.0, 1.0),
        zone(4, 25, 36, -0.0, 0.25),
        zone(5, 37, 48, -0.0, -0.0),
    ]);
    let selector = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
    let mut velocities = vec![0.0, -0.0, 1.0, f32::from_bits(1)];
    for value in [0.25_f32, 0.5, 0.75, 1.0] {
        let bits = value.to_bits();
        velocities.push(f32::from_bits(bits - 1));
        velocities.push(value);
        if value < 1.0 {
            velocities.push(f32::from_bits(bits + 1));
        }
    }
    for key in 0..128 {
        for &velocity in &velocities {
            assert_eq!(
                choose(&selector, key, velocity),
                oracle(&map, key, velocity),
                "{key}/{velocity:?}"
            );
        }
    }
    assert_eq!(choose(&selector, 12, -0.0), Some(SampleRef::new(0)));
    assert_eq!(choose(&selector, 0, 0.0), None);
    assert_eq!(choose(&selector, 80, 0.625), None);
    assert_eq!(choose(&selector, 25, -0.0), Some(SampleRef::new(4)));
    assert_eq!(choose(&selector, 37, 0.0), Some(SampleRef::new(5)));
}
fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    *state
}
#[test]
fn deterministic_overlapping_ranges_agree_with_independent_linear_float_selection() {
    let mut state = 41;
    for count in 1..=8 {
        let mut zones = Vec::new();
        let mut probes = vec![0.0, -0.0, 1.0, f32::from_bits(1)];
        for number in 0..count {
            let key_low = u8::try_from(next(&mut state) % 128).unwrap();
            let key_high = u8::try_from(next(&mut state) % 128).unwrap();
            let a = u32::try_from(next(&mut state) % u64::from(ONE_CODE + 1)).unwrap();
            let low = f32::from_bits(a);
            let b_code = u32::try_from(next(&mut state) % u64::from(ONE_CODE + 1)).unwrap();
            let high = f32::from_bits(b_code);
            zones.push(zone(
                number,
                key_low.min(key_high),
                key_low.max(key_high),
                low.min(high),
                low.max(high),
            ));
            for code in [a, b_code] {
                probes.push(f32::from_bits(code));
                if code > 0 {
                    probes.push(f32::from_bits(code - 1));
                }
                if code < ONE_CODE {
                    probes.push(f32::from_bits(code + 1));
                }
            }
        }
        let map = SampleMap::new(zones);
        let selector = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
        for key in 0..128 {
            for &velocity in &probes {
                assert_eq!(
                    choose(&selector, key, velocity),
                    oracle(&map, key, velocity)
                );
            }
        }
    }
}
fn refusal_without_allocation(
    map: &SampleMap,
    limits: SelectionLimits,
    expected: fn(&SelectionError) -> bool,
) {
    let mut failure = None;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        failure = FirstMatchSelector::prepare(map, limits).err();
    });
    assert_eq!(allocations, 0);
    assert!(expected(&failure.unwrap()));
}
#[test]
fn preflight_limits_and_storage_checks_refuse_safely() {
    let map = SampleMap::new(vec![zone(0, 0, 127, 0.0, 1.0), zone(1, 0, 127, 0.0, 1.0)]);
    let req = SelectionRequirements::for_map(&map).unwrap();
    let admitted = limits(&map);
    let mut low = admitted;
    low.zones = SamplerZoneCount::limit(1).unwrap();
    refusal_without_allocation(&map, low, |error| {
        matches!(error, SelectionError::ZoneLimit { .. })
    });
    low = admitted;
    low.work = SamplerSelectionWork::limit(req.work().get() - 1).unwrap();
    refusal_without_allocation(&map, low, |error| {
        matches!(error, SelectionError::WorkLimit { .. })
    });
    low = admitted;
    low.scratch = PreparedBytes::limit(req.scratch().get() - 1).unwrap();
    refusal_without_allocation(&map, low, |error| {
        matches!(error, SelectionError::ScratchLimit { .. })
    });
    low = admitted;
    low.prepared = PreparedBytes::limit(req.prepared().get() - 1).unwrap();
    refusal_without_allocation(&map, low, |error| {
        matches!(error, SelectionError::PreparedLimit { .. })
    });
    assert!(matches!(
        SelectionRequirements::for_count(usize::MAX),
        Err(SelectionError::SizeOverflow)
    ));
    assert!(matches!(
        SelectionRequirements::for_count(usize::try_from(u32::MAX).unwrap()),
        Err(SelectionError::SizeOverflow)
    ));
    assert!(matches!(
        admitted.admit_bytes(
            PreparedBytes::measured(admitted.prepared.get() + 1),
            PreparedBytes::NONE
        ),
        Err(SelectionError::PreparedLimit { .. })
    ));
    assert!(matches!(
        admitted.admit_bytes(
            PreparedBytes::NONE,
            PreparedBytes::measured(admitted.scratch.get() + 1)
        ),
        Err(SelectionError::ScratchLimit { .. })
    ));
    let mut values: Vec<VelocityRun> = Vec::new();
    assert!(matches!(
        reserve(&mut values, usize::MAX, SelectionStorage::Runs),
        Err(SelectionError::Allocation {
            storage: SelectionStorage::Runs,
            ..
        })
    ));
    let selector = FirstMatchSelector::prepare(&map, admitted).unwrap();
    assert!(selector.prepared_bytes() <= admitted.prepared);
    assert!(selector.scratch_bytes() <= admitted.scratch);
}
#[test]
fn choices_are_bound_to_selector_and_first_queries_allocate_nothing() {
    let map = SampleMap::new(vec![zone(0, 0, 63, 0.0, 1.0), zone(1, 64, 127, 0.0, 1.0)]);
    let selector = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
    let other = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        for key in 0..128 {
            for velocity in [0.0, -0.0, 0.5, 1.0] {
                let choice = selector
                    .select(
                        MidiNote::new(key).unwrap(),
                        Velocity::new(velocity).unwrap(),
                    )
                    .unwrap()
                    .unwrap();
                let expected = if key < 64 { 0 } else { 1 };
                assert_eq!(
                    selector.resolve(choice).unwrap().sample(),
                    SampleRef::new(expected)
                );
                assert!(matches!(
                    other.resolve(choice),
                    Err(SelectionError::ForeignSelector)
                ));
            }
        }
    });
    assert_eq!(allocations, 0);
}
#[test]
fn invalid_private_storage_is_a_fault_not_a_silent_range_miss() {
    let mut work = Work {
        used: 0,
        bound: SamplerSelectionWork::NONE,
    };
    assert!(
        matches!(work.step(),Err(SelectionError::WorkInvariant{used,bound}) if used.get()==1 && bound.get()==0)
    );
    let map = SampleMap::new(vec![zone(0, 0, 127, 0.0, 1.0)]);
    let mut selector = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
    selector.rows[0].start = RunOffset(u32::MAX);
    assert!(matches!(
        selector.select(MidiNote::MIN, Velocity::FULL),
        Err(SelectionError::InvalidStorage)
    ));
    let choice = SelectedZone {
        owner: &selector,
        zone: ZoneOrdinal(u32::MAX),
    };
    assert!(matches!(
        selector.resolve(choice),
        Err(SelectionError::InvalidStorage)
    ));
    assert!(matches!(
        SelectionLimits::new(
            SamplerZoneCount::NONE,
            SamplerSelectionWork::limit(1).unwrap(),
            PreparedBytes::limit(1).unwrap(),
            PreparedBytes::limit(1).unwrap()
        ),
        Err(SelectionError::ZeroLimit)
    ));
}

#[test]
fn count_only_preflight_matches_the_complete_source_map_without_allocating_zones() {
    for count in 0..8 {
        let map = SampleMap::first_match(vec![zone(0, 0, 127, 0.0, 1.0); count]);
        let counted = SelectionRequirements::for_zone_count(SamplerZoneCount::measured(
            u32::try_from(count).unwrap(),
        ))
        .unwrap();
        let mapped = SelectionRequirements::for_map(&map).unwrap();
        assert_eq!(counted.zones(), mapped.zones());
        assert_eq!(counted.work(), mapped.work());
        assert_eq!(counted.scratch(), mapped.scratch());
        assert_eq!(counted.prepared(), mapped.prepared());
        assert_eq!(
            counted.prepared_map_bytes().unwrap(),
            mapped.prepared_map_bytes().unwrap()
        );
    }
}

struct ReservationProbe {
    target: SelectionStorage,
    fail: bool,
    calls: Vec<(SelectionStorage, usize)>,
}
impl Reservations for ReservationProbe {
    fn reserve<T>(
        &mut self,
        values: &mut Vec<T>,
        count: usize,
        storage: SelectionStorage,
    ) -> Result<(), SelectionError> {
        assert!(values.is_empty(), "building began before all reservations");
        self.calls.push((storage, 0));
        let requested = if storage != self.target {
            count
        } else if self.fail {
            usize::MAX
        } else {
            count.checked_add(1).unwrap()
        };
        reserve(values, requested, storage)?;
        self.calls.last_mut().unwrap().1 = values.capacity();
        Ok(())
    }
}

#[test]
fn constructor_propagates_each_real_reservation_failure_and_allows_retry() {
    let map = SampleMap::first_match(vec![zone(0, 0, 63, 0.0, 1.0), zone(1, 64, 127, 0.0, 1.0)]);
    let original = map.clone();
    let stages = [
        SelectionStorage::Zones,
        SelectionStorage::Runs,
        SelectionStorage::Boundaries,
    ];
    for (index, target) in stages.into_iter().enumerate() {
        let mut reservations = ReservationProbe {
            target,
            fail: true,
            calls: Vec::new(),
        };
        let error =
            FirstMatchSelector::prepare_with(&map, limits(&map), &mut reservations).unwrap_err();
        assert!(matches!(error, SelectionError::Allocation { storage, .. } if storage == target));
        assert_eq!(
            reservations
                .calls
                .iter()
                .map(|call| call.0)
                .collect::<Vec<_>>(),
            stages[..=index],
            "a failed reservation must stop later storage stages"
        );
        assert_eq!(map, original);
        let retry = FirstMatchSelector::prepare(&map, limits(&map)).unwrap();
        assert_eq!(choose(&retry, 60, 1.0), Some(SampleRef::new(0)));
        assert_eq!(choose(&retry, 64, 1.0), Some(SampleRef::new(1)));
    }
}

#[test]
fn constructor_checks_actual_returned_capacity_for_every_storage_stage() {
    let map = SampleMap::first_match(vec![zone(0, 0, 63, 0.0, 1.0), zone(1, 64, 127, 0.0, 1.0)]);
    let original = map.clone();
    for target in [
        SelectionStorage::Zones,
        SelectionStorage::Runs,
        SelectionStorage::Boundaries,
    ] {
        let mut reservations = ReservationProbe {
            target,
            fail: false,
            calls: Vec::new(),
        };
        let admitted = limits(&map);
        let error =
            FirstMatchSelector::prepare_with(&map, admitted, &mut reservations).unwrap_err();
        assert_eq!(reservations.calls.len(), 3);
        let prepared = size_of::<FirstMatchSelector>()
            + reservations.calls[0].1 * size_of::<SampleZone>()
            + reservations.calls[1].1 * size_of::<VelocityRun>();
        let scratch = size_of::<Vec<u32>>() + reservations.calls[2].1 * size_of::<u32>();
        match target {
            SelectionStorage::Zones | SelectionStorage::Runs => assert!(matches!(
                error,
                SelectionError::PreparedLimit { required, limit }
                    if required.get() == u64::try_from(prepared).unwrap()
                        && limit == admitted.prepared && required > limit
            )),
            SelectionStorage::Boundaries => assert!(matches!(
                error,
                SelectionError::ScratchLimit { required, limit }
                    if required.get() == u64::try_from(scratch).unwrap()
                        && limit == admitted.scratch && required > limit
            )),
        }
        assert_eq!(map, original);
        let retry = FirstMatchSelector::prepare(&map, admitted).unwrap();
        assert_eq!(choose(&retry, 64, 1.0), Some(SampleRef::new(1)));
    }
}

#[test]
fn shared_selector_storage_getter_matches_actual_body_and_array_capacities() {
    for zones in [
        vec![zone(0, 0, 127, 0.0, 1.0)],
        vec![
            zone(0, 0, 70, 0.0, 0.5),
            zone(1, 40, 127, 0.25, 1.0),
            zone(2, 0, 127, 0.0, 1.0),
        ],
    ] {
        let map = SampleMap::first_match(zones);
        let limits = limits(&map);
        let mut held = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            held = Some(std::sync::Arc::new(
                FirstMatchSelector::prepare(&map, limits).unwrap(),
            ));
        });
        let held = held.unwrap();
        let mut bytes = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(
                || bytes = Some(held.retained_view_backing_bytes().unwrap())
            ),
            0
        );
        assert_eq!(
            i128::from(measured.bytes_current),
            i128::from(bytes.unwrap().get())
        );
    }
}
