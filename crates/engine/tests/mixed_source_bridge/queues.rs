//! Host queues with observed peaks.
use super::*;

// ---------------------------------------------------------------------------------------
// Host queues: a preallocated lock-free SPSC ring that can lie about its capacity or
// lose one accepted packet, to inject host faults.

/// Immediate push-side peaks are qualified only for the serial source/control/audio
/// schedule. A concurrent consumer may pop before the occupancy load.
#[derive(Clone)]
pub(super) struct QueuePeak(Arc<AtomicUsize>);

impl QueuePeak {
    pub(super) fn new() -> Self {
        Self(Arc::new(AtomicUsize::new(0)))
    }
    pub(super) fn observe(&self, occupied: usize) {
        let _previous = self.0.fetch_max(occupied, Ordering::Relaxed);
    }
    pub(super) fn get(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.0.load(Ordering::Relaxed))
    }
}

#[derive(Clone)]
pub(super) struct OwnerQueuePeaks {
    pub(super) commands: QueuePeak,
    pub(super) results: QueuePeak,
}

pub(super) struct ObservedProducer<T> {
    pub(super) ring: HeapProd<T>,
    pub(super) peak: QueuePeak,
}
impl<T> ObservedProducer<T> {
    fn try_push(&mut self, packet: T) -> Result<(), T> {
        let result = self.ring.try_push(packet);
        if result.is_ok() {
            self.peak.observe(self.ring.occupied_len());
        }
        result
    }
    pub(super) fn is_full(&self) -> bool {
        self.ring.is_full()
    }
}

impl<T> MixedTransferProducer<T> for ObservedProducer<T> {
    fn try_push(&mut self, packet: T) -> Result<(), T> {
        ObservedProducer::try_push(self, packet)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CellPeaks {
    occupied: MixedTransferPlaces,
    protected: MixedTransferPlaces,
    pub(super) charged: MixedTransferPlaces,
}
impl CellPeaks {
    pub(super) fn empty() -> Self {
        Self {
            occupied: MixedTransferPlaces::NONE,
            protected: MixedTransferPlaces::NONE,
            charged: MixedTransferPlaces::NONE,
        }
    }
    pub(super) fn observe(&mut self, occupied: usize, protected: usize) {
        let charged = occupied
            .checked_add(protected)
            .expect("allocated cell counts fit");
        self.occupied = MixedTransferPlaces::new(self.occupied.get().max(occupied));
        self.protected = MixedTransferPlaces::new(self.protected.get().max(protected));
        self.charged = MixedTransferPlaces::new(self.charged.get().max(charged));
    }
}

pub(super) struct HostQueue<T> {
    pub(super) ring: HeapRb<T>,
    pub(super) peak: QueuePeak,
    pub(super) reported_capacity: Option<usize>,
    pub(super) lose_push: Option<usize>,
}

impl<T> HostQueue<T> {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            ring: HeapRb::new(capacity),
            peak: QueuePeak::new(),
            reported_capacity: None,
            lose_push: None,
        }
    }
}

pub(super) struct HostProducer<T> {
    ring: HeapProd<T>,
    peak: QueuePeak,
    lose_push: Option<usize>,
    pushes: usize,
}

pub(super) struct HostConsumer<T>(HeapCons<T>);

impl<T> MixedTransferQueue<T> for HostQueue<T> {
    type Producer = HostProducer<T>;
    type Consumer = HostConsumer<T>;

    fn capacity(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(
            self.reported_capacity
                .unwrap_or_else(|| self.ring.capacity().get()),
        )
    }

    fn occupied(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.ring.occupied_len())
    }

    fn split(self) -> (Self::Producer, Self::Consumer) {
        let (producer, consumer) = self.ring.split();
        (
            HostProducer {
                ring: producer,
                peak: self.peak,
                lose_push: self.lose_push,
                pushes: 0,
            },
            HostConsumer(consumer),
        )
    }
}

impl<T> MixedTransferProducer<T> for HostProducer<T> {
    fn try_push(&mut self, packet: T) -> Result<(), T> {
        self.pushes += 1;
        if self.lose_push == Some(self.pushes) {
            // A deliberately unqualified queue: it accepts and then loses this packet.
            drop(packet);
            return Ok(());
        }
        let result = self.ring.try_push(packet);
        if result.is_ok() {
            self.peak.observe(self.ring.occupied_len());
        }
        result
    }
}

impl<T> MixedTransferConsumer<T> for HostConsumer<T> {
    fn try_pop(&mut self) -> Option<T> {
        self.0.try_pop()
    }
}

pub(super) type Commands = HostQueue<MixedTransferCommand>;
pub(super) type Results = HostQueue<MixedTransferResult>;
pub(super) type ControlPort =
    MixedTransferControlPort<HostProducer<MixedTransferCommand>, HostConsumer<MixedTransferResult>>;
pub(super) type AudioPort =
    MixedTransferAudioPort<HostConsumer<MixedTransferCommand>, HostProducer<MixedTransferResult>>;

#[test]
fn serial_queue_observers_retain_push_stage_and_raw_reservation_peaks() {
    let mut rig = Rig::new(Setup {
        raw_ring: MixedTransferPlaces::new(32),
        ..Setup::default()
    });
    assert!(rig.callback_observations.is_none());
    rig.prime();
    rig.send_all(
        FIRST,
        &[
            message(100, note_on(60)),
            message(101, note_on(62)),
            frontier(200),
        ],
    );
    rig.send_all(
        SECOND,
        &[
            message(110, note_on(64)),
            message(111, note_on(67)),
            frontier(200),
        ],
    );
    rig.service();
    rig.render(256).expect("onset callbacks");
    rig.collect();
    rig.send_all(
        FIRST,
        &[
            message(400, note_off(60)),
            message(401, note_off(62)),
            frontier(450),
        ],
    );
    rig.send_all(
        SECOND,
        &[
            message(410, note_off(64)),
            message(411, note_off(67)),
            frontier(450),
        ],
    );
    rig.service();
    rig.render(256).expect("release callbacks");
    rig.collect();
    let joined = rig.join();
    joined.assert_each_packet_once();
    assert_eq!(joined.queue_owners.len(), 1);
    assert_eq!(joined.queue_owners[0].commands.get().get(), 4);
    assert_eq!(joined.queue_owners[0].results.get().get(), 4);
    assert_eq!(joined.raw_packet_peak.get().get(), 6);
    // Primed output retains Play plus two startup frontiers until this prefix.
    assert_eq!(joined.raw_completion_peak.get().get(), 9);
    assert_eq!(joined.raw_command_peak.get().get(), 1);
    assert_eq!(joined.raw_action_peak.get().get(), 8);
    for source in [FIRST, SECOND] {
        assert_eq!(joined.source_peaks[source].get(), 3);
        assert_eq!(joined.stage_peaks[source].charged.get(), 4);
        assert_eq!(joined.raw_input_peaks[source].charged.get(), 6);
    }
}
