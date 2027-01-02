//! Reads authored values and maps curve positions.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::owned_patch) enum ValueMap {
    /// Direct `[0, 1]` linear value.
    Unit,
    /// Linear amplitude scaled to `[0, 2]` (master/instance/patch trim).
    TrimGain,
    /// Bipolar `[-1, 1]` from `[0, 1]`.
    Bipolar,
    /// Thresholded boolean (`>= 0.5 => 1.0`, `< 0.5 => 0.0`).
    Bool,
    /// Logarithmic frequency sweep `[min_hz, max_hz]`.
    LogRange { min: f32, max: f32 },
    /// Linear physical range `[min, max]`.
    LinearRange { min: f32, max: f32 },
    /// Physical range `[min, max]` with finer steps at the bottom.
    SquareRange { min: f32, max: f32 },
}

impl ValueMap {
    pub(in crate::owned_patch) fn map(self, unit: f32) -> f32 {
        let u = unit.clamp(0.0, 1.0);
        match self {
            Self::Unit => u,
            Self::TrimGain => u * 2.0,
            Self::Bipolar => u * 2.0 - 1.0,
            Self::Bool => {
                if u >= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::LogRange { min, max } => min * (max / min).powf(u),
            Self::LinearRange { min, max } => min + (max - min) * u,
            Self::SquareRange { min, max } => min + (max - min) * u * u,
        }
    }
}

pub(super) fn evaluate_curve(v0: f32, v1: f32, t: f64, curve: AutomationCurve) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let shaped = match curve {
        AutomationCurve::Step => 0.0,
        AutomationCurve::Linear => t,
        AutomationCurve::Exponential(strength) => {
            let k = f64::from(strength.as_i8()) / 127.0;
            if k >= 0.0 {
                t.powf(1.0 + 3.0 * k)
            } else {
                1.0 - (1.0 - t).powf(1.0 - 3.0 * k)
            }
        }
        AutomationCurve::SCurve => t * t * (3.0 - 2.0 * t),
    };
    (f64::from(v0) + (f64::from(v1) - f64::from(v0)) * shaped) as f32
}

pub(super) fn node_parameter(
    node: &GraphNode,
    selector: &ParameterSelector,
) -> Result<(perty_engine::ir::ParameterId, ValueMap)> {
    if let NodeDefinition::Script(script) = &node.definition {
        let ParameterSelector::Script(param_id) = selector else {
            return Err(unsupported(node.id, "automation parameter selector"));
        };
        let _entry = script
            .parameters()
            .entries()
            .iter()
            .find(|e| e.id == *param_id)
            .ok_or_else(|| unsupported(node.id, "automation script parameter"))?;
        return Ok((
            perty_engine::ir::ParameterId::new(param_id.as_u16()),
            ValueMap::Unit,
        ));
    }
    let ParameterSelector::Native(key) = selector else {
        return Err(unsupported(node.id, "automation parameter selector"));
    };
    crate::owned_patch::driven::automation(&node.definition, key.as_str())
        .ok_or_else(|| unsupported(node.id, "automation node parameter"))
}
