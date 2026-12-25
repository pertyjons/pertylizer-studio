//! Bend values written to sounding notes.
use super::*;

pub(in super::super::super) fn bend_at(
    control: &mut MixedOneShotControl,
    scope: MixedLiveScope,
    at: u64,
    value: f32,
) -> MixedIngressRequest {
    let (_, request) = control
        .submit_bend(ORIGIN, scope, SampleTime::new(at), cents(value))
        .expect("bend fits a ring place and its credits");
    request
}

pub(in super::super::super) fn written(outcome: MixedIngressOutcome) -> Vec<LiveOccurrenceId> {
    let MixedIngressOutcome::Bend(Ok(bent)) = outcome else {
        panic!("bend must apply, got {outcome:?}");
    };
    bent.written().collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(in super::super::super) enum Entry {
    On(NoteIdentity, u64),
    Off(NoteIdentity, u64),
    Bend(NoteIdentity, f32, u64),
    Group(ReleaseCause, Vec<NoteIdentity>),
}

/// Every entry still waiting in the registered ingress queue, in queue order.
pub(in super::super::super) fn entries(audio: &MixedOneShotAudio) -> Vec<Entry> {
    let mut queue = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio
        .test_ingress
        .copy_queue_for_test(&mut queue)
        .expect("journal copy");
    queue
        .into_iter()
        .take(len)
        .flatten()
        .map(|(event, _)| {
            let at = event.envelope().time().as_u64();
            match event.payload() {
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::On { .. },
                } => Entry::On(identity, at),
                EventPayload::Note {
                    identity,
                    edge: NoteEdge::Off,
                } => Entry::Off(identity, at),
                EventPayload::Bend { identity, cents } => Entry::Bend(identity, cents.as_f32(), at),
                EventPayload::ReleaseGroup(group) => {
                    Entry::Group(group.cause(), group.identities().collect())
                }
                other => panic!("unexpected live entry {other:?}"),
            }
        })
        .collect()
}

/// Every undrained bend entry's event and origin.
pub(in super::super::super) fn bend_origins(
    audio: &MixedOneShotAudio,
) -> Vec<(crate::render::TimedEvent, MixedBendOrigin)> {
    let mut copied = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio
        .test_ingress
        .copy_mixed_bend_entries_for_test(&mut copied)
        .expect("bend copy");
    copied.into_iter().take(len).flatten().collect()
}

/// Orphaned note events the renderer counted, once the whole queue has drained.
pub(in super::super::super) fn orphans(audio: &MixedOneShotAudio) -> u64 {
    assert!(audio.test_ingress.is_empty(), "every entry was published");
    audio.audio.renderer.diagnostics().orphan_note_events()
}

/// Submit, serve and collect one onset/release pair on `scope`.
pub(in super::super::super) fn pair(
    control: &mut MixedOneShotControl,
    audio: &mut MixedOneShotAudio,
    scope: MixedLiveScope,
    at: u64,
    raw: u8,
) {
    let note = onset_in(control, scope, at, raw);
    release(control, note, at);
    audio.service_test_ingress_queue();
    for result in collect_all(control) {
        assert!(matches!(
            result.outcome,
            MixedIngressOutcome::Onset(Ok(_)) | MixedIngressOutcome::Release(Ok(_))
        ));
    }
}

/// Offer one onset the saturated queue must refuse, then its key-up, which the
/// tombstone consumes. Returns the onset's refusal.
pub(in super::super::super) fn refused_probe(
    control: &mut MixedOneShotControl,
    audio: &mut MixedOneShotAudio,
    scope: MixedLiveScope,
    at: u64,
) -> IngressRefused {
    let probe = onset_in(control, scope, at, 127);
    release(control, probe, at);
    audio.service_test_ingress_queue();
    let results = collect_all(control);
    let MixedIngressOutcome::Onset(Err(reason)) =
        outcome_for(&results, onset_request_in(probe, scope, at, 127))
    else {
        panic!("the saturated queue must refuse the probe onset");
    };
    reason
}

#[test]
fn a_later_bend_appends_after_an_intervening_onsets_inherited_entry() {
    let s = scope(1, 1);
    let (mut control, audio) = armed_with(true, 3);
    let budget = audio.test_ingress.mixed_bend_budget();
    let first = onset_in(&mut control, s, 100, 60);
    let initial = bend_at(&mut control, s, 110, 30.0);
    let second = onset_in(&mut control, s, 115, 62);
    let later = bend_at(&mut control, s, 120, 70.0);
    let mut audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    let ifirst = accepted(outcome_for(&results, onset_request_in(first, s, 100, 60)));
    let isecond = accepted(outcome_for(&results, onset_request_in(second, s, 115, 62)));
    assert_eq!(written(outcome_for(&results, initial)), vec![first]);
    // The later bend appends one entry per member at its own stamp. The second note's
    // inherited entry keeps its value at the onset stamp; nothing applies early.
    assert_eq!(written(outcome_for(&results, later)), vec![first, second]);
    assert_eq!(
        entries(&audio),
        vec![
            Entry::On(ifirst, 100),
            Entry::Bend(ifirst, 30.0, 110),
            Entry::On(isecond, 115),
            Entry::Bend(isecond, 30.0, 115),
            Entry::Bend(ifirst, 70.0, 120),
            Entry::Bend(isecond, 70.0, 120),
        ]
    );
    assert_eq!(
        bend_origins(&audio)
            .into_iter()
            .map(|(_, origin)| origin)
            .collect::<Vec<_>>(),
        vec![
            MixedBendOrigin::Ordinary,
            MixedBendOrigin::Inherited,
            MixedBendOrigin::Ordinary,
            MixedBendOrigin::Ordinary,
        ]
    );
    let _free = free_units(&audio);
    assert_eq!(settled_credits(&control, &audio), budget - 4);
    render(&mut audio);
    assert_eq!(orphans(&audio), 0);
    assert_eq!(settled_credits(&control, &audio), budget);
}

#[test]
fn a_bend_needs_no_ordinary_unit_when_no_onset_fits() {
    let slot = IngressRefused::Dropped {
        resource: ExhaustedResource::Slot,
    };
    let (s, filler) = (scope(1, 1), scope(3, 1));
    let (mut control, audio) = armed_with(true, 3);
    let first = onset_in(&mut control, s, 100, 60);
    let mut audio = service_without_allocation(audio);
    let ifirst = accepted(outcome_for(
        &collect_all(&mut control),
        onset_request_in(first, s, 100, 60),
    ));
    saturate(&mut control, &mut audio, filler, 100);
    assert_eq!(refused_probe(&mut control, &mut audio, filler, 100), slot);
    let free = free_units(&audio);
    assert!(free < 2);
    let len = audio.test_ingress.ring_len_for_test();
    let later = bend_at(&mut control, s, 110, 50.0);
    audio = service_without_allocation(audio);
    assert_eq!(
        written(outcome_for(&collect_all(&mut control), later)),
        vec![first]
    );
    // The bend took a new entry charged to a credit, not to ordinary room.
    assert_eq!(audio.test_ingress.ring_len_for_test(), len + 1);
    assert!(entries(&audio).ends_with(&[Entry::Bend(ifirst, 50.0, 110)]));
    assert_eq!(free_units(&audio), free);
    render(&mut audio);
    assert_eq!(orphans(&audio), 0);
}

#[test]
fn commands_at_one_stamp_apply_in_command_order() {
    for compiled_first in [true, false] {
        let s = scope(1, 1);
        let (mut control, audio) = armed_with(compiled_first, 4);
        let first = onset_in(&mut control, s, 200, 60);
        let bend = bend_at(&mut control, s, 200, 30.0);
        let second = onset_in(&mut control, s, 200, 61);
        release(&mut control, first, 200);
        let again = bend_at(&mut control, s, 200, 70.0);
        let mut audio = service_without_allocation(audio);
        let results = collect_all(&mut control);
        let ifirst = accepted(outcome_for(&results, onset_request_in(first, s, 200, 60)));
        let isecond = accepted(outcome_for(&results, onset_request_in(second, s, 200, 61)));
        assert_eq!(written(outcome_for(&results, bend)), vec![first]);
        // The first note's key-up preceded the second bend, so only the second note is a
        // member, and it takes a new entry after its inherited one. The first note keeps
        // the value it had when it was released.
        assert_eq!(written(outcome_for(&results, again)), vec![second]);
        assert_eq!(
            outcome_for(&results, release_request(first, 200)),
            MixedIngressOutcome::Release(Ok(MixedRetired {
                occurrence: first,
                cause: MixedRetireCause::Released(ifirst),
            }))
        );
        assert_eq!(
            entries(&audio),
            vec![
                Entry::On(ifirst, 200),
                Entry::Bend(ifirst, 30.0, 200),
                Entry::On(isecond, 200),
                Entry::Bend(isecond, 30.0, 200),
                Entry::Off(ifirst, 200),
                Entry::Bend(isecond, 70.0, 200),
            ]
        );

        // A bend behind the order fence is refused at its nominal stamp. It
        // cannot silently take a later place or change the scope's value.
        let late = bend_at(&mut control, s, 199, 90.0);
        audio = service_without_allocation(audio);
        let results = collect_all(&mut control);
        assert_eq!(
            outcome_for(&results, late),
            MixedIngressOutcome::Bend(Err(MixedBendRefused::Ingress(
                IngressRefused::NonMonotoneStamp {
                    time: SampleTime::new(199),
                    last: SampleTime::new(200),
                }
            )))
        );
        assert_eq!(audio.test_ingress.counters().non_monotone(), 1);
        assert_eq!(audio.occurrences.bend_of(s), cents(70.0));
        assert_eq!(entries(&audio).len(), 6);

        // Each bend resolves after its note-on and before its note-off at one sample.
        render(&mut audio);
        render(&mut audio);
        assert!(audio.test_ingress.is_empty());
        assert_eq!(orphans(&audio), 0);
        assert!(sounding(&audio).contains(&isecond));
    }
}

/// The value `identity` carries at `frame` from the bends in `published`, in queue order.
pub(super) fn bend_value_at(
    published: &[Entry],
    identity: NoteIdentity,
    frame: u64,
) -> Option<f32> {
    published.iter().rev().find_map(|entry| match entry {
        Entry::Bend(bent, value, at) if *bent == identity && *at <= frame => Some(*value),
        _ => None,
    })
}

#[test]
fn an_onset_takes_two_ordinary_units_and_its_inherited_bend_one_credit() {
    let slot = IngressRefused::Dropped {
        resource: ExhaustedResource::Slot,
    };
    let (s, other) = (scope(1, 1), scope(2, 1));
    let (mut control, audio) = armed_with(true, 2);
    let budget = audio.test_ingress.mixed_bend_budget();
    let set = bend_at(&mut control, s, 100, 40.0);
    let mut audio = service_without_allocation(audio);
    assert_eq!(
        written(outcome_for(&collect_all(&mut control), set)),
        vec![]
    );
    saturate(&mut control, &mut audio, other, 100);
    // No ordinary unit is left: neither a bent onset nor a plain one fits, because
    // each needs its note-on and its hold.
    assert_eq!(free_units(&audio), 0);
    let bent = onset_in(&mut control, s, 100, 60);
    let plain = onset_in(&mut control, other, 100, 100);
    audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    assert_eq!(
        outcome_for(&results, onset_request_in(bent, s, 100, 60)),
        MixedIngressOutcome::Onset(Err(slot))
    );
    assert_eq!(
        outcome_for(&results, onset_request_in(plain, other, 100, 100)),
        MixedIngressOutcome::Onset(Err(slot))
    );
    assert_eq!(holds(&audio), 0);
    assert_eq!(free_units(&audio), 0);
    assert_eq!(state_of(&audio, bent), MixedOccurrenceState::Refused(slot));
    assert_eq!(audio.test_ingress.counters().dropped_slot(), 2);
    // The refused bent onset returned its unused credit at service.
    assert_eq!(settled_credits(&control, &audio), budget);

    // The tombstone consumes its key-up and is never a bend member.
    release(&mut control, bent, 101);
    release(&mut control, plain, 101);
    let after = bend_at(&mut control, s, 102, 45.0);
    audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    assert_eq!(
        outcome_for(&results, release_request(bent, 101)),
        MixedIngressOutcome::Release(Ok(MixedRetired {
            occurrence: bent,
            cause: MixedRetireCause::AfterRefusal(slot),
        }))
    );
    assert_eq!(written(outcome_for(&results, after)), vec![]);
    render(&mut audio);
    assert_eq!(orphans(&audio), 0);

    // With two units left, a bent onset takes both for its note-on and hold and one
    // credit for its inherited bend. A plain onset then finds no unit and is refused.
    pair(&mut control, &mut audio, other, 300, 0);
    assert_eq!(free_units(&audio), 2);
    let bent = onset_in(&mut control, s, 300, 60);
    let plain = onset_in(&mut control, other, 300, 100);
    audio = service_without_allocation(audio);
    let results = collect_all(&mut control);
    let ibent = accepted(outcome_for(&results, onset_request_in(bent, s, 300, 60)));
    assert_eq!(
        outcome_for(&results, onset_request_in(plain, other, 300, 100)),
        MixedIngressOutcome::Onset(Err(slot))
    );
    assert!(entries(&audio).ends_with(&[Entry::On(ibent, 300), Entry::Bend(ibent, 45.0, 300)]));
    assert_eq!(audio.test_ingress.mixed_bend_queued(), 1);
    assert_eq!(free_units(&audio), 0);
    assert_eq!(settled_credits(&control, &audio), budget - 1);
    release(&mut control, plain, 301);
    audio.service_test_ingress_queue();
    let _results = collect_all(&mut control);
    render(&mut audio);
    assert_eq!(orphans(&audio), 0);
    assert_eq!(settled_credits(&control, &audio), budget);
}
