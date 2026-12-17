//! WASAPI must never block on speech recognition. Budget by actual audio time
//! per source, and cap packet count even when a driver returns tiny fragments.
use super::traits::{AudioChunk, AudioSourceKind};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

const SOURCE_SAMPLES: usize = 3 * 16_000;
const MIN_PACKET_COST: usize = 100;
type Packet = (AudioChunk, OwnedSemaphorePermit);
type Warning = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct AudioSender {
    queue: mpsc::Sender<Packet>,
    capacity: [Arc<Semaphore>; 2],
    warning: Warning,
}

pub struct AudioReceiver {
    queue: mpsc::Receiver<Packet>,
    warning: Warning,
}

pub fn audio_channel(warning: impl Fn() + Send + Sync + 'static) -> (AudioSender, AudioReceiver) {
    let (tx, rx) = mpsc::channel(2 * SOURCE_SAMPLES / MIN_PACKET_COST);
    let warning: Warning = Arc::new(warning);
    (
        AudioSender {
            queue: tx,
            capacity: std::array::from_fn(|_| Arc::new(Semaphore::new(SOURCE_SAMPLES))),
            warning: warning.clone(),
        },
        AudioReceiver { queue: rx, warning },
    )
}

#[derive(Debug)]
pub enum SendFailure {
    Overloaded,
    Closed,
}

impl AudioSender {
    pub fn send(&self, chunk: AudioChunk) -> Result<(), SendFailure> {
        let index = usize::from(chunk.source == AudioSourceKind::Loopback);
        let samples = chunk
            .samples
            .len()
            .max(MIN_PACKET_COST)
            .min(u32::MAX as usize);
        let Ok(permit) = self.capacity[index]
            .clone()
            .try_acquire_many_owned(samples as u32)
        else {
            (self.warning)();
            return Err(SendFailure::Overloaded);
        };
        self.queue
            .try_send((chunk, permit))
            .map_err(|_| SendFailure::Closed)
    }
}

impl AudioReceiver {
    pub async fn recv(&mut self) -> Option<AudioChunk> {
        self.queue.recv().await.map(|(chunk, _)| chunk)
    }

    pub fn try_recv(&mut self) -> Result<AudioChunk, mpsc::error::TryRecvError> {
        self.queue.try_recv().map(|(chunk, _)| chunk)
    }

    pub fn queued_chunks(&self) -> usize {
        self.queue.len()
    }
    pub fn warn(&self) {
        (self.warning)();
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
}
