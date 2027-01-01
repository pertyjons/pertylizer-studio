//! Allocation-free VM invocation over numeric bindings.
use super::{ParameterRead, PreparedInput, ScriptVoiceId};
use crate::node::kernels::{ControlIndex, InputBuffer, NodeIo, NodeState, PreparedNode};
use crate::time::FrameCount;

pub(crate) fn run(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Script {
        program,
        rate,
        scope,
        ..
    } = prepared
    else {
        return;
    };
    let NodeState::Script {
        registers,
        seed,
        reset_pending,
        voice,
        age,
        ..
    } = state
    else {
        return;
    };
    let Some(program) = io.scripts.programs.get(program.index()) else {
        io.out.fill(0.0);
        return;
    };
    let reset_now = io.controls.iter().any(|control| {
        control
            .scalar()
            .is_some_and(|scalar| scalar.control == ControlIndex::RESET)
            && control.offset == crate::time::QuantumOffset::ZERO
    });
    if *reset_pending || reset_now {
        registers.reset_for(&program.code, 0, seed.as_u64());
    }
    *reset_pending = io.controls.iter().any(|control| {
        control
            .scalar()
            .is_some_and(|scalar| scalar.control == ControlIndex::RESET)
            && control.offset != crate::time::QuantumOffset::ZERO
    });
    let gate_on = io.assignments.for_scope(*scope).any();
    if gate_on {
        *age = FrameCount::ZERO;
    }
    // The evaluation rate is one quantum; `age` counts frames.
    let note = NoteStart {
        first: false,
        gate_on,
        age: seconds(*age, *rate * f32::from(crate::time::QUANTUM_FRAMES as u16)),
    };
    let mut sources = [0.0; perty_script::MAX_SOURCES];
    for (input, source) in program.inputs.iter().zip(&mut sources) {
        *source = input_value(*input, io, 0, *voice, note);
    }
    *age = age.saturating_add(FrameCount::QUANTUM);
    let values =
        program
            .code
            .eval_multi(&sources, registers, &perty_script::EvalContext::new(*rate));
    let [first, rest @ ..] = values;
    io.out.fill(first.unwrap_or(0.0));
    for (out, value) in io.auxiliary.iter_mut().zip(rest) {
        if let Some(out) = out {
            out.fill(value.unwrap_or(0.0));
        }
    }
}

pub(crate) fn audio(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Script {
        program,
        rate,
        scope,
        ..
    } = prepared
    else {
        return;
    };
    let NodeState::Script {
        registers,
        seed,
        voice,
        first_sample,
        age,
        ..
    } = state
    else {
        return;
    };
    let Some(program) = io.scripts.programs.get(program.index()) else {
        io.out.fill(0.0);
        return;
    };
    let dt = if *rate > 0.0 { 1.0 / *rate } else { 0.0 };
    let mut sources = [0.0; perty_script::MAX_SOURCES];
    // Split quantum-invariant inputs (resolved once before the sample loop) from
    // sample-varying inputs (audio signals, first_sample).
    let mut varying_slots = [0u8; perty_script::MAX_SOURCES];
    let mut varying_count = 0usize;
    let input_count = program.inputs.len().min(perty_script::MAX_SOURCES);
    for idx in 0..input_count {
        let input = program.inputs[idx];
        match input {
            PreparedInput::AudioSignal { .. }
            | PreparedInput::FirstSample
            | PreparedInput::GateOn
            | PreparedInput::Age => {
                varying_slots[varying_count] = idx as u8;
                varying_count += 1;
            }
            _ => {
                sources[idx] = input_value(input, io, 0, *voice, NoteStart::default());
            }
        }
    }
    let has_reset = io.controls.iter().any(|control| {
        control
            .scalar()
            .is_some_and(|scalar| scalar.control == ControlIndex::RESET)
    });
    let mut ws = perty_script::EvalWorkspace::new();
    ws.prepare_for(&program.code);
    let channels = io.channels.channels();
    let frames = io.out.len() / channels;
    let mono_output = program.mono_output;
    let assignments = io.assignments.for_scope(*scope);
    let factor = io.timeline.rate.factor();
    for frame in 0..frames {
        if has_reset
            && io.controls.iter().any(|control| {
                control
                    .scalar()
                    .is_some_and(|scalar| scalar.control == ControlIndex::RESET)
                    && control.frame() == frame
            })
        {
            registers.reset_for(&program.code, 0, seed.as_u64());
            *first_sample = true;
        }
        let gate_on = frame.is_multiple_of(factor) && assignments.contains(frame / factor);
        if gate_on {
            *age = FrameCount::ZERO;
        }
        let note = NoteStart {
            first: *first_sample,
            gate_on,
            age: seconds(*age, *rate),
        };
        *age = age.saturating_add(FrameCount::new(1));
        for v in 0..varying_count {
            let idx = usize::from(varying_slots[v]);
            sources[idx] = input_value(program.inputs[idx], io, frame, *voice, note);
        }
        let (left, right) = program.code.eval_audio_sample_with_history(
            &sources[..input_count],
            registers,
            dt,
            mono_output,
            io.history,
            &mut ws,
        );
        if channels == 2 {
            let base = frame * 2;
            if let Some(pair) = io.out.get_mut(base..base + 2) {
                pair[0] = left;
                pair[1] = right;
            }
        } else if let Some(out) = io.out.get_mut(frame * channels) {
            *out = left;
        }
        *first_sample = false;
    }
}

/// What a Script knows of the start of its note at one evaluation.
#[derive(Clone, Copy, Default)]
struct NoteStart {
    first: bool,
    gate_on: bool,
    age: f32,
}

fn seconds(frames: FrameCount, rate: f32) -> f32 {
    if rate > 0.0 {
        frames.as_u64() as f32 / rate
    } else {
        0.0
    }
}

fn input_value(
    input: PreparedInput,
    io: &NodeIo<'_>,
    frame: usize,
    voice: ScriptVoiceId,
    note: NoteStart,
) -> f32 {
    match input {
        PreparedInput::Local(index) => {
            let value = io.slots.get(usize::from(index.as_u8()));
            value.copied().unwrap_or(0.0)
        }
        PreparedInput::Signal(index) => match io.inputs.get(index.index()) {
            Some(InputBuffer::Patched(buffer)) => buffer.first().copied().unwrap_or(0.0),
            _ => 0.0,
        },
        PreparedInput::AudioSignal {
            index,
            layout,
            channel,
        } => match io.inputs.get(index.index()) {
            Some(InputBuffer::Patched(buffer)) => buffer
                .get(frame * layout.channels() + channel.index())
                .copied()
                .unwrap_or(0.0),
            _ => 0.0,
        },
        PreparedInput::FirstSample => f32::from(note.first),
        PreparedInput::GateOn => f32::from(note.gate_on),
        PreparedInput::Age => note.age,
        PreparedInput::Constant(value) => value.as_f32(),
        PreparedInput::Parameter {
            slot,
            read,
            per_voice,
        } => {
            let offset = if per_voice { voice.0 as usize } else { 0 };
            io.scripts
                .parameters
                .get(slot.index().saturating_add(offset))
                .map_or(0.0, |values| match read {
                    ParameterRead::Base => values.base.as_f32(),
                    ParameterRead::Automated => values.automated.as_f32(),
                    ParameterRead::PreviousResolved => values.previous.as_f32(),
                })
        }
    }
}
