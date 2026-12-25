use perty_engine::{
    quantities::SampleRate,
    tempo::{
        Bpm, MusicalTick, TempoChange, TempoError, TempoMap,
        projection::{
            IntervalProjectionDisposition as Output, IntervalProjectionError,
            IntervalProjectionInput as Input, ProjectionInputCount, ProjectionInterval,
            ProjectionLimits, ProjectionWork, project_intervals,
        },
    },
};

fn map(bpm: f64) -> TempoMap {
    TempoMap::new(
        Bpm::new(bpm).unwrap(),
        &[],
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap()
}
fn limits(work: usize) -> ProjectionLimits {
    ProjectionLimits {
        inputs: ProjectionInputCount::new(16),
        work: ProjectionWork::new(work),
    }
}
fn interval(start: u64, end: u64) -> ProjectionInterval {
    ProjectionInterval::new(MusicalTick::new(start), MusicalTick::new(end)).unwrap()
}

#[test]
fn source_intervals_reject_equal_or_reversed_endpoints() {
    for (start, end) in [(0, 0), (2, 1)] {
        assert!(ProjectionInterval::new(MusicalTick::new(start), MusicalTick::new(end)).is_err());
    }
    assert_eq!(interval(1, 2).start(), MusicalTick::new(1));
    assert_eq!(interval(1, 2).end(), MusicalTick::new(2));
}

#[test]
fn projection_moves_nonclone_payloads_and_keeps_map_rate_absolute_coordinates_and_order() {
    #[derive(Debug)]
    struct Token(&'static str);
    let output = project_intervals(
        map(240.0),
        vec![
            Input::Interval {
                interval: interval(3, 4),
                payload: Token("later"),
            },
            Input::Omitted(Token("omitted")),
            Input::Interval {
                interval: interval(1, 2),
                payload: Token("earlier"),
            },
        ],
        limits(8),
    )
    .unwrap();
    assert_eq!(output.work(), ProjectionWork::new(8));
    assert_eq!(output.sample_rate().as_f32(), 48_000.0);
    assert_eq!(output.dispositions().len(), 3);
    let Output::Interval(later) = &output.dispositions()[0] else {
        panic!("positive")
    };
    let Output::Omitted(omitted) = &output.dispositions()[1] else {
        panic!("omitted")
    };
    let Output::Interval(earlier) = &output.dispositions()[2] else {
        panic!("positive")
    };
    assert_eq!(later.payload().0, "later");
    assert_eq!(omitted.0, "omitted");
    assert_eq!(earlier.payload().0, "earlier");
    assert_eq!(later.start().as_u64(), 38);
    assert_eq!(later.end().as_u64(), 50);
    assert_eq!(earlier.start().as_u64(), 13);
    assert_eq!(earlier.end().as_u64(), 25);
    for note in [later, earlier] {
        assert_eq!(
            output
                .tempo_map()
                .position_of(note.musical_interval().start())
                .unwrap(),
            note.start()
        );
        assert_eq!(
            output
                .tempo_map()
                .position_of(note.musical_interval().end())
                .unwrap(),
            note.end()
        );
    }
}

#[test]
fn collapsed_intervals_keep_their_source_and_do_not_shorten_a_neighbour() {
    let output = project_intervals(
        map(1e9),
        vec![
            Input::Interval {
                interval: interval(1, 2),
                payload: "zero frames",
            },
            Input::Interval {
                interval: interval(2, 1_000_000),
                payload: "neighbour",
            },
        ],
        limits(7),
    )
    .unwrap();
    let Output::Collapsed(zero) = &output.dispositions()[0] else {
        panic!("collapsed")
    };
    let Output::Interval(neighbour) = &output.dispositions()[1] else {
        panic!("positive")
    };
    assert_eq!(zero.musical_interval(), interval(1, 2));
    assert_eq!(zero.position().as_u64(), 0);
    assert_eq!(*zero.payload(), "zero frames");
    assert_eq!(neighbour.start().as_u64(), 0);
    assert_eq!(neighbour.end().as_u64(), 3);
    assert_eq!(*neighbour.payload(), "neighbour");
}

#[test]
fn input_and_work_limits_include_omissions_and_every_endpoint_even_on_cache_hits() {
    let inputs = || {
        vec![
            Input::Interval {
                interval: interval(1, 2),
                payload: (),
            },
            Input::Omitted(()),
            Input::Interval {
                interval: interval(1, 2),
                payload: (),
            },
        ]
    };
    assert!(
        matches!(project_intervals(map(240.0), inputs(), ProjectionLimits {
        inputs: ProjectionInputCount::new(2), ..limits(100)
    }), Err(IntervalProjectionError::Inputs { required, capacity }) if required.get() == 3 && capacity.get() == 2)
    );
    assert!(matches!(project_intervals(map(240.0), inputs(), limits(7)),
        Err(IntervalProjectionError::Work { capacity }) if capacity.get() == 7));
    assert_eq!(
        project_intervals(map(240.0), inputs(), limits(8))
            .unwrap()
            .work()
            .get(),
        8
    );
    let empty = project_intervals::<()>(map(240.0), vec![], limits(1)).unwrap();
    assert!(empty.dispositions().is_empty());
    assert_eq!(empty.work().get(), 1);
}

#[test]
fn an_out_of_domain_later_endpoint_refuses_the_entire_batch() {
    let map = TempoMap::new(Bpm::new(1e6).unwrap(), &[], SampleRate::new(1.0).unwrap()).unwrap();
    let result = project_intervals(
        map,
        vec![
            Input::Interval {
                interval: interval(1, 2),
                payload: (),
            },
            Input::Interval {
                interval: interval(1 << 53, (1 << 53) + 1),
                payload: (),
            },
        ],
        limits(7),
    );
    assert!(matches!(result, Err(IntervalProjectionError::Tempo {
        input, cause: TempoError::PositionNotExactlyRepresentable { tick }
    }) if input.get() == 1 && tick.as_u64() == (1 << 53) + 1));
}

#[allow(
    unsafe_code,
    reason = "ADR-0104 clause 8: test-only FTZ/DAZ guard verifying arithmetic-environment refusal"
)]
mod test_denormal {
    #[must_use]
    pub struct DenormalGuard {
        #[cfg(target_arch = "x86_64")]
        previous_mxcsr: u32,
        #[cfg(target_arch = "aarch64")]
        previous_fpcr: u64,
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        _phantom: (),
    }

    impl DenormalGuard {
        #[inline]
        pub fn new() -> Self {
            core::cfg_select! {
                target_arch = "x86_64" => {
                    let mut previous: u32 = 0;
                    // Safety: reading/writing thread-local MXCSR; RAII restores on drop.
                    unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut previous, options(nostack)) };
                    let new_val = previous | (1 << 15) | (1 << 6);
                    unsafe {
                        core::arch::asm!("ldmxcsr [{}]", in(reg) &new_val, options(nostack, readonly))
                    };
                    Self { previous_mxcsr: previous }
                }
                target_arch = "aarch64" => {
                    let previous: u64;
                    // Safety: reading/writing thread-local FPCR; RAII restores on drop.
                    unsafe { core::arch::asm!("mrs {}, fpcr", out(reg) previous) };
                    unsafe { core::arch::asm!("msr fpcr, {}", in(reg) previous | (1 << 24)) };
                    Self { previous_fpcr: previous }
                }
                _ => {
                    Self { _phantom: () }
                }
            }
        }
    }

    impl Drop for DenormalGuard {
        #[inline]
        fn drop(&mut self) {
            core::cfg_select! {
                target_arch = "x86_64" => {
                    unsafe {
                        core::arch::asm!("ldmxcsr [{}]", in(reg) &self.previous_mxcsr, options(nostack, readonly))
                    };
                }
                target_arch = "aarch64" => {
                    unsafe { core::arch::asm!("msr fpcr, {}", in(reg) self.previous_fpcr) };
                }
                _ => {}
            }
        }
    }
}

#[test]
fn arithmetic_environment_is_checked_even_for_an_empty_batch() {
    let tempo = map(240.0);
    let guard = test_denormal::DenormalGuard::new();
    let result = project_intervals::<()>(tempo, vec![], limits(1));
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    assert!(matches!(
        result,
        Err(IntervalProjectionError::Environment(_))
    ));
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    assert!(result.is_ok());
    drop(guard);
    assert!(project_intervals::<()>(map(240.0), vec![], limits(1)).is_ok());
}

#[test]
fn a_real_ramp_inversion_between_individually_accepted_inputs_refuses_the_merged_batch() {
    // ADR-0049 deliberately permits rare inversions far outside musical use.
    // This fixture checks the actual map, not an independently rounded formula.
    let end = 549_755_813_888;
    let earlier = 549_755_803_953;
    let later = earlier + 1;
    let tempo = TempoMap::new(
        Bpm::new(60.0).unwrap(),
        &[
            TempoChange::ramp(MusicalTick::ZERO, Bpm::new(60.0).unwrap()),
            TempoChange::step(MusicalTick::new(end), Bpm::new(6_000_000.0).unwrap()),
        ],
        SampleRate::new(48_000.0).unwrap(),
    )
    .unwrap();
    let first = tempo.position_of(MusicalTick::new(earlier)).unwrap();
    let second = tempo.position_of(MusicalTick::new(later)).unwrap();
    assert!(first > second);
    let left = || Input::Interval {
        interval: interval(earlier - 1000, earlier),
        payload: "left",
    };
    let right = || Input::Interval {
        interval: interval(later, later + 1000),
        payload: "right",
    };
    assert!(project_intervals(tempo.clone(), vec![left()], limits(5)).is_ok());
    assert!(project_intervals(tempo.clone(), vec![right()], limits(5)).is_ok());
    assert!(
        matches!(project_intervals(tempo, vec![left(), right()], limits(8)),
        Err(IntervalProjectionError::Order { input, inversion })
        if input.get() == 1 && inversion.earlier_tick.as_u64() == earlier
            && inversion.later_tick.as_u64() == later
            && inversion.earlier_frame == first && inversion.later_frame == second)
    );
}
