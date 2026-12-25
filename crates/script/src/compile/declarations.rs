//! Register names, states, delays, parameters, bindings and arrays.
use super::*;

impl<S: Storage> Compiler<S> {
    // ---- statements -------------------------------------------------------

    pub(super) fn name_taken(&self, name: &str) -> bool {
        self.bindings.iter().any(|b| b.alias == name)
            || self.arrays.iter().any(|a| a.name == name)
            || self.states.iter().any(|s| s.name == name)
            || self.locals.iter().any(|l| l == name)
            || self.params.iter().any(|p| p.name == name)
            || self.delay_names.iter().any(|d| d == name)
    }

    /// Emit a diagnostic if `name` shadows a built-in or collides with an
    /// existing declaration. The single guard shared by every declaration site
    /// (`src` / `arr` / `state` / `let` / `delay`), so the rules and wording stay in lockstep.
    pub(super) fn check_unique_name(&mut self, name: &str, span: Span) {
        if symbols::is_reserved(name)
            || (self.note_event && symbols::is_note_event_reserved(name))
            || (self.control_ports && control_ports_reserves(name))
        {
            self.error(span, format_args!("cannot shadow built-in `{name}`"));
        } else if self.name_taken(name) {
            self.error(span, format_args!("duplicate name `{name}`"));
        }
    }

    /// Register a `state s = <const>` declaration: allocate one persistent cell,
    /// record `name → cell`, and store its finite compile-time constant initializer.
    pub(super) fn register_state(&mut self, s: &StateDecl) {
        let name = &s.name.name;
        self.check_unique_name(name, s.name.span);
        let init_val = match self.const_eval(&s.init) {
            Some(v) if v.is_finite() => v,
            Some(_) => {
                self.error(
                    s.init.span(),
                    "state initializer must be a finite compile-time constant",
                );
                0.0
            }
            None => {
                self.error(s.init.span(), "state initializer must be a constant");
                0.0
            }
        };
        let cell = self.alloc_state(1, s.span);
        if let Some(slot) = self.state_inits.get_mut(cell as usize) {
            *slot = init_val;
        }
        let value = StateEntry {
            name: self.storage.text(name),
            cell,
        };
        self.storage.push(&mut self.states, value);
    }

    /// Register a `delay <name>[<len>]` declaration (AudioScript only).
    pub(super) fn register_delay(&mut self, d: &DelayDecl) {
        let name = &d.name.name;
        if !self.audio_rate {
            self.error(
                d.span,
                "`delay` declarations are only available in audio-rate scripts",
            );
            return;
        }
        self.check_unique_name(name, d.name.span);
        let len = match self.const_eval(&d.len) {
            Some(v)
                if v.is_finite()
                    && v >= 1.0
                    && v <= (MAX_DELAY_STORAGE as f32)
                    && (v - v.floor()).abs() < f32::EPSILON =>
            {
                v as usize
            }
            _ => {
                self.error(
                    d.len.span(),
                    format_args!(
                        "delay length must be a positive integer constant (1..={MAX_DELAY_STORAGE})"
                    ),
                );
                return;
            }
        };
        if self.delay_names.len() >= MAX_DELAYS {
            self.error(
                d.span,
                format_args!("too many delay lines (max {MAX_DELAYS})"),
            );
            return;
        }
        let next_total = self.delay_storage.saturating_add(len);
        if next_total > MAX_DELAY_STORAGE {
            self.error(
                d.span,
                format_args!("delay storage exceeds limit (max {MAX_DELAY_STORAGE} samples)"),
            );
            return;
        }
        let idx = self.delay_names.len();
        self.delay_specs[idx] = DelayLineSpec {
            offset: self.delay_storage as u32,
            len: len as u32,
        };
        self.delay_storage = next_total;
        self.delay_names.push(self.storage.text(name));
    }

    pub(super) fn find_delay(&self, name: &str) -> Option<usize> {
        self.delay_names.iter().position(|d| d == name)
    }

    pub(super) fn compile_delay_write(&mut self, w: &DelayWrite) {
        let Some(idx) = self.find_delay(&w.name.name) else {
            self.error(
                w.name.span,
                format_args!("`{}` is not a declared delay line", w.name.name),
            );
            self.compile_expr(&w.expr, 0);
            return;
        };
        if self.delay_writes_seen[idx] > 0 {
            self.error(
                w.span,
                format_args!(
                    "delay line `{}` may only be written once per sample",
                    w.name.name
                ),
            );
        }
        self.delay_writes_seen[idx] = self.delay_writes_seen[idx].saturating_add(1);
        self.compile_expr(&w.expr, 0);
        self.storage.push(&mut self.code, Op::DelayWrite(idx as u8));
    }

    /// Register a `param <name> = <default> [ [min, max] ] [ "label" ] [ "tooltip" ]`
    /// knob. Script / AudioScript modules only — a control-rate Mod Matrix `scr`
    /// script has no knobs. The default and optional range bounds must const-fold.
    pub(super) fn register_param(&mut self, p: &ParamDecl) {
        let name = &p.name.name;
        // Dialect gate: knobs belong to the two script *modules*, not the Mod Matrix.
        if !self.control_ports && !self.audio_rate && !self.note_params {
            self.error(
                p.name.span,
                "`param` knobs are only available in a Script or AudioScript program",
            );
            return;
        }
        self.check_unique_name(name, p.name.span);
        if self.params.len() >= SCRIPT_MAX_PARAMS {
            self.error(
                p.span,
                format_args!("too many params (max {SCRIPT_MAX_PARAMS})"),
            );
            return;
        }
        // The default (and optional range bounds) must fold to constants.
        let Some(default) = self.const_eval(&p.default) else {
            self.error(p.default.span(), "param default must be a constant");
            return;
        };
        let (min, max) = match &p.range {
            Some((lo, hi)) => match (self.const_eval(lo), self.const_eval(hi)) {
                (Some(lo), Some(hi)) => (lo, hi),
                _ => {
                    self.error(p.span, "param range bounds must be constants");
                    return;
                }
            },
            None => (0.0, 1.0),
        };
        let value = ScriptParamDecl {
            name: self.storage.text(name),
            default,
            min,
            max,
            label: p.label.as_deref().map(|s| self.storage.text(s)),
            tooltip: p.tooltip.as_deref().map(|s| self.storage.text(s)),
            unit: p.unit,
        };
        self.storage.push(&mut self.params, value);
    }

    pub(super) fn register_binding(&mut self, b: &Binding) {
        let name = &b.alias.name;
        self.check_unique_name(name, b.alias.span);
        if self.note_event {
            // A note-event script transforms one note event; it has no module
            // graph to sample, so a `src x = module.member` binding would read 0
            // at runtime. Reject it at the source rather than silently zero it.
            self.error(
                b.alias.span,
                "module references are not available in a note-event script",
            );
            return;
        }
        let value = BindingEntry {
            alias: self.storage.text(name),
            module: self.storage.text(&b.address.module),
            instance: b.address.instance.unwrap_or(1),
            member: self.storage.text(&b.address.member),
        };
        self.storage.push(&mut self.bindings, value);
    }

    pub(super) fn register_array(&mut self, a: &ArrayDecl) {
        let name = &a.name.name;
        self.check_unique_name(name, a.name.span);
        if a.elements.is_empty() {
            self.error(
                a.span,
                format_args!("array `{name}` must have at least one element"),
            );
            return;
        }
        if self.arrays.len() >= MAX_ARRAYS {
            self.error(a.span, format_args!("too many arrays (max {MAX_ARRAYS})"));
        }
        // Fold each element to a constant and bake it contiguously into the pool.
        let base = self.constants.len() as u16;
        for el in &a.elements {
            let Some(v) = self.const_eval(el) else {
                self.error(el.span(), "array elements must be constant");
                self.storage.push(&mut self.constants, 0.0);
                continue;
            };
            self.storage.push(&mut self.constants, v);
        }
        let len = a.elements.len();
        self.array_storage += len;
        if self.array_storage > MAX_ARRAY_STORAGE {
            self.error(
                a.span,
                format_args!("array storage exceeds {MAX_ARRAY_STORAGE} elements"),
            );
        }
        let value = ArrayEntry {
            name: self.storage.text(name),
            base,
            len: len as u16,
        };
        self.storage.push(&mut self.arrays, value);
    }
}
