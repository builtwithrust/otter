//! Counts work that must not be cut off, so an update can wait for it.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct Jobs(Arc<AtomicUsize>);

/// One running job. It ends when this is dropped, so a cancelled or failed one ends too.
#[derive(Debug)]
#[must_use]
pub struct JobGuard(Arc<AtomicUsize>);

impl Jobs {
    pub fn begin(&self) -> JobGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        JobGuard(self.0.clone())
    }

    pub fn active(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_until_the_last_job_ends() {
        let jobs = Jobs::default();
        assert!(!jobs.active());
        let scan = jobs.begin();
        let ports = jobs.clone().begin();
        drop(scan);
        assert!(jobs.active());
        drop(ports);
        assert!(!jobs.active());
    }
}
