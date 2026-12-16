//! Public Rust handles for local and remote pools.
use super::message::FeedReceipt;
use super::message::ReadStart;
use super::{
    Durability, Feed, FeedInput, LocalClient, Pool as CorePool, PoolDescription, PoolInfo,
    PoolOptions, PoolRef, Read, RemoteClient, RemotePool, Since, TailOutcome, TailState, UdpClient,
    UdpFollow, UdpPool, UdpStreamEvent, select_view,
};
use crate::abi_remote::RemoteFrames;
use crate::view::{JsonWriter, MessageView};
use crate::{Error, ErrorKind};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

impl From<&str> for PoolRef {
    fn from(reference: &str) -> Self {
        if reference.contains("://") {
            Self::uri(reference)
        } else if reference.chars().any(std::path::is_separator) {
            Self::path(reference)
        } else {
            Self::name(reference)
        }
    }
}

impl From<String> for PoolRef {
    fn from(reference: String) -> Self {
        Self::from(reference.as_str())
    }
}

impl From<&Path> for PoolRef {
    fn from(path: &Path) -> Self {
        Self::path(path)
    }
}

impl From<PathBuf> for PoolRef {
    fn from(path: PathBuf) -> Self {
        Self::path(path)
    }
}

/// Opens pools in a default or explicit local directory, or by network URL.
#[derive(Clone, Debug, Default)]
pub struct Client {
    local: LocalClient,
}

impl Client {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_pool_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.local = self.local.with_pool_dir(directory);
        self
    }

    pub fn open(&self, reference: impl Into<PoolRef>) -> Result<Pool, Error> {
        Pool::options().open_with(self, reference)
    }

    pub fn create_pool(
        &self,
        reference: impl Into<PoolRef>,
        options: PoolOptions,
    ) -> Result<Pool, Error> {
        let reference = reference.into();
        let storage = match &reference {
            PoolRef::Uri(uri) => {
                reject_udp_management(uri)?;
                let remote = RemoteClient::for_pool_uri(uri)?;
                Storage::Remote(Box::new(remote.create_pool(&reference, options)?))
            }
            _ => Storage::local(self.local.create_pool(&reference, options)?),
        };
        Ok(Pool {
            storage,
            source: None,
        })
    }

    /// List pools in this client's local directory.
    pub fn list_pools(&self) -> Result<Vec<PoolInfo>, Error> {
        self.local.list_pools()
    }

    pub fn delete_pool(&self, reference: impl Into<PoolRef>) -> Result<(), Error> {
        let reference = reference.into();
        if let PoolRef::Uri(uri) = &reference {
            reject_udp_management(uri)?;
            return RemoteClient::for_pool_uri(uri)?.delete_pool(&reference);
        }
        self.local.delete_pool(&reference)
    }
}

fn is_udp(uri: &str) -> bool {
    uri.get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("udp://"))
}

fn reject_udp_management(uri: &str) -> Result<(), Error> {
    if is_udp(uri) {
        Err(usage("UDP does not support pool management"))
    } else {
        Ok(())
    }
}

/// Set create-on-open and the declared source for new messages.
#[derive(Clone, Debug, Default)]
pub struct PoolOpen {
    create: bool,
    source: Option<String>,
}

impl PoolOpen {
    pub fn create(mut self, create: bool) -> Self {
        self.create = create;
        self
    }

    pub fn source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    pub fn open(self, reference: impl Into<PoolRef>) -> Result<Pool, Error> {
        self.open_with(&Client::new(), reference)
    }

    pub fn open_with(self, client: &Client, reference: impl Into<PoolRef>) -> Result<Pool, Error> {
        if let Some(source) = &self.source {
            crate::view::validate_source(source)?;
        }
        let reference = reference.into();
        let storage = match &reference {
            PoolRef::Uri(uri) if is_udp(uri) => {
                if self.create {
                    return Err(usage("UDP cannot create a pool"));
                }
                let (endpoint, name) = UdpClient::parse_pool_url(uri)?;
                Storage::Udp(UdpClient::new(endpoint)?.open_pool(&PoolRef::name(name))?)
            }
            PoolRef::Uri(uri) => {
                let remote = RemoteClient::for_pool_uri(uri)?;
                Storage::Remote(Box::new(remote.open_pool(&reference, self.create)?))
            }
            _ => Storage::local(client.local.open_pool(&reference, self.create)?),
        };
        Ok(Pool {
            storage,
            source: self.source,
        })
    }
}

enum Storage {
    Local(Box<Local>),
    Remote(Box<RemotePool>),
    Udp(UdpPool),
}

impl Storage {
    fn local(pool: CorePool) -> Self {
        Self::Local(Box::new(Local {
            writer: Mutex::new(pool),
            reader: OnceLock::new(),
        }))
    }
}

struct Local {
    writer: Mutex<CorePool>,
    reader: OnceLock<Arc<CorePool>>,
}

impl Local {
    fn writer(&self) -> Result<std::sync::MutexGuard<'_, CorePool>, Error> {
        self.writer
            .lock()
            .map_err(|_| Error::new(ErrorKind::Internal).with_message("pool writer is unavailable"))
    }

    fn reader(&self) -> Result<Arc<CorePool>, Error> {
        if let Some(reader) = self.reader.get() {
            return Ok(Arc::clone(reader));
        }
        let writer = self.writer()?;
        if let Some(reader) = self.reader.get() {
            return Ok(Arc::clone(reader));
        }
        // The writer's original file identity must match the separate mapping.
        let reader = Arc::new(writer.reopen()?);
        let _ = self.reader.set(Arc::clone(&reader));
        Ok(reader)
    }
}

/// One pool handle supports both writing and opening independent readers.
pub struct Pool {
    storage: Storage,
    source: Option<String>,
}

impl Pool {
    /// Open an existing pool with the default client.
    pub fn open(reference: impl Into<PoolRef>) -> Result<Self, Error> {
        Self::options().open(reference)
    }

    /// Configure creation and the declared source before opening a pool.
    pub fn options() -> PoolOpen {
        PoolOpen::default()
    }

    pub fn info(&self) -> Result<PoolInfo, Error> {
        match &self.storage {
            Storage::Local(local) => local.writer()?.info(),
            Storage::Remote(remote) => remote.info(),
            Storage::Udp(_) => Err(usage("UDP does not support pool info")),
        }
    }

    pub fn set_description(&self, description: PoolDescription) -> Result<(), Error> {
        match &self.storage {
            Storage::Local(local) => local.writer()?.set_description(description),
            Storage::Remote(remote) => remote.set_description(description),
            Storage::Udp(_) => Err(usage("UDP does not support pool descriptions")),
        }
    }

    pub fn feed(&self, data: &(impl Serialize + ?Sized)) -> Result<Option<Receipt>, Error> {
        self.writer().feed(data)
    }

    /// Store a batch in one operation and return its ordered receipts.
    pub fn feed_many<T: Serialize>(&self, values: &[T]) -> Result<Vec<Receipt>, Error> {
        self.writer().feed_many(values)
    }

    pub fn feed_json(&self, data: &[u8]) -> Result<Option<Receipt>, Error> {
        self.writer().feed_json(data)
    }

    pub fn forward(&self, message: &Message) -> Result<Option<Receipt>, Error> {
        self.writer().forward(message)
    }

    pub fn writer(&self) -> Writer<'_> {
        Writer {
            pool: self,
            tags: None,
            durability: Durability::Fast,
        }
    }

    pub fn reader(&self) -> ReadOptions<'_> {
        ReadOptions {
            pool: self,
            read: Read::default(),
            conflicting_start: false,
        }
    }

    pub fn fetch(&self) -> Result<Reader, Error> {
        self.reader().fetch()
    }

    pub fn follow(&self) -> Result<Reader, Error> {
        self.reader().follow()
    }
}

/// Retains write options for the next feed or a repeated feed loop.
pub struct Writer<'a> {
    pool: &'a Pool,
    tags: Option<Vec<String>>,
    durability: Durability,
}

impl Writer<'_> {
    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tags = Some(tags.into_iter().map(Into::into).collect());
        self
    }

    pub fn durability(mut self, durability: Durability) -> Self {
        self.durability = durability;
        self
    }

    /// The local and HTTPS paths return the committed sequence and time. UDP returns
    /// None because the socket only confirms submission.
    pub fn feed(&self, data: &(impl Serialize + ?Sized)) -> Result<Option<Receipt>, Error> {
        let tags = self
            .tags
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        if let Storage::Local(local) = &self.pool.storage {
            let body = JsonWriter::encode(data)?
                .finish_receipt_body(&tags, self.pool.source.as_deref())?;
            let receipt = local
                .writer()?
                .append_prepared_text(&body, self.durability)?;
            return Ok(Some(receipt.into()));
        }
        let view = MessageView::encode_text_value(data, &tags, self.pool.source.as_deref())?;
        self.feed_view(view)
    }

    /// Validate every value before publishing the batch.
    pub fn feed_many<T: Serialize>(&self, values: &[T]) -> Result<Vec<Receipt>, Error> {
        if matches!(self.pool.storage, Storage::Udp(_)) {
            return Err(usage("UDP does not support batches"));
        }
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let tags = self
            .tags
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let source = self.pool.source.as_deref();
        let receipts = match &self.pool.storage {
            Storage::Local(local) => {
                let bodies = values
                    .iter()
                    .map(|value| JsonWriter::encode(value)?.finish_receipt_body(&tags, source))
                    .collect::<Result<Vec<_>, Error>>()?;
                local
                    .writer()?
                    .append_prepared_text_batch(&bodies, self.durability)?
            }
            Storage::Remote(remote) => {
                let encoded = values
                    .iter()
                    .map(|value| MessageView::encode_text_value(value, &tags, source))
                    .collect::<Result<Vec<_>, Error>>()?;
                remote.feed_many_views(&encoded, self.durability)?
            }
            Storage::Udp(_) => unreachable!("UDP was rejected before encoding"),
        };
        Ok(receipts.into_iter().map(Receipt::from).collect())
    }

    pub fn feed_json(&self, data: &[u8]) -> Result<Option<Receipt>, Error> {
        let tags = self.tags.as_deref().unwrap_or_default();
        let tags = tags.iter().map(String::as_str).collect::<Vec<_>>();
        if let Storage::Local(local) = &self.pool.storage {
            let body = crate::view::text::checked_json_feed_body(
                data,
                &tags,
                self.pool.source.as_deref(),
            )?;
            let receipt = local
                .writer()?
                .append_prepared_text(&body, self.durability)?;
            return Ok(Some(receipt.into()));
        }
        self.feed_view(MessageView::from_text_json(
            data,
            &tags,
            self.pool.source.as_deref(),
        )?)
    }

    pub fn forward(&self, message: &Message) -> Result<Option<Receipt>, Error> {
        let mut feed = Feed::new().durability(self.durability);
        if let Some(tags) = &self.tags {
            feed = feed.tags(tags.iter().cloned());
        }
        let (view, _) =
            feed.prepare(FeedInput::Message(&message.0), self.pool.source.as_deref())?;
        self.feed_view(view)
    }

    fn feed_view(&self, view: MessageView) -> Result<Option<Receipt>, Error> {
        let receipt = match &self.pool.storage {
            Storage::Local(local) => {
                let message = local.writer()?.feed_prepared_view(view, self.durability)?;
                FeedReceipt {
                    seq: message.seq,
                    time: message.time,
                }
            }
            Storage::Remote(remote) => remote.feed_view_receipt(&view, self.durability)?,
            Storage::Udp(udp) => {
                udp.feed_prepared(&view, self.durability)?;
                return Ok(None);
            }
        };
        Ok(Some(Receipt::from(receipt)))
    }
}

/// The sequence and time a pool assigned to a committed message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub seq: u64,
    pub time: SystemTime,
}

impl Receipt {
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn time(&self) -> SystemTime {
        self.time
    }
}

impl From<FeedReceipt> for Receipt {
    fn from(receipt: FeedReceipt) -> Self {
        Self {
            seq: receipt.seq,
            time: UNIX_EPOCH + Duration::from_nanos(receipt.time),
        }
    }
}

/// Selects retained messages or a live start before a reader opens.
pub struct ReadOptions<'a> {
    pool: &'a Pool,
    read: Read,
    conflicting_start: bool,
}

impl ReadOptions<'_> {
    fn start(mut self, start: ReadStart) -> Self {
        self.conflicting_start |= !matches!(self.read.start, ReadStart::Default);
        self.read.start = start;
        self
    }

    pub fn since(self, sequence: u64) -> Self {
        self.start(ReadStart::Since(Since::Seq(sequence)))
    }

    /// Resume after a sequence already seen by the caller.
    pub fn after(self, sequence: u64) -> Self {
        self.start(ReadStart::After(sequence))
    }

    pub fn since_time(self, time: SystemTime) -> Result<Self, Error> {
        let time = time
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
            .ok_or_else(|| usage("time must fit Unix nanoseconds"))?;
        Ok(self.start(ReadStart::Since(Since::At(time))))
    }

    pub fn since_ago(self, age: Duration) -> Self {
        self.start(ReadStart::Since(Since::Ago(age)))
    }

    pub fn oldest(self) -> Self {
        self.start(ReadStart::Since(Since::Oldest))
    }

    pub fn last(self, count: u64) -> Self {
        self.start(ReadStart::Last(count))
    }

    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.read = self.read.tags(tags);
        self
    }

    pub fn follow(self) -> Result<Reader, Error> {
        self.open(true)
    }

    pub fn fetch(self) -> Result<Reader, Error> {
        self.open(false)
    }

    fn open(self, live: bool) -> Result<Reader, Error> {
        if self.conflicting_start {
            return Err(usage("choose one read start: since, after, or last"));
        }
        let kind = match &self.pool.storage {
            Storage::Local(local) => {
                let pool = local.reader()?;
                pool.check_current_path()?;
                let state = pool.read_state(self.read, live)?;
                ReaderKind::Local(Box::new(LocalRead { pool, state }))
            }
            Storage::Remote(remote) => {
                let cancel = Arc::new(crate::core::notify::CancelSignal::default());
                let selection = self.read.with_cancel_signal(Arc::clone(&cancel));
                let stream = if live {
                    remote.follow(selection)
                } else {
                    remote.fetch(selection)
                }?;
                ReaderKind::Remote(Box::new(RemoteFrames::start(stream, cancel)?))
            }
            Storage::Udp(udp) => ReaderKind::Udp(Box::new(if live {
                udp.follow(self.read)
            } else {
                udp.fetch(self.read)
            }?)),
        };
        Ok(Reader { kind })
    }
}

struct LocalRead {
    pool: Arc<CorePool>,
    state: TailState,
}

enum ReaderKind {
    Local(Box<LocalRead>),
    Remote(Box<RemoteFrames>),
    Udp(Box<UdpFollow>),
    Closed,
}

/// A message, skip notice, or progress notice from a UDP reader.
pub type UdpEvent = UdpStreamEvent<Message>;

/// Reads from a fixed fetch boundary or a live subscription.
pub struct Reader {
    kind: ReaderKind,
}

impl Reader {
    /// Wait for a message. A finished or closed reader returns NotFound.
    pub fn recv(&mut self) -> Result<Message, Error> {
        self.wait(None)?
            .ok_or_else(|| Error::new(ErrorKind::NotFound).with_message("reader is complete"))
    }

    /// Wait for one message, then append the available messages up to max.
    pub fn recv_many(&mut self, buffer: &mut Vec<Message>, max: usize) -> Result<usize, Error> {
        if max == 0 {
            return Ok(0);
        }
        let result = match &mut self.kind {
            ReaderKind::Local(reader) => {
                reader.pool.check_current_path()?;
                reader
                    .state
                    .next_batch_wait(&reader.pool, None, max, usize::MAX, select_view)?
            }
            ReaderKind::Remote(reader) => reader.next_many(None, max, usize::MAX)?,
            ReaderKind::Udp(_) => return Err(usage("UDP does not support batches")),
            ReaderKind::Closed => return Ok(0),
        };
        let TailOutcome::Item(messages) = result else {
            return Ok(0);
        };
        let count = messages.len();
        buffer.extend(
            messages
                .into_iter()
                .map(|view| Message(super::Message::from_view(view))),
        );
        Ok(count)
    }

    /// Wait for a message up to the deadline. A timeout leaves the reader open.
    pub fn recv_timeout(&mut self, timeout: Duration) -> Result<Option<Message>, Error> {
        self.wait(Some(timeout))
    }

    pub fn recv_event(&mut self) -> Result<Option<UdpEvent>, Error> {
        let ReaderKind::Udp(reader) = &mut self.kind else {
            return Err(usage("transport events require a UDP reader"));
        };
        reader.next_event().map(|event| {
            event.map(|event| match event {
                UdpStreamEvent::Frame(message) => UdpStreamEvent::Frame(Message(message)),
                UdpStreamEvent::Skip {
                    first,
                    last,
                    reason,
                } => UdpStreamEvent::Skip {
                    first,
                    last,
                    reason,
                },
                UdpStreamEvent::Progress {
                    start_seq,
                    next_seq,
                    end_seq,
                    terminal,
                } => UdpStreamEvent::Progress {
                    start_seq,
                    next_seq,
                    end_seq,
                    terminal,
                },
            })
        })
    }

    pub fn close(&mut self) {
        self.kind = ReaderKind::Closed;
    }

    fn wait(&mut self, wait: Option<Duration>) -> Result<Option<Message>, Error> {
        let outcome = match &mut self.kind {
            ReaderKind::Local(reader) => {
                reader
                    .state
                    .next_wait_current(&reader.pool, wait, select_view)?
            }
            ReaderKind::Remote(reader) => reader.next(wait, usize::MAX, select_view)?,
            ReaderKind::Udp(reader) => {
                let Some(wait) = wait else {
                    return reader.next_message().map(|result| result.map(Message));
                };
                let started = Instant::now();
                let mut remaining = wait;
                while let Some(event) = reader.next_event_timeout(remaining)? {
                    if let UdpStreamEvent::Frame(message) = event {
                        return Ok(Some(Message(message)));
                    }
                    let Some(unspent) = wait.checked_sub(started.elapsed()) else {
                        break;
                    };
                    remaining = unspent;
                }
                return Ok(None);
            }
            ReaderKind::Closed => return Ok(None),
        };
        match outcome {
            TailOutcome::Item(view) => Ok(Some(Message(super::Message::from_view(view)))),
            _ => Ok(None),
        }
    }
}

impl Iterator for Reader {
    type Item = Result<Message, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.wait(None).transpose()
    }
}

/// Owns a checked stored message after its reader and pool close.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message(super::Message);

impl Message {
    pub fn seq(&self) -> u64 {
        self.0.seq
    }

    pub fn time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_nanos(self.0.time)
    }

    pub fn tags(&self) -> Vec<&str> {
        self.0.tags().expect("checked message metadata")
    }

    pub fn source(&self) -> Option<&str> {
        self.0.source()
    }

    pub fn sender(&self) -> Option<&str> {
        self.0.sender()
    }

    pub fn data<'a, T: Deserialize<'a>>(&'a self) -> Result<T, Error> {
        self.0.decode()
    }

    pub fn json(&self) -> Result<Vec<u8>, Error> {
        self.0.to_json()
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0.to_json().map_err(|_| fmt::Error)?;
        f.write_str(std::str::from_utf8(&bytes).map_err(|_| fmt::Error)?)
    }
}

fn usage(message: &str) -> Error {
    Error::new(ErrorKind::Usage).with_message(message)
}
