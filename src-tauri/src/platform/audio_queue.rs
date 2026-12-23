//! WASAPI must never block on speech recognition. Budget by actual audio time
//! per source, and cap packet count even when a driver returns tiny fragments.
use super::traits::{AudioChunk, AudioSourceKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

const SOURCE_SAMPLES: usize = 3 * 16_000;
const MIN_PACKET_COST: usize = 100;
type Packet = (AudioChunk, OwnedSemaphorePermit);
type Warning = Arc<dyn Fn() + Send + Sync>;
type SampleCounts = Arc<[AtomicUsize; 2]>;

#[derive(Clone)]
pub struct AudioSender {
    queue: mpsc::Sender<Packet>,
    capacity: [Arc<Semaphore>; 2],
    queued_samples: SampleCounts,
    warning: Warning,
}

pub struct AudioReceiver {
    queue: mpsc::Receiver<Packet>,
    queued_samples: SampleCounts,
    warning: Warning,
}

fn source_index(source: AudioSourceKind) -> usize {
    usize::from(source == AudioSourceKind::Loopback)
}

fn subtract_samples(counter: &AtomicUsize, amount: usize) {
    let mut current = counter.load(Ordering::Relaxed);
    while current > 0 {
        match counter.compare_exchange_weak(
            current,
            current.saturating_sub(amount),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }
}

pub fn audio_channel(warning: impl Fn() + Send + Sync + 'static) -> (AudioSender, AudioReceiver) {
    let (tx, rx) = mpsc::channel(2 * SOURCE_SAMPLES / MIN_PACKET_COST);
    let warning: Warning = Arc::new(warning);
    let queued_samples: SampleCounts = Arc::new(std::array::from_fn(|_| AtomicUsize::new(0)));
    (
        AudioSender {
            queue: tx,
            capacity: std::array::from_fn(|_| Arc::new(Semaphore::new(SOURCE_SAMPLES))),
            queued_samples: queued_samples.clone(),
            warning: warning.clone(),
        },
        AudioReceiver {
            queue: rx,
            queued_samples,
            warning,
        },
    )
}

#[derive(Debug)]
pub enum SendFailure {
    Overloaded,
    Closed,
}

impl AudioSender {
    pub fn send(&self, chunk: AudioChunk) -> Result<(), SendFailure> {
        let index = source_index(chunk.source);
        let exact_samples = chunk.samples.len();
        let permit_cost = chunk
            .samples
            .len()
            .max(MIN_PACKET_COST)
            .min(u32::MAX as usize);
        let Ok(permit) = self.capacity[index]
            .clone()
            .try_acquire_many_owned(permit_cost as u32)
        else {
            (self.warning)();
            return Err(SendFailure::Overloaded);
        };
        self.queued_samples[index].fetch_add(exact_samples, Ordering::Relaxed);
        if self.queue.try_send((chunk, permit)).is_err() {
            subtract_samples(&self.queued_samples[index], exact_samples);
            return Err(SendFailure::Closed);
        }
        Ok(())
    }
}

impl AudioReceiver {
    pub async fn recv(&mut self) -> Option<AudioChunk> {
        self.queue.recv().await.map(|(chunk, _permit)| {
            subtract_samples(
                &self.queued_samples[source_index(chunk.source)],
                chunk.samples.len(),
            );
            chunk
        })
    }

    pub fn try_recv(&mut self) -> Result<AudioChunk, mpsc::error::TryRecvError> {
        self.queue.try_recv().map(|(chunk, _permit)| {
            subtract_samples(
                &self.queued_samples[source_index(chunk.source)],
                chunk.samples.len(),
            );
            chunk
        })
    }

    pub fn queued_samples(&self, source: AudioSourceKind) -> usize {
        self.queued_samples[source_index(source)].load(Ordering::Relaxed)
    }

    pub fn queued_chunks(&self) -> usize {
        self.queue.len()
    }
    pub fn warn(&self) {
        (self.warning)();
    }
}

impl Drop for AudioReceiver {
    fn drop(&mut self) {
        // Drain any un-read packets so per-source sample counters also reach zero on drop.
        while let Ok((chunk, _permit)) = self.queue.try_recv() {
            subtract_samples(
                &self.queued_samples[source_index(chunk.source)],
                chunk.samples.len(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn one_source_cannot_consume_the_other_sources_capacity() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let seen = dropped.clone();
        let (tx, mut rx) = audio_channel(move || {
            seen.fetch_add(1, Ordering::Relaxed);
        });
        let mic = AudioChunk {
            source: AudioSourceKind::Microphone,
            sample_rate: 16_000,
            samples: vec![0.0; 160],
        };
        for _ in 0..300 {
            tx.send(mic.clone()).unwrap();
        }
        assert!(tx.send(mic.clone()).is_err());
        tx.send(AudioChunk {
            source: AudioSourceKind::Loopback,
            ..mic.clone()
        })
        .unwrap();
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        rx.recv().await.unwrap();
        tx.send(mic).unwrap();
        assert_eq!(rx.queued_chunks(), 301);
    }

    #[tokio::test]
    async fn queued_samples_tracks_exact_samples_per_source_and_drains_to_zero() {
        let (tx, mut rx) = audio_channel(|| {});
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 0);
        assert_eq!(rx.queued_samples(AudioSourceKind::Loopback), 0);

        let mic_a = AudioChunk {
            source: AudioSourceKind::Microphone,
            sample_rate: 16_000,
            samples: vec![0.25; 160],
        };
        let mic_small = AudioChunk {
            source: AudioSourceKind::Microphone,
            sample_rate: 16_000,
            samples: vec![0.5; 17],
        };
        let loopback = AudioChunk {
            source: AudioSourceKind::Loopback,
            sample_rate: 16_000,
            samples: vec![-0.25; 240],
        };

        tx.send(mic_a.clone()).unwrap();
        tx.send(loopback.clone()).unwrap();
        tx.send(mic_small.clone()).unwrap();

        // Exact sample lengths are counted, not MIN_PACKET_COST permit weights.
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 177);
        assert_eq!(rx.queued_samples(AudioSourceKind::Loopback), 240);
        assert_eq!(rx.queued_chunks(), 3);

        let first = rx.try_recv().expect("queued mic packet");
        assert_eq!(first.samples.len(), 160);
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 17);
        assert_eq!(rx.queued_samples(AudioSourceKind::Loopback), 240);

        assert!(rx.recv().await.is_some());
        assert_eq!(rx.queued_samples(AudioSourceKind::Loopback), 0);
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 17);

        let last = rx.try_recv().expect("last mic packet");
        assert_eq!(last.samples.len(), 17);
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 0);
        assert_eq!(rx.queued_samples(AudioSourceKind::Loopback), 0);
        assert_eq!(rx.queued_chunks(), 0);
        assert!(rx.try_recv().is_err());
        assert_eq!(rx.queued_samples(AudioSourceKind::Microphone), 0);
    }

    #[test]
    fn subtract_samples_saturates_instead_of_underflowing() {
        let counter = AtomicUsize::new(10);
        subtract_samples(&counter, 25);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
    }
}
