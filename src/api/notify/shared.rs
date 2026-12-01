//! Share one native write wait across the listeners on an opened pool file.

use super::{NotifyWait, open_for_pool};
use crate::api::{Error, ErrorKind, Pool};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

type Callback = dyn Fn(bool) + Send + Sync;
type Sources = Arc<Mutex<HashMap<String, Source>>>;

struct Source {
    pool: Arc<Pool>,
    listeners: Vec<Weak<Callback>>,
}

/// Keep a callback registered for as long as its caller needs change signals.
pub struct PoolSubscription {
    _callback: Arc<Callback>,
}

#[derive(Clone, Default)]
pub struct SharedPoolWaiters {
    sources: Sources,
}

impl SharedPoolWaiters {
    /// Call `wake(false)` on progress and `wake(true)` if the opened file disappears.
    pub fn subscribe(
        &self,
        pool: &Pool,
        open: impl FnOnce() -> Result<Arc<Pool>, Error>,
        wake: impl Fn(bool) + Send + Sync + 'static,
    ) -> Result<(Arc<Pool>, PoolSubscription), Error> {
        let identity = pool.incarnation()?;
        let callback: Arc<Callback> = Arc::new(wake);
        let listener = Arc::downgrade(&callback);
        let subscription = PoolSubscription {
            _callback: callback,
        };
        if let Some(source) = self
            .sources
            .lock()
            .expect("pool wait sources")
            .get_mut(&identity)
        {
            source.listeners.push(listener);
            return Ok((source.pool.clone(), subscription));
        }

        let observer = open()?;
        if observer.incarnation()? != identity {
            return Err(Error::new(ErrorKind::NotFound).with_message("pool was replaced"));
        }
        // Check progress before registering so the recovery check sees writes
        // that land while we open the native wait handle.
        let newest = observer.bounds()?.newest_seq;
        let notify = open_for_pool(&observer);
        // Opening a pool and taking its bounds can wait for the file lock.
        // Another subscriber may have started this waiter while we did that.
        let mut sources = self.sources.lock().expect("pool wait sources");
        if let Some(source) = sources.get_mut(&identity) {
            source.listeners.push(listener);
            return Ok((source.pool.clone(), subscription));
        }
        let worker_pool = observer.clone();
        let registry = self.sources.clone();
        let worker_identity = identity.clone();
        std::thread::Builder::new()
            .name("plasmite-pool-wait".into())
            .spawn(move || {
                let mut newest = newest;
                let mut notified_hint = None;
                let mut notify = notify;
                loop {
                    {
                        let mut sources = registry.lock().expect("pool wait sources");
                        let source = sources.get_mut(&worker_identity).expect("worker's pool");
                        source.listeners.retain(|wake| wake.strong_count() != 0);
                        if source.listeners.is_empty() {
                            sources.remove(&worker_identity);
                            return;
                        }
                    }
                    let previous_hint = notify
                        .as_ref()
                        .and_then(super::NotifyHandle::observed_progress);
                    let wait = match notify
                        .as_mut()
                        .map(|handle| handle.wait(Duration::from_secs(1)))
                    {
                        Some(wait @ (NotifyWait::Signaled | NotifyWait::TimedOut)) => wait,
                        Some(NotifyWait::Unavailable) | None => {
                            notify = None;
                            std::thread::sleep(Duration::from_millis(50));
                            NotifyWait::Unavailable
                        }
                    };
                    let hint = notify
                        .as_ref()
                        .and_then(super::NotifyHandle::observed_progress);
                    let advanced = wait == NotifyWait::Signaled
                        && previous_hint.is_some()
                        && hint != previous_hint;
                    let mut removed = false;
                    match worker_pool.check_current_path().and_then(|()| {
                        // Readers verify their own position after a wake. A
                        // native hint can wake them without taking their pool
                        // lock. Periodic reads still recover missed hints.
                        if advanced {
                            Ok(None)
                        } else {
                            worker_pool.bounds().map(Some)
                        }
                    }) {
                        Ok(Some(bounds)) => {
                            // Compare the full sequence to the 48-bit hint
                            // without truncating it. A recovered publication
                            // with no corresponding wake still needs a callback.
                            let already_notified = bounds.newest_seq.is_some()
                                && bounds.newest_seq == notified_hint
                                && bounds.newest_seq == hint;
                            let unchanged = newest == bounds.newest_seq;
                            newest = bounds.newest_seq;
                            notified_hint = None;
                            if unchanged || already_notified {
                                continue;
                            }
                        }
                        Ok(None) => notified_hint = hint,
                        Err(error) if error.kind() == ErrorKind::NotFound => removed = true,
                        Err(_) => std::thread::sleep(Duration::from_millis(50)),
                    }
                    let callbacks = {
                        let mut sources = registry.lock().expect("pool wait sources");
                        let callbacks = sources[&worker_identity]
                            .listeners
                            .iter()
                            .filter_map(Weak::upgrade)
                            .collect::<Vec<_>>();
                        if removed {
                            sources.remove(&worker_identity);
                        }
                        callbacks
                    };
                    for wake in callbacks {
                        wake(removed);
                    }
                    if removed {
                        return;
                    }
                }
            })
            .map_err(|err| {
                Error::new(ErrorKind::Io)
                    .with_message("could not start a pool waiter")
                    .with_source(err)
            })?;
        sources.insert(
            identity,
            Source {
                pool: observer.clone(),
                listeners: vec![listener],
            },
        );
        Ok((observer, subscription))
    }

    #[doc(hidden)]
    pub fn pool_count(&self) -> usize {
        self.sources.lock().expect("pool wait sources").len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Feed, PoolOptions};
    use std::sync::mpsc;

    #[test]
    fn quiet_recovery_poll_does_not_repeat_a_progress_callback() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("no-repeat");
        let mut pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let waiters = SharedPoolWaiters::default();
        let (changed, received) = mpsc::channel();
        let (_, _subscription) = waiters
            .subscribe(
                &pool,
                || Pool::open(&path).map(Arc::new),
                move |removed| {
                    let _ = changed.send(removed);
                },
            )
            .unwrap();
        pool.feed(&serde_json::json!({"n": 1}), Feed::new())
            .unwrap();
        assert!(!received.recv_timeout(Duration::from_secs(2)).unwrap());
        assert_eq!(
            received.recv_timeout(Duration::from_millis(1500)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        pool.feed(&serde_json::json!({"n": 2}), Feed::new())
            .unwrap();
        assert!(!received.recv_timeout(Duration::from_secs(2)).unwrap());
    }

    #[test]
    fn shared_waiter_observes_publication_before_hint() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("quiet-publication");
        let pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let waiters = SharedPoolWaiters::default();
        let (changed, received) = mpsc::channel();
        let (observer, _subscription) = waiters
            .subscribe(
                &pool,
                || Pool::open(&path).map(Arc::new),
                move |removed| {
                    let _ = changed.send(removed);
                },
            )
            .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::text_pool::tests::process_interruption_exposes_only_published_plaintext_records"])
            .env("PLASMITE_TEXT_INTERRUPT_TEST_POOL", &path)
            .env("PLASMITE_TEST_INTERRUPT_TEXT_APPEND", "published")
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(93));
        assert!(!received.recv_timeout(Duration::from_secs(4)).unwrap());
        assert_eq!(observer.bounds().unwrap().newest_seq, Some(1));
    }

    #[test]
    fn opening_one_pool_does_not_delay_a_callback_for_another() {
        let directory = tempfile::tempdir().unwrap();
        let first_path = directory.path().join("first.plasmite");
        let second_path = directory.path().join("second.plasmite");
        let first_pool = Pool::create(&first_path, PoolOptions::new(65536)).unwrap();
        let mut second_pool = Pool::create(&second_path, PoolOptions::new(65536)).unwrap();
        let waiters = SharedPoolWaiters::default();
        let (changed, received) = mpsc::channel();
        let (_, _subscription) = waiters
            .subscribe(
                &second_pool,
                || Pool::open(&second_path).map(Arc::new),
                move |_| {
                    let _ = changed.send(());
                },
            )
            .unwrap();
        let (opening, started) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let opener = std::thread::spawn(move || {
            waiters.subscribe(
                &first_pool,
                || {
                    opening.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(5)).unwrap();
                    Pool::open(&first_path).map(Arc::new)
                },
                |_| {},
            )
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        second_pool
            .feed(&serde_json::json!({}), Feed::new())
            .unwrap();
        let result = received.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        opener.join().unwrap().unwrap();
        result.expect("the second pool should notify while the first opens");
    }
}
