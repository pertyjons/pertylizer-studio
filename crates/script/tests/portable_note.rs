//! The native profile is additive: Host entry points retain their own semantics.
#[path = "support/denormal.rs"]
mod denormal;

use perty_script::{
    Builtin, CompileOptions, MAX_SOURCE_LEN, NoteField, RegisterFile, SourceInput, compile,
    compile_note_portable,
};

fn evaluate(source: &str, inputs: &[f32]) -> u32 {
    let (program, diagnostics) = compile_note_portable(source).unwrap();
    assert!(
        !diagnostics.iter().any(perty_script::Diagnostic::is_error),
        "{source}: {diagnostics:?}"
    );
    let program = program.unwrap();
    program
        .eval_note(inputs, &mut RegisterFile::new(0, 42))
        .unwrap()
        .pitch
        .unwrap()
        .to_bits()
}

#[test]
fn portable_fold_matches_runtime_for_every_scalar_builtin() {
    let cases = [
        ("abs", Builtin::Abs, vec![-0.7]),
        ("sign", Builtin::Sign, vec![-0.7]),
        ("min", Builtin::Min, vec![-0.0, 0.0]),
        ("max", Builtin::Max, vec![0.0, -0.0]),
        ("clamp", Builtin::Clamp, vec![0.7, -0.2, 0.3]),
        ("floor", Builtin::Floor, vec![-0.7]),
        ("ceil", Builtin::Ceil, vec![-0.7]),
        ("round", Builtin::Round, vec![-0.5]),
        ("trunc", Builtin::Trunc, vec![-0.7]),
        ("quantize", Builtin::Quantize, vec![0.7, 0.2]),
        ("pow", Builtin::Pow, vec![1.7, 0.3]),
        ("sqrt", Builtin::Sqrt, vec![1.7]),
        ("exp", Builtin::Exp, vec![0.7]),
        ("log", Builtin::Log, vec![1.7]),
        ("sin", Builtin::Sin, vec![0.7]),
        ("cos", Builtin::Cos, vec![0.7]),
        ("tan", Builtin::Tan, vec![0.7]),
        ("atan", Builtin::Atan, vec![0.7]),
        ("atan2", Builtin::Atan2, vec![0.7, -0.2]),
        ("tanh", Builtin::Tanh, vec![0.7]),
        ("lerp", Builtin::Lerp, vec![0.7, 0.2, 0.3]),
        ("smoothstep", Builtin::Smoothstep, vec![0.0, 1.0, 0.3]),
        ("sigmoid", Builtin::Sigmoid, vec![0.7]),
        ("gauss", Builtin::Gauss, vec![0.7]),
        ("semis", Builtin::Semis, vec![0.7]),
        ("mtof", Builtin::Mtof, vec![70.7]),
        ("unipolar", Builtin::Unipolar, vec![-0.7]),
        ("bipolar", Builtin::Bipolar, vec![0.7]),
    ];
    // Captured from the pinned software profile. These are drift sentinels,
    // rather than a claim of independent mathematical accuracy measurement.
    let golden = [
        0x3f333333, 0xbf800000, 0x80000000, 0x00000000, 0x3e99999a, 0xbf800000, 0x80000000,
        0xbf800000, 0x80000000, 0x3f4ccccd, 0x3f961669, 0x3fa6e43f, 0x4000e153, 0x3f07d741,
        0x3f24eb73, 0x3f43ccb3, 0x3f57a036, 0x3f1c5889, 0x3fecaf2d, 0x3f1ab7d8, 0x3f0ccccc,
        0x3e5d2f1c, 0x3f2b0e5a, 0x3f1cd516, 0x3f854814, 0x43f2b305, 0x3e19999a, 0x3ecccccc,
    ];
    assert_eq!(cases.len(), golden.len());
    for ((name, builtin, values), expected) in cases.into_iter().zip(golden) {
        let args = values
            .iter()
            .map(|v| format!("{v:?}"))
            .collect::<Vec<_>>()
            .join(",");
        let fields = ["note_pitch", "note_vel", "note_dur"];
        let dynamic = fields[..values.len()].join(",");
        assert_eq!(
            builtin.eval_portable(&values).to_bits(),
            expected,
            "scalar {name}"
        );
        assert_eq!(
            evaluate(&format!("out.pitch = {name}({args})"), &[]),
            expected,
            "fold {name}"
        );
        assert_eq!(
            evaluate(&format!("out.pitch = {name}({dynamic})"), &values),
            expected,
            "runtime {name}"
        );
        // Compare the existing Host API to its original scalar math entry point.
        let opts = CompileOptions {
            note_event: true,
            ..CompileOptions::default()
        };
        let (host, diagnostics) = compile(&format!("out.pitch = {name}({dynamic})"), &opts);
        assert!(!diagnostics.iter().any(perty_script::Diagnostic::is_error));
        let host = host
            .unwrap()
            .script
            .eval_note(&values, &mut RegisterFile::new(0, 42))
            .pitch
            .unwrap();
        assert_eq!(
            host.to_bits(),
            builtin.eval(&values).to_bits(),
            "Host {name}"
        );
    }
}

#[test]
fn portable_zero_signs_survive_constant_interning() {
    assert_eq!(
        evaluate("out.pitch = atan2(0, min(-0.0, 0))", &[]),
        0x4049_0fdb
    );
    assert_eq!(
        evaluate("let z = 0\nout.pitch = atan2(z, min(-0.0, z))", &[]),
        0x4049_0fdb
    );
    assert_eq!(evaluate("out.pitch = max(-0.0, 0)", &[]), 0);
    assert_eq!(evaluate("out.pitch = min(0, -0.0)", &[]), 0x8000_0000);
    assert_eq!(
        evaluate("out.pitch = min(note_pitch, note_vel)", &[-0.0, 0.0]),
        0x8000_0000
    );
    assert_eq!(
        evaluate("out.pitch = min(note_pitch, note_vel)", &[0.0, -0.0]),
        0x8000_0000
    );
}

#[test]
fn operators_and_lag_use_matching_portable_math() {
    for (op, a, b) in [
        ("^", 1.7, 0.3),
        ("%", -1.7, 0.3),
        ("+", 1.7, 0.3),
        ("-", 1.7, 0.3),
        ("*", 1.7, 0.3),
        ("/", 1.7, 0.3),
    ] {
        assert_eq!(
            evaluate(&format!("out.pitch = {a} {op} {b}"), &[]),
            evaluate(&format!("out.pitch = note_pitch {op} note_vel"), &[a, b])
        );
    }
    let (program, diagnostics) = compile_note_portable("out.pitch = lag(note_pitch, 5ms)").unwrap();
    assert!(!diagnostics.iter().any(perty_script::Diagnostic::is_error));
    let program = program.unwrap();
    assert_eq!(
        program.inputs(),
        vec![SourceInput::NoteField(NoteField::Pitch)]
    );
    let expected = (1.0 - libm::expf(-1.0 / (750.0 * 0.005))) * 0.7;
    assert_eq!(
        program
            .eval_note(&[0.7], &mut RegisterFile::new(0, 42))
            .unwrap()
            .pitch
            .unwrap()
            .to_bits(),
        expected.to_bits()
    );
}

#[test]
fn portable_stack_child() {
    if std::env::var_os("PERTYLIZER_PORTABLE_STACK_CHILD").is_none() {
        return;
    }
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            // Accepted boundary shapes are compiled, folded, lowered and dropped
            // on the same bounded stack, including the lag compiler path.
            for source in [
                format!("out.pitch = {}1{}", "(".repeat(31), ")".repeat(31)),
                format!("out.pitch = {}1", "-".repeat(31)),
                format!("out.pitch = {}note_pitch", "-".repeat(31)),
                format!("out.pitch = {}note_pitch", "1+".repeat(31)),
                format!("out.pitch = note_pitch{}", "+1".repeat(31)),
                format!("out.pitch = {}1", "1+".repeat(31)),
                format!("out.pitch = lag(note_pitch, {}note_vel)", "-".repeat(30)),
                format!(
                    "out.pitch = {}{}1{}",
                    "(".repeat(15),
                    "-".repeat(31),
                    ")".repeat(15)
                ),
            ] {
                let mut padded = source.clone();
                padded.extend(std::iter::repeat_n(' ', MAX_SOURCE_LEN - source.len()));
                let (program, diagnostics) = compile_note_portable(&padded).unwrap();
                assert!(
                    program.is_some(),
                    "accepted boundary {source}: {diagnostics:?}"
                );
            }
            for source in [
                format!("out.pitch = {}1{}", "(".repeat(32), ")".repeat(32)),
                format!("out.pitch = {}1", "-".repeat(32)),
                format!("out.pitch = {}1", "1+".repeat(32)),
            ] {
                let (native, diagnostics) = compile_note_portable(&source).unwrap();
                assert!(native.is_none(), "native bound accepted {source}");
                assert!(diagnostics.iter().any(perty_script::Diagnostic::is_error));
                let opts = CompileOptions {
                    note_event: true,
                    ..CompileOptions::default()
                };
                let (host, diagnostics) = compile(&source, &opts);
                assert!(host.is_some(), "Host acceptance changed: {diagnostics:?}");
            }
            let n = 1800;
            let shapes = [
                format!("out.pitch = {}1", "-".repeat(n)),
                format!("out.pitch = {}1{}", "(".repeat(n), ")".repeat(n)),
                format!("out.pitch = {}1", "1+".repeat(n)),
                format!("out.pitch = {}1", "1^".repeat(n)),
                format!("out.pitch = {}1", "1?1:".repeat(900)),
                format!("arr t = [{}1]\nout.pitch = 1", "1+".repeat(n)),
                format!("state s = {}0\nout.pitch = 1", "-".repeat(n)),
                format!("param p = {}0\nout.pitch = 1", "-".repeat(n)),
                format!("let x = {}1\nout.pitch = x", "1+".repeat(n)),
                format!("state s = 0\ns = {}1\nout.pitch = s", "1+".repeat(n)),
                format!("out.pitch = 1 < 1 < {}1", "1+".repeat(n)),
                format!("out.pitch = min({}1, 0)", "1+".repeat(n)),
                format!("arr t = [1]\nout.pitch = t[{}1]", "1+".repeat(n)),
            ];
            for source in shapes {
                assert!(source.len() <= MAX_SOURCE_LEN);
                let (program, diagnostics) = compile_note_portable(&source).unwrap();
                assert!(program.is_none(), "deep source was accepted");
                assert!(diagnostics.iter().any(perty_script::Diagnostic::is_error));
            }
            for size in [4097, 100_000] {
                let source = "(".repeat(size);
                let (program, diagnostics) = compile_note_portable(&source).unwrap();
                assert!(program.is_none());
                assert_eq!(diagnostics.len(), 1);
                assert!(diagnostics[0].message.contains("too long"));
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn bounded_preparation_and_ast_drop_fit_two_megabyte_stack() {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "portable_stack_child", "--nocapture"])
        .env("PERTYLIZER_PORTABLE_STACK_CHILD", "1")
        .status()
        .unwrap();
    assert!(
        status.success(),
        "bounded parser overflowed or failed its child assertions"
    );
}

#[test]
fn portable_program_refuses_flush_to_zero_before_compilation_or_evaluation() {
    let (program, diagnostics) = compile_note_portable("out.pitch = note_pitch * 0.5").unwrap();
    assert!(!diagnostics.iter().any(perty_script::Diagnostic::is_error));
    let program = program.unwrap();
    let mut registers = RegisterFile::new(0, 42);
    assert_eq!(
        program
            .eval_note(&[f32::MIN_POSITIVE], &mut registers)
            .unwrap()
            .pitch
            .unwrap()
            .to_bits(),
        0x0040_0000
    );
    let guard = denormal::DenormalGuard::new();
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        assert_eq!(
            program.eval_note(&[f32::MIN_POSITIVE], &mut registers),
            Err(perty_script::PortableNoteEvaluationError::FloatingPointEnvironment)
        );
        let (compiled, diagnostics) = compile_note_portable("out.pitch = 1").unwrap();
        assert!(compiled.is_none());
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("gradual underflow"))
        );
    }
    drop(guard);
    assert_eq!(
        program
            .eval_note(&[f32::MIN_POSITIVE], &mut registers)
            .unwrap()
            .pitch
            .unwrap()
            .to_bits(),
        0x0040_0000
    );
}

#[test]
fn portable_dynamic_lag_and_slew_match_host_semantics() {
    let (dyn_prog, d1) = compile_note_portable("out.vel = lag(note_vel, in1)").unwrap();
    assert!(d1.is_empty(), "{d1:?}");
    let dyn_prog = dyn_prog.unwrap();
    let (const_pos, d2) = compile_note_portable("out.vel = lag(note_vel, 50ms)").unwrap();
    assert!(d2.is_empty(), "{d2:?}");
    let const_pos = const_pos.unwrap();
    let (const_zero, d3) = compile_note_portable("out.vel = lag(note_vel, 0)").unwrap();
    assert!(d3.is_empty(), "{d3:?}");
    let const_zero = const_zero.unwrap();

    // Positive time: exact bit parity with constant-time portable lag at cr=750.
    let mut r_dyn = RegisterFile::new(0, 7);
    let mut r_const = RegisterFile::new(0, 7);
    let v_dyn = dyn_prog
        .eval_note(&[0.8, 0.05, 750.0], &mut r_dyn)
        .unwrap()
        .vel
        .unwrap();
    let v_const = const_pos
        .eval_note(&[0.8], &mut r_const)
        .unwrap()
        .vel
        .unwrap();
    assert_eq!(v_dyn.to_bits(), v_const.to_bits());

    // Zero / negative time: both Portable and Host lower dynamic `lag` to
    // `Op::LagAlpha`, so `t <= 0` follows immediately (`alpha = 1.0`).
    for t in [0.0_f32, -0.0_f32, -1.0_f32] {
        let mut r_d = RegisterFile::new(0, 7);
        let mut r_c = RegisterFile::new(0, 7);
        let vd = dyn_prog
            .eval_note(&[0.8, t, 750.0], &mut r_d)
            .unwrap()
            .vel
            .unwrap();
        let vc = const_zero.eval_note(&[0.8], &mut r_c).unwrap().vel.unwrap();
        assert_eq!(vd.to_bits(), vc.to_bits(), "portable mismatch for t={t}");
    }

    // Negative slew rates clamp independently to 0.0 in portable mode too.
    let (slew_prog, sd) = compile_note_portable("out.vel = slew(note_vel, -5, -5)").unwrap();
    assert!(sd.is_empty(), "{sd:?}");
    let slew_prog = slew_prog.unwrap();
    let mut r_slew = RegisterFile::new(0, 7);
    let vs = slew_prog
        .eval_note(&[0.8], &mut r_slew)
        .unwrap()
        .vel
        .unwrap();
    assert_eq!(vs.to_bits(), 0.0_f32.to_bits());
}

#[test]
fn portable_fold_matches_runtime_for_new_v2_builtins() {
    let big = 2.0_f32.powi(60); // 2^60 ≡ 1 (mod 3), 2^60 ≡ 4 (mod 6)
    let cases: &[(&str, Builtin, &[f32])] = &[
        ("mod", Builtin::Mod, &[-0.3, 1.0]),
        ("mod", Builtin::Mod, &[big, 3.0]),
        ("wrap", Builtin::Wrap, &[1.25, -1.0, 1.0]),
        ("wrap", Builtin::Wrap, &[big, 0.0, 3.0]),
        ("wrap", Builtin::Wrap, &[big, 1.0, 4.0]),
        ("wrap", Builtin::Wrap, &[-1.0, -2.0, big]),
        ("fold", Builtin::Fold, &[1.2, -1.0, 1.0]),
        ("fold", Builtin::Fold, &[big, 0.0, 3.0]),
        ("fold", Builtin::Fold, &[big, 1.0, 4.0]),
        ("fold", Builtin::Fold, &[-1.0, -2.0, big]),
        ("ftom", Builtin::Ftom, &[440.0]),
        ("dbtoa", Builtin::Dbtoa, &[-6.0]),
        ("atodb", Builtin::Atodb, &[0.5]),
    ];
    assert_eq!(Builtin::Mod.eval_portable(&[big, 3.0]), 1.0);
    assert_eq!(Builtin::Wrap.eval_portable(&[big, 0.0, 3.0]), 1.0);
    assert_eq!(Builtin::Wrap.eval_portable(&[big, 1.0, 4.0]), 1.0);
    assert_eq!(Builtin::Wrap.eval_portable(&[-1.0, -2.0, big]), -1.0);
    assert_eq!(Builtin::Fold.eval_portable(&[big, 0.0, 3.0]), 2.0);
    assert_eq!(Builtin::Fold.eval_portable(&[big, 1.0, 4.0]), 4.0);
    assert_eq!(Builtin::Fold.eval_portable(&[-1.0, -2.0, big]), -1.0);
    assert_eq!(
        evaluate(
            "arr t = [10, 20, 30]\nout.pitch = table_wrap(t, note_pitch)",
            &[big]
        ),
        20.0_f32.to_bits()
    );
    let fields = ["note_pitch", "note_vel", "note_dur"];
    for &(name, builtin, values) in cases {
        let args = values
            .iter()
            .map(|v| format!("{v:?}"))
            .collect::<Vec<_>>()
            .join(",");
        let dynamic = fields[..values.len()].join(",");
        let expected = builtin.eval_portable(values).to_bits();
        assert_eq!(
            evaluate(&format!("out.pitch = {name}({args})"), &[]),
            expected,
            "fold {name}"
        );
        assert_eq!(
            evaluate(&format!("out.pitch = {name}({dynamic})"), values),
            expected,
            "runtime {name}"
        );
    }
}
