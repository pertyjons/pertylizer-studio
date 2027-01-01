//! From one program to the next while a preview plays.
use super::{JobError, preparation};
use perty_engine::{
    host::live::LiveInputStream, quantities::ChannelLayout, render::AudioBlockMut,
    time::QUANTUM_FRAMES,
};

const QUANTUM: usize = QUANTUM_FRAMES as usize;

/// The end of the old program. The new one is silent for one quantum and then fades in.
pub(super) struct Handover {
    end: [f32; QUANTUM * 4],
    played: usize,
}

impl Handover {
    /// Gives `new` the states that go on, and takes the last sound of `old`.
    pub(super) fn between(
        old: &mut LiveInputStream,
        new: &mut LiveInputStream,
    ) -> Result<Self, JobError> {
        // `old` has one more quantum to give out, the length of the silence of `new`.
        new.take_over(old);
        let mut end = [0.0; QUANTUM * 4];
        let block = AudioBlockMut::new(&mut end, QUANTUM * 2, ChannelLayout::Stereo);
        old.render(block.map_err(preparation)?)
            .map_err(preparation)?;
        Ok(Self { end, played: 0 })
    }

    /// Mixes the end into `samples` of the new program. Returns whether more of it is left.
    pub(super) fn mix(&mut self, samples: &mut [f32]) -> bool {
        let left = self
            .end
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .skip(self.played);
        for ((at, old), new) in left.zip(samples.as_chunks_mut::<2>().0) {
            let gain = at.saturating_sub(QUANTUM) as f32 / QUANTUM as f32;
            for (new, old) in new.iter_mut().zip(old) {
                *new = *new * gain + old * (1.0 - gain);
            }
            self.played += 1;
        }
        self.played < QUANTUM * 2
    }
}
