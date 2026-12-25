//! Headers, declarations, bindings and module addresses.
use super::*;

impl<S: ParserStorage> Parser<S> {
    /// Parse the header section: `src` bindings, `arr` const-table declarations,
    /// `state` cell declarations, `param` knob declarations, and `delay` line
    /// declarations, in any order, until the body (`let` / assignment / `out`) begins.
    #[allow(clippy::type_complexity)]
    pub(super) fn parse_header(
        &mut self,
    ) -> (
        Vec<Binding>,
        Vec<ArrayDecl>,
        Vec<StateDecl>,
        Vec<ParamDecl>,
        Vec<DelayDecl>,
    ) {
        let mut bindings = self.storage.root(Root::Bindings);
        let mut arrays = self.storage.root(Root::Arrays);
        let mut states = self.storage.root(Root::States);
        let mut params = self.storage.root(Root::Params);
        let mut delays = self.storage.root(Root::Delays);
        loop {
            match self.cur_kind() {
                TokenKind::Src => match self.parse_binding() {
                    Some(b) => self.storage.push_root(&mut bindings, b),
                    None => self.recover_to_sep(),
                },
                TokenKind::Arr => match self.parse_array_decl() {
                    Some(a) => self.storage.push_root(&mut arrays, a),
                    None => self.recover_to_sep(),
                },
                TokenKind::State => match self.parse_state_decl() {
                    Some(s) => self.storage.push_root(&mut states, s),
                    None => self.recover_to_sep(),
                },
                TokenKind::Param => match self.parse_param_decl() {
                    Some(p) => self.storage.push_root(&mut params, p),
                    None => self.recover_to_sep(),
                },
                TokenKind::Ident(name)
                    if name == "delay" && matches!(self.peek_kind(1), TokenKind::Ident(_)) =>
                {
                    match self.parse_delay_decl() {
                        Some(d) => self.storage.push_root(&mut delays, d),
                        None => self.recover_to_sep(),
                    }
                }
                _ => break,
            }
        }
        (bindings, arrays, states, params, delays)
    }

    /// `delay <name>[<len>]` — declare a bounded audio-rate delay line.
    fn parse_delay_decl(&mut self) -> Option<DelayDecl> {
        let start = self.cur_span();
        self.advance(); // `delay`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'delay'");
            return None;
        };
        if !self.eat(&TokenKind::LBracket) {
            self.error_here("expected '[' after delay line name");
            return None;
        }
        let len = self.expr();
        let end = self.cur_span();
        if !self.eat(&TokenKind::RBracket) {
            self.error_here("expected ']' after delay length");
            return None;
        }
        let span = start.to(end);
        self.expect_terminator();
        Some(DelayDecl { name, len, span })
    }

    /// `param <name> = <default> [ '[' <min> ',' <max> ']' ] [ <str> [ <str> ] ]`
    /// — a user-facing knob declaration (dialect-checked by the compiler).
    fn parse_param_decl(&mut self) -> Option<ParamDecl> {
        let start = self.cur_span();
        self.advance(); // `param`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'param'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in param declaration");
            return None;
        }
        let default = self.expr();
        // Optional `[min, max]` range.
        let range = if self.eat(&TokenKind::LBracket) {
            let min = self.expr();
            if !self.eat(&TokenKind::Comma) {
                self.error_here("expected ',' between the param's min and max");
                return None;
            }
            let max = self.expr();
            if !self.eat(&TokenKind::RBracket) {
                self.error_here("expected ']' to close the param range");
                return None;
            }
            Some((min, max))
        } else {
            None
        };
        // Optional positional strings: label first, then tooltip.
        let label = self.eat_str();
        let tooltip = if label.is_some() {
            self.eat_str()
        } else {
            None
        };
        // Optional `unit <token>` clause (e.g. `unit hz`) — a bare `unit`
        // identifier followed by a unit token. An unrecognized token maps to
        // `None`, so scripts stay forward-compatible.
        let unit = if matches!(self.cur_kind(), TokenKind::Ident(n) if n == "unit") {
            self.advance(); // `unit`
            match self.eat_ident() {
                Some(tok) => crate::unit::ParameterUnit::from_token(&tok.name),
                None => {
                    self.error_here("expected a unit token after 'unit' (e.g. hz, db, ms)");
                    crate::unit::ParameterUnit::None
                }
            }
        } else {
            crate::unit::ParameterUnit::None
        };
        let span = start.to(self.cur_span());
        self.expect_terminator();
        Some(ParamDecl {
            name,
            default,
            range,
            label,
            tooltip,
            unit,
            span,
        })
    }

    /// Consume a string-literal token, returning its content (or `None` if the
    /// current token is not a string). Used for the optional `param` label/tooltip.
    fn eat_str(&mut self) -> Option<String> {
        if matches!(self.cur_kind(), TokenKind::Str(_)) {
            let s = self.copy_current_text();
            self.advance();
            Some(s)
        } else {
            None
        }
    }

    /// `state <name> = <expr>` — declare a persistent state cell.
    fn parse_state_decl(&mut self) -> Option<StateDecl> {
        let start = self.cur_span();
        self.advance(); // `state`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected a name after 'state'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in state declaration");
            return None;
        }
        let init = self.expr();
        let span = start.to(init.span());
        self.expect_terminator();
        Some(StateDecl { name, init, span })
    }

    fn parse_array_decl(&mut self) -> Option<ArrayDecl> {
        let start = self.cur_span();
        self.advance(); // `arr`
        let Some(name) = self.eat_ident() else {
            self.error_here("expected an array name after 'arr'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in arr declaration");
            return None;
        }
        if !self.eat(&TokenKind::LBracket) {
            self.error_here("expected '[' to begin the array elements");
            return None;
        }
        let mut elements = Vec::new();
        if !self.is(&TokenKind::RBracket) {
            loop {
                let expr = self.expr();
                self.storage.push_list(&mut elements, expr);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = self.cur_span();
        if !self.eat(&TokenKind::RBracket) {
            self.error_here("expected ',' or ']' in array elements");
            return None;
        }
        let span = start.to(end);
        self.expect_terminator();
        Some(ArrayDecl {
            name,
            elements,
            span,
        })
    }

    fn parse_binding(&mut self) -> Option<Binding> {
        let start = self.cur_span();
        self.advance(); // `src`
        let Some(alias) = self.eat_ident() else {
            self.error_here("expected an alias name after 'src'");
            return None;
        };
        if !self.eat(&TokenKind::Eq) {
            self.error_here("expected '=' in src binding");
            return None;
        }
        let address = self.parse_address()?;
        let span = start.to(address.span);
        self.expect_terminator();
        Some(Binding {
            alias,
            address,
            span,
        })
    }

    fn parse_address(&mut self) -> Option<ModuleRef> {
        let Some(module) = self.eat_ident() else {
            self.error_here("expected a module name");
            return None;
        };
        let mut instance = None;
        if self.eat(&TokenKind::Minus) {
            match self.cur_kind() {
                TokenKind::Number {
                    value,
                    is_int: true,
                    ..
                } => {
                    // Checked `u32` conversion: every `u32` (0..=4_294_967_295)
                    // is exact in `f64`, and `4_294_967_296.0` is also exact, so
                    // any integer >= 2^32 parses >= 4_294_967_296.0 (or +inf).
                    let raw = *value;
                    if raw.is_finite()
                        && raw >= 0.0
                        && raw <= f64::from(u32::MAX)
                        && raw.fract() == 0.0
                    {
                        instance = Some(raw as u32);
                        self.advance();
                    } else {
                        self.error_here("module instance number is out of range");
                        return None;
                    }
                }
                _ => {
                    self.error_here("expected an integer instance number after '-'");
                    return None;
                }
            }
        }
        if !self.eat(&TokenKind::Dot) {
            self.error_here("expected '.' before the member name");
            return None;
        }
        let Some(member) = self.eat_member() else {
            self.error_here("expected a member (port or param) name");
            return None;
        };
        let span = module.span.to(member.span);
        Some(ModuleRef {
            module: module.name,
            instance,
            member: member.name,
            span,
        })
    }
}
