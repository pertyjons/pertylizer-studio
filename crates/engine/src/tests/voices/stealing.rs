//! Voice stealing, fades and waiting notes.
use super::*;

#[cfg(feature = "simulated-ingress")]
#[test]
fn a_live_steal_at_generation_exhaustion_preserves_the_victim_and_its_hold() {
    // Admission requires holds <= notes, so the full two-voice case reaches
    // the transfer-hold path when both notes and reservations are occupied.
    let graph = voice_composed_for(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
        NoteProducerDeclaration {
            compiled: false,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::measured(2),
        },
        crate::ir::VoiceAllocation::Polyphonic,
    );
    let plan = admit(&graph);
    let slot = plan.resolve_note(ENVELOPE).expect("a live note target");
    let (mut control, renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the live stream opens");
    control.minter_mut().set_generation_ceiling_for_test(0);
    let mut ingress = PerformanceIngress::prepare(&profile(), &plan, ProducerId::new(0), &renderer)
        .expect("the live store prepares");
    let key = |midi| MidiNote::new(midi).expect("a keyboard key");
    let first = control
        .offer_note_on(
            &mut ingress,
            SampleTime::ZERO,
            slot,
            key(60),
            Velocity::FULL,
        )
        .expect("first voice");
    let second = control
        .offer_note_on(
            &mut ingress,
            SampleTime::new(Q),
            slot,
            key(67),
            Velocity::FULL,
        )
        .expect("second voice");
    assert_eq!(
        control.offer_note_on(
            &mut ingress,
            SampleTime::new(4 * Q + 5),
            slot,
            key(72),
            Velocity::FULL,
        ),
        Err(IngressRefused::Dropped {
            resource: ExhaustedResource::Identity,
        }),
        "a retiring victim must remain live"
    );
    assert_eq!(control.minter_mut().live(), 2);
    assert_eq!(control.minter_mut().retired(), 0);
    assert_eq!(control.minter_mut().resolve(first), Resolution::Live);
    assert_eq!(control.minter_mut().resolve(second), Resolution::Live);
    assert_eq!(ingress.holds_outstanding(), EventCount::measured(2));
    assert_eq!(ingress.counters().dropped_identity(), 1);
    assert_eq!(ingress.counters().orphan_releases(), 0);

    control
        .offer_note_off(&mut ingress, SampleTime::new(20 * Q), first)
        .expect("the refused steal left the first release deliverable");
    assert_eq!(control.minter_mut().retired(), 1);
    assert_eq!(ingress.holds_outstanding(), EventCount::measured(1));
    assert_eq!(
        control.offer_note_on(
            &mut ingress,
            SampleTime::new(21 * Q),
            slot,
            key(75),
            Velocity::FULL,
        ),
        Err(IngressRefused::Dropped {
            resource: ExhaustedResource::Identity,
        }),
        "range erosion must not be reported as a leaked hold"
    );
    control
        .offer_note_off(&mut ingress, SampleTime::new(22 * Q), second)
        .expect("the second release remains deliverable");
    assert_eq!(ingress.holds_outstanding(), EventCount::NONE);
    assert_eq!(control.minter_mut().retired(), 2);
    assert_eq!(control.live_notes_open(), HeldNoteCount::NONE);
}

#[test]
fn a_full_producer_takes_the_oldest_voice_fades_it_and_starts_the_new_note_when_the_fade_ends() {
    // ADR-0058 clauses 3 and 4 on a two-voice plan: A and B hold both voices when C arrives
    // at `p`. A is the oldest, so A's voice fades linearly over 128 frames from `p` while B
    // plays on, and at `p + 128` the voice is reset and C starts on it as a fresh note. The
    // oracle is three single-note renders combined sample for sample — A alone scaled by
    // the fade, then C alone started at `p + 128`, B alone added throughout — in the order
    // the sum adds them, so the comparison is exact. A's own release, later, names a note
    // the steal ended: dropped at preparation and counted once.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let a = note(&plan, 60, 0, 30 * Q);
    let b = note(&plan, 67, 2 * Q, 30 * Q);
    let c = note(&plan, 72, p, 30 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 24);
    let alone_b = render(&plan, std::slice::from_ref(&b), 24);
    let alone_c = render(&plan, &[note(&plan, 72, 0, 30 * Q)], 24);
    let (together, dropped, _) = render_counted(&plan, &[a, b, c], 24);
    assert_eq!(dropped, 1, "A's release names a note the steal ended");
    // Output lags engine time by the primed quantum. The reset voice is a **fresh** one —
    // its oscillator restarts at phase zero — so C's oracle is C rendered from time zero on a
    // fresh stream, shifted to where the fade completes; C rendered alone at `p + 128` would
    // carry the phase its oscillator had accumulated by then.
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k] + alone_b[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64) + alone_b[k]
        } else {
            alone_c[k - shift] + alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the steal did not fade A over 128 frames and start C on its voice"
        );
    }
    // The new note is audible: C's voice is not silent after the fade.
    assert!(
        together[fade_to..]
            .iter()
            .zip(&alone_b[fade_to..])
            .any(|(t, b)| t != b)
    );
}

#[test]
fn releasing_a_superseded_unison_key_preserves_the_active_stack() {
    let ir = voice_composed_for(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::NONE,
        },
        crate::ir::VoiceAllocation::Unison(crate::ir::UnisonSettings::new(
            crate::quantities::PitchCents::new(0.0).unwrap(),
            NormalizedValue::ZERO,
        )),
    );
    let plan = admit(&ir);
    let held = render(
        &plan,
        &[note(&plan, 60, 0, 30 * Q), note(&plan, 67, 2 * Q, 30 * Q)],
        16,
    );
    let released = render(
        &plan,
        &[note(&plan, 60, 0, 4 * Q), note(&plan, 67, 2 * Q, 30 * Q)],
        16,
    );
    assert!(
        held[(8 * Q) as usize..]
            .iter()
            .any(|sample| sample.abs() > 0.1)
    );
    assert_eq!(released, held);
}

#[test]
fn two_playable_nodes_share_one_instrument_phrase() {
    use crate::schedule::exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactCompiledStreamError,
        ExactNoteIssuer, ExactPlanEvent,
    };
    let other = NodeId::new(77);
    let envelope = IrNodeKind::Envelope {
        attack: Seconds::ZERO,
        decay: Seconds::ZERO,
        sustain: NormalizedValue::FULL,
        release: Seconds::ZERO,
        velocity_sensitivity: NormalizedValue::ZERO,
        shaping: crate::voice::EnvelopeShaping::LINEAR,
    };
    let ir = GraphIr::builder()
        .node(ENVELOPE, envelope, ExecutionScope::Voice)
        .node(other, envelope, ExecutionScope::Voice)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .instrument_performance(
            ExecutionScope::Voice,
            crate::tuning::PreparedTuning::equal_temperament().unwrap(),
            Seconds::ZERO,
            crate::oversampling::InstrumentRate::Base,
            crate::ir::VoiceAllocation::Legato,
        )
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(2),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(2),
            ..PlanDeclarations::default()
        })
        .build()
        .unwrap();
    let plan = admit(&ir);
    let first = plan.resolve_note(ENVELOPE).unwrap();
    let second = plan.resolve_note(other).unwrap();
    let root = MidiNote::new(60).unwrap();
    let next = MidiNote::new(67).unwrap();
    let on = |slot, key| CompiledPayload::NoteOn {
        slot,
        key,
        velocity: Velocity::FULL,
    };
    let events = [
        PlanEvent::new(PlanPosition::ZERO, on(first, root)),
        PlanEvent::new(PlanPosition::new(Q), on(second, next)),
        PlanEvent::new(
            PlanPosition::new(2 * Q),
            CompiledPayload::NoteOff {
                slot: first,
                key: root,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(3 * Q),
            CompiledPayload::NoteOff {
                slot: second,
                key: next,
            },
        ),
    ];
    let admitted = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    assert_eq!(admitted.events().len(), 3);
    assert_eq!(
        admitted.events()[1].payload(),
        CompiledPayload::Expression {
            slot: first,
            key: root,
            expression: crate::controller::NoteExpression::Legato {
                key: next,
                velocity: Velocity::FULL,
                articulation: crate::articulation::PreparedVoiceArticulation::NONE
            },
        }
    );
    assert_eq!(
        admitted.events()[2].payload(),
        CompiledPayload::NoteOff {
            slot: first,
            key: root
        }
    );
    let mut issuer = ExactNoteIssuer::new().unwrap();
    let mut exact_on = |position, slot, key| {
        ExactPlanEvent::new(
            position,
            ExactCompiledPayload::NoteOn {
                slot,
                key,
                velocity: Velocity::FULL,
                note: issuer.issue().unwrap(),
                articulation: crate::articulation::PreparedVoiceArticulation::NONE,
            },
        )
    };
    let exact = [
        exact_on(PlanPosition::ZERO, first, root),
        exact_on(PlanPosition::new(Q), second, next),
    ];
    assert!(matches!(
        AdmittedExactCompiledStream::admit(&plan, &issuer, &exact),
        Err(ExactCompiledStreamError::OverlappingPhrase {
            event_index: 1,
            note_on_index: 0
        })
    ));
}

#[test]
fn legato_counts_only_sounding_events_and_delivers_only_the_final_release_velocity() {
    let graph = voice_composed_for(
        2,
        StealingPolicy::None,
        Seconds::ZERO,
        NormalizedValue::FULL,
        None,
        NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::NONE,
        },
        crate::ir::VoiceAllocation::Legato,
    );
    let plan = admit(&graph);
    let slot = plan.resolve_note(ENVELOPE).unwrap();
    let position = PlanPosition::new;
    let release_velocity = |key, value| CompiledPayload::Expression {
        slot,
        key: MidiNote::new(key).unwrap(),
        expression: crate::controller::NoteExpression::ReleaseVelocity(value),
    };
    let a = note(&plan, 60, 0, 4 * Q);
    let b = note(&plan, 67, Q, Q);
    let independent = PlanEvent::new(position(1), release_velocity(60, NormalizedValue::FULL));
    let mut input = vec![a[0], independent, b[0]];
    // These physical expressions all address a key masked by the active key.
    for _ in 0..=plan.compiled_event_share().get() {
        input.push(PlanEvent::new(
            position(Q),
            release_velocity(60, NormalizedValue::FULL),
        ));
    }
    input.push(PlanEvent::new(
        position(2 * Q),
        release_velocity(67, NormalizedValue::FULL),
    ));
    input.push(b[1]);
    input.push(PlanEvent::new(
        position(4 * Q),
        release_velocity(60, NormalizedValue::ZERO),
    ));
    input.push(a[1]);
    let stream = AdmittedCompiledStream::admit(&plan, &input).unwrap();
    let events = stream.events();
    assert_eq!(events.len(), 6);
    assert_eq!(events[1], independent);
    assert_eq!(
        events[4],
        PlanEvent::new(position(4 * Q), release_velocity(60, NormalizedValue::ZERO))
    );
    assert_eq!(events[5], a[1]);
}

#[test]
fn a_same_note_policy_retriggers_the_held_key_at_once_and_without_a_fade() {
    // ADR-0058 clause 4's retrigger: A holds key 60, B holds 67, and a second note on key 60
    // arrives with the producer full. Under `SameNote` it takes A's voice at its own
    // position with no fade and no reset — the gate falls and rises before one frame is
    // written, so the envelope re-attacks from the level it stood at, here full — so the only
    // audible change is the new note's velocity: instance 0 emits A's signal at half level
    // from `p`, exactly, and B is untouched. **A compiled release names a key**, so A's
    // release at `20 Q` pairs with the newest open note of its key, which is the new one,
    // and ends it: from there instance 0 is silent. The new note's own release then names a
    // note the steal took, and is dropped and counted. An independent read asked whether
    // the taken note's release "ends another note" here against the record's falsifier; it
    // does, by the key-pairing rule the compiled stream has always had, which the record's
    // identity clause cannot reach where a release carries no identity.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::SameNote {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let a = note(&plan, 60, 0, 20 * Q);
    let b = note(&plan, 67, 2 * Q, 30 * Q);
    let again = struck(&plan, 60, Velocity::saturating(0.5), p, 18 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 24);
    let alone_b = render(&plan, std::slice::from_ref(&b), 24);
    let (together, dropped, _) = render_counted(&plan, &[a, b, again], 24);
    assert_eq!(dropped, 1, "the new note's own release, after A's ended it");
    let from = (p + Q) as usize;
    let ended = (20 * Q + Q) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < from {
            alone_a[k] + alone_b[k]
        } else if k < ended {
            alone_a[k] * 0.5 + alone_b[k]
        } else {
            alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the retrigger did not take the held key's voice at once"
        );
    }
}

#[test]
fn the_taken_voice_is_reset_so_the_new_note_attacks_from_silence() {
    // ADR-0058 clause 4's reset, made audible by an attack: on the taken voice the new note
    // must climb from zero as a fresh voice does. Without the reset the envelope would still
    // be held at full level and a gate re-asserted on it is not an edge, so the new note
    // would start at full level instead. The oracle is the same fresh-voice shift as above.
    let plan = admit(&voice_shaped(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
        Seconds::new(0.01).expect("not negative"),
    ));
    let p = 4 * Q + 5;
    let a = note(&plan, 60, 0, 30 * Q);
    let b = note(&plan, 67, 2 * Q, 30 * Q);
    let c = note(&plan, 72, p, 30 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 24);
    let alone_b = render(&plan, std::slice::from_ref(&b), 24);
    let alone_c = render(&plan, &[note(&plan, 72, 0, 30 * Q)], 24);
    let together = render(&plan, &[a, b, c], 24);
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k] + alone_b[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64) + alone_b[k]
        } else {
            alone_c[k - shift] + alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the new note did not attack from silence"
        );
    }
}

#[test]
fn a_same_note_policy_takes_the_newest_held_note_of_the_key() {
    // Two held notes share the key on a three-voice plan, with a third key held beside them;
    // a fourth note on the shared key takes the **newest** of the two — the rule a release
    // uses — so the older one plays on at full level and the newer one's voice carries the
    // new velocity. Taking the oldest would leave the two voices the other way round, and
    // the sum tells them apart because their oscillators changed pitch at different times.
    let plan = admit(&voice_with(
        3,
        StealingPolicy::SameNote {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 6 * Q + 9;
    let first = note(&plan, 60, 0, 30 * Q);
    let second = note(&plan, 60, 2 * Q, 30 * Q);
    let other = note(&plan, 67, 3 * Q, 30 * Q);
    let fourth = struck(&plan, 60, Velocity::saturating(0.5), p, 30 * Q);
    let alone_first = render(&plan, std::slice::from_ref(&first), 16);
    let alone_second = render(&plan, std::slice::from_ref(&second), 16);
    let alone_other = render(&plan, std::slice::from_ref(&other), 16);
    let together = render(&plan, &[first, second, other, fourth], 16);
    let from = (p + Q) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < from {
            alone_first[k] + alone_second[k] + alone_other[k]
        } else {
            alone_first[k] + alone_second[k] * 0.5 + alone_other[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the retrigger took the wrong voice"
        );
    }
}

#[test]
fn a_note_shorter_than_the_fade_still_starts_and_ends_on_the_voice_it_took() {
    // The note that takes a voice starts `fade` frames late, and its release is displaced
    // with it, so a note shorter than the fade is not released before it starts — which
    // would leave it sounding with no release to come — and every taken-in note keeps its
    // authored length. An independent read found the release left at its authored position.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let a = note(&plan, 60, 0, 30 * Q);
    let b = note(&plan, 67, 2 * Q, 30 * Q);
    let short = note(&plan, 72, p, 50);
    let alone_a = render(&plan, std::slice::from_ref(&a), 16);
    let alone_b = render(&plan, std::slice::from_ref(&b), 16);
    let alone_short = render(&plan, &[note(&plan, 72, 0, 50)], 16);
    let (together, dropped, _) = render_counted(&plan, &[a, b, short], 16);
    assert_eq!(dropped, 1, "A's release");
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k] + alone_b[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64) + alone_b[k]
        } else {
            alone_short[k - shift] + alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the short note did not keep its length"
        );
    }
    // And it did end: past its displaced release the voice is silent, so B alone remains.
    let silent_from = shift + 50 + Q as usize;
    assert_eq!(&together[silent_from..], &alone_b[silent_from..]);
    assert!(
        together[fade_to..silent_from]
            .iter()
            .zip(&alone_b[fade_to..])
            .any(|(t, b)| t != b)
    );
}

#[test]
fn an_oldest_policy_fades_a_taken_voice_even_when_the_keys_match() {
    // `Oldest` names the oldest voice and says nothing about keys: a third note on the first
    // note's key still takes that voice by fade-then-start, not by `SameNote`'s retrigger.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let a = note(&plan, 60, 0, 30 * Q);
    let b = note(&plan, 67, 2 * Q, 30 * Q);
    let c = struck(&plan, 60, Velocity::saturating(0.5), p, 30 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 16);
    let alone_b = render(&plan, std::slice::from_ref(&b), 16);
    let alone_c = render(
        &plan,
        &[struck(&plan, 60, Velocity::saturating(0.5), 0, 30 * Q)],
        16,
    );
    let together = render(&plan, &[a, b, c], 16);
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k] + alone_b[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64) + alone_b[k]
        } else {
            alone_c[k - shift] + alone_b[k]
        };
        assert_eq!(
            actual, expected,
            "frame {k}: the same key was retriggered under Oldest"
        );
    }
}

#[test]
fn a_voice_waiting_to_start_is_not_taken_and_a_released_one_stays_committed_to_its_tail() {
    // Two holes an independent read found, on the stamped events. C takes A's voice at `p` and
    // starts at `p + 128`; D arrives at `p + 60`, while C waits. The only voice that may be
    // taken is B's — C's is committed to a start that has not happened — so D's fade names
    // B's occurrence, not C's. And C's own release at `p + 50`, displaced to `p + 178`, keeps
    // C's index in the minter until then: a release freed at its authored position let a
    // later note mint onto a voice whose deferred start then clobbered it.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let mut events: Vec<PlanEvent> = [
        note(&plan, 60, 0, 30 * Q),
        note(&plan, 67, 2 * Q, 30 * Q),
        note(&plan, 72, p, 50),
        note(&plan, 76, p + 60, 30 * Q),
    ]
    .iter()
    .flatten()
    .copied()
    .collect();
    events.sort_by_key(|event| event.position());
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
    let placed: Vec<crate::schedule::CompiledEvent> = stream
        .events()
        .iter()
        .map(|event| {
            crate::schedule::CompiledEvent::new(
                SampleTime::new(event.position().as_u64()),
                event.payload(),
            )
        })
        .collect();
    let mut minter = control
        .minter_mut()
        .working_copy()
        .expect("working identity storage");
    let (stamped, _) = crate::schedule::stamp_into(&mut minter, &plan, control.epoch(), &placed)
        .expect("the list stamps");
    let fades: Vec<(u64, u16)> = stamped
        .iter()
        .filter_map(|event| match event.payload() {
            crate::render::EventPayload::Fade { identity, .. } => {
                Some((event.envelope().time().as_u64(), identity.index()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        fades,
        vec![(p, 0), (p + 60, 1)],
        "C took A's voice (index 0); D, arriving while C waits, took B's (index 1)"
    );
    // C's displaced release is the last edge of its voice, and D never lands on index 0.
    let starts: Vec<(u64, u16)> = stamped
        .iter()
        .filter_map(|event| match event.payload() {
            crate::render::EventPayload::Note {
                identity,
                edge: crate::render::NoteEdge::On { .. },
            } => Some((event.envelope().time().as_u64(), identity.index())),
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        vec![(0, 0), (2 * Q, 1), (p + FADE, 0), (p + 60 + FADE, 1)]
    );
}

#[test]
fn a_note_on_finding_every_voice_waiting_to_start_is_an_over_emission() {
    // On one voice, C takes A at `p` and waits to start; D arrives at `p + 60` while it waits.
    // The only voice is committed, so nothing may be taken and the note-on is what it would
    // be without stealing: an over-emission, refused at preparation with the minter's cause.
    // Once the fade has passed, the voice has started and D takes it.
    let plan = admit(&voice_with(
        1,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let p = 4 * Q + 5;
    let prepare = |third_at: u64| {
        let mut events: Vec<PlanEvent> = [
            note(&plan, 60, 0, 30 * Q),
            note(&plan, 72, p, 30 * Q),
            note(&plan, 76, third_at, 30 * Q),
        ]
        .iter()
        .flatten()
        .copied()
        .collect();
        events.sort_by_key(|event| event.position());
        let (mut control, _renderer) =
            StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
        let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the stream fits");
        CompiledEventScheduler::prepare(&mut control, &stream).map(|_| ())
    };
    assert!(matches!(
        prepare(p + 60),
        Err(crate::schedule::SchedulePrepareError::Identity {
            event_index: 2,
            source: crate::identity::IdentityError::ProducerOverEmitted { .. },
        })
    ));
    assert!(prepare(p + FADE).is_ok());
}

#[test]
fn a_one_voice_stealing_plan_sums_its_single_voice_so_the_fade_has_a_step() {
    // With one voice there is no voice sum to fade on unless the compiler inserts one, and
    // ADR-0058 makes it insert one for a stealing plan. The second note steals the first,
    // through the same fade-then-start as on a wider plan.
    let plan = admit(&voice_with(
        1,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    assert_eq!(
        plan.sum_groups().len(),
        1,
        "one sum group, of one copy step"
    );
    assert_eq!(
        plan.instance_groups().len(),
        4,
        "three voice nodes and the sum"
    );
    let p = 3 * Q + 17;
    let a = note(&plan, 60, 0, 30 * Q);
    let c = note(&plan, 72, p, 30 * Q);
    let alone_a = render(&plan, std::slice::from_ref(&a), 16);
    let alone_c = render(&plan, &[note(&plan, 72, 0, 30 * Q)], 16);
    let together = render(&plan, &[a, c], 16);
    let fade_from = (p + Q) as usize;
    let fade_to = fade_from + FADE as usize;
    let shift = (p + FADE) as usize;
    for (k, actual) in together.iter().copied().enumerate() {
        let expected = if k < fade_from {
            alone_a[k]
        } else if k < fade_to {
            alone_a[k] * fade_gain((k - fade_from) as u64)
        } else {
            alone_c[k - shift]
        };
        assert_eq!(actual, expected, "frame {k}");
    }
}

#[test]
fn a_plan_declaring_no_stealing_refuses_a_full_producer_as_before() {
    // `None` is today's behaviour: the third note on a two-voice plan is an over-emission,
    // refused at preparation with the minter's own cause, and nothing renders.
    let plan = admit(&voice(2));
    let events: Vec<PlanEvent> = [
        note(&plan, 60, 0, 30 * Q),
        note(&plan, 67, Q, 30 * Q),
        note(&plan, 72, 2 * Q, 30 * Q),
    ]
    .iter()
    .flatten()
    .copied()
    .collect();
    let mut sorted = events;
    sorted.sort_by_key(|event| event.position());
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &sorted).expect("the stream fits");
    match CompiledEventScheduler::prepare(&mut control, &stream) {
        Err(crate::schedule::SchedulePrepareError::Identity {
            event_index: 2,
            source: crate::identity::IdentityError::ProducerOverEmitted { .. },
        }) => {}
        other => panic!("expected the over-emission refusal, got {other:?}"),
    }
}

#[test]
fn a_steal_whose_expansion_overruns_the_compiled_share_is_refused_at_preparation() {
    // ADR-0058 clause 7: the reset and the new note land `fade` frames after the note-on,
    // and they are charged against the compiled share there. Fill that quantum with the
    // share's worth of writes and the source stream still admits — each quantum holds no
    // more than the share — but the expansion puts two more into it, and preparation
    // refuses by name.
    let plan = admit(&voice_with(
        2,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    ));
    let share = plan.compiled_event_share().get() as u64;
    let p = 4 * Q;
    let gate = plan
        .resolve_parameter(ENVELOPE, crate::ir::parameters::ENVELOPE_GATE)
        .expect("the gate is addressable");
    let mut events: Vec<PlanEvent> = [
        note(&plan, 60, 0, 30 * Q),
        note(&plan, 67, Q, 30 * Q),
        note(&plan, 72, p, 30 * Q),
    ]
    .iter()
    .flatten()
    .copied()
    .collect();
    events.extend((0..share).map(|_| {
        PlanEvent::new(
            PlanPosition::new(p + FADE),
            CompiledPayload::SetParameter {
                slot: gate,
                value: crate::quantities::ParameterValue::ONE,
            },
        )
    }));
    events.sort_by_key(|event| event.position());
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let stream = AdmittedCompiledStream::admit(&plan, &events).expect("the source stream fits");
    assert!(matches!(
        CompiledEventScheduler::prepare(&mut control, &stream),
        Err(crate::schedule::SchedulePrepareError::StealsOverrunShare { .. })
    ));
}

#[test]
fn the_steal_expansion_is_derived_alike_from_the_ir_and_the_plan() {
    // Admission charges from the IR and preparation from the plan, so the two must be one
    // figure: three voice-scope nodes and one voice sum reset per steal on this voice, and
    // one write — nothing to charge — where the plan does not steal.
    let stealing = voice_with(
        4,
        StealingPolicy::Oldest {
            fade: FrameCount::new(FADE),
        },
    );
    let plan = admit(&stealing);
    assert_eq!(stealing.steal_expansion().get(), 4);
    assert_eq!(plan.steal_expansion(), stealing.steal_expansion());
    let plain = voice(4);
    assert_eq!(
        plain.steal_expansion(),
        crate::quantities::WritesPerNote::GATE_ONLY
    );
    assert_eq!(admit(&plain).steal_expansion(), plain.steal_expansion());
}
