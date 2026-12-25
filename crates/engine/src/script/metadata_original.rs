//! Frozen 10f5d043 Script descriptor; caller and owned record name adapters only.
use super::*;
impl ScriptProgram {
    pub(crate) fn descriptor_original(
        &self,
    ) -> crate::node::metadata_original::OriginalDescriptor<'_> {
        use crate::{
            ir::{PortId, SignalDomain},
            node::{ControlSpec, ModulationLaw, ParameterDefault, Smoothing},
            quantities::ChannelLayout,
            validate::{PortDirection, PortSpec},
        };
        let (domain, layout, kernel) = match self.domain {
            ScriptDomain::Note => (
                SignalDomain::Event,
                ChannelLayout::Mono,
                crate::node::kernels::NOTE_SCRIPT,
            ),
            ScriptDomain::Control => (
                SignalDomain::Control,
                ChannelLayout::Mono,
                crate::node::kernels::SCRIPT,
            ),
            ScriptDomain::Audio(layout) => (
                SignalDomain::Audio,
                layout,
                crate::node::kernels::AUDIO_SCRIPT,
            ),
        };
        let mut ports = vec![PortSpec::new(
            PortId::FIRST,
            PortDirection::Output,
            domain,
            layout,
        )];
        for (index, (_, _, domain, layout)) in self.signals().enumerate() {
            ports.push(PortSpec::new(
                PortId::new(u16::try_from(index).unwrap_or(u16::MAX)),
                PortDirection::Input,
                domain,
                layout,
            ));
        }
        let controls = self
            .parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| ControlSpec {
                controller: false,
                parameter: parameter.id,
                name: parameter.declaration.name(),
                default: ParameterDefault::ScriptScalar(self.parameter_initial(parameter)),
                law: ModulationLaw::PhysicalLinearAdditive,
                smoothing: Smoothing::None,
                control: crate::node::kernels::ControlIndex::new(
                    u8::try_from(index).unwrap_or(u8::MAX),
                ),
                rate: crate::plan::ControlRate::Quantum,
                magnitude: None,
            })
            .collect();
        crate::node::metadata_original::OriginalDescriptor {
            kernel,
            ports,
            controls,
            in_place_safe: false,
            note_control: None,
        }
    }
}
