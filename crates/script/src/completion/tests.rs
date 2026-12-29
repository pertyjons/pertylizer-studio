use super::*;
use Dialect::{AudioStereo as Audio, Control, ModMatrix, Note, NoteWithParams};

fn at(marked: &str, dialect: Dialect) -> Completion {
    let offset = marked.find('|').unwrap();
    let source = marked.replacen('|', "", 1);
    complete(Cursor::new(&source, offset).unwrap(), dialect, &[])
}

fn names(marked: &str, dialect: Dialect) -> Vec<String> {
    at(marked, dialect)
        .items
        .into_iter()
        .map(|item| item.text)
        .collect()
}

#[test]
fn cursor_validates_byte_boundaries_and_limits() {
    assert_eq!(
        Cursor::new("å", 1).unwrap_err(),
        CursorError::InvalidBoundary
    );
    assert_eq!(Cursor::new("å", 3).unwrap_err(), CursorError::OutOfBounds);
    assert_eq!(
        Cursor::new(&"a".repeat(MAX_SOURCE_LEN + 1), 0).unwrap_err(),
        CursorError::SourceTooLong
    );
    let source = "# å\nout = phasorr(1)";
    let result = complete(
        Cursor::new(source, source.find("sorr").unwrap()).unwrap(),
        ModMatrix,
        &[],
    );
    let span = result.replace;
    assert_eq!(&source[span.start as usize..span.end as usize], "phasorr");
    assert_eq!(result.items[0].text, "phasor");
    assert_eq!(result.items[0].arguments, Some("rate[, sync]"));
}

#[test]
fn scope_ends_before_current_statement() {
    let items = at(
        "src vib = lfo-1.out; state s = 0\nparam depth = 1\nlet a = vib\nlet b = |\nlet c = 1",
        Control,
    )
    .items;
    for (text, kind) in [
        ("vib", Kind::Source),
        ("depth", Kind::Parameter),
        ("s", Kind::State),
        ("a", Kind::Local),
    ] {
        assert!(items.iter().any(|i| i.kind == kind && i.text == text));
    }
    assert!(!items.iter().any(|i| matches!(i.text.as_str(), "b" | "c")));
    assert_eq!(
        names("let prev = 1; out = prev|", ModMatrix),
        ["prev", "prev"]
    );
    assert_eq!(names("let x = 1\n|\nout = x", ModMatrix), ["let", "out"]);
    assert!(names("let |", Audio).is_empty());
    assert!(names("out = 1 |", Audio).is_empty());
}

#[test]
fn dialect_filters_inputs_functions_and_outputs() {
    assert_eq!(names("out = in|", Audio), ["in", "in_l", "in_r"]);
    assert_eq!(names("out = in|", Control), ["in1", "in2", "in3", "in4"]);
    assert!(names("out = in|", ModMatrix).is_empty());
    assert_eq!(
        names("out.pitch = note_|", Note),
        ["note_pitch", "note_vel", "note_dur"]
    );
    for name in ["velocity", "beat", "prev", "z1", "dc_block", "first_sample"] {
        assert!(!names("out.pitch = |", Note).iter().any(|s| s == name));
    }
    assert_eq!(names("out = dc|", Audio), ["dc_block"]);
    assert!(names("out = dc|", Control).is_empty());
    assert_eq!(names("out.left = in_l\nout.|", Audio), ["right"]);
    // Playback reads one output and supplies only the rates.
    assert_eq!(names("out|", Control), ["out", "out1"]);
    assert!(names("out = in1; out|", Control).is_empty());
    for name in ["beat", "gate", "note_hz", "pulse"] {
        assert!(
            !names("out = |", Control).iter().any(|s| s == name),
            "{name}"
        );
    }
    assert_eq!(names("out = s|", Control)[..1], ["sr"]);
    assert_eq!(names("out.pitch = 60; out.|", Note), ["vel", "dur", "gate"]);
    assert!(names("pa|", Note).is_empty());
    assert_eq!(names("pa|", NoteWithParams), ["param"]);
}

#[test]
fn nested_calls_track_active_argument_and_special_operands() {
    let sig = at("out = lerp(min(1, 2), (si|", ModMatrix)
        .signature
        .unwrap();
    assert_eq!(sig.name, "lerp");
    assert_eq!(sig.active.as_usize(), 1);
    assert_eq!(sig.arguments, "a, b, t");
    assert_eq!(
        names("arr steps = [1]; out = scale_snap(min(1,2), |", ModMatrix),
        ["steps"]
    );
    assert_eq!(names("delay d[4]; delay_write(|", Audio), ["d"]);
    assert_eq!(
        names("delay d[4]; out = delay_read(d, in_|", Audio),
        ["in_l", "in_r"]
    );
    assert!(names("param amount = pha|", Audio).is_empty());
    assert_eq!(names("arr a = [si|", ModMatrix), ["sign", "sin", "sigmoid"]);
}

#[test]
fn suppress_comments_and_strings() {
    for source in [
        "# |",
        "let x = 2 # ph|",
        "param p = 1 \"# |",
        "param p = 1 \"a|b\"",
    ] {
        assert!(names(source, Audio).is_empty());
    }
    assert_eq!(names("param p = 1 \"#\"; out = ph|", Audio), ["phasor"]);
}

#[test]
fn offered_calls_compile_in_each_dialect() {
    for dialect in [ModMatrix, Control, Audio, Note, NoteWithParams] {
        let options = crate::CompileOptions {
            audio_rate: dialect == Audio,
            control_ports: dialect == Control,
            note_event: dialect.is_note(),
            ..Default::default()
        };
        let output = if dialect.is_note() {
            "out.pitch"
        } else {
            "out"
        };
        for (name, args) in functions(dialect, false) {
            let mut header = "";
            let mut statement = "";
            let call = match name {
                "delay_read" | "delay_write" => {
                    header = "delay d[4]\n";
                    statement = "delay_write(d, 1)\n";
                    "delay_read(d, 1)".to_owned()
                }
                "len" | "table_lin" | "table_wrap" | "scale_snap" => {
                    header = "arr a = [0, 2, 4]\n";
                    format!("{name}({})", args.replace("arr", "a").replace('x', "1"))
                }
                _ => format!(
                    "{name}({})",
                    vec!["1"; args.split_terminator(',').count()].join(", ")
                ),
            };
            let source = format!("{header}{statement}{output} = {call}");
            let (program, diagnostics) = if dialect == NoteWithParams {
                crate::compile::compile_note_with_params(&source, options.control_rate)
            } else {
                crate::compile(&source, &options)
            };
            assert!(program.is_some(), "{dialect:?} {source}: {diagnostics:?}");
        }
    }
}

#[test]
fn module_members_are_scoped_to_instance() {
    let first = NonZeroU32::MIN;
    let addresses = [
        ModuleMember::new("lfo", first, "out").unwrap(),
        ModuleMember::new("lfo", NonZeroU32::new(2).unwrap(), "rate").unwrap(),
        ModuleMember::new("lfo", first, "freq").unwrap(),
    ];
    assert!(ModuleMember::new("out", first, "rate").is_err());
    assert!(ModuleMember::new("lfo", first, "bad/path").is_err());
    let suggest = |source: &str| {
        complete(
            Cursor::new(source, source.len()).unwrap(),
            ModMatrix,
            &addresses,
        )
        .items
        .into_iter()
        .map(|i| i.text)
        .collect::<Vec<_>>()
    };
    let source = "src a = lfo-1.out";
    for offset in ["src a = lf", "src a = lfo-", "src a = lfo-1"] {
        let completion = complete(
            Cursor::new(source, offset.len()).unwrap(),
            ModMatrix,
            &addresses,
        );
        let span = completion.replace;
        assert_eq!(&source[span.start as usize..span.end as usize], "lfo-1");
    }
    assert!(suggest("src a = lfo-1 ").is_empty());
    assert_eq!(suggest("src a = lfo-"), ["lfo-1", "lfo-2"]);
    assert_eq!(suggest("src a = lf"), ["lfo-1", "lfo-2"]);
    assert_eq!(suggest("src a = lfo-1."), ["freq", "out"]);
    assert_eq!(suggest("src a = lfo.o"), ["out"]);
    assert_eq!(suggest("src a = lfo-2."), ["rate"]);
}
