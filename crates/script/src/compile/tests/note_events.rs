//! The note event dialect and its fields.
use super::*;

// ---- Phase 7 B1: `note_event` dialect ---------------------------------

fn note_opts() -> CompileOptions {
    CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    }
}

fn compile_note_ok(src: &str) -> CompiledProgram {
    let (prog, diags) = compile(src, &note_opts());
    let errs: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errs.is_empty(), "unexpected errors: {errs:?}");
    prog.expect("a compiled note-event program")
}

fn note_errors(src: &str) -> Vec<String> {
    compile(src, &note_opts())
        .1
        .into_iter()
        .filter(Diagnostic::is_error)
        .map(|d| d.message)
        .collect()
}

/// Compile+run a note-event program, filling each source via `fill`.
fn eval_note(prog: &CompiledProgram, fill: impl Fn(&SourceInput) -> f32) -> NoteOutputs {
    let sources: Vec<f32> = prog.inputs.iter().map(fill).collect();
    let mut regs = RegisterFile::new(0, SEED);
    prog.script.eval_note_portable(&sources, &mut regs)
}

#[test]
fn note_event_transposes_pitch_and_passes_the_rest_through() {
    // (a) `out.pitch = note_pitch + 12` → pitch Some(+12), others None.
    let prog = compile_note_ok("out.pitch = note_pitch + 12");
    assert_eq!(prog.inputs, vec![SourceInput::NoteField(NoteField::Pitch)]);
    let outs = eval_note(&prog, |inp| match inp {
        SourceInput::NoteField(NoteField::Pitch) => 60.0,
        _ => 0.0,
    });
    assert_eq!(outs.pitch, Some(72.0));
    assert_eq!(outs.vel, None);
    assert_eq!(outs.dur, None);
    assert_eq!(outs.gate, None);
}

#[test]
fn note_event_reads_note_vel_and_a_value_input() {
    // (b) `out.vel = note_vel * (0.5 + 0.5 * in1)` reads note_vel and in1.
    let prog = compile_note_ok("out.vel = note_vel * (0.5 + 0.5 * in1)");
    assert!(
        prog.inputs
            .contains(&SourceInput::NoteField(NoteField::Vel))
    );
    assert!(prog.inputs.contains(&SourceInput::NoteInput(0)));
    // note_vel = 0.8, in1 = 1.0 → 0.8 * (0.5 + 0.5) = 0.8.
    let outs = eval_note(&prog, |inp| match inp {
        SourceInput::NoteField(NoteField::Vel) => 0.8,
        SourceInput::NoteInput(0) => 1.0,
        _ => 0.0,
    });
    assert!(outs.vel.is_some_and(|v| approx(v, 0.8)));
    // in1 = -1 → 0.8 * (0.5 - 0.5) = 0.
    let muted = eval_note(&prog, |inp| match inp {
        SourceInput::NoteField(NoteField::Vel) => 0.8,
        SourceInput::NoteInput(0) => -1.0,
        _ => 0.0,
    });
    assert!(muted.vel.is_some_and(|v| approx(v, 0.0)));
    assert_eq!(muted.pitch, None);
}

#[test]
fn note_event_in1_through_in4_map_to_indices_0_through_3() {
    let prog = compile_note_ok("out.pitch = in1 + in2 + in3 + in4");
    for idx in 0u8..4 {
        assert!(
            prog.inputs.contains(&SourceInput::NoteInput(idx)),
            "missing in{}",
            idx + 1
        );
    }
}

#[test]
fn note_event_unwritten_fields_are_none() {
    // (c) pass-through: writing only `out.gate` leaves the rest None.
    let prog = compile_note_ok("out.gate = 1");
    let outs = eval_note(&prog, |_| 0.0);
    assert_eq!(outs.gate, Some(1.0));
    assert_eq!(outs.pitch, None);
    assert_eq!(outs.vel, None);
    assert_eq!(outs.dur, None);
}

#[test]
fn note_event_identifiers_error_without_the_dialect() {
    // (d) note_event reads/writes are errors when note_event = false.
    for name in ["note_pitch", "note_vel", "note_dur", "tick", "in1", "in4"] {
        assert!(
            errors(&format!("out = {name}"))
                .iter()
                .any(|e| e.contains("note-event")),
            "`{name}` should be rejected in a control-rate script"
        );
    }
    assert!(
        errors("out.pitch = 60")
            .iter()
            .any(|e| e.contains("note-event")),
        "`out.pitch` should be rejected in a control-rate script"
    );
}

#[test]
fn note_event_rejects_audio_channels_and_bare_out() {
    // (e) `out.left` is a compile error in a note_event (non-audio) script.
    assert!(
        note_errors("out.left = 1")
            .iter()
            .any(|e| e.contains("audio-rate")),
        "`out.left` must be rejected in a note-event script"
    );
    // A bare mono `out` has no meaning in the note-event dialect.
    assert!(
        note_errors("out = note_pitch")
            .iter()
            .any(|e| e.contains("not a bare")),
        "a bare `out` must be rejected in a note-event script"
    );
}

#[test]
fn note_event_names_reserved_only_in_note_event_dialect() {
    // In a note-event script the note identifiers cannot be shadowed…
    for name in ["note_pitch", "note_vel", "note_dur", "tick", "in1"] {
        assert!(
            note_errors(&format!("let {name} = 1\nout.pitch = 0"))
                .iter()
                .any(|e| e.contains("shadow")),
            "`{name}` must be reserved inside a note-event script"
        );
        // …but in every OTHER dialect they are ordinary bindable identifiers,
        // so pre-existing mod-matrix/audio scripts using them keep compiling
        // (regression fix: they were briefly reserved in all dialects).
        assert!(
            errors(&format!("let {name} = 1\nout = {name}")).is_empty(),
            "`{name}` must be bindable in a control-rate script"
        );
    }
}

#[test]
fn note_event_rejects_engine_graph_sources() {
    // Macros, context vars, and module references are engine-graph modulation
    // sources with no meaning in a per-event note script — they must be a
    // compile error, not a silent runtime 0.
    for (src, kind) in [
        ("out.vel = note_vel * velocity", "macro"),
        ("out.vel = note_vel * tempo", "context var"),
        (
            "src x = lfo-1.out\nout.pitch = note_pitch + x",
            "module ref",
        ),
    ] {
        assert!(
            note_errors(src)
                .iter()
                .any(|e| e.contains("not available in a note-event")
                    || e.contains("module references are not available")),
            "note-event {kind} must be rejected: {src}"
        );
    }
}

#[test]
fn note_event_duplicate_field_is_an_error() {
    assert!(
        note_errors("out.pitch = 1\nout.pitch = 2")
            .iter()
            .any(|e| e.contains("duplicate"))
    );
}
