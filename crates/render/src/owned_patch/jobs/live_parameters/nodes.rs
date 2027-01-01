//! Cold-path field metadata, native value reads and revision comparisons.
use super::*;
use crate::owned_patch::driven;

// The field identifier is also the canonical path segment. Keep the typed
// transfer next to the read so unsupported differences survive classification.
macro_rules! live_fields {
    ($($kind:ident { $($field:ident => $parameter:ident, $v:ident => $read:expr;)+ })+) => {
        pub(super) fn bindings(def: &NodeDefinition) -> &'static [(&'static str, ParameterId)] {
            match def {
                $(NodeDefinition::$kind(_) => &[
                    $((concat!("/", stringify!($field)), parameters::$parameter),)+
                ],)+
                _ => &[],
            }
        }

        /// Physical value of a static live field, before plan-specific checks.
        /// Dynamic Script values and defaults belong to their declaration. A setting that
        /// every source can move has none: a write of it reaches the plan as new settings.
        #[must_use]
        pub fn static_live_value(def: &NodeDefinition, path: &str) -> Option<ParameterValue> {
            match (def, path) {
                $($( (NodeDefinition::$kind(node), concat!("/", stringify!($field))) => {
                    let $v = node.$field;
                    ParameterValue::new($read).ok()
                }, )+)+
                _ => None,
            }
        }

        /// Copy only changed static live fields into a comparison candidate.
        /// Callers must still compare the complete candidate and check the plan.
        pub fn take_static_live_changes(
            candidate: &mut GraphNode,
            next: &GraphNode,
            mut emit: impl FnMut(LiveParameterTarget, ParameterValue),
        ) {
            if candidate.id != next.id {
                return;
            }
            match (&mut candidate.definition, &next.definition) {
                $((NodeDefinition::$kind(left), NodeDefinition::$kind(right)) => {
                    $(
                        let path = concat!("/", stringify!($field));
                        if left.$field != right.$field
                            && let Some(value) = static_live_value(&next.definition, path)
                        {
                            left.$field = right.$field;
                            emit(LiveParameterTarget::node_field(next, path), value);
                        }
                    )+
                },)+
                _ => {}
            }
        }
    };
}

live_fields! {
    Filter {
        cutoff => FILTER_CUTOFF, v => v.as_hertz().as_f32();
        resonance => FILTER_RESONANCE, v => v.as_normalized().as_f32();
    }
    Oscillator {
        level => OSCILLATOR_LEVEL, v => v.as_gain().as_f32();
        unison_detune => OSCILLATOR_UNISON_DETUNE, v => v.as_cents().as_f32();
    }
    SidOscillator {
        // The engine reads the 12-bit register as a part of its largest value.
        pw_reg => SID_OSCILLATOR_PULSE_WIDTH, v => v.as_u32() as f32 / 4095.0;
    }
    Amplifier {
        level => VOICE_AMPLIFIER_LEVEL, v => v.as_gain().as_f32();
        pan => VOICE_AMPLIFIER_PAN, v => v.as_f32();
    }
    Lfo {
        rate => LFO_RATE, v => v.as_hertz().as_f32();
        depth => LFO_DEPTH, v => v.as_normalized().as_f32();
    }
    Envelope {
        attack => ENVELOPE_ATTACK, v => v.as_seconds().as_f32();
        decay => ENVELOPE_DECAY, v => v.as_seconds().as_f32();
        sustain => ENVELOPE_SUSTAIN, v => v.as_normalized().as_f32();
        release => ENVELOPE_RELEASE, v => v.as_seconds().as_f32();
        velocity_sensitivity => ENVELOPE_VELOCITY_SENSITIVITY, v => v.as_normalized().as_f32();
    }
    Sampler {
        level => SAMPLER_LEVEL, v => v.as_gain().as_f32();
        velocity_sensitivity => SAMPLER_VELOCITY_SENSITIVITY, v => v.as_normalized().as_f32();
    }
    Distortion {
        drive => DISTORTION_DRIVE, v => v.as_normalized().as_f32();
        tone => DISTORTION_TONE, v => v.as_normalized().as_f32();
        mix => DISTORTION_MIX, v => v.as_normalized().as_f32();
    }
    Reverb {
        mix => REVERB_MIX, v => v.as_normalized().as_f32();
    }
    Delay {
        time_left => DELAY_TIME_LEFT, v => v.as_seconds().as_f32();
        time_right => DELAY_TIME_RIGHT, v => v.as_seconds().as_f32();
        feedback => DELAY_FEEDBACK, v => v.as_normalized().as_f32();
        mix => DELAY_MIX, v => v.as_normalized().as_f32();
        high_cut_position => DELAY_TONE, v => v.as_normalized().as_f32();
    }
    SpectralBlur {
        freeze => SPECTRAL_BLUR_FREEZE, v => if v { 1.0 } else { 0.0 };
    }
    GranularFx {
        freeze => GRANULAR_FX_FREEZE, v => if v { 1.0 } else { 0.0 };
    }
}

/// A candidate address alone does not establish an active plan slot.
#[must_use]
pub fn is_live_candidate(def: &NodeDefinition, path: &str) -> bool {
    if let NodeDefinition::Script(script) = def {
        return script
            .parameters()
            .entries()
            .iter()
            .any(|entry| path == format!("/parameters/{}", entry.id.as_u16()));
    }
    bindings(def).iter().any(|(key, _)| *key == path)
        || driven::is_driven(def, path.trim_start_matches('/'))
}

impl LiveParameterTable {
    pub(super) fn insert_single(
        &mut self,
        target: LiveParameterTarget,
        slot: ParameterSlot,
        unit: ParameterUnit,
        nyquist_guarded: bool,
    ) {
        self.insert_single_bounded(target, slot, unit, nyquist_guarded, None);
    }

    /// Lets a field reach the same parameter of further nodes.
    pub(super) fn extend_slots(
        &mut self,
        plan: &CompiledPlan,
        target: &LiveParameterTarget,
        nodes: &[CoreNode],
        parameter: ParameterId,
    ) {
        if let Some(entry) = self.entries.get_mut(target) {
            let slots = nodes
                .iter()
                .filter_map(|node| plan.resolve_parameter(*node, parameter));
            entry.slots.extend(slots);
        }
    }

    pub(super) fn insert_single_bounded(
        &mut self,
        target: LiveParameterTarget,
        slot: ParameterSlot,
        unit: ParameterUnit,
        nyquist_guarded: bool,
        native_range: Option<(f32, f32)>,
    ) {
        self.entries.entry(target).or_insert(LiveEntry {
            slots: vec![slot],
            settings: Vec::new(),
            written: None,
            unit,
            nyquist_guarded,
            native_range,
        });
    }

    pub(super) fn collect_node(
        &mut self,
        plan: &CompiledPlan,
        authored: &BTreeMap<NodeId, CoreNode>,
        node: &GraphNode,
        copies: &[CoreNode],
    ) {
        let Some(&core_node) = authored.get(&node.id) else {
            return;
        };
        let all = std::iter::once(&core_node).chain(copies);
        let playing: Vec<CoreNode> = all.filter(|node| plan.plays(**node)).copied().collect();
        let fields = (!playing.is_empty()).then(|| driven::fields(&node.definition));
        for (name, parameter, unit) in fields.into_iter().flatten() {
            let target = LiveParameterTarget::node_field(node, &format!("/{name}"));
            let entry = LiveEntry {
                slots: Vec::new(),
                settings: playing.iter().map(|node| (*node, parameter)).collect(),
                written: None,
                unit,
                nyquist_guarded: false,
                native_range: None,
            };
            self.entries.insert(target, entry);
        }
        let mut bind = |path: &str, param_id| {
            if let Some(slot) = plan.resolve_parameter(core_node, param_id)
                && let Some(unit) = is_live_eligible(plan, slot)
            {
                let target = LiveParameterTarget::node_field(node, path);
                let guarded = target.cutoff_node().is_some();
                self.insert_single(target.clone(), slot, unit, guarded);
                self.extend_slots(plan, &target, copies, param_id);
            }
        };
        for &(path, parameter) in bindings(&node.definition) {
            bind(path, parameter);
        }
        if let NodeDefinition::Script(script) = &node.definition {
            for entry in script.parameters().entries() {
                let id = entry.id.as_u16();
                bind(&format!("/parameters/{id}"), ParameterId::new(id));
            }
        }
    }
}
