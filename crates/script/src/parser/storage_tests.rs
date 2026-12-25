use super::*;
#[test]
fn portable_ast_and_messages_match_original() {
    for source in [
        "",
        "out.vel = 1",
        "out.pitch = -1+2*3^4",
        "arr a = [0,1,2]\nout.pitch = a[1]",
        "let x = min(1,2)\nout.vel = x ? 1 : 0",
        "src x = lfo-1.out\nstate y = 0\nlet z = x\ny = z\nout.pitch = y",
        "param a = 1 [0,2] \"label\" \"tip\" unit hz\nout.vel = a",
        "out.no = +",
        "out1 = f(,)",
        "out = (1",
        "out = 1 < 2 < 3",
    ] {
        let actual = parse_note_portable(source).unwrap();
        let old = original::parse_bounded_note(source).unwrap();
        assert_eq!(actual, old, "{source}");
        assert_eq!(parse(source), original::parse(source));
    }
}

fn child_bytes(child: &crate::ast::ExprChild) -> usize {
    assert_eq!(child.capacity(), 1, "failed child escaped accepted AST");
    size_of::<Expr>() + expression_bytes(child)
}
fn expression_bytes(expr: &Expr) -> usize {
    match expr {
        Expr::Number { .. } | Expr::Error { .. } => 0,
        Expr::Var { name, .. } => name.capacity(),
        Expr::Unary { rhs, .. } => child_bytes(rhs),
        Expr::Binary { lhs, rhs, .. } => child_bytes(lhs) + child_bytes(rhs),
        Expr::Ternary {
            cond, then, els, ..
        } => child_bytes(cond) + child_bytes(then) + child_bytes(els),
        Expr::Call { name, args, .. } => {
            name.capacity()
                + args.capacity() * size_of::<Expr>()
                + args.iter().map(expression_bytes).sum::<usize>()
        }
        Expr::Index { name, index, .. } => name.capacity() + child_bytes(index),
    }
}
fn retained(program: &Program, diags: &Vec<Diagnostic>) -> usize {
    let mut bytes = program.bindings.capacity() * size_of::<Binding>()
        + program.arrays.capacity() * size_of::<ArrayDecl>()
        + program.states.capacity() * size_of::<StateDecl>()
        + program.params.capacity() * size_of::<ParamDecl>()
        + program.delays.capacity() * size_of::<DelayDecl>()
        + program.body.capacity() * size_of::<BodyStmt>()
        + program.outputs.capacity() * size_of::<Output>()
        + diags.capacity() * size_of::<Diagnostic>();
    for b in &program.bindings {
        bytes +=
            b.alias.name.capacity() + b.address.module.capacity() + b.address.member.capacity();
    }
    for a in &program.arrays {
        bytes += a.name.name.capacity()
            + a.elements.capacity() * size_of::<Expr>()
            + a.elements.iter().map(expression_bytes).sum::<usize>();
    }
    for s in &program.states {
        bytes += s.name.name.capacity() + expression_bytes(&s.init);
    }
    for p in &program.params {
        bytes += p.name.name.capacity()
            + expression_bytes(&p.default)
            + p.label.as_ref().map_or(0, String::capacity)
            + p.tooltip.as_ref().map_or(0, String::capacity);
        if let Some((min, max)) = &p.range {
            bytes += expression_bytes(min) + expression_bytes(max);
        }
    }
    for d in &program.delays {
        bytes += d.name.name.capacity() + expression_bytes(&d.len);
    }
    for b in &program.body {
        bytes += match b {
            BodyStmt::Local(v) => v.name.name.capacity() + expression_bytes(&v.expr),
            BodyStmt::Assign(v) => v.name.name.capacity() + expression_bytes(&v.expr),
            BodyStmt::DelayWrite(v) => v.name.name.capacity() + expression_bytes(&v.expr),
        };
    }
    for o in &program.outputs {
        bytes += expression_bytes(&o.expr);
    }
    bytes + diags.iter().map(|d| d.message.capacity()).sum::<usize>()
}
fn compare_portable(source: &str) {
    let result = parse_note_portable(source).unwrap();
    assert_eq!(
        result,
        original::parse_bounded_note(source).unwrap(),
        "{source}"
    );
    assert_eq!(result.1.capacity(), result.1.len());
    assert!(
        u64::try_from(retained(&result.0, &result.1)).unwrap()
            <= PortableParserStorageQuote::for_source(source)
                .unwrap()
                .parser_backing_bound()
                .as_u64()
    );
}
fn compare(source: &str) {
    compare_portable(source);
    assert_eq!(parse(source), original::parse(source), "Host: {source}");
}
#[test]
fn declaration_expression_list_recovery_and_source_text_families_keep_exact_ast() {
    let headers = [
        "",
        "src a = lfo-1.out\n",
        "arr a = [0,1,2]\n",
        "state a = 0\n",
        "param a = 1 [0,2] \"label\" \"tip\" unit hz\n",
        "let a = 0\n",
        "a = 0\n",
        "src = .\n",
        "arr a = [,,]\n",
        "state =\n",
        "param a = 1 [0]\n",
    ];
    let exprs = [
        "1",
        "-1",
        "!0",
        "1+2*3^4",
        "1 < 2 == 0",
        "1 < 2 < 3",
        "a ? 1 : 2",
        "a ? 1",
        "min(1,2)",
        "f(,)",
        "a[0]",
        "(1+2)",
        "((1)",
        "a[",
        "",
        "out",
    ];
    for head in headers {
        for expr in exprs {
            compare(&format!("{head}out.pitch = {expr}\nout.vel = 0.5"));
        }
    }
    for field in [
        "out",
        "out.pitch",
        "out.vel",
        "out.dur",
        "out.gate",
        "out.left",
        "out.right",
        "out.no",
        "out1",
        "out4",
        "out5",
    ] {
        compare(&format!("{field} = 1"));
    }
}
#[test]
fn native_maximum_deep_and_malformed_inputs_match_frozen_depth_and_diagnostic_cursor() {
    let max = crate::bytecode::MAX_SOURCE_LEN;
    let mut cases = vec![
        "".to_owned(),
        "@".repeat(max),
        "+".repeat(max),
        "?".repeat(max),
        "(".repeat(max),
        "out".repeat(max / 3),
        "arr".repeat(max / 3),
        "param".repeat(max / 5),
        "=".repeat(max),
        ";".repeat(max),
        format!("out.pitch = f({})", vec!["0"; 512].join(",")),
        format!("arr a = [{}]\nout.pitch = a[0]", vec!["0"; 512].join(",")),
        format!("out.pitch = {}1", "-".repeat(32)),
        format!("out.pitch = {}1", "1+".repeat(32)),
    ];
    for n in [1, 16, 31, 32, 33, 63] {
        cases.push(format!("out.pitch = {}1{}", "(".repeat(n), ")".repeat(n)));
        cases.push(format!("out.pitch = {}1{}", "f(".repeat(n), ")".repeat(n)));
    }
    for source in cases {
        assert!(source.len() <= max);
        compare(&source);
    }
    // Deep nesting beyond the new Host recursion guard (`descent >= 128` / tree > 64):
    // portable parity stays exact against `original::parse_bounded_note`, while
    // Host `parse` intentionally aborts with a bounded recursion diagnostic
    // instead of descending unboundedly.
    let mut deep_cases = Vec::new();
    for n in [64, 65, 256] {
        deep_cases.push(format!("out.pitch = {}1{}", "(".repeat(n), ")".repeat(n)));
        deep_cases.push(format!("out.pitch = {}1{}", "f(".repeat(n), ")".repeat(n)));
    }
    for source in deep_cases {
        assert!(source.len() <= max);
        compare_portable(&source);
        let (_, host_diags) = parse(&source);
        assert!(
            host_diags
                .iter()
                .any(|d| d.message.contains("parser descent exceeds 128")),
            "Host parser must bound deep recursion for `{source}`: {host_diags:?}"
        );
    }
    // Long left-associated binary chain in Host mode also triggers the tree-depth bound.
    let long_chain = format!("out = {}1", "1+".repeat(80));
    let (_, chain_diags) = parse(&long_chain);
    assert!(
        chain_diags
            .iter()
            .any(|d| d.message.contains("expression tree exceeds 64 levels")),
        "Host parser must bound deep binary chains: {chain_diags:?}"
    );
    // Checked u32 module instance parsing: u32::MAX accepted, >= 2^32 rejected.
    compare("src x = lfo-4294967295.out\nout = x");
    for bad in [
        "src x = lfo-4294967296.out\nout = x",
        "src x = lfo-999999999999999999999999999999.out\nout = x",
    ] {
        let (_, inst_diags) = parse(bad);
        assert!(
            inst_diags
                .iter()
                .any(|d| d.message.contains("module instance number is out of range")),
            "Oversized module instance must error for `{bad}`: {inst_diags:?}"
        );
    }
}
#[test]
fn first_resource_failure_stops_allocations_and_cannot_publish_a_program_or_sentinel() {
    let source =
        "arr a = [1,2,3]\nparam x = 1 [0,2] \"label\"\nlet v = f(a[0],-2)\nout.pitch = v ? 1 : 2";
    let quote = PortableParserStorageQuote::for_source(source).unwrap();
    let mut failures = 0;
    let mut successes = 0;
    for after in 0..100 {
        let (tokens, diags) = lex_bounded_note(source).unwrap();
        let (mut storage, diags) = Bounded::new(quote, diags).unwrap();
        storage.fail_after(after);
        let mut parser = Parser {
            tokens,
            pos: 0,
            diags,
            bounded: true,
            descent: 0,
            storage,
        };
        let program = parser.program();
        let diags = parser.storage.compact(std::mem::take(&mut parser.diags));
        if parser.storage.failed() {
            failures += 1;
            let attempts = parser.storage.allocation_attempts();
            let _ignored = parser.program();
            let _empty = parser.storage.compact(Vec::new());
            assert_eq!(parser.storage.allocation_attempts(), attempts);
            assert_eq!(
                parser.storage.finish(),
                Err(PortableScriptStorageError::Allocation(
                    "injected parser allocation"
                ))
            );
        } else {
            successes += 1;
            parser.storage.finish().unwrap();
            assert_eq!(
                (program, diags),
                original::parse_bounded_note(source).unwrap()
            );
        }
        // The actual outer Result boundary has the same guard and must refuse.
        let (tokens, diags) = lex_bounded_note(source).unwrap();
        let (mut storage, diags) = Bounded::new(quote, diags).unwrap();
        storage.fail_after(after);
        let result = parse_tokens(tokens, diags, true, storage);
        if result.is_err() {
            assert!(matches!(
                result,
                Err(PortableScriptStorageError::Allocation(
                    "injected parser allocation"
                ))
            ));
        }
    }
    assert!(failures > 10 && successes > 0);
}

#[test]
fn deterministic_malformed_token_streams_keep_recovery_and_resource_limits() {
    let pieces = [
        "out", "let", "arr", "param", "x", "=", "?", ":", ",", "(", ")", "[", "]", "+", "!", "1",
        ";", "\"s\"",
    ];
    let mut state = 0x1274_5918_u32;
    for case in 0..1200 {
        let mut source = String::new();
        for _ in 0..(case % 48) {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let index = usize::try_from(state).unwrap() % pieces.len();
            source.push_str(pieces[index]);
            source.push(' ');
        }
        compare(&source);
    }
}
