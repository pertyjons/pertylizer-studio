//! Peak levels for the mixer.
use super::*;

/// Absolute stereo maxima in the rendered arrangement, before device gain.
#[derive(Clone, Copy, PartialEq)]
#[must_use]
pub(in crate::app) struct Peaks([Amplitude; 2]);

impl Default for Peaks {
    fn default() -> Self {
        Self([Amplitude::SILENT; 2])
    }
}

impl Peaks {
    pub(super) fn measure(
        frames: &[[f32; 2]],
    ) -> Result<Self, perty_project::authoring::jobs::JobError> {
        use perty_project::authoring::jobs::{JobError, JobStage};
        let mut left = 0_f32;
        let mut right = 0_f32;
        for &[l, r] in frames {
            if !l.is_finite() || !r.is_finite() {
                return Err(JobError::Execution {
                    stage: JobStage::Rendering,
                    message: "Non-finite stereo sample in arrangement output".into(),
                });
            }
            left = left.max(l.abs());
            right = right.max(r.abs());
        }
        let amplitude = |level| {
            Amplitude::new(level).map_err(|error| JobError::Execution {
                stage: JobStage::Rendering,
                message: error.to_string(),
            })
        };
        Ok(Self([amplitude(left)?, amplitude(right)?]))
    }

    pub(super) fn include(&mut self, other: Self) {
        for channel in 0..2 {
            if other.0[channel] > self.0[channel] {
                self.0[channel] = other.0[channel];
            }
        }
    }

    pub(in crate::app) fn dbfs(self) -> [Option<Decibels>; 2] {
        self.0.map(|amplitude| {
            // Silence has no finite decibel value.
            if amplitude == Amplitude::SILENT {
                None
            } else {
                Decibels::new(20. * amplitude.as_f32().log10()).ok()
            }
        })
    }
}
