use crate::domain::contracts::{JobPhase as Phase, JobSnapshot, PublicError, UInt};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tokio::sync::Notify;

pub(crate) fn error(code: &str, message: &str) -> PublicError {
    PublicError {
        retryable: true,
        ..PublicError::permanent(code, message)
    }
}
fn busy() -> PublicError {
    error("jobBusy", "Já existe uma operação em andamento.")
}
fn cancelled() -> PublicError {
    PublicError::permanent("cancelled", "Operação cancelada.")
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub(crate) struct Registry {
    latest: Mutex<Option<Job>>,
    resetting: AtomicBool,
    exclusive: Arc<AtomicBool>,
}
pub(crate) struct Reset<'a>(&'a Registry);
impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.resetting.store(false, Ordering::Release);
    }
}
pub(crate) struct Lease(Arc<AtomicBool>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
impl Registry {
    // A transferência do job ao processo é indivisível em relação a reset e reserve.
    pub fn lease(&self, launching: Option<&Job>) -> Result<Lease, PublicError> {
        let slot = lock(&self.latest);
        let available = match (slot.as_ref(), launching) {
            (Some(active), Some(job)) => {
                Arc::ptr_eq(&active.0, &job.0) && matches!(job.snapshot().phase, Phase::Committing)
            }
            (Some(active), None) => terminal(&active.snapshot().phase),
            (None, None) => true,
            _ => false,
        };
        if !available
            || self.resetting.load(Ordering::Acquire)
            || self.exclusive.swap(true, Ordering::AcqRel)
        {
            return Err(busy());
        }
        Ok(Lease(self.exclusive.clone()))
    }

    pub fn reset(&self) -> Result<Reset<'_>, PublicError> {
        let slot = lock(&self.latest);
        if self.exclusive.load(Ordering::Acquire) || self.resetting.swap(true, Ordering::AcqRel) {
            return Err(busy());
        }
        if let Some(job) = slot.as_ref() {
            job.cancel()
        }
        Ok(Reset(self))
    }
    pub fn clear(&self) {
        *lock(&self.latest) = None;
    }
    pub fn reserve(
        &self,
        emit: impl Fn(JobSnapshot) + Send + Sync + 'static,
    ) -> Result<Job, PublicError> {
        let mut slot = lock(&self.latest);
        if self.exclusive.load(Ordering::Acquire)
            || self.resetting.load(Ordering::Acquire)
            || slot
                .as_ref()
                .is_some_and(|j| !terminal(&j.snapshot().phase))
        {
            return Err(busy());
        }
        let job = Job(Arc::new(Inner {
            state: Mutex::new(State {
                last: None,
                snapshot: JobSnapshot {
                    job_id: uuid::Uuid::new_v4().into(),
                    phase: Phase::Verifying,
                    stage: None,
                    seq: UInt::ZERO,
                    bytes_done: UInt::ZERO,
                    bytes_total: None,
                    files_done: UInt::ZERO,
                    error: None,
                },
            }),
            cancelled: AtomicBool::new(false),
            wake: Notify::new(),
            emit: Box::new(emit),
        }));
        *slot = Some(job.clone());
        Ok(job)
    }
    pub fn snapshot(&self) -> Option<JobSnapshot> {
        lock(&self.latest).as_ref().map(Job::snapshot)
    }
    pub fn cancel(&self, id: &str) {
        if let Some(job) = lock(&self.latest)
            .as_ref()
            .filter(|j| j.snapshot().job_id.as_str() == id)
        {
            job.cancel()
        }
    }
}
fn terminal(p: &Phase) -> bool {
    matches!(p, Phase::Cancelled | Phase::Completed | Phase::Failed)
}
#[derive(Clone)]
pub(crate) struct Job(Arc<Inner>);
struct Inner {
    state: Mutex<State>,
    cancelled: AtomicBool,
    wake: Notify,
    emit: Box<dyn Fn(JobSnapshot) + Send + Sync>,
}
struct State {
    last: Option<Instant>,
    snapshot: JobSnapshot,
}
impl Job {
    pub fn snapshot(&self) -> JobSnapshot {
        lock(&self.0.state).snapshot.clone()
    }
    pub fn check(&self) -> Result<(), PublicError> {
        if self.0.cancelled.load(Ordering::Acquire) {
            Err(cancelled())
        } else {
            Ok(())
        }
    }
    pub async fn cancelled(&self) {
        let signal = self.0.wake.notified();
        if self.check().is_ok() {
            signal.await
        }
    }
    fn update(&self, change: impl FnOnce(&mut JobSnapshot) -> bool) {
        let mut s = lock(&self.0.state);
        if terminal(&s.snapshot.phase) || !change(&mut s.snapshot) {
            return;
        }
        // A job has bounded duration and byte count (well below 2^32 transitions).
        s.snapshot.seq = ((u64::from(&s.snapshot.seq) as u32).saturating_add(1)).into();
        if !terminal(&s.snapshot.phase)
            && s.last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        s.last = Some(Instant::now());
        let event = s.snapshot.clone();
        drop(s);
        (self.0.emit)(event);
    }
    fn cancel(&self) {
        self.update(|s| {
            if matches!(s.phase, Phase::Committing | Phase::Cancelling) {
                return false;
            }
            self.0.cancelled.store(true, Ordering::Release);
            self.0.wake.notify_waiters();
            s.phase = Phase::Cancelling;
            true
        });
    }
    pub fn stage(&self, stage: crate::domain::contracts::LaunchStage) -> Result<(), PublicError> {
        self.update(|s| {
            if matches!(s.phase, Phase::Cancelling) {
                return false;
            }
            s.stage = Some(stage);
            s.phase = Phase::Verifying;
            s.bytes_done = UInt::ZERO;
            s.bytes_total = None;
            s.files_done = UInt::ZERO;
            true
        });
        self.check()
    }
    pub fn pack_start(&self, total: UInt) {
        self.update(|s| {
            if !matches!(s.phase, Phase::Verifying) {
                return false;
            }
            s.phase = Phase::Downloading;
            s.bytes_total = Some(total);
            true
        });
    }
    pub fn pack_progress(&self, bytes: u64, files: u32) {
        self.update(|s| {
            if !matches!(s.phase, Phase::Downloading) {
                return false;
            }
            let Some(done) = UInt::new(u64::from(&s.bytes_done) + bytes) else {
                return false;
            };
            s.bytes_done = done;
            s.files_done = (u64::from(&s.files_done) as u32 + files).into();
            true
        });
    }
    pub fn downloading(&self, done: u32, total: u32) {
        self.update(|s| {
            if !matches!(s.phase, Phase::Verifying | Phase::Downloading) {
                return false;
            }
            s.phase = Phase::Downloading;
            s.bytes_done = done.into();
            s.bytes_total = Some(total.into());
            true
        });
    }
    pub fn verifying(&self) {
        self.update(|s| {
            if !matches!(s.phase, Phase::Downloading) {
                return false;
            }
            s.phase = Phase::Verifying;
            true
        });
    }
    pub fn commit(&self) -> Result<(), PublicError> {
        let mut result = Err(cancelled());
        self.update(|s| {
            if matches!(s.phase, Phase::Cancelling | Phase::Committing) {
                return false;
            }
            s.phase = Phase::Committing;
            result = Ok(());
            true
        });
        result
    }
    pub fn finish(&self, result: Result<(), PublicError>) {
        self.update(|s| {
            s.phase = if self.check().is_err() {
                Phase::Cancelled
            } else if let Err(mut e) = result {
                e.job_id = Some(s.job_id.clone());
                s.error = Some(e);
                Phase::Failed
            } else {
                Phase::Completed
            };
            true
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn exclusive_cancellation_and_commit() {
        let r = Registry::default();
        let job = r.reserve(|_| {}).unwrap();
        assert!(r.reserve(|_| {}).is_err());
        r.cancel("other");
        job.check().unwrap();
        let id = job.snapshot().job_id;
        r.cancel(id.as_str());
        tokio::time::timeout(Duration::from_secs(1), job.cancelled())
            .await
            .unwrap();
        assert!(job.commit().is_err());
        assert!(r.reserve(|_| {}).is_err());
        job.finish(Err(cancelled()));
        assert!(matches!(job.snapshot().phase, Phase::Cancelled));
        let next = r.reserve(|_| {}).unwrap();
        next.commit().unwrap();
        let reset = r.reset().unwrap();
        next.check().unwrap();
        next.finish(Ok(()));
        assert!(r.reserve(|_| {}).is_err());
        r.clear();
        drop(reset);
        assert!(r.snapshot().is_none());
        assert!(r.reserve(|_| {}).is_ok());
    }
    #[test]
    fn parallel_progress_fits_four_gib() {
        let job = Registry::default().reserve(|_| {}).unwrap();
        job.pack_start(UInt::new(1 << 32).unwrap());
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| job.pack_progress(1 << 29, 1));
            }
        });
        let done = job.snapshot();
        assert_eq!(u64::from(&done.bytes_done), 1 << 32);
        assert_eq!(u64::from(&done.files_done), 8);
    }
    #[test]
    fn terminal_bypasses_throttle() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let job = Registry::default()
            .reserve(move |s| lock(&sink).push(s))
            .unwrap();
        job.downloading(0, 10);
        job.downloading(10, 10);
        job.verifying();
        job.finish(Ok(()));
        let events = lock(&events);
        assert_eq!(events.len(), 2);
        assert_eq!(u64::from(&events[1].seq), 4);
        assert!(matches!(events[1].phase, Phase::Completed));
    }
}

#[test]
fn one_job_transfers_exclusivity_to_game() -> Result<(), PublicError> {
    use crate::domain::contracts::LaunchStage::*;
    let jobs = Registry::default();
    let job = jobs.reserve(|_| {})?;
    for stage in [Java, Pack, Minecraft, Launching] {
        job.stage(stage)?;
        assert!(job.snapshot().bytes_total.is_none());
        job.downloading(1, 2);
        job.commit()?;
    }
    let game = jobs.lease(Some(&job))?;
    job.finish(Ok(()));
    assert!(jobs.reset().is_err() && jobs.reserve(|_| {}).is_err() && jobs.lease(None).is_err());
    drop(game);
    let next = jobs.reserve(|_| {})?;
    next.cancel();
    assert!(next.stage(Java).is_err());
    Ok(())
}
