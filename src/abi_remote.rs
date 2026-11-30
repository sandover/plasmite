//! Remote storage and bounded reads behind the native ABI.
use crate::api::internal::LocalPoolTransport;
use crate::api::{Error, ErrorKind, Feed, FeedReceipt, FrameRef, Pool, RemotePool, TailOutcome};
use crate::core::pool::Durability;
use crate::view::MessageView;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub(crate) enum PoolHandle {
    Local(Box<Pool>),
    Remote(RemotePool),
}

impl From<Pool> for PoolHandle {
    fn from(pool: Pool) -> Self {
        Self::Local(Box::new(pool))
    }
}

impl PoolHandle {
    pub(crate) fn info(&self) -> Result<crate::api::PoolInfo, Error> {
        match self {
            Self::Local(pool) => pool.info(),
            Self::Remote(pool) => pool.info(),
        }
    }

    pub(crate) fn set_description(
        &mut self,
        description: crate::api::PoolDescription,
    ) -> Result<(), Error> {
        match self {
            Self::Local(pool) => pool.set_description(description),
            Self::Remote(pool) => pool.set_description(description),
        }
    }

    pub(crate) fn source(&self) -> Option<&str> {
        match self {
            Self::Local(pool) => pool.source.as_deref(),
            Self::Remote(pool) => pool.source.as_deref(),
        }
    }

    pub(crate) fn append_prepared(
        &mut self,
        bytes: &[u8],
        durability: Durability,
    ) -> Result<FeedReceipt, Error> {
        let sourced;
        let bytes = match self.source() {
            Some(source) => {
                sourced = MessageView::from_feed_bytes(bytes)?.with_source(source)?;
                sourced.bytes()
            }
            None => bytes,
        };
        match self {
            Self::Local(pool) => pool.append_prepared(bytes, durability),
            Self::Remote(pool) => pool.feed_view_receipt(
                &MessageView::from_owned(bytes.to_vec(), 0, 0, 0)?,
                durability,
            ),
        }
    }

    pub(crate) fn feed_lite3(
        &mut self,
        bytes: &[u8],
        feed: Feed,
    ) -> Result<crate::api::MessageEnvelope, Error> {
        match self {
            Self::Local(pool) => pool.feed_lite3(bytes, feed),
            Self::Remote(pool) => {
                let view = MessageView::from_owned(bytes.to_vec(), 0, 0, 0)?;
                let view = pool.publish_view(&view, feed.encoded_durability()?)?;
                crate::api::MessageEnvelope::from_lite3(view.seq, view.time, view.to_lite3()?)
            }
        }
    }

    pub(crate) fn feed_lite3_receipt(
        &mut self,
        bytes: &[u8],
        feed: Feed,
    ) -> Result<FeedReceipt, Error> {
        match self {
            Self::Local(pool) => pool.feed_lite3_receipt(bytes, feed),
            Self::Remote(pool) => {
                let view = MessageView::from_owned(bytes.to_vec(), 0, 0, 0)?;
                pool.feed_view_receipt(&view, feed.encoded_durability()?)
            }
        }
    }

    pub(crate) fn stores_plaintext(&self) -> bool {
        matches!(self, Self::Local(pool) if pool.stores_plaintext())
    }

    pub(crate) fn feed_prepared_json(
        &mut self,
        data: &[u8],
        tags: &[&str],
        durability: Durability,
    ) -> Result<MessageView, Error> {
        match self {
            Self::Local(pool) => pool.feed_prepared_json(data, tags, durability),
            Self::Remote(_) => {
                self.feed_prepared_view(MessageView::from_text_json(data, tags, None)?, durability)
            }
        }
    }

    pub(crate) fn feed_prepared_view(
        &mut self,
        view: MessageView,
        durability: Durability,
    ) -> Result<MessageView, Error> {
        let view = match self.source() {
            Some(source) => view.with_source(source)?,
            None => view,
        };
        match self {
            Self::Local(pool) => pool.feed_prepared_view(view, durability),
            Self::Remote(pool) => pool.publish_view(&view, durability),
        }
    }

    pub(crate) fn feed_view(
        &mut self,
        view: &MessageView,
        feed: Feed,
    ) -> Result<MessageView, Error> {
        match self {
            Self::Local(pool) => pool.feed_view(view, feed),
            Self::Remote(pool) => pool.publish_view(view, feed.encoded_durability()?),
        }
    }
}

// The HTTP decoder can be partway through a frame when a caller's wait expires.
// Keep that read in flight, and resume waiting for its result on the next call.
pub(super) struct RemoteFrames {
    replies: mpsc::Receiver<Result<Option<FrameRef>, Error>>,
    cancel: Arc<AtomicBool>,
    buffered_bytes: Arc<AtomicUsize>,
    worker: std::thread::Thread,
    staged: Option<FrameRef>,
    complete: bool,
    failure: Option<Error>,
}

impl RemoteFrames {
    pub(super) fn start(
        mut reader: crate::api::RemoteRead,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, Error> {
        const READ_AHEAD_BYTES: usize = 4 * 1024 * 1024;
        let (reply, replies) = mpsc::sync_channel(32);
        let buffered_bytes = Arc::new(AtomicUsize::new(0));
        let queued = Arc::clone(&buffered_bytes);
        let cancelled = Arc::clone(&cancel);
        let worker = std::thread::Builder::new()
            .name("plasmite-native-http-reader".into())
            .spawn(move || {
                while !cancelled.load(Ordering::Acquire) {
                    let result = reader.next_text_frame();
                    let finished = !matches!(result, Ok(Some(_)));
                    if let Ok(Some(frame)) = &result {
                        queued.fetch_add(frame.payload.len(), Ordering::AcqRel);
                    }
                    if reply.send(result).is_err() || finished {
                        break;
                    }
                    // Count alone would let a stream queue 32 large messages.
                    while queued.load(Ordering::Acquire) >= READ_AHEAD_BYTES
                        && !cancelled.load(Ordering::Acquire)
                    {
                        std::thread::park();
                    }
                }
            })
            .map_err(|err| {
                Error::new(ErrorKind::Io)
                    .with_message("could not start remote reader")
                    .with_source(err)
            })?;
        Ok(Self {
            replies,
            cancel,
            buffered_bytes,
            worker: worker.thread().clone(),
            staged: None,
            complete: false,
            failure: None,
        })
    }

    pub(super) fn next<T>(
        &mut self,
        wait: Option<Duration>,
        max_bytes: usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        if let Some(error) = self.failure.as_ref() {
            return Err(error.clone());
        }
        if self.cancel.load(Ordering::Acquire) {
            return Ok(TailOutcome::Cancelled);
        }
        if self.complete {
            return Ok(TailOutcome::Finished);
        }
        if self.staged.is_none() {
            let result = match wait {
                Some(wait) => self.replies.recv_timeout(wait),
                None => self
                    .replies
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            self.staged = match result {
                Ok(Ok(Some(frame))) => {
                    self.buffered_bytes
                        .fetch_sub(frame.payload.len(), Ordering::AcqRel);
                    self.worker.unpark();
                    Some(frame)
                }
                Ok(Ok(None)) if self.cancel.load(Ordering::Acquire) => {
                    return Ok(TailOutcome::Cancelled);
                }
                Ok(Ok(None)) => {
                    self.complete = true;
                    return Ok(TailOutcome::Finished);
                }
                Ok(Err(error)) => return Err(self.remember(error)),
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(TailOutcome::WaitExpired),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(self.remember(disconnected()));
                }
            };
        }

        let frame = self.staged.as_ref().expect("received frame");
        if frame.payload.len() > max_bytes {
            return Err(Error::new(ErrorKind::Usage).with_message(format!(
                "next frame needs {} encoded bytes, above batch budget {max_bytes}",
                frame.payload.len()
            )));
        }
        let frame = self.staged.take().expect("received frame");
        match select(frame, &[]) {
            Ok(Some(item)) => Ok(TailOutcome::Item(item)),
            Ok(None) => Err(self.remember(
                Error::new(ErrorKind::Internal)
                    .with_message("remote reader returned a filtered record"),
            )),
            Err(error) => Err(self.remember(error)),
        }
    }

    pub(super) fn next_many(
        &mut self,
        wait: Option<Duration>,
        max_count: usize,
        mut max_bytes: usize,
    ) -> Result<TailOutcome<Vec<MessageView>>, Error> {
        let mut messages = Vec::new();
        let select = |frame: FrameRef, tags: &[String]| {
            let size = frame.payload.len();
            crate::api::select_view(frame, tags).map(|view| view.map(|view| (view, size)))
        };
        let mut wait = wait;
        while messages.len() < max_count && max_bytes != 0 {
            match self.next(wait, max_bytes, select) {
                Ok(TailOutcome::Item((message, size))) => {
                    messages.push(message);
                    max_bytes -= size;
                    wait = Some(Duration::ZERO);
                }
                result if messages.is_empty() => {
                    return match result? {
                        TailOutcome::WaitExpired => Ok(TailOutcome::WaitExpired),
                        TailOutcome::Finished => Ok(TailOutcome::Finished),
                        TailOutcome::Cancelled => Ok(TailOutcome::Cancelled),
                        TailOutcome::Item(_) => unreachable!("handled the first item"),
                    };
                }
                _ => break,
            }
        }
        Ok(TailOutcome::Item(messages))
    }

    fn remember(&mut self, error: Error) -> Error {
        self.failure = Some(error.clone());
        error
    }
}

impl Drop for RemoteFrames {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.worker.unpark();
    }
}

fn disconnected() -> Error {
    Error::new(ErrorKind::Io).with_message("remote reader stopped without an ending")
}
