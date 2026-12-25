use super::*;
use crate::ast::Expr;

fn parse_ok(src: &str) -> Program {
    let (program, diags) = parse(src);
    let errors: Vec<_> = diags.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    program
}

fn errors(src: &str) -> Vec<String> {
    let (_program, diags) = parse(src);
    diags
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| d.message)
        .collect()
}

fn out_expr(program: &Program) -> &Expr {
    &program.outputs.first().expect("an output").expr
}

#[test]
fn binding_with_instance() {
    let p = parse_ok("src lfo = lfo-1.out\nout = lfo");
    assert_eq!(p.bindings.len(), 1);
    let b = &p.bindings[0];
    assert_eq!(b.alias.name, "lfo");
    assert_eq!(b.address.module, "lfo");
    assert_eq!(b.address.instance, Some(1));
    assert_eq!(b.address.member, "out");
}

#[test]
fn binding_without_instance_defaults_later() {
    let p = parse_ok("src o = osc.detune\nout = o");
    assert_eq!(p.bindings[0].address.instance, None);
    assert_eq!(p.bindings[0].address.member, "detune");
}

#[test]
fn locals_and_output() {
    let p = parse_ok("let depth = 0.5\nout = depth");
    assert_eq!(p.body.len(), 1);
    let BodyStmt::Local(l) = &p.body[0] else {
        panic!("expected a local");
    };
    assert_eq!(l.name.name, "depth");
    assert!(matches!(out_expr(&p), Expr::Var { .. }));
}

#[test]
fn state_decl_and_assignment_parse() {
    // `state` is a header declaration; `s = expr` is an ordered body statement.
    let p = parse_ok("state s = 0\nlet x = s + 1\ns = x\nout = s");
    assert_eq!(p.states.len(), 1);
    assert_eq!(p.states[0].name.name, "s");
    assert_eq!(p.body.len(), 2);
    assert!(matches!(p.body[0], BodyStmt::Local(_)));
    let BodyStmt::Assign(a) = &p.body[1] else {
        panic!("expected an assignment");
    };
    assert_eq!(a.name.name, "s");
}

#[test]
fn precedence_mul_binds_tighter_than_add() {
    // 1 + 2 * 3 → Add(1, Mul(2, 3))
    let p = parse_ok("out = 1 + 2 * 3");
    let Expr::Binary { op, rhs, .. } = out_expr(&p) else {
        panic!("expected binary");
    };
    assert_eq!(*op, BinaryOp::Add);
    assert!(matches!(
        **rhs,
        Expr::Binary {
            op: BinaryOp::Mul,
            ..
        }
    ));
}

#[test]
fn power_is_right_associative() {
    // 2 ^ 3 ^ 2 → Pow(2, Pow(3, 2))
    let p = parse_ok("out = 2 ^ 3 ^ 2");
    let Expr::Binary { op, rhs, .. } = out_expr(&p) else {
        panic!("expected binary");
    };
    assert_eq!(*op, BinaryOp::Pow);
    assert!(matches!(
        **rhs,
        Expr::Binary {
            op: BinaryOp::Pow,
            ..
        }
    ));
}

#[test]
fn unary_neg_binds_looser_than_power() {
    // -a ^ 2 → Neg(Pow(a, 2))
    let p = parse_ok("out = -a ^ 2");
    let Expr::Unary { op, rhs, .. } = out_expr(&p) else {
        panic!("expected unary");
    };
    assert_eq!(*op, UnaryOp::Neg);
    assert!(matches!(
        **rhs,
        Expr::Binary {
            op: BinaryOp::Pow,
            ..
        }
    ));
}

#[test]
fn ternary_is_right_associative() {
    // a ? b : c ? d : e → a ? b : (c ? d : e)
    let p = parse_ok("out = a ? b : c ? d : e");
    let Expr::Ternary { els, .. } = out_expr(&p) else {
        panic!("expected ternary");
    };
    assert!(matches!(**els, Expr::Ternary { .. }));
}

#[test]
fn call_with_args() {
    let p = parse_ok("out = clamp(a, 0, 1)");
    let Expr::Call { name, args, .. } = out_expr(&p) else {
        panic!("expected call");
    };
    assert_eq!(name, "clamp");
    assert_eq!(args.len(), 3);
}

#[test]
fn mixed_comparison_levels_allowed() {
    // a < b == c → (a < b) == c — different levels, not chaining.
    let p = parse_ok("out = a < b == c");
    let Expr::Binary { op, lhs, .. } = out_expr(&p) else {
        panic!("expected binary");
    };
    assert_eq!(*op, BinaryOp::Eq);
    assert!(matches!(
        **lhs,
        Expr::Binary {
            op: BinaryOp::Lt,
            ..
        }
    ));
}

#[test]
fn chained_relational_is_an_error() {
    let errs = errors("out = a < b < c");
    assert!(
        errs.iter().any(|e| e.contains("cannot be chained")),
        "got: {errs:?}"
    );
}

#[test]
fn chained_equality_is_an_error() {
    let errs = errors("out = a == b == c");
    assert!(
        errs.iter().any(|e| e.contains("cannot be chained")),
        "got: {errs:?}"
    );
}

#[test]
fn multi_out_channels_parse() {
    // `out.left` / `out.right` parse into channel-tagged Output statements.
    let p = parse_ok("out.left = a\nout.right = b");
    assert_eq!(p.outputs.len(), 2);
    assert_eq!(p.outputs[0].channel, OutChannel::Left);
    assert_eq!(p.outputs[1].channel, OutChannel::Right);
    // A bare `out` is mono.
    let m = parse_ok("out = a");
    assert_eq!(m.outputs[0].channel, OutChannel::Mono);
}

#[test]
fn bad_output_forms_are_errors() {
    // A bare identifier after `out` (no dot) is not a channel — it's a syntax
    // error (the old "named output" form is gone).
    assert!(!errors("out foo = 1").is_empty());
    // An unknown member after the dot is rejected.
    assert!(
        errors("out.middle = 1")
            .iter()
            .any(|e| e.contains("`left`, `right`, `pitch`"))
    );
}

#[test]
fn missing_output_is_an_error() {
    let errs = errors("src lfo = lfo-1.out");
    assert!(errs.iter().any(|e| e.contains("out")), "got: {errs:?}");
}

#[test]
fn non_integer_instance_is_an_error() {
    let errs = errors("src x = lfo-1.5\nout = x");
    assert!(
        errs.iter().any(|e| e.contains("integer instance")),
        "got: {errs:?}"
    );
}

#[test]
fn recovers_after_a_bad_binding() {
    // First binding is malformed (no '='); the second + output still parse.
    let (program, diags) = parse("src a lfo-1.out\nsrc b = osc.out\nout = b");
    assert!(diags.iter().any(Diagnostic::is_error));
    assert_eq!(program.bindings.len(), 1);
    assert_eq!(program.bindings[0].alias.name, "b");
    assert!(!program.outputs.is_empty());
}

#[test]
fn array_decl_parses() {
    let p = parse_ok("arr seq = [0, 0.5, 1, -0.3]\nout = seq[0]");
    assert_eq!(p.arrays.len(), 1);
    assert_eq!(p.arrays[0].name.name, "seq");
    assert_eq!(p.arrays[0].elements.len(), 4);
    let Expr::Index { name, .. } = out_expr(&p) else {
        panic!("expected index");
    };
    assert_eq!(name, "seq");
}

#[test]
fn empty_array_decl_parses() {
    // Emptiness is a compile-time error, not a parse error.
    let p = parse_ok("arr e = []\nout = 0");
    assert!(p.arrays[0].elements.is_empty());
}

#[test]
fn index_with_complex_expression() {
    let p = parse_ok("arr s = [1, 2]\nout = s[floor(beat) % 2]");
    let Expr::Index { name, index, .. } = out_expr(&p) else {
        panic!("expected index");
    };
    assert_eq!(name, "s");
    assert!(matches!(
        **index,
        Expr::Binary {
            op: BinaryOp::Rem,
            ..
        }
    ));
}

#[test]
fn header_mixes_src_and_arr() {
    let p = parse_ok("src lfo = lfo-1.out\narr s = [1, 2]\nout = lfo + s[0]");
    assert_eq!(p.bindings.len(), 1);
    assert_eq!(p.arrays.len(), 1);
}

#[test]
fn unterminated_array_is_an_error() {
    let errs = errors("arr s = [1, 2\nout = 0");
    assert!(!errs.is_empty(), "got: {errs:?}");
}

#[test]
fn worked_example_full_program() {
    let p = parse_ok(
        "src lfo = lfo-1.out\nsrc env = env-2.out\nlet depth = lerp(0.2, 1.0, velocity)\nout = clamp(env * depth + lfo * 0.1, 0, 1)",
    );
    assert_eq!(p.bindings.len(), 2);
    assert_eq!(p.body.len(), 1);
    assert!(matches!(out_expr(&p), Expr::Call { .. }));
}
