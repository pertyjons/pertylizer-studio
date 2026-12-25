//! Allocation-free VM invocation over numeric bindings.
use super::{ParameterRead, PreparedInput, ScriptVoiceId};
use crate::node::kernels::{ControlIndex, InputBuffer, NodeIo, NodeState, PreparedNode};

pub(crate) fn run(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Script { program, rate, .. } = prepared else {
        return;
    };
    let NodeState::Script {
        registers,
        seed,
        reset_pending,
        voice,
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
    let mut sources = [0.0; perty_script::MAX_SOURCES];
    for (input, source) in program.inputs.iter().zip(&mut sources) {
        *source = input_value(*input, io, 0, *voice, false);
    }
    let values =
        program
            .code
            .eval_multi(&sources, registers, &perty_script::EvalContext::new(*rate));
    io.out.fill(values[0].unwrap_or(0.0));
}

pub(crate) fn audio(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Script { program, rate, .. } = prepared else {
        return;
    };
    let NodeState::Script {
        registers,
        seed,
        voice,
        first_sample,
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
    // sample-varying inputs (audio signals, local parameter ramps, first_sample).
    let mut varying_slots = [0u8; perty_script::MAX_SOURCES];
    let mut varying_count = 0usize;
    let input_count = program.inputs.len().min(perty_script::MAX_SOURCES);
    for idx in 0..input_count {
        let input = program.inputs[idx];
        match input {
            PreparedInput::Local(_)
            | PreparedInput::AudioSignal { .. }
            | PreparedInput::FirstSample => {
                varying_slots[varying_count] = idx as u8;
                varying_count += 1;
            }
            _ => {
                sources[idx] = input_value(input, io, 0, *voice, false);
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
        for v in 0..varying_count {
            let idx = usize::from(varying_slots[v]);
            sources[idx] = input_value(program.inputs[idx], io, frame, *voice, *first_sample);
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

fn input_value(
    input: PreparedInput,
    io: &NodeIo<'_>,
    frame: usize,
    voice: ScriptVoiceId,
    first: bool,
) -> f32 {
    match input {
        PreparedInput::NoteField(_) => 0.0,
        PreparedInput::Local(index) => io
            .timeline
            .rate
            .ramp(io.ramps, usize::from(index.as_u8()))
            .get(frame)
            .copied()
            .unwrap_or(0.0),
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
        PreparedInput::FirstSample => f32::from(first),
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

/// Semantic storage owned by the Note node, independent of arena reuse or observation.
pub(crate) fn capture(prepared: &PreparedNode, state: &mut NodeState, io: &mut NodeIo<'_>) {
    let PreparedNode::Script { program, .. } = prepared else {
        return;
    };
    let NodeState::Script {
        captured,
        captured_once,
        voice,
        ..
    } = state
    else {
        return;
    };
    let Some(program) = io.scripts.programs.get(program.index()) else {
        return;
    };
    for (input, source) in program.inputs.iter().zip(captured) {
        *source = input_value(*input, io, 0, *voice, false);
    }
    *captured_once = true;
    io.out.fill(0.0);
}
