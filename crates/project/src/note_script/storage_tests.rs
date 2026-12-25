//! Allocation witnesses without adding a dependency to the language crate.
use super::*;
use perty_script::{
    PortableLexStorageQuote, PortableScriptStorageError,
    lexer::{Token, TokenKind, lex_bounded_note},
};
fn retained(tokens: &Vec<Token>, diags: &Vec<Diagnostic>) -> u64 {
    let mut bytes =
        tokens.capacity() * size_of::<Token>() + diags.capacity() * size_of::<Diagnostic>();
    for token in tokens {
        if let TokenKind::Ident(s) | TokenKind::Str(s) = &token.kind {
            bytes += s.capacity();
        }
    }
    for diag in diags {
        bytes += diag.message.capacity();
    }
    u64::try_from(bytes).unwrap()
}
#[test]
fn real_portable_lexer_output_and_text_backings_fit_the_allocation_free_quote() {
    for source in [
        "".to_owned(),
        "out.vel = note_vel * 0.5".to_owned(),
        "@".repeat(4096),
        "x".repeat(4096),
        format!("\"{}", "é".repeat(2047)),
        "# comment\n out.vel = 1e-3".to_owned(),
    ] {
        let mut quote = None;
        let q = allocation_counter::measure(|| {
            quote = Some(PortableLexStorageQuote::for_source(&source).unwrap());
        });
        assert_eq!(q.count_total, 0);
        let mut output = None;
        let info = allocation_counter::measure(|| {
            output = Some(lex_bounded_note(&source).unwrap());
        });
        let (tokens, diags) = output.unwrap();
        assert_eq!(info.bytes_total, retained(&tokens, &diags));
        assert_eq!(u64::try_from(info.bytes_current).unwrap(), info.bytes_total);
        assert!(info.bytes_total <= quote.unwrap().backing_bytes().as_u64());
    }
    let too_long = " ".repeat(4097);
    let measured = allocation_counter::measure(|| {
        assert!(matches!(
            lex_bounded_note(&too_long),
            Err(PortableScriptStorageError::SourceLength { .. })
        ));
    });
    assert_eq!(measured.count_total, 0);
}
#[test]
fn canonical_script_compilation_preserves_typed_resource_refusal_without_a_partial_program() {
    let graph = GraphId::try_from(1).unwrap();
    let result = PreparedScript::compile_with(graph, "out.vel = 1", [None; 4], |_| {
        Err(PortableScriptStorageError::Allocation(
            "injected portable lexer",
        ))
    });
    assert!(matches!(
        result,
        Err(NoteScriptError::Storage(
            PortableScriptStorageError::Allocation("injected portable lexer")
        ))
    ));
}

fn ast_expr_bytes(expr: &perty_script::ast::Expr) -> usize {
    use perty_script::ast::Expr;
    let child = |expr: &Expr| size_of::<Expr>() + ast_expr_bytes(expr);
    match expr {
        Expr::Number { .. } | Expr::Error { .. } => 0,
        Expr::Var { name, .. } => name.capacity(),
        Expr::Unary { rhs, .. } => child(rhs),
        Expr::Binary { lhs, rhs, .. } => child(lhs) + child(rhs),
        Expr::Ternary {
            cond, then, els, ..
        } => child(cond) + child(then) + child(els),
        Expr::Call { name, args, .. } => {
            name.capacity()
                + args.capacity() * size_of::<Expr>()
                + args.iter().map(ast_expr_bytes).sum::<usize>()
        }
        Expr::Index { name, index, .. } => name.capacity() + child(index),
    }
}
fn ast_retained(program: &perty_script::ast::Program, diags: &Vec<Diagnostic>) -> usize {
    use perty_script::ast::*;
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
            + a.elements.iter().map(ast_expr_bytes).sum::<usize>();
    }
    for s in &program.states {
        bytes += s.name.name.capacity() + ast_expr_bytes(&s.init);
    }
    for p in &program.params {
        bytes += p.name.name.capacity()
            + ast_expr_bytes(&p.default)
            + p.label.as_ref().map_or(0, String::capacity)
            + p.tooltip.as_ref().map_or(0, String::capacity);
        if let Some((min, max)) = &p.range {
            bytes += ast_expr_bytes(min) + ast_expr_bytes(max);
        }
    }
    for d in &program.delays {
        bytes += d.name.name.capacity() + ast_expr_bytes(&d.len);
    }
    for b in &program.body {
        bytes += match b {
            BodyStmt::Local(v) => v.name.name.capacity() + ast_expr_bytes(&v.expr),
            BodyStmt::Assign(v) => v.name.name.capacity() + ast_expr_bytes(&v.expr),
            BodyStmt::DelayWrite(v) => v.name.name.capacity() + ast_expr_bytes(&v.expr),
        };
    }
    for o in &program.outputs {
        bytes += ast_expr_bytes(&o.expr);
    }
    bytes + diags.iter().map(|d| d.message.capacity()).sum::<usize>()
}
#[test]
fn actual_portable_parser_construction_reallocation_and_compaction_fit_the_prelex_quote() {
    for source in ["".to_owned(),"out.pitch = -1 + 2 * 3 ? 1 : 2".to_owned(),
        "src a = lfo-1.out\narr b = [0,1,2]\nstate x = 0\nparam p = 1 [0,2] \"label\" \"tip\" unit hz\nlet z = b[0]+x\nx = z\nout.pitch = p".to_owned(),
        "@".repeat(4096),"(".repeat(4096),"=".repeat(4096),
        format!("out.pitch = f({})",vec!["0";512].join(",")),
        format!("arr a = [{}]\nout.pitch = a[0]",vec!["0";512].join(","))]{
        let mut quote=None;
        let q=allocation_counter::measure(||{quote=Some(perty_script::PortableParserStorageQuote::for_source(&source).unwrap());});
        assert_eq!(q.count_total,0);
        let mut result=None;
        let info=allocation_counter::measure(||{result=Some(perty_script::parse_note_portable(&source).unwrap());});
        let (program,diags)=result.unwrap();
        assert!(info.bytes_max<=quote.unwrap().construction_backing_bound().as_u64());
        assert_eq!(u64::try_from(info.bytes_current).unwrap(),u64::try_from(ast_retained(&program,&diags)).unwrap());
        assert_eq!(diags.capacity(),diags.len());
    }
    let source = " ".repeat(4097);
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            perty_script::parse_note_portable(&source),
            Err(PortableScriptStorageError::SourceLength { .. })
        ));
    });
    assert_eq!(info.count_total, 0);
}

#[test]
fn real_portable_compiler_peak_compaction_and_retention_fit_its_allocation_free_quote() {
    use perty_script::{PortableCompileStorageQuote, SourceInput};
    for source in [
        "".to_owned(), "out.vel = 1".to_owned(),
        "arr a = [0,1,2]\nstate s = 0\nlet v = lag(note_vel,in1)\ns = v\nout.pitch = table_lin(a,v)\nout.vel = s".to_owned(),
        "src a = lfo-1.out\nparam knob = 1 [0,1] \"label\"\nout.vel = a".to_owned(),
        "arr a = [0,1]\nout.pitch = a[99999999999999999999999999999999999999]".to_owned(),
        "@".repeat(4096), "x".repeat(4096), "=".repeat(4096), " ".repeat(4097),
        format!("arr a = [{}]\nout.vel = a[0]",vec!["0";512].join(",")),
        format!("{}out.vel = 1",(0..200).map(|n|format!("let x{n} = pulse(4)\n")).collect::<String>()),
    ] {
        let mut quote = None;
        let count = allocation_counter::measure(|| {quote=Some(PortableCompileStorageQuote::for_source(&source).unwrap());});
        assert_eq!(count.count_total,0);
        let quote=quote.unwrap();
        let mut result = None;
        let info=allocation_counter::measure(||{result=Some(perty_script::compile_note_portable(&source).unwrap());});
        let (program,diags)=result.unwrap();
        assert!(info.bytes_max<=quote.construction_backing_bound().as_u64(),"{source}");
        let program_bytes=program.as_ref().map_or(0,|p| {
            assert!(!p.inputs().iter().any(|v|matches!(v,SourceInput::Module { .. })));
            let bytes=std::mem::size_of_val(p.code())+std::mem::size_of_val(p.constants())+std::mem::size_of_val(p.inputs());
            assert_eq!(u64::try_from(bytes).unwrap(),p.retained_backing_bytes().unwrap().as_u64());
            assert!(u64::try_from(bytes).unwrap()<=quote.program_backing_bound().as_u64());
            bytes
        });
        let diag_bytes=diags.capacity()*size_of::<Diagnostic>()+diags.iter().map(|d|d.message.capacity()).sum::<usize>();
        assert!(u64::try_from(diag_bytes).unwrap()<=quote.diagnostic_backing_bound().as_u64());
        assert_eq!(diags.len(),diags.capacity());
        assert_eq!(u64::try_from(info.bytes_current).unwrap(),u64::try_from(program_bytes+diag_bytes).unwrap(),"{source}");
    }
}
