use super::*;
use crate::stream::mixed::transfer::{
    MixedTransferArmed, MixedTransferCommand, MixedTransferConsumer, MixedTransferPlaces,
    MixedTransferProducer, MixedTransferQueue, MixedTransferResult,
};
use ringbuf::{
    HeapCons, HeapProd,
    traits::{Consumer, Observer, Producer},
};
struct Queue<T>(Arc<HeapRb<T>>);
struct Sender<T>(HeapProd<T>);
struct Receiver<T>(HeapCons<T>);
impl<T> MixedTransferQueue<T> for Queue<T> {
    type Producer = Sender<T>;
    type Consumer = Receiver<T>;
    fn capacity(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.0.capacity().get())
    }
    fn occupied(&self) -> MixedTransferPlaces {
        MixedTransferPlaces::new(self.0.occupied_len())
    }
    fn split(self) -> (Self::Producer, Self::Consumer) {
        let (p, c) = self.0.split();
        (Sender(p), Receiver(c))
    }
}
impl<T> MixedTransferProducer<T> for Sender<T> {
    fn try_push(&mut self, p: T) -> Result<(), T> {
        self.0.try_push(p)
    }
}
impl<T> MixedTransferConsumer<T> for Receiver<T> {
    fn try_pop(&mut self) -> Option<T> {
        self.0.try_pop()
    }
}
type Rig = MixedTransferArmed<Queue<MixedTransferCommand>, Queue<MixedTransferResult>>;
#[test]
fn initial_transfer_getter_prices_extra_views_and_refuses_after_actual_callback() {
    let (owner, candidate) = fixture(true, true);
    let profile = history_tests::mixed_profile();
    let depth = profile
        .limits()
        .events()
        .queues()
        .performance_ingress_capacity()
        .as_usize()
        .unwrap();
    // Host queue allocations precede measurement and are outside the engine fee.
    let commands = Queue(Arc::new(HeapRb::new(depth)));
    let results = Queue(Arc::new(HeapRb::new(depth)));
    let before = STORAGE
        .add(
            owner.retained_backing_bytes().unwrap(),
            candidate.retained_backing_bytes().unwrap(),
        )
        .unwrap();
    let mut rig = None;
    let measured = crate::tests::render_allocation::measure_allocations(|| {
        rig = Some(
            owner
                .arm_transfer_rehearsal(candidate, &profile, commands, results)
                .unwrap(),
        )
    });
    let mut rig: Rig = rig.unwrap();
    let extras = STORAGE
        .add(
            STORAGE
                .add(
                    scalar_shared_views().unwrap(),
                    embedded_ring_views(depth + 1).unwrap(),
                )
                .unwrap(),
            shared_body::<AtomicUsize>().unwrap(),
        )
        .unwrap();
    assert_eq!(
        i128::from(rig.initial_engine_backing_bytes().unwrap().get()),
        i128::from(before.get()) + i128::from(measured.bytes_current) + i128::from(extras.get())
    );
    assert_eq!(
        Rig::initial_shared_view_backing_bound().unwrap(),
        STORAGE
            .add(
                STORAGE
                    .add(
                        shared_body::<AtomicUsize>().unwrap(),
                        shared_body::<AtomicUsize>().unwrap()
                    )
                    .unwrap(),
                shared_body::<AtomicU64>().unwrap()
            )
            .unwrap()
    );
    let mut samples = [0.0; 64];
    rig.audio
        .render(
            &mut rig.audio_port,
            AudioBlockMut::new(&mut samples, 64, ChannelLayout::Mono).unwrap(),
        )
        .unwrap();
    assert!(rig.initial_engine_backing_bytes().is_err());
}
