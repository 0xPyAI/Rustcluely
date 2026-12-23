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
    review_tokens: HashMap<String, String>,
}

struct Active {
    chat: Option<String>,
    stop: watch::Sender<bool>,
    review: Option<oneshot::Sender<bool>>,
    review_token: Option<String>,
}

impl Active {
    fn cancel(&mut self) {
        self.stop.send_replace(true);
        self.review.take();
        self.review_token = None;
    }
}

fn random_review_token() -> String {
    let mut bytes = [0u8; 16];
    let ok = unsafe {
        windows::Win32::Security::Cryptography::BCryptGenRandom(
            None,
            &mut bytes,
            windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    }
    .is_ok();
    if ok {
        return hex_bytes(&bytes);
    }
    // Fallback keeps review tokens unique even if the system RNG call fails.
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{}-{nanos}-{seq}", std::process::id()).as_bytes());
    hex_bytes(&digest[..16])
}

fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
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
            let tokens: Vec<String> = registry
                .active
                .values()
                .filter_map(|a| a.review_token.clone())
                .collect();
            for token in tokens {
                registry.review_tokens.remove(&token);
            }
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
                review_token: None,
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
        let mut registry = self.lock();
        let token = registry.active.get_mut(id).and_then(|job| {
            job.cancel();
            job.review_token.take()
        });
        if let Some(token) = token {
            registry.review_tokens.remove(&token);
        }
    }

    pub fn cancel_chat(&self, chat: &str) {
        self.cancel_matching(|a| a.chat.as_deref() == Some(chat));
    }

    pub fn cancel_answers(&self) {
        self.cancel_matching(|a| a.chat.is_some());
    }

    pub fn cancel_all(&self) {
        self.cancel_matching(|_| true);
    }

    fn cancel_matching(&self, predicate: impl Fn(&Active) -> bool) {
        let mut registry = self.lock();
        let tokens: Vec<String> = registry
            .active
            .values_mut()
            .filter(|a| predicate(a))
            .filter_map(|a| {
                a.cancel();
                a.review_token.take()
            })
            .collect();
        for token in tokens {
            registry.review_tokens.remove(&token);
        }
    }

    /// Only a server-generated review token can approve an image. The job/request id
    /// stored in chat history is never accepted here.
    pub fn decide(&self, review_token: &str, allow: bool) -> Result<(), String> {
        let mut registry = self.lock();
        let job_id = registry
            .review_tokens
            .remove(review_token)
            .ok_or_else(|| "Image review expired.".to_string())?;
        let active = registry
            .active
            .get_mut(&job_id)
            .ok_or_else(|| "Image review expired.".to_string())?;
        active.review_token = None;
        let sender = active
            .review
            .take()
            .ok_or_else(|| "Image review expired.".to_string())?;
        sender
            .send(allow)
            .map_err(|_| "Image review expired.".to_string())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let mut registry = self.work.lock();
        if let Some(mut active) = registry.active.remove(&self.id)
            && let Some(token) = active.review_token.take()
        {
            registry.review_tokens.remove(&token);
        }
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

    /// Registers one pending review and returns its receiver plus an unguessable token.
    pub fn review(&self) -> Result<(oneshot::Receiver<bool>, String), String> {
        let mut registry = self.work.lock();
        self.check()?;
        if let Some(old) = registry
            .active
            .get(&self.id)
            .and_then(|a| a.review_token.clone())
        {
            registry.review_tokens.remove(&old);
        }
        let token = random_review_token();
        let (tx, rx) = oneshot::channel();
        {
            let active = registry.active.get_mut(&self.id).ok_or(STOPPED)?;
            active.review = Some(tx);
            active.review_token = Some(token.clone());
        }
        registry
            .review_tokens
            .insert(token.clone(), self.id.clone());
        Ok((rx, token))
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
        let (first, token_a) = a.review().unwrap();
        let (second, token_b) = b.review().unwrap();
        work.cancel_chat("a");
        assert!(first.await.is_err());
        assert!(work.decide(&token_a, true).is_err());
        assert!(a.check().is_err());
        work.decide(&token_b, false).unwrap();
        assert!(!second.await.unwrap());
        assert!(work.decide(&token_b, true).is_err());
        assert!(b.check().is_ok());
        work.cancel("2");
        assert!(b.check().is_err());
        drop(b);
        assert!(work.begin("2", Some("b")).is_ok());
    }

    #[tokio::test]
    async fn image_approval_requires_review_token_not_job_id_and_is_single_use() {
        let work = Work::default();
        let job = work.begin("job-request-id", Some("chat")).unwrap();
        let (rx, token) = job.review().unwrap();
        assert_ne!(token, "job-request-id");
        // Chat entry/job id from broadcast chat lists cannot approve the review.
        assert!(work.decide("job-request-id", true).is_err());
        assert!(!rx.is_terminated());
        let rx_task = tokio::spawn(rx);
        work.decide(&token, true).unwrap();
        assert!(rx_task.await.unwrap().unwrap());
        assert!(work.decide(&token, false).is_err());

        // Cancelling the job invalidates its outstanding review token too.
        let (rx2, token2) = job.review().unwrap();
        work.cancel_all();
        drop(rx2);
        assert!(work.decide(&token2, true).is_err());
        drop(job);
    }

    #[test]
    fn dropping_job_releases_review_token_and_job_slot() {
        let work = Work::default();
        let token = {
            let job = work.begin("drop-me", Some("chat")).unwrap();
            let (_rx, token) = job.review().unwrap();
            token
        };
        assert!(work.decide(&token, true).is_err());
        assert!(work.begin("drop-me", Some("chat")).is_ok());
    }
}
