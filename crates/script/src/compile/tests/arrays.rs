//! Array literals, indexing and array functions.
use super::*;

#[test]
fn table_lin_interpolates_an_array() {
    let prog = compile_ok("arr s = [0, 10, 20]\nout = table_lin(s, beat)");
    let at = |beat: f32| {
        eval(&prog, |inp| match inp {
            SourceInput::Context(Context::Beat) => beat,
            _ => 0.0,
        })
    };
    assert!(approx(at(0.5), 5.0));
    assert!(approx(at(1.5), 15.0));
}

#[test]
fn scale_snap_snaps_to_an_array_scale() {
    let prog = compile_ok("arr maj = [0, 2, 4, 5, 7, 9, 11]\nout = scale_snap(beat, maj)");
    let snap = |p: f32| {
        eval(&prog, |inp| match inp {
            SourceInput::Context(Context::Beat) => p,
            _ => 0.0,
        })
    };
    assert!(approx(snap(3.4), 4.0));
    assert!(approx(snap(11.8), 12.0)); // octave-aware
}

#[test]
fn array_fn_on_non_array_is_an_error() {
    assert!(
        errors("let x = 1\nout = table_lin(x, beat)")
            .iter()
            .any(|e| e.contains("not an array"))
    );
    assert!(
        errors("arr s = [1]\nout = scale_snap(beat, 5)")
            .iter()
            .any(|e| e.contains("expects an array name"))
    );
}

#[test]
fn array_fn_arity_is_checked() {
    assert!(
        errors("arr s = [1, 2]\nout = table_lin(s)")
            .iter()
            .any(|e| e.contains("arguments"))
    );
}

#[test]
fn array_builtins_are_reserved_names() {
    for name in ["table_lin", "scale_snap", "unipolar", "bipolar", "pulse"] {
        assert!(
            errors(&format!("let {name} = 1\nout = 0"))
                .iter()
                .any(|e| e.contains("shadow")),
            "`{name}` must be reserved"
        );
    }
}

#[test]
fn array_step_sequencer_indexes_and_clamps() {
    // The headline example: a per-parameter step sequencer over `beat`.
    let prog = compile_ok("arr seq = [0, 0.5, 1, 0.25]\nout = seq[floor(beat) % 4]");
    let at = |beat: f32| {
        eval(&prog, |inp| match inp {
            SourceInput::Context(Context::Beat) => beat,
            _ => 0.0,
        })
    };
    assert!(approx(at(0.0), 0.0));
    assert!(approx(at(1.0), 0.5));
    assert!(approx(at(2.5), 1.0)); // floor(2.5) = 2 → seq[2]
    assert!(approx(at(3.0), 0.25));
    assert!(approx(at(4.0), 0.0)); // wraps via % 4
}

#[test]
fn array_out_of_bounds_clamps_without_wrap() {
    // Without an explicit `% len`, an OOB index clamps to the edges.
    let prog = compile_ok("arr s = [10, 20, 30]\nout = s[beat]");
    let at = |beat: f32| {
        eval(&prog, |inp| match inp {
            SourceInput::Context(Context::Beat) => beat,
            _ => 0.0,
        })
    };
    assert!(approx(at(-5.0), 10.0));
    assert!(approx(at(99.0), 30.0));
}

#[test]
fn array_constant_oob_index_warns_but_compiles() {
    // A provably-constant OOB index is a warning, not an error — the runtime
    // clamps safely, so the program still compiles.
    let (prog, diags) = compile("arr t = [1, 2, 3]\nout = t[5]", &CompileOptions::default());
    assert!(
        prog.is_some(),
        "OOB constant index must not be a hard error"
    );
    let warns: Vec<_> = diags
        .iter()
        .filter(|d| !d.is_error() && d.message.contains("out of bounds"))
        .collect();
    assert_eq!(warns.len(), 1, "expected one OOB warning, got {diags:?}");

    // A folded arithmetic index that lands OOB also warns (3 + 4 = 7).
    let (_p, folded) = compile(
        "arr t = [1, 2, 3]\nout = t[3 + 4]",
        &CompileOptions::default(),
    );
    assert!(
        folded
            .iter()
            .any(|d| !d.is_error() && d.message.contains("out of bounds"))
    );

    // A negative constant index warns too.
    let (_p, neg) = compile(
        "arr t = [1, 2, 3]\nout = t[0 - 1]",
        &CompileOptions::default(),
    );
    assert!(neg.iter().any(|d| d.message.contains("out of bounds")));

    // In-bounds constant and dynamic indices must NOT warn.
    for src in [
        "arr t = [1, 2, 3]\nout = t[2]",
        "arr t = [1, 2, 3]\nout = t[beat]",
    ] {
        let (_p, d) = compile(src, &CompileOptions::default());
        assert!(
            !d.iter().any(|x| x.message.contains("out of bounds")),
            "should not warn for `{src}`: {d:?}"
        );
    }
}

#[test]
fn array_with_negative_and_folded_elements() {
    // Elements may be any constant expression (negatives, `pi`, arithmetic).
    let prog = compile_ok("arr s = [-0.3, 1 + 1, pi]\nout = s[1]");
    assert!(approx(eval(&prog, |_| 0.0), 2.0));
}

#[test]
fn len_folds_to_element_count() {
    let prog = compile_ok("arr s = [1, 2, 3, 4, 5]\nout = len(s)");
    assert!(approx(eval(&prog, |_| 0.0), 5.0));
}

#[test]
fn array_elements_are_baked_contiguously() {
    // Two tables plus a stray literal must each occupy a contiguous slice;
    // indexing the second table reads its own elements, not the first's.
    let prog = compile_ok("arr a = [1, 2]\narr b = [7, 8, 9]\nout = b[2] + a[0]");
    assert!(approx(eval(&prog, |_| 0.0), 10.0));
}

#[test]
fn empty_array_is_an_error() {
    assert!(
        errors("arr e = []\nout = 0")
            .iter()
            .any(|e| e.contains("at least one element"))
    );
}

#[test]
fn array_in_arithmetic_is_an_error() {
    assert!(
        errors("arr s = [1, 2]\nout = s + 1")
            .iter()
            .any(|e| e.contains("cannot be used directly"))
    );
}

#[test]
fn len_of_non_array_is_an_error() {
    assert!(
        errors("let x = 1\nout = len(x)")
            .iter()
            .any(|e| e.contains("expected an array name"))
    );
}

#[test]
fn array_name_collisions_are_errors() {
    assert!(
        errors("arr s = [1]\nlet s = 2\nout = s[0]")
            .iter()
            .any(|e| e.contains("duplicate"))
    );
    assert!(
        errors("arr sin = [1]\nout = sin[0]")
            .iter()
            .any(|e| e.contains("shadow"))
    );
}

#[test]
fn array_storage_cap_is_enforced() {
    // One array of 257 elements > MAX_ARRAY_STORAGE (256).
    let body = (0..257).map(|_| "0").collect::<Vec<_>>().join(", ");
    let src = format!("arr s = [{body}]\nout = s[0]");
    assert!(errors(&src).iter().any(|e| e.contains("array storage")));
}

#[test]
fn too_many_arrays_is_an_error() {
    // 17 single-element arrays > MAX_ARRAYS (16).
    let decls = (0..17)
        .map(|i| format!("arr a{i} = [0]"))
        .collect::<Vec<_>>()
        .join("\n");
    let src = format!("{decls}\nout = a0[0]");
    assert!(errors(&src).iter().any(|e| e.contains("too many arrays")));
}
