//! Script parameter declarations.
use super::*;

// ---- `param` knob declarations ----------------------------------------

#[test]
fn param_declares_a_knob_read_as_a_local_param() {
    let prog = compile_cp_ok("param drive = 0.5\nout1 = in1 * drive");
    assert_eq!(prog.params.len(), 1);
    let d = &prog.params[0];
    assert_eq!(d.name(), "drive");
    assert!(approx(d.default, 0.5));
    assert!(approx(d.min, 0.0) && approx(d.max, 1.0));
    assert_eq!(d.label, None);
    assert_eq!(d.tooltip, None);
    // The body reads it as a LocalParam source register.
    assert!(
        prog.inputs
            .iter()
            .any(|i| matches!(i, SourceInput::LocalParam(n) if *n == d.name))
    );
}

#[test]
fn param_range_label_and_tooltip_parse() {
    let prog = compile_cp_ok(
        "param cutoff = 1000 [20, 20000] \"Cutoff\" \"filter cutoff\"\nout1 = cutoff",
    );
    let d = &prog.params[0];
    assert!(approx(d.default, 1000.0));
    assert!(approx(d.min, 20.0) && approx(d.max, 20000.0));
    assert_eq!(d.label.as_deref(), Some("Cutoff"));
    assert_eq!(d.tooltip.as_deref(), Some("filter cutoff"));
}

#[test]
fn param_unit_clause_parses() {
    // Full form: range + strings + `unit hz`.
    let prog =
        compile_cp_ok("param cutoff = 1000 [20, 20000] \"Cutoff\" \"tip\" unit hz\nout1 = cutoff");
    assert_eq!(prog.params[0].unit, crate::unit::ParameterUnit::Hertz);
    // `unit` works with no label/tooltip too.
    let bare = compile_cp_ok("param drive = 0.5 unit db\nout1 = drive");
    assert_eq!(bare.params[0].unit, crate::unit::ParameterUnit::Decibels);
    // An unrecognized token is simply unitless (forward-compatible), not an error.
    let unknown = compile_cp_ok("param x = 0.5 unit wat\nout1 = x");
    assert_eq!(unknown.params[0].unit, crate::unit::ParameterUnit::None);
    // No clause → None.
    let none = compile_cp_ok("param y = 0.5\nout1 = y");
    assert_eq!(none.params[0].unit, crate::unit::ParameterUnit::None);
}

#[test]
fn param_is_gated_to_script_modules() {
    // A plain control-rate `scr` script has no knobs.
    assert!(
        errors("param drive = 0.5\nout = drive")
            .iter()
            .any(|e| e.contains("only available in a Script or AudioScript"))
    );
    // Both the audio-rate and control-ports dialects allow it.
    assert_eq!(
        compile_audio_ok("param drive = 0.5\nout = in * drive")
            .params
            .len(),
        1
    );
}

#[test]
fn param_default_and_range_must_be_constant() {
    assert!(
        cp_errors("param drive = velocity\nout1 = drive")
            .iter()
            .any(|e| e.contains("must be a constant"))
    );
    assert!(
        cp_errors("param drive = 0.5 [velocity, 1]\nout1 = drive")
            .iter()
            .any(|e| e.contains("bounds must be constants"))
    );
}

#[test]
fn duplicate_param_name_is_an_error() {
    assert!(
        cp_errors("param drive = 0.1\nparam drive = 0.2\nout1 = drive")
            .iter()
            .any(|e| e.contains("duplicate"))
    );
}

#[test]
fn param_count_is_capped() {
    let decls = (0..=SCRIPT_MAX_PARAMS)
        .map(|i| format!("param p{i} = 0"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        cp_errors(&format!("{decls}\nout1 = p0"))
            .iter()
            .any(|e| e.contains("too many params"))
    );
}
