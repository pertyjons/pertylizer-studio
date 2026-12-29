use super::*;
fn check(source: &str) {
    let (program, diags) = compile_note_portable(source).unwrap();
    assert!(
        program.is_some() || !diags.is_empty(),
        "silent refusal: {source}"
    );
    if let Some(program) = program {
        assert!(
            program.retained_backing_bytes().unwrap().as_u64()
                <= PortableCompileStorageQuote::for_source(source)
                    .unwrap()
                    .program_backing_bound()
                    .as_u64()
        );
        assert_eq!(program.0.inputs.len(), program.0.inputs.capacity());
    }
    for opts in [
        CompileOptions::default(),
        CompileOptions {
            audio_rate: true,
            ..CompileOptions::default()
        },
        CompileOptions {
            control_ports: true,
            ..CompileOptions::default()
        },
        CompileOptions {
            note_event: true,
            ..CompileOptions::default()
        },
    ] {
        for params in [false, true] {
            let (program, diags) = compile_unoptimized(source, &opts, params);
            assert!(
                program.is_some() || !diags.is_empty(),
                "silent refusal: {source}"
            );
        }
    }
}
#[test]
fn portable_and_host_compiler_never_refuse_silently_and_stay_within_the_quote() {
    for header in [
        "",
        "src a = lfo-1.out\n",
        "arr a = [0,1,2]\n",
        "state a = 0\n",
        "param a = 1 [0,2] \"label\" \"tip\"\n",
        "let a = 0\n",
        "arr a = []\n",
        "state a = missing\n",
    ] {
        for expr in [
            "1",
            "-0",
            "1/0",
            "note_vel",
            "note_pitch+in1",
            "tick",
            "age",
            "in",
            "first_sample",
            "a",
            "a[999999999999999999999999999999999999999]",
            "f(1)",
            "min(1,2)",
            "min(1)",
            "1 < 2 < 3",
            "a ? note_dur : 0",
            "lag(note_vel,0.5)",
            "lag(note_vel,in1)",
            "slew(note_vel,1,2)",
            "sah(in1,in2)",
            "accum(in1,in2)",
            "delta(in1)",
            "phasor(in1,in2)",
            "edge(in1)",
            "counter(in1)",
            "rand()",
            "rand(0,1)",
            "white()",
            "rand_smooth(in1)",
            "pulse(4)",
            "pulse(1)",
            "len(a)",
            "table_lin(a,in1)",
            "scale_snap(in1,a)",
        ] {
            check(&format!("{header}out.pitch = {expr}\nout.vel = 0.5"));
        }
    }
    for source in [
        "",
        "out = 1",
        "out.left = 1\nout.right = 2",
        "out1 = 1\nout4 = 2",
        "out.vel = 1\nout.vel = 2",
        "missing = 1\nout.pitch = missing",
        "arr a = [note_vel]\nout.vel = a[0]",
        "src a = lfo-1.out\nlet a = a\nout = a",
    ] {
        check(source);
    }
}
#[test]
fn native_compiler_maximum_caps_depth_and_malformed_streams_stay_bounded() {
    let deep_calls = format!("out.vel = {}1{}", "f(".repeat(64), ")".repeat(64));
    check(&deep_calls);
    let (prog, diags) = compile(&deep_calls, &CompileOptions::default());
    assert!(prog.is_none());
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("parser descent exceeds 128")),
        "Host compiler must bound deep parser descent: {diags:?}"
    );
    for source in [
        "@".repeat(MAX_SOURCE_LEN),
        "(".repeat(MAX_SOURCE_LEN),
        "=".repeat(MAX_SOURCE_LEN),
        "x".repeat(MAX_SOURCE_LEN),
        " ".repeat(MAX_SOURCE_LEN + 1),
        format!("arr a = [{}]\nout.vel = a[999]", vec!["0"; 512].join(",")),
        format!(
            "{}out.vel = 1",
            (0..160)
                .map(|n| format!("let x{n} = note_vel\n"))
                .collect::<String>()
        ),
        format!(
            "{}out.vel = 1",
            (0..80)
                .map(|n| format!("state x{n} = 0\n"))
                .collect::<String>()
        ),
        format!("out.vel = {}note_vel", "1+".repeat(32)),
    ] {
        check(&source);
    }
    let mut state = 0x4352_1786_u32;
    let pieces = [
        "out", "let", "arr", "state", "x", "=", "?", ":", ",", "(", ")", "[", "]", "+", "!", "1",
        ";", "\"s\"",
    ];
    for case in 0..400 {
        let mut source = String::new();
        for _ in 0..case % 40 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            source.push_str(pieces[usize::try_from(state).unwrap() % pieces.len()]);
            source.push(' ');
        }
        check(&source);
    }
}
#[test]
fn mid_compiler_resource_failures_latch_stop_allocation_and_refuse_the_real_boundary() {
    let source = "arr a = [0,1,2]\nstate s = 0\nlet v = lag(note_vel,in1)\ns = v\nout.pitch = table_lin(a,v)\nout.vel = s";
    let quote = PortableCompileStorageQuote::for_source(source).unwrap();
    let opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    let mut failures = 0;
    let mut successes = 0;
    for after in 0..100 {
        let (program, diags) = parse_note_portable(source).unwrap();
        let mut storage = Bounded::new(quote);
        storage.fail_after(after);
        let mode = CompilerMode {
            note_params: false,
            portable: true,
            fixed_audio_rate: false,
            optimize: false,
        };
        let mut compiler = Compiler::new(&opts, mode, diags, storage);
        let result = compiler.run(&program);
        let diags = compiler
            .storage
            .compact(std::mem::take(&mut compiler.diags));
        if compiler.storage.failed() {
            failures += 1;
            let attempts = compiler.storage.attempts();
            let _result = compiler.run(&program);
            let _empty = compiler.storage.compact(Vec::<Op>::new());
            assert_eq!(attempts, compiler.storage.attempts());
            assert!(matches!(
                compiler.storage.finish(),
                Err(PortableScriptStorageError::Allocation(
                    "injected compiler allocation"
                ))
            ));
        } else {
            successes += 1;
            compiler.storage.finish().unwrap();
            let actual = result.unwrap();
            let expected = compile_note_portable(source).unwrap();
            assert_eq!(diags, expected.1);
            assert!(
                actual
                    .script
                    .code()
                    .iter()
                    .any(|op| matches!(op, RegOp::LagAlpha { .. }))
            );
            assert_eq!(actual.inputs, expected.0.unwrap().0.inputs);
        }
        let (program, diags) = parse_note_portable(source).unwrap();
        let mut storage = Bounded::new(quote);
        storage.fail_after(after);
        let result = compile_parsed(source, &opts, false, true, &program, diags, storage);
        if result.is_err() {
            assert!(matches!(
                result,
                Err(PortableScriptStorageError::Allocation(
                    "injected compiler allocation"
                ))
            ));
        }
    }
    assert!(failures > 10 && successes > 0);
}

#[test]
fn exact_instruction_and_table_cap_adversaries_are_refused_by_name() {
    let instructions = format!(
        "{}out.vel = 1",
        (0..200)
            .map(|n| format!("let x{n} = pulse(4)\n"))
            .collect::<String>()
    );
    assert!(instructions.len() <= MAX_SOURCE_LEN);
    let (program, diags) = compile_note_portable(&instructions).unwrap();
    assert!(program.is_none());
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("script is too complex"))
    );
    check(&instructions);
    let arrays = format!(
        "{}out.vel = 1",
        (0..MAX_ARRAYS + 1)
            .map(|n| format!("arr a{n} = [0]\n"))
            .collect::<String>()
    );
    assert!(arrays.len() <= MAX_SOURCE_LEN);
    let (program, diags) = compile_note_portable(&arrays).unwrap();
    assert!(program.is_none());
    assert!(diags.iter().any(|d| d.message.contains("too many arrays")));
    check(&arrays);
    let sources = format!(
        "{}out = {}",
        (0..MAX_SOURCES + 1)
            .map(|n| format!("src s{n} = lfo-{n}.out\n"))
            .collect::<String>(),
        (0..MAX_SOURCES + 1)
            .map(|n| format!("s{n}"))
            .collect::<Vec<_>>()
            .join("+")
    );
    assert!(sources.len() <= MAX_SOURCE_LEN);
    let (program, diags) = compile(&sources, &CompileOptions::default());
    assert!(program.is_none());
    assert!(diags.iter().any(|d| d.message.contains("too many sources")));
    check(&sources);
}

#[test]
fn a_failed_diagnostic_before_the_first_constant_never_underflows_constant_interning() {
    let source = "out.vel = unknown";
    let quote = PortableCompileStorageQuote::for_source(source).unwrap();
    let opts = CompileOptions {
        note_event: true,
        ..CompileOptions::default()
    };
    let mut failures = 0;
    let mut successes = 0;
    for after in 0..30 {
        let (program, diags) = parse_note_portable(source).unwrap();
        let mut storage = Bounded::new(quote);
        storage.fail_after(after);
        let result = compile_parsed(source, &opts, false, true, &program, diags, storage);
        match result {
            Err(PortableScriptStorageError::Allocation("injected compiler allocation")) => {
                failures += 1
            }
            Ok((None, diags)) => {
                successes += 1;
                assert_eq!(diags, compile_note_portable(source).unwrap().1);
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }
    assert!(failures > 0 && successes > 0);
}

#[test]
fn host_signed_zero_interning_and_stack_depth_verification() {
    use crate::eval::{EvalContext, RegisterFile};
    // Host constant interning must not merge -0.0 with an earlier +0.0.
    let (prog, diags) = compile(
        "let unused = 0\nlet z = -0\nout = atan2(z, -1)",
        &CompileOptions::default(),
    );
    assert!(diags.is_empty(), "{diags:?}");
    let prog = prog.expect("compiled");
    let mut regs = RegisterFile::new(0, 1);
    let v = prog.script.eval(&[], &mut regs, &EvalContext::new(750.0));
    assert!(
        (v + core::f32::consts::PI).abs() < 1e-5,
        "expected -pi for atan2(-0.0, -1.0), got {v}"
    );

    // 32 nested 3-arg calls leave 2 operands per level -> peak stack depth 65 > MAX_STACK (64).
    let mut expr = "velocity".to_string();
    for _ in 0..32 {
        expr = format!("lerp(0, 1, {expr})");
    }
    let src = format!("out = {expr}");
    let (prog, diags) = compile(&src, &CompileOptions::default());
    assert!(
        prog.is_none(),
        "stack depth 65 must be rejected at compile time"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("evaluation stack depth")),
        "expected stack-depth diagnostic, got: {diags:?}"
    );
}
