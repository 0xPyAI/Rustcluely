//! A request is registered before capture or file preparation and stays registered
//! until its stream, including failover, is finished. Cancellation survives resume.
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{oneshot, watch};

pub const STOPPED: &str = "Stopped.";
const PAUSED: &str = "Processing is paused. Resume before starting a new action.";

#[derive(Default, Clone)]
pub struct Work(Arc<Mutex<Registry>>);

#[derive(Default)]
struct Registry {
    paused: bool,
    active: HashMap<String, Active>,
}

struct Active {
    chat: Option<String>,
    stop: watch::Sender<bool>,
    review: Option<oneshot::Sender<bool>>,
}

impl Active {
    fn cancel(&mut self) {
        self.stop.send_replace(true);
        self.review.take();
    }
}

pub struct Job {
    work: Work,
    id: String,
    stop: watch::Receiver<bool>,
}

impl Work {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    pub fn ready(&self) -> Result<(), String> {
        if self.paused() {
            Err(PAUSED.into())
        } else {
            Ok(())
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let mut registry = self.lock();
        registry.paused = paused;
        if paused {
            registry.active.values_mut().for_each(Active::cancel);
        }
    }

    pub fn begin(&self, id: &str, chat: Option<&str>) -> Result<Job, String> {
        let mut registry = self.lock();
        if registry.paused {
            return Err(PAUSED.into());
        }
        if id.is_empty() || registry.active.contains_key(id) {
            return Err("Invalid or duplicate request.".into());
        }
        let (stop, rx) = watch::channel(false);
        registry.active.insert(
            id.to_string(),
            Active {
                chat: chat.map(str::to_owned),
                stop,
                review: None,
            },
        );
        Ok(Job {
            work: self.clone(),
            id: id.to_owned(),
            stop: rx,
        })
    }

    pub fn background(&self) -> Result<Job, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        self.begin(
            &format!("@{}", SEQUENCE.fetch_add(1, Ordering::Relaxed)),
            None,
        )
    }

    pub fn cancel(&self, id: &str) {
        if let Some(job) = self.lock().active.get_mut(id) {
            job.cancel();
        }
    }

    pub fn cancel_chat(&self, chat: &str) {
        for active in self
            .lock()
            .active
            .values_mut()
            .filter(|a| a.chat.as_deref() == Some(chat))
        {
            active.cancel();
        }
    }

    pub fn cancel_answers(&self) {
        for active in self.lock().active.values_mut().filter(|a| a.chat.is_some()) {
            active.cancel();
        }
    }

    pub fn cancel_all(&self) {
        self.lock().active.values_mut().for_each(Active::cancel);
    }

    pub fn decide(&self, id: &str, allow: bool) -> Result<(), String> {
        self.lock()
            .active
            .get_mut(id)
            .and_then(|a| a.review.take())
            .ok_or_else(|| "Image review expired.".to_string())?
            .send(allow)
            .map_err(|_| "Image review expired.".to_string())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.work.lock().active.remove(&self.id);
    }
}

impl Job {
    pub fn signal(&self) -> watch::Receiver<bool> {
        self.stop.clone()
    }
    pub fn check(&self) -> Result<(), String> {
        if *self.stop.borrow() {
            Err(STOPPED.to_string())
        } else {
            Ok(())
        }
    }

    pub fn review(&self) -> Result<oneshot::Receiver<bool>, String> {
        let mut registry = self.work.lock();
        self.check()?;
        let active = registry.active.get_mut(&self.id).ok_or(STOPPED)?;
        let (tx, rx) = oneshot::channel();
        active.review = Some(tx);
        Ok(rx)
    }

    /// Dropping a reqwest future also drops a pending body stream. Poll stop first
    /// so that even a ready retry or a late successful response loses the race.
    pub async fn run<T>(
        &self,
        future: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let mut stop = self.stop.clone();
        self.check()?;
        tokio::select! {
            biased;
            _ = stop.changed() => Err(STOPPED.into()),
            result = future => { self.check()?; result }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pause_cancels_pending_work_and_resume_only_accepts_new_requests() {
        let work = Work::default();
        let delayed = work.begin("a", Some("chat")).unwrap();
        let run = delayed.run(async {
            tokio::task::yield_now().await;
            std::future::pending::<Result<(), String>>().await
        });
        let (result, ()) = tokio::join!(run, async {
            work.set_paused(true);
            assert!(work.background().is_err());
            work.set_paused(false);
        });
        assert_eq!(result.unwrap_err(), STOPPED);
        assert!(
            delayed
                .run(async {
                    panic!("retry should never be polled");
                    #[allow(unreachable_code)]
                    Ok(())
                })
                .await
                .is_err()
        );
        assert!(work.background().is_ok());
    }

    #[tokio::test]
    async fn stop_and_delete_close_only_the_intended_reviews() {
        let work = Work::default();
        let a = work.begin("1", Some("a")).unwrap();
        let b = work.begin("2", Some("b")).unwrap();
        assert!(work.begin("1", Some("b")).is_err());
        let first = a.review().unwrap();
        let second = b.review().unwrap();
        work.cancel_chat("a");
        assert!(first.await.is_err());
        assert!(work.decide("1", true).is_err());
        assert!(a.check().is_err());
        work.decide("2", false).unwrap();
        assert!(!second.await.unwrap());
        assert!(work.decide("2", true).is_err());
        assert!(b.check().is_ok());
        work.cancel("2");
        assert!(b.check().is_err());
        drop(b);
        assert!(work.begin("2", Some("b")).is_ok());
    }
}
