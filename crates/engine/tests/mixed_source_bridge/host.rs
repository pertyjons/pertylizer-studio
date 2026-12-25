//! The mixed host callback.
use super::*;

/// The audio thread's whole callback: the raw owner's audio half and its rings beside the
/// mixed audio half and its wrapper. Both render every callback over the same frames.
pub(super) struct HostCallback {
    pub(super) maximum_block: FrameCount,
    pub(super) mixed_layout: ChannelLayout,
    pub(super) mixed: Option<MixedHostAudio>,
    pub(super) raw: InputCaptureAudio,
    pub(super) raw_halt: InputCaptureHalt,
    /// The sources' halt, which raw capture never requests.
    pub(super) host_halt: SourceHostHalt,
    /// A raw render or packet-preparation fault has no reliable receipt classifier.
    pub(super) raw_aux_terminal: Arc<AtomicBool>,
    /// The first exact raw render error, retained with the callback until join.
    pub(super) raw_terminal_error: Option<LoopSessionError>,
    pub(super) raw_command_peak: QueuePeak,
    pub(super) raw_action_peak: QueuePeak,
    pub(super) raw_usage_error: Option<perty_engine::render::RehearsalUsageError>,
    pub(super) packets: HeapCons<LoopTransferPacket>,
    pub(super) completions: ObservedProducer<LoopTransferCompletion>,
    /// A packet the raw audio half refused; FIFO stops behind it until teardown.
    pub(super) refused: Option<LoopTransferPacket>,
    /// A completion the full completion ring refused; it goes first next time.
    pub(super) failed: Option<LoopTransferCompletion>,
    /// The raw owner's own output: its graph is silent and the host does not mix it.
    pub(super) scratch: Vec<f32>,
}

pub(super) enum MixedHostAudio {
    Direct(Box<MixedTransferAudio>, AudioPort),
    Reset(
        Box<
            MixedBridgeResetAudio<
                HostConsumer<MixedTransferCommand>,
                HostProducer<MixedTransferResult>,
            >,
        >,
    ),
}

impl MixedHostAudio {
    fn render(&mut self, output: AudioBlockMut<'_>) -> Result<(), MixedHostRenderError> {
        match self {
            Self::Direct(audio, port) => audio
                .render(port, output)
                .map_err(MixedHostRenderError::Direct),
            Self::Reset(wrapper) => wrapper.render(output).map_err(MixedHostRenderError::Reset),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MixedHostRenderError {
    Direct(MixedTransferRenderError),
    Reset(MixedBridgeResetRenderError),
    Host(MixedTransferRenderError),
}

impl MixedHostRenderError {
    fn is_output_shape(self) -> bool {
        matches!(
            self,
            Self::Direct(MixedTransferRenderError::OutputShape)
                | Self::Reset(MixedBridgeResetRenderError::OutputShape)
                | Self::Host(MixedTransferRenderError::OutputShape)
        )
    }

    /// Older direct-owner fault fixtures compare transfer-shaped host failures.
    pub(super) fn transfer_view(self) -> MixedTransferRenderError {
        match self {
            Self::Direct(error) | Self::Host(error) => error,
            Self::Reset(_) => panic!("the direct-owner fixture received a reset error"),
        }
    }
}

/// One host callback's two results.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rendered {
    pub(super) mixed: Result<(), MixedHostRenderError>,
    pub(super) raw_ok: bool,
}

impl HostCallback {
    pub(super) fn record_raw_render_error(
        &mut self,
        error: LoopSessionError,
        samples: &mut [f32],
    ) -> bool {
        if matches!(error, LoopSessionError::Session(SessionError::Closed)) {
            return false;
        }
        if self.raw_terminal_error.is_none() {
            self.raw_terminal_error = Some(error);
        }
        self.raw_aux_terminal.store(true, Ordering::Release);
        self.host_halt.request();
        self.raw_halt.request_invalid();
        samples.fill(0.0);
        true
    }

    pub(super) fn admit_raw(&mut self) {
        while self.refused.is_none() {
            let Some(packet) = self.packets.try_pop() else {
                return;
            };
            if let Err((packet, _)) = self.raw.enqueue(packet) {
                self.refused = Some(packet);
            }
            match self.raw.rehearsal_queue_occupancy() {
                Ok((commands, actions)) => {
                    self.raw_command_peak.observe(commands.get() as usize);
                    self.raw_action_peak.observe(actions.get() as usize);
                }
                Err(error) => {
                    self.raw_usage_error.get_or_insert(error);
                }
            }
        }
    }

    fn flush_raw(&mut self) {
        if let Some(completion) = self.failed.take()
            && let Err(completion) = self.completions.try_push(completion)
        {
            self.failed = Some(completion);
            return;
        }
        while !self.completions.is_full() {
            let Some(completion) = self.raw.take_completed() else {
                return;
            };
            if let Err(completion) = self.completions.try_push(completion) {
                self.failed = Some(completion);
                return;
            }
        }
    }

    /// Make raw handoff progress while the simulated clock grants no callback.
    /// Completed packets can outlive a full completion ring; draining that ring on
    /// control must not require another render to publish the remaining completions.
    pub(super) fn service_between_callbacks(&mut self) {
        self.admit_raw();
        self.flush_raw();
    }

    /// Render the mixed half into `samples`, then the raw owner over the same frames. A
    /// terminal mixed callback halts the whole host first, sources and then raw, so the
    /// raw owner observes it in this same callback. A raw render fault silences this
    /// complete callback and publishes the host halt before the call returns.
    pub(super) fn render(&mut self, samples: &mut [f32]) -> Rendered {
        if self.host_halt.is_requested() {
            samples.fill(0.0);
            return Rendered {
                mixed: Err(MixedHostRenderError::Host(
                    MixedTransferRenderError::RemoteHalt,
                )),
                raw_ok: false,
            };
        }
        let frames = samples.len() / self.mixed_layout.channels();
        self.admit_raw();
        let Ok(output) = AudioBlockMut::new(samples, frames, self.mixed_layout) else {
            samples.fill(0.0);
            return Rendered {
                mixed: Err(MixedHostRenderError::Host(
                    MixedTransferRenderError::OutputShape,
                )),
                raw_ok: false,
            };
        };
        let mixed = self.mixed.as_mut().expect("mixed owner").render(output);
        if mixed.is_err_and(|error| !error.is_output_shape()) {
            self.host_halt.request();
            self.raw_halt.request_invalid();
        }
        let Some(scratch) = self.scratch.get_mut(..frames) else {
            samples.fill(0.0);
            let terminal = match self.raw.synchronize_halt() {
                Ok(()) => false,
                Err(error) => self.record_raw_render_error(error, samples),
            };
            self.flush_raw();
            return Rendered {
                mixed: if terminal {
                    Err(MixedHostRenderError::Host(
                        MixedTransferRenderError::RemoteHalt,
                    ))
                } else {
                    mixed.and(Err(MixedHostRenderError::Host(
                        MixedTransferRenderError::OutputShape,
                    )))
                },
                raw_ok: !terminal && mixed.is_ok(),
            };
        };
        let raw_ok = if let Ok(raw) = AudioBlockMut::new(scratch, frames, ChannelLayout::Mono) {
            match self.raw.render(raw) {
                Ok(()) => true,
                Err(error) => {
                    if self.record_raw_render_error(error, samples) {
                        self.flush_raw();
                        return Rendered {
                            mixed: Err(MixedHostRenderError::Host(
                                MixedTransferRenderError::RemoteHalt,
                            )),
                            raw_ok: false,
                        };
                    }
                    false
                }
            }
        } else {
            self.host_halt.request();
            self.raw_halt.request_invalid();
            samples.fill(0.0);
            false
        };
        self.flush_raw();
        Rendered { mixed, raw_ok }
    }
}
