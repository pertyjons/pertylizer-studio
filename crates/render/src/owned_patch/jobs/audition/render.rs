//! Renders blocks and writes a note to WAV.
use super::*;
use perty_engine::ingress::IngressRefused;

impl Audition {
    /// Write a two-second diagnostic clip to an unpublished, empty sink.
    /// The second half captures release. Longer tails are cut at the end.
    pub fn write_note<W: std::io::Write + std::io::Seek>(
        mut self,
        sink: W,
    ) -> Result<(), JobError> {
        if self.last.is_some() || self.stream.clock() != perty_engine::time::SampleTime::ZERO {
            return Err(preparation("A preview clip needs a fresh audition"));
        }
        let mut writer = hound::WavWriter::new(
            sink,
            hound::WavSpec {
                channels: 2,
                sample_rate: self.rate.as_u32(),
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .map_err(preparation)?;
        let mut block = [0.0; 512];
        // Consume the initial silent quantum before timing the held key.
        let prime = usize::try_from(perty_engine::time::QUANTUM_FRAMES).map_err(preparation)?;
        self.render(&mut block[..prime * 2])?;
        let mut non_silent = false;
        for held in [true, false] {
            if held {
                self.press()?;
            } else {
                self.release()?;
            }
            let mut remaining = usize::try_from(self.rate.as_u32()).map_err(preparation)?;
            while remaining != 0 {
                let frames = remaining.min(block.len() / 2);
                let samples = &mut block[..frames * 2];
                self.render(samples)?;
                for sample in samples.iter().copied() {
                    non_silent |= sample != 0.0;
                    writer.write_sample(sample).map_err(preparation)?;
                }
                remaining -= frames;
            }
        }
        if !self.released() {
            return Err(preparation("Unresolved preview release"));
        }
        if !non_silent {
            return Err(preparation(
                "Silent preview. Check patch connections, gain and mute settings.",
            ));
        }
        writer.finalize().map_err(preparation)
    }

    /// Render at most 256 frames and settle both edges, including a fast tap.
    pub fn render(&mut self, samples: &mut [f32]) -> Result<(), JobError> {
        self.offer_waiting()?;
        let frames = samples.len() / 2;
        let output =
            AudioBlockMut::new(samples, frames, ChannelLayout::Stereo).map_err(rendering)?;
        let rendered = if let Some(observers) = self.observers.as_mut() {
            self.stream.render_observed(output, observers)
        } else {
            self.stream.render(output)
        }
        .map_err(rendering);
        if let Some(handover) = &mut self.handover
            && !handover.mix(samples)
        {
            self.handover = None;
        }
        let mut failure = None;
        // Only keys played by hand compete for voices. A sequencer must learn of a lost note.
        let manual = [&mut self.onset, &mut self.release]
            .into_iter()
            .map(|pending| (pending, self.chorded))
            .chain(self.extras.iter_mut().map(|pending| (pending, true)));
        let sequenced = self.edges.iter_mut().map(|pending| (pending, false));
        for (pending, competing) in manual.chain(sequenced) {
            if let Some(id) = *pending
                && let Some(result) = self.stream.take_outcome(id)
            {
                *pending = None;
                let reason = match result {
                    AuditionOutcome::Executed { .. } => continue,
                    // Too few voices for the chord. The other keys still play.
                    AuditionOutcome::NotSounded
                    | AuditionOutcome::UnmatchedRelease
                    | AuditionOutcome::Refused(IngressRefused::Dropped { .. })
                        if competing =>
                    {
                        continue;
                    }
                    AuditionOutcome::Refused(error) => error.to_string(),
                    AuditionOutcome::Unsupported => "unsupported input".to_owned(),
                    AuditionOutcome::UnmatchedRelease => "no matching held key".to_owned(),
                    AuditionOutcome::NotSounded => "note did not sound".to_owned(),
                    AuditionOutcome::Cancelled => "cancelled".to_owned(),
                };
                failure.get_or_insert_with(|| {
                    rendering(format!(
                        "MIDI key {}, event {}: {reason}",
                        self.key.as_u8(),
                        id.serial()
                    ))
                });
            }
        }
        self.edges.retain(Option::is_some);
        self.extras.retain(Option::is_some);
        rendered?;
        if let Some(error) = failure {
            return Err(error);
        }
        if samples.iter().any(|value| !value.is_finite()) {
            return Err(rendering("Non-finite preview audio"));
        }
        Ok(())
    }
}
