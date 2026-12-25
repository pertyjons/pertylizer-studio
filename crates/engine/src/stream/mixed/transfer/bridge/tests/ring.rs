//! The test ring, its source and rig.
use super::*;

pub(super) struct Ring<T>(pub(super) HeapRb<T>);

pub(super) struct Prod<T>(HeapProd<T>);

pub(super) struct Cons<T>(HeapCons<T>);

impl<T> MixedTransferQueue<T> for Ring<T> {
    type Producer = Prod<T>;
    type Consumer = Cons<T>;

    fn capacity(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.0.capacity().get())
    }

    fn occupied(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.0.occupied_len())
    }

    fn split(self) -> (Prod<T>, Cons<T>) {
        let (producer, consumer) = self.0.split();
        (Prod(producer), Cons(consumer))
    }
}

impl<T> MixedTransferProducer<T> for Prod<T> {
    fn try_push(&mut self, packet: T) -> Result<(), T> {
        self.0.try_push(packet)
    }
}

impl<T> MixedTransferConsumer<T> for Cons<T> {
    fn try_pop(&mut self) -> Option<T> {
        self.0.try_pop()
    }
}

pub(super) type Armed = MixedBridgeArmed<Ring<MixedTransferCommand>, Ring<MixedTransferResult>>;

/// One bound source: a connection generation a simulated input issued, and the serials
/// its source ring gives its packets, messages and frontiers alike.
pub(in super::super::super) struct Source {
    pub(super) generation: ConnectionGeneration,
    pub(super) serial: u64,
}

impl Source {
    pub(super) fn new(name: &str) -> Self {
        let mut input = SimulatedNoteInput::new(
            EndpointId::new(name.to_owned()).expect("endpoint"),
            InputLimits {
                cells: InputCapacity::new(64).expect("cells"),
                bytes: PreparedBytes::measured(1 << 20),
            },
        )
        .expect("input");
        let generation = input.begin().expect("generation");
        Self {
            generation,
            serial: 0,
        }
    }

    pub(super) fn packet(&mut self) -> MixedSourcePacketId {
        self.serial += 1;
        MixedSourcePacketId::new(self.generation, self.serial).expect("nonzero packet serial")
    }

    pub(super) fn handoff(&mut self, frames: u64, bytes: [u8; 3]) -> MixedSourceHandoff {
        MixedSourceHandoff {
            packet: self.packet(),
            at: SampleTime::new(frames),
            input: Midi1Input::from_bytes(bytes).expect("message"),
        }
    }

    pub(super) fn frontier(&mut self, frames: u64) -> (MixedSourcePacketId, SampleTime) {
        (self.packet(), SampleTime::new(frames))
    }
}

pub(super) struct Rig {
    pub(super) armed: Armed,
    pub(super) first: Source,
    pub(super) second: Source,
}

impl Rig {
    pub(super) fn new() -> Self {
        let profile = history_tests::mixed_profile();
        let depth = MixedJoinedPrepared::transfer_capacity(&profile).get();
        let (prepared, candidate) = history_tests::one_shot_with_boundary_on(true);
        let first = Source::new("first");
        let second = Source::new("second");
        let armed = prepared
            .arm_bridge_rehearsal(
                candidate,
                &profile,
                MixedTransferSources::new(first.generation, second.generation).expect("sources"),
                MixedTransferFence {
                    stage_cells: MixedTransferPlaces::new(8),
                    held_onsets: MixedTransferPlaces::new(64),
                    peer_wait: FrameCount::new(1 << 20),
                },
                Ring(HeapRb::new(depth + 1)),
                Ring(HeapRb::new(depth + 1)),
            )
            .expect("bridge arms");
        Self {
            armed,
            first,
            second,
        }
    }

    pub(in super::super) fn stage(
        &mut self,
        handoff: MixedSourceHandoff,
    ) -> Result<MixedStaged, MixedBridgeError> {
        self.armed.control.stage(handoff)
    }

    /// The second source promises nothing earlier than `frames`.
    pub(in super::super) fn release_peer(&mut self, frames: u64) {
        let (packet, at) = self.second.frontier(frames);
        self.armed
            .control
            .advance_frontier(packet, at)
            .expect("frontier");
    }

    pub(in super::super) fn pump(&mut self) -> Result<MixedPumpStep, MixedBridgeError> {
        self.armed.control.pump(&mut self.armed.control_port)
    }

    pub(super) fn set_boundary(&self, frames: u64) {
        self.armed
            .control
            .state
            .boundary
            .store(frames, Ordering::Release);
    }

    pub(in super::super) fn render(
        &mut self,
        frames: usize,
    ) -> Result<(), MixedTransferRenderError> {
        let mut samples = vec![0.5_f32; frames];
        let output = AudioBlockMut::new(&mut samples, frames, ChannelLayout::Mono).expect("block");
        self.armed.audio.render(&mut self.armed.audio_port, output)
    }

    pub(in super::super) fn collect(&mut self) -> Vec<MixedBridgeReport> {
        let mut reports = Vec::new();
        while let Some(report) = self
            .armed
            .control
            .collect(&mut self.armed.control_port)
            .expect("collect")
        {
            reports.push(report);
        }
        reports
    }

    pub(super) fn join(self) -> MixedBridgeTeardown {
        let MixedBridgeArmed {
            control,
            audio,
            control_port,
            audio_port,
        } = self.armed;
        control
            .join(audio, Some(control_port), Some(audio_port))
            .expect("bound wrappers join")
    }
}
