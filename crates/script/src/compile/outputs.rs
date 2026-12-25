//! Compile locals, assignments and output channels.
use super::*;

impl<S: Storage> Compiler<S> {
    pub(super) fn compile_local(&mut self, l: &Local, stmt_idx: usize, program: &Program) {
        let name = &l.name.name;
        self.check_unique_name(name, l.name.span);
        if self.optimize {
            if let Some(v) = self.const_eval(&l.expr) {
                // Pure compile-time constant `let`: propagate directly to reads
                // (preserving exact `f32` bits including `-0.0`) without
                // allocating a physical local slot or emitting StoreLocal.
                self.local_consts.push(Some(v));
                self.local_phys.push(0);
                let owned = self.storage.text(name);
                self.storage.push(&mut self.locals, owned);
                if self.locals.len() > MAX_LOCALS {
                    self.error(l.span, format_args!("too many locals (max {MAX_LOCALS})"));
                }
                return;
            }
            self.compile_expr(&l.expr, 0);
            let last_use = local_last_use(name, stmt_idx, program);
            let phys = self
                .live_slots
                .iter()
                .position(Option::is_none)
                .unwrap_or(self.locals.len()) as u16;
            if let Some(entry) = self.live_slots.get_mut(usize::from(phys)) {
                *entry = Some(last_use);
            }
            self.storage.push(&mut self.code, Op::StoreLocal(phys));
            self.local_consts.push(None);
            self.local_phys.push(phys);
            let owned = self.storage.text(name);
            self.storage.push(&mut self.locals, owned);
            if self.locals.len() > MAX_LOCALS {
                self.error(l.span, format_args!("too many locals (max {MAX_LOCALS})"));
            }
            return;
        }
        self.compile_expr(&l.expr, 0);
        let slot = self.locals.len() as u16;
        self.storage.push(&mut self.code, Op::StoreLocal(slot));
        let name = self.storage.text(name);
        self.storage.push(&mut self.locals, name);
        if self.locals.len() > MAX_LOCALS {
            self.error(l.span, format_args!("too many locals (max {MAX_LOCALS})"));
        }
    }

    /// Compile a `state`-cell assignment `s = expr` → evaluate the expression and
    /// pop it into the cell (`Op::StoreState`). Stack-neutral, like `let`. Only a
    /// declared `state` name is assignable.
    pub(super) fn compile_assign(&mut self, a: &Assign) {
        let name = &a.name.name;
        let Some(cell) = self.states.iter().find(|s| s.name == *name).map(|s| s.cell) else {
            if symbols::is_reserved(name)
                || (self.note_event && symbols::is_note_event_reserved(name))
                || (self.control_ports && control_ports_reserves(name))
            {
                self.error(
                    a.name.span,
                    format_args!("cannot assign to built-in `{name}`"),
                );
            } else if self.name_taken(name) {
                self.error(
                    a.name.span,
                    format_args!(
                        "`{name}` is not a `state` cell; only `state` cells can be assigned"
                    ),
                );
            } else {
                self.error(
                    a.name.span,
                    format_args!(
                        "assignment to undeclared `{name}`; declare it with `state {name} = 0`"
                    ),
                );
            }
            // Still compile the RHS so nested errors in it are reported; the
            // emitted code is discarded (an error path never yields a program).
            self.compile_expr(&a.expr, 0);
            return;
        };
        self.compile_expr(&a.expr, 0);
        self.storage.push(&mut self.code, Op::StoreState(cell));
    }

    /// Compile the program's output statement(s), validating the channel mix.
    ///
    /// Control-rate: exactly one mono `out` (a channel output or a second `out`
    /// is an error). Audio-rate: either one mono `out` (the
    /// [`eval_block`](crate::CompiledScript::eval_block) fallback duplicates it to both channels) or up
    /// to two channel outputs `out.left`/`out.right` (no duplicate channel, not
    /// mixed with a mono `out`). `note_event`: one or more of `out.pitch`/
    /// `out.vel`/`out.dur`/`out.gate` (no mono, no stereo). A mono `out` leaves
    /// its value on the value stack; every other output emits `Op::StoreOut`
    /// into its slot (`0..3`).
    pub(super) fn compile_outputs(&mut self, outputs: &[Output]) {
        self.validate_output_channels(outputs);
        for o in outputs {
            self.compile_expr(&o.expr, 0);
            match o.channel {
                // A bare `out` leaves its value on the stack (the VM reads the top
                // as the mono result and duplicates it to both channels).
                OutChannel::Mono => {}
                // Audio left / note pitch share output slot 0; right / vel slot 1.
                // A script is a single dialect, so the slot is unambiguous.
                OutChannel::Left | OutChannel::Pitch => {
                    self.storage.push(&mut self.code, Op::StoreOut(0))
                }
                OutChannel::Right | OutChannel::Vel => {
                    self.storage.push(&mut self.code, Op::StoreOut(1))
                }
                OutChannel::Dur => self.storage.push(&mut self.code, Op::StoreOut(2)),
                OutChannel::Gate => self.storage.push(&mut self.code, Op::StoreOut(3)),
                // Numbered CV output `out1..out4` → slot `0..3`.
                OutChannel::Out(slot) => self.storage.push(&mut self.code, Op::StoreOut(slot)),
            }
        }
    }

    /// Validate the set of output statements for the active dialect, emitting a
    /// diagnostic per violation (the emission itself stays simple).
    fn validate_output_channels(&mut self, outputs: &[Output]) {
        // Reject any output member that does not belong to the active dialect.
        for o in outputs {
            if !self.channel_allowed(o.channel) {
                self.error(o.span, channel_reject_msg(o.channel));
            }
        }
        // Audio-rate: a mono `out` and a stereo channel `out` cannot be mixed.
        if self.audio_rate
            && outputs.iter().any(|o| o.channel == OutChannel::Mono)
            && let Some(o) = outputs
                .iter()
                .find(|o| matches!(o.channel, OutChannel::Left | OutChannel::Right))
        {
            self.error(
                o.span,
                "use a single `out` OR `out.left`/`out.right`, not both",
            );
        }
        // Control-ports: a bare `out` is sugar for `out1`, so both target slot 0 —
        // writing both is a duplicate (the second would silently win).
        if self.control_ports
            && outputs.iter().any(|o| o.channel == OutChannel::Mono)
            && let Some(o) = outputs.iter().find(|o| o.channel == OutChannel::Out(0))
        {
            self.error(
                o.span,
                "use `out` OR `out1` (they are the same port), not both",
            );
        }
        // Each channel may appear at most once (a later one would silently win).
        for (channel, label) in [
            (OutChannel::Mono, "out"),
            (OutChannel::Left, "out.left"),
            (OutChannel::Right, "out.right"),
            (OutChannel::Pitch, "out.pitch"),
            (OutChannel::Vel, "out.vel"),
            (OutChannel::Dur, "out.dur"),
            (OutChannel::Gate, "out.gate"),
            (OutChannel::Out(0), "out1"),
            (OutChannel::Out(1), "out2"),
            (OutChannel::Out(2), "out3"),
            (OutChannel::Out(3), "out4"),
        ] {
            self.dup_channel_error(outputs, channel, label);
        }
    }

    /// Whether an output member is legal in the active dialect. A bare mono `out`
    /// is the control/audio result but is *not* a `note_event` output (that
    /// dialect must name a field); stereo channels are audio-only; note fields
    /// are `note_event`-only.
    fn channel_allowed(&self, channel: OutChannel) -> bool {
        match channel {
            OutChannel::Mono => !self.note_event,
            OutChannel::Left | OutChannel::Right => self.audio_rate,
            OutChannel::Pitch | OutChannel::Vel | OutChannel::Dur | OutChannel::Gate => {
                self.note_event
            }
            OutChannel::Out(_) => self.control_ports,
        }
    }

    /// Report the second (and later) occurrence of a duplicated output channel.
    fn dup_channel_error(&mut self, outputs: &[Output], channel: OutChannel, label: &str) {
        for o in outputs.iter().filter(|o| o.channel == channel).skip(1) {
            self.error(o.span, format_args!("duplicate `{label}`"));
        }
    }
}

/// The diagnostic for an output member used in the wrong dialect. A bare mono
/// `out` only reaches here in `note_event` mode (it is allowed everywhere else).
fn channel_reject_msg(channel: OutChannel) -> &'static str {
    match channel {
        OutChannel::Left | OutChannel::Right => {
            "`out.left`/`out.right` (stereo output) is only available in an audio-rate script"
        }
        OutChannel::Pitch | OutChannel::Vel | OutChannel::Dur | OutChannel::Gate => {
            "`out.pitch`/`out.vel`/`out.dur`/`out.gate` is only available in a note-event script"
        }
        OutChannel::Mono => {
            "a note-event script writes `out.pitch`/`out.vel`/`out.dur`/`out.gate`, not a bare `out`"
        }
        OutChannel::Out(_) => {
            "`out1`..`out4` (numbered CV output) is only available in a control-ports (Script module) script"
        }
    }
}

/// Whether `name` is a control-ports reserved port token (`in1..in4` /
/// `out1..out4`). Those names belong to the `Script` module's CV ports, so a
/// control-ports script cannot bind (`src`/`let`/`state`/`arr`) or assign over
/// them. The caller ANDs this with its `control_ports` flag.
pub(super) fn control_ports_reserves(name: &str) -> bool {
    symbols::note_input(name).is_some() || matches!(symbols::output_port_index(name), Some(Ok(_)))
}
