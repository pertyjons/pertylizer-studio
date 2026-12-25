use super::*;

fn fmt(src: &str) -> String {
    format(src).expect("formats")
}

fn idempotent(src: &str) {
    let once = fmt(src);
    let twice = fmt(&once);
    assert_eq!(
        once, twice,
        "not idempotent:\n--once--\n{once}\n--twice--\n{twice}"
    );
}

#[test]
fn canonical_spacing_and_blank_line() {
    let out = fmt("src lfo=lfo-1.out\nout=lfo*0.45+velocity*0.6");
    assert_eq!(
        out,
        "src lfo = lfo-1.out\n\nout = lfo * 0.45 + velocity * 0.6\n"
    );
}

#[test]
fn minimal_parens() {
    // Required parens kept; single-atom parens already dropped by the parser.
    assert_eq!(fmt("out = (a + b) * c"), "out = (a + b) * c\n");
    assert_eq!(fmt("out = a * b + c"), "out = a * b + c\n");
    assert_eq!(fmt("out = (a) + b"), "out = a + b\n");
    assert_eq!(fmt("out = a - (b - c)"), "out = a - (b - c)\n");
}

#[test]
fn power_and_unary() {
    assert_eq!(fmt("out = 2^3^2"), "out = 2 ^ 3 ^ 2\n");
    assert_eq!(fmt("out = (2^3)^2"), "out = (2 ^ 3) ^ 2\n");
    assert_eq!(fmt("out = -a^2"), "out = -a ^ 2\n");
    assert_eq!(fmt("out = -(a+b)"), "out = -(a + b)\n");
}

#[test]
fn number_canonicalization() {
    assert_eq!(fmt("out = 0.50"), "out = 0.5\n");
    assert_eq!(fmt("out = 1.0"), "out = 1\n");
    assert_eq!(
        fmt("out = lag(velocity, 50ms)"),
        "out = lag(velocity, 50ms)\n"
    );
}

#[test]
fn does_not_constant_fold() {
    // The formatter is not an optimizer (decision #7).
    assert_eq!(fmt("out = 1 + 2 * 3"), "out = 1 + 2 * 3\n");
}

#[test]
fn ternary_and_calls() {
    assert_eq!(
        fmt("out = velocity>0.8?lfo:lfo*0.2"),
        "out = velocity > 0.8 ? lfo : lfo * 0.2\n"
    );
    assert_eq!(fmt("out = clamp(a,0,1)"), "out = clamp(a, 0, 1)\n");
}

#[test]
fn address_without_instance() {
    assert_eq!(
        fmt("src o=osc.detune\nout=o"),
        "src o = osc.detune\n\nout = o\n"
    );
}

#[test]
fn own_line_comment_leads_statement() {
    // A leading own-line comment is always followed by one blank line.
    let out = fmt("# header\nout = 1");
    assert_eq!(out, "# header\n\nout = 1\n");
}

#[test]
fn comment_block_gets_exactly_one_blank_line() {
    // One or more own-line comments -> exactly one blank line before the
    // statement they document (no matter how many comment lines).
    let out = fmt("# line one\n# line two\nout = velocity");
    assert_eq!(out, "# line one\n# line two\n\nout = velocity\n");
}

#[test]
fn trailing_comment_stays_on_line() {
    let out = fmt("out = velocity   #the velocity");
    assert_eq!(out, "out = velocity  # the velocity\n");
}

#[test]
fn trailing_comment_does_not_force_blank_line() {
    // A comment on a code line stays on that line and does NOT insert a blank
    // before the next statement -- only own-line comment blocks do. (`let b`
    // follows `let a` with no blank; the blank before `out` is the separate
    // end-of-program rule, not the trailing comment.)
    let out = fmt("let a = 1 # first\nlet b = 2\nout = a + b");
    assert_eq!(out, "let a = 1  # first\nlet b = 2\n\nout = a + b\n");
}

#[test]
fn out_set_off_by_blank_when_code_precedes() {
    // The final `out` gets a blank line before it when code precedes it, so
    // the end of the program is clear.
    assert_eq!(fmt("let d = 0.5\nout = d"), "let d = 0.5\n\nout = d\n");
}

#[test]
fn out_alone_has_no_leading_blank() {
    // ... but only if there is code before it: a lone `out` is not.
    assert_eq!(fmt("out = velocity"), "out = velocity\n");
}

#[test]
fn comment_canonicalizes_and_is_idempotent() {
    idempotent("#header\nsrc lfo=lfo-1.out\nout=lfo # trail");
}

#[test]
fn idempotent_on_examples() {
    idempotent(
        "src lfo=lfo-1.out\nsrc env=env-2.out\nlet depth=lerp(0.2,1.0,velocity)\nout=clamp(env*depth+lfo*0.1,0,1)",
    );
    idempotent("out = velocity > 0.8 ? lfo : lfo * 0.2");
    idempotent("out = -a ^ 2 + (b - c) * d");
}

#[test]
fn array_decl_and_index_format() {
    assert_eq!(
        fmt("arr seq=[0,0.5,1.0,-0.3]\nout=seq[floor(beat)%4]"),
        "arr seq = [0, 0.5, 1, -0.3]\n\nout = seq[floor(beat) % 4]\n"
    );
}

#[test]
fn array_header_mixes_with_src() {
    // Header statements keep source order (here `arr` precedes `src`).
    assert_eq!(
        fmt("arr s=[1,2]\nsrc lfo=lfo-1.out\nout=lfo+s[0]"),
        "arr s = [1, 2]\nsrc lfo = lfo-1.out\n\nout = lfo + s[0]\n"
    );
}

#[test]
fn array_format_is_idempotent() {
    idempotent("arr s = [0, 0.5, 1, -0.3]\nout = s[floor(beat) % len(s)]");
}

#[test]
fn header_keeps_source_order_so_comments_stay_attached() {
    // `arr` before `src` in source must NOT be reordered, or the per-line
    // comment attachment would relocate these comments to the wrong owners.
    let out = fmt(
        "# arr doc\narr a = [1, 2]  # arr trail\n# src doc\nsrc lfo = lfo-1.out  # src trail\nout = lfo + a[0]",
    );
    assert_eq!(
        out,
        "# arr doc\n\narr a = [1, 2]  # arr trail\n# src doc\n\nsrc lfo = lfo-1.out  # src trail\n\nout = lfo + a[0]\n"
    );
}

#[test]
fn parse_error_is_reported() {
    assert!(format("out = a < b < c").is_err());
    assert!(format("src lfo = lfo-1.out").is_err()); // missing out
}

#[test]
fn state_decl_and_assignment_format() {
    // `state` is a header declaration (set off by a blank line); the
    // assignment renders without a keyword, like `out`.
    assert_eq!(
        fmt("state s=0\ns=s+velocity\nout=s"),
        "state s = 0\n\ns = s + velocity\n\nout = s\n"
    );
}

#[test]
fn state_program_is_idempotent() {
    idempotent("state y = 0\nlet a = 0.2\ny = y + a * (velocity - y)\nout = y");
}

#[test]
fn tanh_formats() {
    assert_eq!(fmt("out=tanh(velocity*4)"), "out = tanh(velocity * 4)\n");
}

#[test]
fn multi_out_formats_and_round_trips() {
    // `out.left`/`out.right` render with their channel keyword; only the first
    // gets the leading blank line, so the stereo pair stays together.
    assert_eq!(
        fmt("let x=in_l*0.5\nout.left=x\nout.right=in_r"),
        "let x = in_l * 0.5\n\nout.left = x\nout.right = in_r\n"
    );
    idempotent("out.left = tanh(in_l)\nout.right = tanh(in_r)");
}

#[test]
fn note_event_outputs_format_and_round_trip() {
    // The `note_event` field writes render with their `out.<field>` keyword
    // and format stably; the parser is dialect-agnostic so this is pure text.
    assert_eq!(
        fmt("out.pitch=note_pitch+12\nout.vel=note_vel*in1"),
        "out.pitch = note_pitch + 12\nout.vel = note_vel * in1\n"
    );
    idempotent("out.pitch = note_pitch + 12\nout.dur = note_dur\nout.gate = 1");
}

#[test]
fn numbered_output_ports_format_and_round_trip() {
    // Control-ports `out1..out4` render bare (no dot), like every numbered
    // port; the formatter is dialect-agnostic so this is pure text.
    assert_eq!(
        fmt("out1=in1*in2\nout2=in3+in4"),
        "out1 = in1 * in2\nout2 = in3 + in4\n"
    );
    idempotent("out1 = in1\nout2 = in2\nout3 = in3\nout4 = in4");
}

#[test]
fn param_declarations_render_and_round_trip() {
    // A `param` decl renders in the header with canonical spacing; the
    // optional `[min, max]` range and the label/tooltip strings round-trip.
    let out = fmt("param drive=0.5\nout1=in1*drive");
    assert!(out.contains("param drive = 0.5"), "got: {out}");
    let ranged = fmt("param cutoff=1000 [20,20000] \"Cutoff\" \"tip\"\nout1=cutoff");
    assert!(
        ranged.contains("param cutoff = 1000 [20, 20000] \"Cutoff\" \"tip\""),
        "got: {ranged}"
    );
    // Formatting the canonical output again is a no-op.
    assert_eq!(fmt(&ranged), ranged);
    assert_eq!(fmt(&out), out);
}

#[test]
fn nested_ternary_preserves_meaning_and_round_trips() {
    use crate::compile::{CompileOptions, compile};
    use crate::eval::{EvalContext, RegisterFile};

    let cases = [
        "out = (1 ? 0 : 1) ? 2 : 3",
        "out = 1 ? 0 : (1 ? 2 : 3)",
        "out = 1 ? (0 ? 2 : 3) : 4",
        "out = ((0 ? 1 : 2) ? 0 : 1) ? 5 : 6",
    ];
    for src in cases {
        let formatted = fmt(src);
        assert_eq!(fmt(&formatted), formatted, "not idempotent: {formatted}");
        let (p1, d1) = compile(src, &CompileOptions::default());
        let (p2, d2) = compile(&formatted, &CompileOptions::default());
        assert!(d1.is_empty(), "{d1:?}");
        assert!(d2.is_empty(), "{d2:?}");
        let mut r1 = RegisterFile::new(0, 1);
        let mut r2 = RegisterFile::new(0, 1);
        let ctx = EvalContext::new(750.0);
        let v1 = p1.unwrap().script.eval(&[], &mut r1, &ctx);
        let v2 = p2.unwrap().script.eval(&[], &mut r2, &ctx);
        assert_eq!(
            v1.to_bits(),
            v2.to_bits(),
            "meaning changed: `{src}` -> `{formatted}` ({v1} vs {v2})"
        );
    }
    assert_eq!(
        fmt("out = (1 ? 0 : 1) ? 2 : 3"),
        "out = (1 ? 0 : 1) ? 2 : 3\n"
    );
}

#[test]
fn non_associative_comparisons_keep_required_parens() {
    for src in [
        "out = (1 < 2) < 3",
        "out = (1 < 2) >= 0",
        "out = 1 < (2 < 3)",
        "out = (1 == 2) == 0",
        "out = (1 == 2) != 1",
        "out = 1 == (2 != 3)",
    ] {
        let formatted = fmt(src);
        let (_, diags) = parse(&formatted);
        assert!(
            !diags.iter().any(Diagnostic::is_error),
            "formatted `{formatted}` failed to reparse: {diags:?}"
        );
        assert_eq!(fmt(&formatted), formatted, "not idempotent: {formatted}");
    }
}

#[test]
fn param_preserves_unit_strings_backslashes_hashes_and_ident_defaults() {
    // Known unit token preserved & canonicalized.
    let hz = fmt("param cutoff = 1000 [20, 20000] \"Cutoff\" unit hz\nout1 = cutoff");
    assert_eq!(
        hz,
        "param cutoff = 1000 [20, 20000] \"Cutoff\" unit hz\n\nout1 = cutoff\n"
    );
    assert_eq!(fmt(&hz), hz);

    // Unknown forward-compatible unit token preserved.
    let custom = fmt("param flux = 0.5 [0, 1] \"Flux\" unit fluxions\nout1 = flux");
    assert_eq!(
        custom,
        "param flux = 0.5 [0, 1] \"Flux\" unit fluxions\n\nout1 = flux\n"
    );
    assert_eq!(fmt(&custom), custom);

    // `#` inside string literal is not treated as a comment; real trailing comment survives.
    let hash = fmt("param osc = 1 [0, 2] \"Osc #1\"  # real comment\nout1 = osc");
    assert_eq!(
        hash,
        "param osc = 1 [0, 2] \"Osc #1\"  # real comment\n\nout1 = osc\n"
    );
    assert_eq!(fmt(&hash), hash);

    // Backslash in label stays literal and idempotent (no Rust Debug doubling).
    let slash = fmt("param mode = 0 [0, 1] \"A\\B\" \"L\\R\"\nout1 = mode");
    assert_eq!(
        slash,
        "param mode = 0 [0, 1] \"A\\B\" \"L\\R\"\n\nout1 = mode\n"
    );
    assert_eq!(fmt(&slash), slash);

    // Identifier default before `[min, max]` keeps parens so `[` is not parsed as index.
    for src in [
        "param phase = (pi) [0, tau]\nout1 = phase",
        "param phase = (-pi) [-tau, tau]\nout1 = phase",
        "param phase = (1 + pi) [0, tau]\nout1 = phase",
    ] {
        let formatted = fmt(src);
        let (prog, diags) = parse(&formatted);
        assert!(
            !diags.iter().any(Diagnostic::is_error),
            "reparse failed for `{formatted}`: {diags:?}"
        );
        assert!(prog.params[0].range.is_some(), "range lost: `{formatted}`");
        assert_eq!(fmt(&formatted), formatted);
    }
}

#[test]
fn deep_unary_chain_round_trips_within_host_descent_limit() {
    let src = format!("out = {}1", "-".repeat(50));
    let formatted = fmt(&src);
    assert_eq!(formatted, format!("out = {}1\n", "-".repeat(50)));
    let (_, diags) = parse(&formatted);
    assert!(
        !diags.iter().any(Diagnostic::is_error),
        "formatted unary chain failed reparse: {diags:?}"
    );
    assert_eq!(fmt(&formatted), formatted);
}
