//! Collect statements, values, expressions and addresses.
use super::*;

pub(super) struct Candidates<'a> {
    pub(super) prefix: &'a str,
    pub(super) items: Vec<Item>,
}

impl Candidates<'_> {
    fn add(&mut self, text: &str, kind: Kind) {
        if text.starts_with(self.prefix) {
            self.items.push(Item {
                text: text.to_owned(),
                kind,
                arguments: None,
            });
        }
    }

    fn function(&mut self, name: &str, arguments: &'static str) {
        if name.starts_with(self.prefix) {
            self.items.push(Item {
                text: name.to_owned(),
                kind: Kind::Function,
                arguments: Some(arguments),
            });
        }
    }

    pub(super) fn statements(&mut self, program: &Program, dialect: Dialect, member: bool) {
        if !member && program.outputs.is_empty() {
            if program.body.is_empty() {
                self.add("arr", Kind::Keyword);
                self.add("state", Kind::Keyword);
                if !dialect.is_note() {
                    self.add("src", Kind::Keyword);
                }
                if dialect.has_params() {
                    self.add("param", Kind::Keyword);
                }
                if dialect.is_audio() {
                    self.add("delay", Kind::Keyword);
                }
            }
            self.add("let", Kind::Keyword);
            for state in &program.states {
                self.add(&state.name.name, Kind::State);
            }
            if dialect.is_audio() && !program.delays.is_empty() {
                self.function("delay_write", "d, x");
            }
        }
        let written = |channel| program.outputs.iter().any(|out| out.channel == channel);
        use OutChannel as O;
        if !member && !dialect.is_note() && program.outputs.is_empty() {
            self.add("out", Kind::Output);
        }
        if dialect == Dialect::Control && !member {
            // Playback reads one output. See `crate::playback`.
            if !(written(O::Out(0)) || written(O::Mono)) {
                self.add("out1", Kind::Output);
            }
        }
        let fields: &[(&str, O)] = match dialect {
            Dialect::AudioStereo if !written(O::Mono) => &[("left", O::Left), ("right", O::Right)],
            Dialect::Note | Dialect::NoteWithParams => &[
                ("pitch", O::Pitch),
                ("vel", O::Vel),
                ("dur", O::Dur),
                ("gate", O::Gate),
            ],
            _ => &[],
        };
        for &(name, channel) in fields {
            if !written(channel) {
                if member {
                    self.add(name, Kind::Output);
                } else {
                    self.add(&format!("out.{name}"), Kind::Output);
                }
            }
        }
    }

    fn values(&mut self, program: &Program, dialect: Dialect) {
        for stmt in &program.body {
            if let BodyStmt::Local(local) = stmt {
                self.add(&local.name.name, Kind::Local);
            }
        }
        for state in &program.states {
            self.add(&state.name.name, Kind::State);
        }
        if dialect.has_params() {
            for param in &program.params {
                self.add(&param.name.name, Kind::Parameter);
            }
        }
        if dialect.is_note() {
            for name in ["note_pitch", "note_vel", "note_dur", "tick"] {
                self.add(name, Kind::Input);
            }
        } else {
            for binding in &program.bindings {
                self.add(&binding.alias.name, Kind::Source);
            }
            for &(name, _) in MACRO_CATALOG {
                self.add(name, Kind::Input);
            }
            for &(name, _) in CONTEXT_CATALOG {
                if context_from_name(name).is_some_and(Context::plays) {
                    self.add(name, Kind::Input);
                }
            }
        }
        if dialect.is_note() || dialect == Dialect::Control {
            for name in ["in1", "in2", "in3", "in4"] {
                self.add(name, Kind::Input);
            }
        }
        if dialect.is_audio() {
            for name in ["in", "in_l", "in_r", "first_sample"] {
                self.add(name, Kind::Input);
            }
        }
    }
}

impl Candidates<'_> {
    pub(super) fn expression(
        &mut self,
        program: &Program,
        dialect: Dialect,
        constant: bool,
        call: Option<&Signature>,
    ) {
        match call.map(|s| (s.name, s.active.as_usize())) {
            Some(("table_lin" | "table_wrap" | "len", 0) | ("scale_snap", 1)) => {
                for array in &program.arrays {
                    self.add(&array.name.name, Kind::Array);
                }
                return;
            }
            Some(("delay_read" | "delay_write", 0)) => {
                for delay in &program.delays {
                    self.add(&delay.name.name, Kind::Delay);
                }
                return;
            }
            _ => {}
        }
        if !constant {
            self.values(program, dialect);
            for array in &program.arrays {
                self.add(&array.name.name, Kind::Array);
            }
        }
        for name in ["pi", "tau", "e"] {
            self.add(name, Kind::Constant);
        }
        for (name, args) in functions(dialect, constant) {
            match name {
                "delay_write" => continue,
                "delay_read" if program.delays.is_empty() => continue,
                "len" | "table_lin" | "table_wrap" | "scale_snap" if program.arrays.is_empty() => {
                    continue;
                }
                _ => self.function(name, args),
            }
        }
    }

    pub(super) fn addresses(&mut self, tokens: &[Token], source: &str, addresses: &[ModuleMember]) {
        match tokens {
            [] => {
                for address in addresses {
                    let instance = address.instance.get();
                    self.add(&format!("{}-{instance}", address.module), Kind::Address);
                }
            }
            [base, .., dot] if dot.kind == K::Dot => {
                let instance = match tokens {
                    [_, _] => 1,
                    [_, minus, number, _] if minus.kind == K::Minus => {
                        let span = number.span;
                        let Ok(instance) =
                            source[span.start as usize..span.end as usize].parse::<u32>()
                        else {
                            return;
                        };
                        instance
                    }
                    _ => return,
                };
                for address in addresses {
                    if base.kind.ident_text() == Some(&address.module)
                        && address.instance.get() == instance
                    {
                        self.add(&address.member, Kind::Address);
                    }
                }
            }
            _ => {}
        }
        self.items.sort_by(|a, b| a.text.cmp(&b.text));
        self.items.dedup();
    }
}
