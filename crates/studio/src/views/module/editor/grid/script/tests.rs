use super::*;

#[test]
fn portable_note_diagnostics_locate_errors() {
    assert_eq!(
        diagnostics("out.pitch = note_pitch"),
        "Saved source compiled"
    );
    assert!(diagnostics("out.pitch = note_pitch\nout.vel = unknown_input").contains("Error 2:"));
}
