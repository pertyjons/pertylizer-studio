//! `yamsfmt` — the canonical formatter (decision #7, #11).
//!
//! One canonical form, no config, no opt-out. The formatter renders from the
//! AST, so it is **not** an optimizer (it preserves `2 * 3`, never folds) and it
//! emits the *minimal necessary* parentheses rather than preserving the
//! author's — full author-paren + lossless-trivia preservation is the deferred
//! rowan-CST path (decision #11). Comments are reattached by line: an own-line
//! comment leads the following statement (a leading comment block is always
//! followed by exactly one blank line before its statement); a trailing comment
//! stays on its code line and never forces a blank line. The final `out`
//! statement is set off by a blank line whenever any code precedes it, so the end
//! of the program is visually clear (a lone `out` gets none).
//!
//! Header statements (`src` bindings and `arr` const tables) are emitted in
//! source order — they are not reordered relative to each other — so per-line
//! comment attachment stays sound when the two kinds are interleaved.
//!
//! `format` is idempotent: `format(format(x)) == format(x)`.
//!
//! **v1 limitations** (follow-ups, not silent): long statements are **not**
//! wrapped — each renders on a single line (the spec's 80-column wrapping is
//! unimplemented); and a comment in the *middle* of a multi-line input
//! statement is relocated rather than kept in place (the CST would fix both).

use crate::ast::{BinaryOp, BodyStmt, Expr, ModuleRef, OutChannel, Program, UnaryOp};
use crate::diag::Diagnostic;
use crate::parser::parse;

mod comments;
use comments::*;
mod expressions;
use expressions::*;

/// Format YAMS source into its canonical form, or return the diagnostics if it
/// does not parse (the caller keeps the raw text, per the spec).
///
/// # Errors
/// Returns the collected diagnostics when the source has any parse error.
pub fn format(src: &str) -> Result<String, Vec<Diagnostic>> {
    let (program, diags) = parse(src);
    if diags.iter().any(Diagnostic::is_error) {
        return Err(diags);
    }
    let comments = scan_comments(src);
    let lines = LineMap::new(src);
    Ok(render(&program, src, &comments, &lines))
}

// ---- rendering ------------------------------------------------------------

enum Stmt {
    Binding {
        start: u32,
        sline: usize,
        eline: usize,
        text: String,
    },
    Body {
        sline: usize,
        eline: usize,
        text: String,
    },
}

fn render(program: &Program, src: &str, comments: &[Comment], lines: &LineMap) -> String {
    // Build the canonical statement list with original source line ranges (for
    // comment attachment) and rendered text.
    let mut stmts: Vec<Stmt> = Vec::new();
    for b in &program.bindings {
        stmts.push(Stmt::Binding {
            start: b.span.start,
            sline: lines.line_of(b.span.start),
            eline: lines.line_of(b.span.end),
            text: format!("src {} = {}", b.alias.name, render_address(&b.address)),
        });
    }
    for a in &program.arrays {
        let elems: Vec<String> = a.elements.iter().map(render_expr).collect();
        stmts.push(Stmt::Binding {
            start: a.span.start,
            sline: lines.line_of(a.span.start),
            eline: lines.line_of(a.span.end),
            text: format!("arr {} = [{}]", a.name.name, elems.join(", ")),
        });
    }
    for s in &program.states {
        stmts.push(Stmt::Binding {
            start: s.span.start,
            sline: lines.line_of(s.span.start),
            eline: lines.line_of(s.span.end),
            text: format!("state {} = {}", s.name.name, render_expr(&s.init)),
        });
    }
    for p in &program.params {
        // If `[min, max]` follows a default expression ending in a bare
        // identifier (e.g. `param phase = (pi) [0, tau]`), keep parentheses so
        // the parser does not treat `[` as array indexing on that identifier.
        let default_str = if p.range.is_some() && ends_with_var(&p.default) {
            format!("({})", render_expr(&p.default))
        } else {
            render_expr(&p.default)
        };
        let mut text = format!("param {} = {default_str}", p.name.name);
        if let Some((min, max)) = &p.range {
            text.push_str(&format!(" [{}, {}]", render_expr(min), render_expr(max)));
        }
        // YAMS string literals have no escape sequences; emit raw content
        // inside quotes rather than Rust `Debug` escaping (which doubles `\`).
        if let Some(label) = &p.label {
            text.push_str(&format!(" \"{label}\""));
        }
        if let Some(tooltip) = &p.tooltip {
            text.push_str(&format!(" \"{tooltip}\""));
        }
        if let Some(tok) = p.unit.canonical_token() {
            text.push_str(&format!(" unit {tok}"));
        } else if let Some(raw) = raw_unit_token(src, p.span) {
            text.push_str(&format!(" unit {raw}"));
        }
        // `parse_param_decl` extends `p.span.end` to the terminating separator
        // (`\n`/`;`), which may sit on the next line; trim trailing separators
        // so a trailing comment on the `param` line matches `eline`.
        let mut param_end = (p.span.end as usize).min(src.len());
        let param_start = p.span.start as usize;
        while param_end > param_start
            && matches!(src.as_bytes()[param_end - 1], b'\n' | b'\r' | b';')
        {
            param_end -= 1;
        }
        stmts.push(Stmt::Binding {
            start: p.span.start,
            sline: lines.line_of(p.span.start),
            eline: lines.line_of(param_end as u32),
            text,
        });
    }
    for d in &program.delays {
        stmts.push(Stmt::Binding {
            start: d.span.start,
            sline: lines.line_of(d.span.start),
            eline: lines.line_of(d.span.end),
            text: format!("delay {}[{}]", d.name.name, render_expr(&d.len)),
        });
    }
    // Header declarations are separate AST lists; sort by original byte offset
    // so interleaved `src`/`arr`/`state`/`param` (even on one line) keep exact
    // author order and monotonically non-decreasing `sline` for comment attachment.
    stmts.sort_by_key(|s| match s {
        Stmt::Binding { start, .. } => *start,
        Stmt::Body { .. } => u32::MAX,
    });
    let body_start = stmts.len();
    for stmt in &program.body {
        let (sline, eline, text) = match stmt {
            BodyStmt::Local(l) => (
                lines.line_of(l.span.start),
                lines.line_of(l.span.end),
                format!("let {} = {}", l.name.name, render_expr(&l.expr)),
            ),
            BodyStmt::Assign(a) => (
                lines.line_of(a.span.start),
                lines.line_of(a.span.end),
                format!("{} = {}", a.name.name, render_expr(&a.expr)),
            ),
            BodyStmt::DelayWrite(w) => (
                lines.line_of(w.span.start),
                lines.line_of(w.span.end),
                format!("delay_write({}, {})", w.name.name, render_expr(&w.expr)),
            ),
        };
        stmts.push(Stmt::Body { sline, eline, text });
    }
    // Output statement(s): a mono `out`, or the `out.left`/`out.right` pair.
    let out_start = stmts.len();
    for o in &program.outputs {
        let kw: std::borrow::Cow<str> = match o.channel {
            OutChannel::Mono => "out".into(),
            OutChannel::Left => "out.left".into(),
            OutChannel::Right => "out.right".into(),
            OutChannel::Pitch => "out.pitch".into(),
            OutChannel::Vel => "out.vel".into(),
            OutChannel::Dur => "out.dur".into(),
            OutChannel::Gate => "out.gate".into(),
            // Numbered CV output ports render bare: `out1`..`out4`.
            OutChannel::Out(n) => format!("out{}", n + 1).into(),
        };
        stmts.push(Stmt::Body {
            sline: lines.line_of(o.span.start),
            eline: lines.line_of(o.span.end),
            text: format!("{kw} = {}", render_expr(&o.expr)),
        });
    }

    // The blank line that sets off the output block goes before the first `out`.
    let out_index = (!program.outputs.is_empty()).then_some(out_start);

    let mut out: Vec<String> = Vec::new();
    let mut next = 0usize; // index into comments (sorted by line)
    for (i, stmt) in stmts.iter().enumerate() {
        let (Stmt::Binding {
            sline, eline, text, ..
        }
        | Stmt::Body { sline, eline, text }) = stmt;
        let (sline, eline) = (*sline, *eline);
        // Exactly one blank line between the `src` header and the body.
        if i == body_start && body_start > 0 {
            out.push(String::new());
        }
        // Set the final `out` off with a blank line when any code precedes it, so
        // the end of the program is visually clear. Skipped if a blank is already
        // there (e.g. the src/body separator) to avoid doubling.
        if Some(i) == out_index && i > 0 && out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        // Own-line comments that precede this statement, then exactly one blank
        // line separating the comment block from the statement it documents.
        let mut led_by_comment = false;
        while next < comments.len() && comments[next].own_line && comments[next].line < sline {
            out.push(comments[next].text.clone());
            next += 1;
            led_by_comment = true;
        }
        if led_by_comment {
            out.push(String::new());
        }
        // The statement, plus a trailing comment if one sits on its last line.
        let mut line = text.clone();
        if next < comments.len() && !comments[next].own_line && comments[next].line == eline {
            line.push_str("  ");
            line.push_str(&comments[next].text);
            next += 1;
        }
        out.push(line);
    }
    // Any remaining own-line comments (after the last statement).
    while next < comments.len() {
        out.push(comments[next].text.clone());
        next += 1;
    }

    let mut result = out.join("\n");
    result.push('\n');
    result
}

fn render_address(addr: &ModuleRef) -> String {
    match addr.instance {
        Some(n) => format!("{}-{}.{}", addr.module, n, addr.member),
        None => format!("{}.{}", addr.module, addr.member),
    }
}

/// Recover an unrecognized (forward-compatible) `unit <token>` spelling from
/// the parameter declaration's source slice when `ParameterUnit` mapped it to
/// `None`.
fn raw_unit_token(src: &str, span: crate::span::Span) -> Option<String> {
    let start = span.start as usize;
    let end = (span.end as usize).min(src.len());
    let slice = src.get(start..end)?;
    let (tokens, _) = crate::lexer::lex(slice);
    let non_sep: Vec<&crate::lexer::TokenKind> = tokens
        .iter()
        .map(|t| &t.kind)
        .filter(|k| {
            !matches!(
                k,
                crate::lexer::TokenKind::Sep | crate::lexer::TokenKind::Eof
            )
        })
        .collect();
    if non_sep.len() >= 2
        && matches!(
            non_sep[non_sep.len() - 2],
            crate::lexer::TokenKind::Ident(k) if k == "unit"
        )
        && let crate::lexer::TokenKind::Ident(tok) = non_sep[non_sep.len() - 1]
    {
        return Some(tok.clone());
    }
    None
}

#[cfg(test)]
mod tests;
