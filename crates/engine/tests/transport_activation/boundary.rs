//! Notes and releases at the boundary.
use super::*;

#[test]
fn a_note_the_replaced_schedule_started_is_cut_at_the_boundary() {
    // ADR-0050 clause 5. The outgoing schedule plays a note that never ends inside its own
    // list; the activation replaces that schedule, and the note is ended at the boundary
    // rather than left sounding forever.
    //
    // The falsifier is the sample after the boundary: without the mass release the gate
    // stays raised and the output stays at full scale, because nothing else would ever lower
    // it — the new schedule has no release for an occurrence it did not mint.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();

    let held = admitted(&plan, &[note(&plan, 0, true)]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &held).expect("the held note prepares");

    let quiet = admitted(&plan, &[]);
    let activation = control
        .plan_activation(&quiet, request(4 * Q, 0))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::with_capacity(TOTAL);
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );

    // Sounding from the note's own edge plus the declared carry, silent from the boundary
    // plus the same carry.
    let on = Q as usize;
    let off = (4 * Q + Q) as usize;
    for (frame, sample) in out.iter().copied().enumerate() {
        let expected = if (on..off).contains(&frame) { 1.0 } else { 0.0 };
        assert_eq!(
            sample, expected,
            "frame {frame} is on the wrong side of the boundary release"
        );
    }
}

#[test]
fn a_release_across_the_anchor_pairs_by_key_and_not_by_node() {
    // `SOUND-INV-025`: a release names the newest open note **of its key** on its node, and
    // the anchored walk must classify it by the same rule. Key A opens before the
    // destination, key B opens after it on the same node, and A's release arrives after
    // B's note-on. A walk keyed by node alone would pair A's release with B — it is the
    // newest open note on the node — keep it in the suffix, and stamping would then refuse
    // the whole activation as an unmatched release. An independent review found the
    // mismatch. Keyed, A's release is the crossing one: omitted and counted, leaving its
    // bare gate-down, and B's pair is stamped intact.
    let plan = plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let quiet = admitted(&plan, &[]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let stream = admitted(
        &plan,
        &[
            keyed(&plan, 0, 60, true),
            keyed(&plan, 6 * Q, 67, true),
            keyed(&plan, 10 * Q, 60, false),
            keyed(&plan, 14 * Q, 67, false),
        ],
    );
    let activation = control
        .plan_activation(&stream, request(4 * Q, 4 * Q))
        .expect("a seek between the two keys' note-ons builds");
    assert_eq!(
        activation.omitted_releases(),
        1,
        "A's release crosses the anchor and is the one omitted"
    );
    assert_eq!(
        activation.events(),
        3,
        "B's note-on and release, plus the bare gate-down A's omitted release leaves"
    );
}

/// Admit a stream against a plan the fixture above built.

#[test]
fn the_boundary_mass_release_is_charged_to_the_session_share() {
    // ADR-0046 clause 6, which ADR-0050 clause 5 inherits: the release is **one** operation
    // charged to the session share, never one event per voice. It ran uncharged, which an
    // independent review found — and it matters beyond tidiness, because clause 7's catch-up
    // will share this row when it lands, so an uncharged operation would be exactly the
    // overrun admission was supposed to have refused.
    //
    // The falsifier is the ledger: the session mark must be exactly one, and the amount
    // admission reserves must be that same number.
    let plan = plan();
    let (mut control, mut renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
    let mut arbiter = arbiter();
    let quiet = admitted(&plan, &[]);
    let mut scheduler =
        CompiledEventScheduler::prepare(&mut control, &quiet).expect("an empty stream prepares");

    let activation = control
        .plan_activation(&quiet, request(4 * Q, 8 * Q))
        .expect("the candidate builds");
    scheduler
        .offer(&mut renderer, activation)
        .expect("the offer is accepted");

    let mut out = Vec::new();
    drive(
        &mut scheduler,
        &mut renderer,
        &mut arbiter,
        8 * Q as usize,
        64,
        &mut out,
    );

    assert_eq!(
        arbiter.high_water(ProducerClass::Session),
        session_load(&plan),
        "the boundary quantum carries exactly one release **operation**, never one per voice, \
         plus ADR-0051 clause 1's catch-up row per prepared target"
    );
}

#[test]
fn the_schedule_in_force_releases_its_index_to_the_one_replacing_it() {
    // ADR-0050 clause 3 again, from the other side: the control releases the outgoing
    // schedule's outstanding occurrences into the working copy **before** stamping the
    // candidate, because clause 5's boundary release is what ends those notes. Without it a
    // producer whose declared polyphony the outgoing schedule already uses could not build
    // any replacement at all.
    //
    // The falsifier is the same over-emission, with the index held by the schedule that is
    // running rather than by an abandoned candidate.
    let plan = single_note_plan();
    let (mut control, _renderer) =
        StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");

    // The stream in force holds the partition's only index: a note-on its own list never
    // pairs.
    let held = admitted(&plan, &[note(&plan, 0, true)]);
    let _scheduler =
        CompiledEventScheduler::prepare(&mut control, &held).expect("the held note prepares");

    let replacement = admitted(&plan, &[note(&plan, 8 * Q, true)]);
    let candidate = control
        .plan_activation(&replacement, request(4 * Q, 8 * Q))
        .expect("the replacement can mint into the range the outgoing schedule was using");
    assert_eq!(candidate.outstanding(), 1);
    control
        .withdraw(candidate)
        .expect("the control withdraws its own candidate");
}

#[test]
fn a_crossing_notes_gate_is_cut_whether_or_not_automation_touched_it() {
    // ADR-0051 clause 1, and this is the decision itself rather than a consequence of it.
    //
    // A gate is edge-triggered, so automation writing a raised gate while a note already
    // holds it is **inert while playing through** — the kernel returns early on a re-asserted
    // level. The locate is where that stops being true: the boundary mass release lowers the
    // gate, and the catch-up publishes after those gate-downs, so a batch carrying the raised
    // value would make the pair a **rising edge** and re-attack an envelope with no note
    // contract behind it. That is the note chasing ADR-0050 clause 5 declines.
    //
    // Two falsifiers, and they catch different wrong implementations — which is why both are
    // asserted rather than one standing in for the other.
    //
    // The **equality** catches the abandoned design: distinguishing a gate whose last write
    // came from a note edge from one whose last write came from automation, and restoring the
    // automated value. That makes the two streams below differ, because they differ in exactly
    // that write.
    //
    // The **silence** catches dropping the substitution altogether. Both streams would then
    // restore the raised gate their note-on left in the history, so they would still be equal
    // — equal and both wrong. Mutation-verified: disabling the substitution leaves the
    // equality passing and fails here.
    let render_seek = |automated: bool| -> Vec<f32> {
        let plan = plan();
        let (mut control, mut renderer) =
            StreamControl::open(plan.clone(), ORIGIN).expect("the stream opens");
        let mut arbiter = arbiter();
        let quiet = admitted(&plan, &[]);
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &quiet)
            .expect("an empty stream prepares");

        let gate = plan
            .resolve_parameter(ENVELOPE, perty_engine::ir::parameters::ENVELOPE_GATE)
            .expect("the envelope declares a gate parameter");
        let mut events = vec![note(&plan, 0, true)];
        if automated {
            // Raises a gate the note already holds: no edge, so playing through cannot hear
            // it. Only a locate can turn it into one.
            events.push(PlanEvent::new(
                PlanPosition::new(4 * Q),
                CompiledPayload::SetParameter {
                    slot: gate,
                    value: perty_engine::quantities::ParameterValue::ONE,
                },
            ));
        }
        events.push(note(&plan, 32 * Q, false));
        let stream = admitted(&plan, &events);

        let activation = control
            .plan_activation(&stream, request(4 * Q, 8 * Q))
            .expect("the seek builds");
        scheduler
            .offer(&mut renderer, activation)
            .expect("the offer is accepted");

        let mut out = Vec::new();
        drive(
            &mut scheduler,
            &mut renderer,
            &mut arbiter,
            16 * Q as usize,
            64,
            &mut out,
        );
        out
    };

    let plain = render_seek(false);
    let automated = render_seek(true);
    assert_eq!(
        plain, automated,
        "ADR-0051 clause 1: a gate held open by a note contract at the destination is owed \
         ZERO whatever the last write before it was, so an inert gate write cannot become \
         audible by seeking past it"
    );
    assert!(
        automated.iter().all(|sample| sample.abs() < 1e-6),
        "and the note is cut rather than resumed: ADR-0050 clause 5's audible consequence, \
         which a re-attack at the destination would contradict"
    );
}
