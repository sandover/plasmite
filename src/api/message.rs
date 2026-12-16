//! Purpose: Define public message types and append/get/tail helpers for the API.
//! Exports: message envelopes, feed options and readers.
//! Role: Stable message envelope aligned with the CLI contract.
//! Invariants: Message time holds Unix nanoseconds; text uses RFC 3339 UTC.
//! Invariants: Follow streams preserve ordering and avoid unbounded buffering.
#![allow(clippy::result_large_err)]

use crate::api::notify::{NotifyHandle, open_for_pool};
use crate::core::cursor::{Cursor, CursorResult, FrameRef};
use crate::core::error::{Error, ErrorKind};
use crate::core::notify::{NotifyError, WaitOutcome};
use crate::core::pool::{AppendOptions, Durability, Pool, PoolHeader};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Meta {
    pub tags: Vec<String>,
    pub sender: Option<String>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageEnvelope {
    pub seq: u64,
    pub time: u64,
    pub meta: Meta,
    pub data: Value,
}

impl MessageEnvelope {
    /// Format the stored instant for a text envelope.
    pub fn time_rfc3339(&self) -> String {
        format_ts(self.time).expect("u64 Unix nanoseconds fit in RFC 3339")
    }
}

/// An immutable, owned stored message. Data decodes only when requested.
#[derive(Clone)]
pub struct Message {
    view: crate::view::MessageView,
    pub seq: u64,
    pub time: u64,
}

impl Message {
    pub(crate) fn from_view(view: crate::view::MessageView) -> Self {
        Self {
            seq: view.seq,
            time: view.time,
            view,
        }
    }

    /// Decode native byte fields from a complete JSON message's metadata.
    #[doc(hidden)]
    pub fn from_typed_json(
        data: &Value,
        tags: Vec<String>,
        source: Option<String>,
        types: std::collections::BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        crate::view::MessageView::from_typed_json(data, tags, source, types).map(Self::from_view)
    }

    pub fn tags(&self) -> Result<Vec<&str>, Error> {
        self.view.tags()
    }

    pub fn source(&self) -> Option<&str> {
        self.view.source()
    }

    pub fn sender(&self) -> Option<&str> {
        self.view.sender()
    }

    pub fn data(&self) -> Result<&Value, Error> {
        self.view.decoded_data()
    }

    /// Borrow one field from the data object without decoding the rest.
    pub fn field(&self, key: &str) -> Result<Option<crate::view::ValueRef<'_>>, Error> {
        self.view.data().get(key)
    }

    /// Decode directly into a Rust type using the stored fields it requests.
    pub fn decode<'a, T: serde::Deserialize<'a>>(&'a self) -> Result<T, Error> {
        self.view.data().decode()
    }

    pub fn time_rfc3339(&self) -> String {
        format_ts(self.time).expect("u64 Unix nanoseconds fit in RFC 3339")
    }

    /// Export the complete message envelope as UTF-8 JSON.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        self.view.to_json()
    }

    #[doc(hidden)]
    pub fn to_cli_json(&self) -> Result<Vec<u8>, Error> {
        self.view.to_json()
    }
}

impl PartialEq for Message {
    fn eq(&self, other: &Self) -> bool {
        self.seq == other.seq && self.time == other.time && self.view.same_payload(&other.view)
    }
}

impl Eq for Message {}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Message")
            .field("seq", &self.seq)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

pub(super) fn parse_timestamp_ns(time: &str) -> Result<u64, Error> {
    let time = time::OffsetDateTime::parse(time, &time::format_description::well_known::Rfc3339)
        .map_err(|err| {
            Error::new(ErrorKind::Internal)
                .with_message("invalid message time")
                .with_source(err)
        })?;
    u64::try_from(time.unix_timestamp_nanos()).map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("message time is out of range")
            .with_source(err)
    })
}

/// An inclusive read position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Since {
    Oldest,
    Seq(u64),
    At(u64),
    Ago(Duration),
}

impl std::str::FromStr for Since {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let text = text.trim();
        if text == "oldest" {
            return Ok(Self::Oldest);
        }
        if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
            return text.parse().map(Self::Seq).map_err(|err| {
                Error::new(ErrorKind::Usage)
                    .with_message("sequence is out of range")
                    .with_source(err)
            });
        }
        if let Some(nanos) = crate::since::parse_relative_ns(text) {
            return Ok(Self::Ago(Duration::from_nanos(nanos)));
        }
        crate::since::parse_rfc3339_ns(text)
            .map(Self::At)
            .map_err(|err| {
                Error::new(ErrorKind::Usage)
                    .with_message("since requires a sequence, oldest, duration or RFC 3339 time")
                    .with_source(err)
            })
    }
}

#[derive(Clone, Debug)]
pub(super) enum ReadStart {
    Default,
    Since(Since),
    After(u64),
    Last(u64),
}

/// Options shared by follow and fetch. Tags all have to match.
#[derive(Clone, Debug)]
pub struct Read {
    pub(super) start: ReadStart,
    pub(super) tags: Vec<String>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) cancel_signal: Option<Arc<crate::core::notify::CancelSignal>>,
}

impl Read {
    pub fn new() -> Self {
        Self {
            start: ReadStart::Default,
            tags: Vec::new(),
            cancel: None,
            cancel_signal: None,
        }
    }

    pub fn since(position: Since) -> Self {
        Self {
            start: ReadStart::Since(position),
            ..Self::new()
        }
    }

    /// Start after the last sequence the caller has seen. Zero includes sequence one.
    pub fn after(sequence: u64) -> Self {
        Self {
            start: ReadStart::After(sequence),
            ..Self::new()
        }
    }

    pub(super) fn sequence_after(sequence: u64) -> Result<u64, Error> {
        sequence.checked_add(1).ok_or_else(|| {
            Error::new(ErrorKind::Usage)
                .with_message("after has no following sequence")
                .with_seq(sequence)
        })
    }

    pub fn last(count: u64) -> Self {
        Self {
            start: ReadStart::Last(count),
            ..Self::new()
        }
    }

    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn cancel(mut self, flag: Arc<AtomicBool>) -> Self {
        self.cancel = Some(flag);
        self.cancel_signal = None;
        self
    }

    pub(crate) fn with_cancel_signal(
        mut self,
        signal: Arc<crate::core::notify::CancelSignal>,
    ) -> Self {
        self.cancel = Some(signal.flag());
        self.cancel_signal = Some(signal);
        self
    }
}

impl Default for Read {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for storing or forwarding one message.
#[derive(Clone, Debug, Default)]
pub struct Feed {
    tags: Option<Vec<String>>,
    source: Option<String>,
    durability: Durability,
}

impl Feed {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tags = Some(tags.into_iter().map(Into::into).collect());
        self
    }

    pub fn source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    pub fn durability(mut self, durability: Durability) -> Self {
        self.durability = durability;
        self
    }
}

/// A feed either stores data or forwards a complete message.
pub enum FeedInput<'a> {
    Data(&'a Value),
    Json(&'a [u8]),
    Message(&'a Message),
}

impl<'a> From<&'a Value> for FeedInput<'a> {
    fn from(value: &'a Value) -> Self {
        Self::Data(value)
    }
}

impl<'a> From<&'a Message> for FeedInput<'a> {
    fn from(message: &'a Message) -> Self {
        Self::Message(message)
    }
}

impl Feed {
    pub(crate) fn prepare(
        &self,
        input: FeedInput<'_>,
        default_source: Option<&str>,
    ) -> Result<(crate::view::MessageView, Durability), Error> {
        use crate::view::MessageView;
        let tags = self.tags.as_deref().unwrap_or_default();
        let labels = tags.iter().map(String::as_str).collect::<Vec<_>>();
        let source = self.source.as_deref().or(default_source);
        let view = match input {
            FeedInput::Data(data) => MessageView::from_text_value(data, &labels, None, source)?,
            FeedInput::Json(bytes) => MessageView::from_text_json(bytes, &labels, source)?,
            FeedInput::Message(message) => {
                self.encoded_durability()?;
                message.view.for_feed(None)?
            }
        };
        Ok((view, self.durability))
    }

    pub(crate) fn encoded_durability(&self) -> Result<Durability, Error> {
        if self.tags.is_some() {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("tags cannot accompany a forwarded message"));
        }
        Ok(self.durability)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct FeedReceipt {
    pub seq: u64,
    #[serde(with = "receipt_time")]
    pub time: u64,
}

mod receipt_time {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(time: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::format_ts(*time).map_err(serde::ser::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let time = String::deserialize(deserializer)?;
        super::parse_timestamp_ns(&time).map_err(serde::de::Error::custom)
    }
}

impl FeedReceipt {
    pub fn time_rfc3339(&self) -> String {
        format_ts(self.time).expect("u64 Unix nanoseconds fit in RFC 3339")
    }
}

pub struct Follow<'a>(TailReader<'a>);

/// A pull-based stream of independent immutable message snapshots.
///
/// Retaining a message keeps only that message alive after this tail or pool closes.
pub struct ViewFollow<'a>(TailReader<'a>);

pub trait LocalPoolTransport {
    fn feed_json(&mut self, json: &[u8], options: Feed) -> Result<MessageEnvelope, Error>;

    fn feed_view(
        &mut self,
        view: &crate::view::MessageView,
        options: Feed,
    ) -> Result<crate::view::MessageView, Error>;

    fn feed_text_batch(
        &mut self,
        messages: &[crate::view::MessageView],
        durability: Durability,
    ) -> Result<Vec<FeedReceipt>, Error>;

    fn feed_received_batch(
        &mut self,
        messages: &[crate::view::MessageView],
        durability: Durability,
        sender: Option<&str>,
    ) -> Result<Vec<FeedReceipt>, Error>;

    fn feed_received_view(
        &mut self,
        view: &crate::view::MessageView,
        options: Feed,
        sender: Option<&str>,
    ) -> Result<crate::view::MessageView, Error>;

    fn feed_received_data(
        &mut self,
        data: &Value,
        tags: Vec<String>,
        durability: Durability,
        sender: Option<&str>,
        source: Option<&str>,
    ) -> Result<MessageEnvelope, Error>;

    fn follow_view(&self, read: Read) -> Result<ViewFollow<'_>, Error>;

    fn fetch_view(&self, read: Read) -> Result<ViewFollow<'_>, Error>;

    fn continue_fetch_view(&self, read: Read, until: u64) -> Result<ViewFollow<'_>, Error>;
}

impl LocalPoolTransport for Pool {
    fn feed_json(&mut self, json: &[u8], options: Feed) -> Result<MessageEnvelope, Error> {
        super::feed_numbers::check_feed_integers(json)?;
        let data: Value = serde_json::from_slice(json).map_err(|err| {
            Error::new(ErrorKind::Usage)
                .with_message("invalid JSON object")
                .with_source(err)
        })?;
        self.feed_received_data(
            &data,
            options.tags.unwrap_or_default(),
            options.durability,
            None,
            options
                .source
                .as_deref()
                .or(self.source.as_deref())
                .map(str::to_owned)
                .as_deref(),
        )
    }

    fn feed_view(
        &mut self,
        view: &crate::view::MessageView,
        options: Feed,
    ) -> Result<crate::view::MessageView, Error> {
        self.feed_received_view(view, options, None)
    }

    fn feed_text_batch(
        &mut self,
        messages: &[crate::view::MessageView],
        durability: Durability,
    ) -> Result<Vec<FeedReceipt>, Error> {
        let bodies = messages
            .iter()
            .map(|view| {
                view.text_body().ok_or_else(|| {
                    Error::new(ErrorKind::Internal)
                        .with_message("prepared batch entry has no text body")
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        self.append_prepared_text_batch(&bodies, durability)
    }

    fn feed_received_batch(
        &mut self,
        messages: &[crate::view::MessageView],
        durability: Durability,
        sender: Option<&str>,
    ) -> Result<Vec<FeedReceipt>, Error> {
        let prepared = messages
            .iter()
            .map(|message| {
                let view = message.for_feed(sender)?;
                if view.text_body().is_some() {
                    Ok(view)
                } else {
                    view.text_receipt()
                }
            })
            .collect::<Result<Vec<_>, Error>>()?;
        self.feed_text_batch(&prepared, durability)
    }

    fn feed_received_view(
        &mut self,
        view: &crate::view::MessageView,
        options: Feed,
        sender: Option<&str>,
    ) -> Result<crate::view::MessageView, Error> {
        let durability = options.encoded_durability()?;
        let prepared = view.for_feed(sender)?;
        self.feed_prepared_view(prepared, durability)
    }

    fn feed_received_data(
        &mut self,
        data: &Value,
        tags: Vec<String>,
        durability: Durability,
        sender: Option<&str>,
        source: Option<&str>,
    ) -> Result<MessageEnvelope, Error> {
        let labels = tags.iter().map(String::as_str).collect::<Vec<_>>();
        let view = crate::view::MessageView::from_text_value(data, &labels, sender, source)?;
        let view = self.feed_prepared_view(view, durability)?;
        Ok(MessageEnvelope {
            seq: view.seq,
            time: view.time,
            meta: Meta {
                tags,
                sender: view.sender().map(str::to_owned),
                source: view.source().map(str::to_owned),
            },
            data: view.decoded_data()?.clone(),
        })
    }

    fn follow_view(&self, read: Read) -> Result<ViewFollow<'_>, Error> {
        self.open_read(read, true).map(ViewFollow)
    }

    fn fetch_view(&self, read: Read) -> Result<ViewFollow<'_>, Error> {
        self.open_read(read, false).map(ViewFollow)
    }

    fn continue_fetch_view(&self, read: Read, until: u64) -> Result<ViewFollow<'_>, Error> {
        Ok(ViewFollow(TailReader {
            pool: self,
            state: self.read_state_until(read, false, Some(until), false)?,
        }))
    }
}

impl Pool {
    /// Store data or forward a message using a new sequence and wall-clock time.
    pub fn feed<'a>(
        &mut self,
        input: impl Into<FeedInput<'a>>,
        options: Feed,
    ) -> Result<Message, Error> {
        let input = input.into();
        let tags = options.tags.as_deref().unwrap_or_default();
        let tags = tags.iter().map(String::as_str).collect::<Vec<_>>();
        let source = options.source.as_deref().or(self.source.as_deref());
        let (view, durability) = match input {
            FeedInput::Json(data) => (
                crate::view::MessageView::from_text_json(data, &tags, source)?,
                options.durability,
            ),
            FeedInput::Data(data) => (
                crate::view::MessageView::from_text_value(data, &tags, None, source)?,
                options.durability,
            ),
            _ => options.prepare(input, self.source.as_deref())?,
        };
        self.feed_prepared_view(view, durability)
            .map(Message::from_view)
    }

    pub(crate) fn feed_prepared_json(
        &mut self,
        data: &[u8],
        tags: &[&str],
        durability: Durability,
    ) -> Result<crate::view::MessageView, Error> {
        let view = crate::view::MessageView::from_text_json(data, tags, self.source.as_deref())?;
        self.feed_prepared_view(view, durability)
    }

    pub(crate) fn append_prepared_text_batch(
        &mut self,
        bodies: &[impl AsRef<[u8]>],
        durability: Durability,
    ) -> Result<Vec<FeedReceipt>, Error> {
        if bodies.is_empty() {
            return Ok(Vec::new());
        }
        let prepared = bodies
            .iter()
            .map(|body| Ok((body.as_ref(), now_ns()?)))
            .collect::<Result<Vec<_>, Error>>()?;
        let last = self.append_text_records(&prepared, durability)?;
        let first = last - prepared.len() as u64 + 1;
        Ok((first..=last)
            .zip(prepared)
            .map(|(seq, (_, time))| FeedReceipt { seq, time })
            .collect())
    }

    pub(crate) fn feed_prepared_view(
        &mut self,
        view: crate::view::MessageView,
        durability: Durability,
    ) -> Result<crate::view::MessageView, Error> {
        let view = if view.text_body().is_some() {
            view
        } else {
            view.text_receipt()?
        };
        let body = view.text_body().ok_or_else(|| {
            Error::new(ErrorKind::Internal).with_message("plaintext feed has no encoded body")
        })?;
        let FeedReceipt { seq, time } = self.append_prepared_text(body, durability)?;
        Ok(view.with_identity(seq, time, crate::core::cursor::CANONICAL_TEXT))
    }

    pub(crate) fn append_prepared_text(
        &mut self,
        body: &[u8],
        durability: Durability,
    ) -> Result<FeedReceipt, Error> {
        let time = now_ns()?;
        let seq = self.append_stored(body, AppendOptions::new(time, durability))?;
        Ok(FeedReceipt { seq, time })
    }

    /// Try one fast local append. A declined attempt leaves the pool unchanged.
    pub(crate) fn try_append_prepared_text(
        &mut self,
        body: &[u8],
    ) -> Result<Option<FeedReceipt>, Error> {
        let time = now_ns()?;
        self.try_append_stored(body, time)
            .map(|seq| seq.map(|seq| FeedReceipt { seq, time }))
    }

    /// Open a reader on new messages unless the caller explicitly selects history.
    pub fn follow(&self, read: Read) -> Result<Follow<'_>, Error> {
        self.open_read(read, true).map(Follow)
    }

    /// Open a reader whose last possible sequence is fixed when it opens.
    pub fn fetch(&self, read: Read) -> Result<Follow<'_>, Error> {
        self.open_read(read, false).map(Follow)
    }

    fn open_read(&self, read: Read, live: bool) -> Result<TailReader<'_>, Error> {
        Ok(TailReader {
            pool: self,
            state: self.read_state(read, live)?,
        })
    }

    pub(crate) fn read_state(&self, read: Read, live: bool) -> Result<TailState, Error> {
        self.read_state_until(read, live, None, live)
    }

    pub(crate) fn shared_read_state(&self, read: Read, live: bool) -> Result<TailState, Error> {
        self.read_state_until(read, live, None, false)
    }

    fn read_state_until(
        &self,
        read: Read,
        live: bool,
        until: Option<u64>,
        notify: bool,
    ) -> Result<TailState, Error> {
        let mut cursor = Cursor::new();
        let (first, upper) = {
            let lock = self.read_lock()?;
            let (header, last) = self.header_with_last_locked()?;
            let oldest = (header.oldest_seq != 0).then_some(header.oldest_seq);
            let newest = header.newest_seq;
            let next = newest.checked_add(1);
            let earliest = header.earliest();
            if until.is_some_and(|until| until > newest) {
                return Err(Error::new(ErrorKind::Usage)
                    .with_message("invalid fetch continuation boundary"));
            }
            let start = match read.start {
                ReadStart::After(seq) => ReadStart::Since(Since::Seq(Read::sequence_after(seq)?)),
                start => start,
            };
            let first = match start {
                ReadStart::Default if live => next,
                ReadStart::Default | ReadStart::Since(Since::Oldest) => earliest,
                ReadStart::Last(0) => next,
                ReadStart::Last(count) => oldest
                    .map(|oldest| newest.saturating_sub(count - 1).max(oldest))
                    .or(next),
                ReadStart::Since(Since::Seq(seq)) => {
                    if seq == 0 || next.is_some_and(|next| seq > next) {
                        return Err(Error::new(ErrorKind::Usage)
                            .with_message("since must be a positive sequence at or before the next unwritten message")
                            .with_seq(seq));
                    }
                    Some(seq)
                }
                ReadStart::After(_) => unreachable!("after was converted to a sequence"),
                ReadStart::Since(Since::At(time)) => {
                    drop(lock);
                    cursor.seek_time(self, header, time, || Ok(()))?.or(next)
                }
                ReadStart::Since(Since::Ago(duration)) => {
                    let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
                    let time = now_ns()?.saturating_sub(nanos);
                    drop(lock);
                    cursor.seek_time(self, header, time, || Ok(()))?.or(next)
                }
            };
            if let Some(first) = first {
                if let Some(earliest) = earliest
                    && first < earliest
                {
                    return Err(Error::retention_gap(first, earliest));
                }
                if Some(first) == next {
                    cursor.seek_to(header.head_off as usize);
                } else if oldest.is_some_and(|oldest| first > oldest)
                    && matches!(start, ReadStart::Last(_) | ReadStart::Since(Since::Seq(_)))
                {
                    self.seek_index_locked(&mut cursor, header, first, last);
                }
            }
            (first, (!live).then_some(until.unwrap_or(newest)))
        };
        let state = TailState {
            cursor,
            ahead: VecDeque::new(),
            tags: read.tags,
            cancel: read.cancel,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            cancel_signal: None,
            notify: notify.then(|| open_for_pool(self)).flatten(),
            expected_seq: first,
            terminated: first.is_none()
                || upper.zip(first).is_some_and(|(last, first)| first > last),
            upper,
            failure: None,
        };
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(signal) = read.cancel_signal {
            return Ok(state.with_cancel_signal(signal));
        }
        Ok(state)
    }
}

/// A live reader whose caller manages wake-ups and schedules bounded turns.
#[doc(hidden)]
pub struct HostedRead {
    pool: Arc<Pool>,
    state: TailState,
}

impl HostedRead {
    pub fn new(pool: Arc<Pool>, read: Read) -> Result<Self, Error> {
        let state = pool.read_state_until(read, true, None, false)?;
        Ok(Self { pool, state })
    }

    pub fn start_position(pool: &Pool, read: Read) -> Result<Option<u64>, Error> {
        Ok(pool.read_state_until(read, true, None, false)?.expected_seq)
    }

    pub fn restart(&mut self, read: Read) -> Result<(), Error> {
        self.state = self.pool.read_state_until(read, true, None, false)?;
        Ok(())
    }

    pub fn position(&self) -> Option<u64> {
        self.state.expected_seq
    }

    /// Decrement the record budget as the reader examines frames. If the
    /// budget reaches zero before a match, run another turn before waiting
    /// for a write. A waiting result with budget left means the reader
    /// reached the newest record.
    pub fn turn(
        &mut self,
        remaining: &mut usize,
    ) -> Result<ReadStatus<crate::view::MessageView>, Error> {
        self.turn_selected(remaining, select_view)
    }

    pub fn turn_json(&mut self, remaining: &mut usize) -> Result<ReadStatus<Vec<u8>>, Error> {
        self.turn_selected(remaining, select_frame_json)
    }

    pub(crate) fn turn_selected<T>(
        &mut self,
        remaining: &mut usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<ReadStatus<T>, Error> {
        self.pool.check_current_path()?;
        let outcome = self.state.next_wait_using(
            None,
            Some(Duration::ZERO),
            None,
            |cursor, expected, _| {
                let Some(left) = remaining.checked_sub(1) else {
                    return Ok(CursorResult::WouldBlock);
                };
                match cursor.next_snapshot(&self.pool, expected)? {
                    CursorResult::WouldBlock => Ok(CursorResult::WouldBlock),
                    result => {
                        *remaining = left;
                        Ok(result)
                    }
                }
            },
            select,
        )?;
        Ok(match outcome {
            TailOutcome::Item(item) => ReadStatus::Message(item),
            TailOutcome::WaitExpired => ReadStatus::Waiting,
            TailOutcome::Finished => ReadStatus::Complete,
            TailOutcome::Cancelled => ReadStatus::Cancelled,
        })
    }
}

struct TailReader<'a> {
    pool: &'a Pool,
    state: TailState,
}

// Shared policy, independent of whether the adapter borrows or owns its Pool.
pub(crate) struct TailState {
    cursor: Cursor,
    ahead: Ahead,
    tags: Vec<String>,
    cancel: Option<Arc<AtomicBool>>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    cancel_signal: Option<Arc<crate::core::notify::CancelSignal>>,
    notify: Option<NotifyHandle>,
    expected_seq: Option<u64>,
    terminated: bool,
    upper: Option<u64>,
    failure: Option<Box<Error>>,
}

type Ahead = VecDeque<(FrameRef, Cursor)>;

const READ_AHEAD_COUNT: usize = 16;
const READ_AHEAD_BYTES: usize = 64 * 1024;
// Bound checksum, copy and view work on the caller's event loop.
const INLINE_BYTES: usize = 32 * 1024;

fn copy_ahead(
    ahead: &mut Ahead,
    pool: &Pool,
    cursor: &Cursor,
    header: PoolHeader,
    first: &FrameRef,
    last: Option<u64>,
    max_bytes: usize,
) {
    let last = last.unwrap_or(header.newest_seq).min(header.newest_seq);
    let mut bytes = max_bytes.saturating_sub(first.payload.len());
    let mut position = first.seq;
    if position >= last || bytes == 0 {
        return;
    }
    let mut cursor = cursor.clone();
    while position < last && bytes != 0 && ahead.len() + 1 < READ_AHEAD_COUNT {
        position += 1;
        let Ok(Some(frame)) = cursor.next_companion(pool, header, position, bytes) else {
            // Wait until the caller reaches an uncopied record to report failure.
            break;
        };
        bytes -= frame.payload.len();
        ahead.push_back((frame, cursor.clone()));
    }
}

pub(crate) enum TailOutcome<T> {
    Item(T),
    WaitExpired,
    Finished,
    Cancelled,
}

impl<'a> TailReader<'a> {
    fn next<T>(
        &mut self,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<Option<T>, Error> {
        self.state.next(self.pool, select)
    }
}

impl TailState {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub(crate) fn with_cancel_signal(
        mut self,
        signal: Arc<crate::core::notify::CancelSignal>,
    ) -> Self {
        #[cfg(target_os = "macos")]
        if let Some(notify) = &self.notify {
            notify.bind_cancel(&signal);
        }
        self.cancel = Some(signal.flag());
        self.cancel_signal = Some(signal);
        self
    }

    pub(crate) fn next<T>(
        &mut self,
        pool: &Pool,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<Option<T>, Error> {
        match self.next_wait(pool, None, select)? {
            TailOutcome::Item(item) => Ok(Some(item)),
            _ => Ok(None),
        }
    }

    pub(crate) fn next_wait<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        self.next_local_wait(pool, wait, false, select)
    }

    /// An optional local shortcut. The normal read handles scans and retries.
    pub(crate) fn try_next_view(
        &mut self,
        pool: &Pool,
    ) -> Result<TailOutcome<crate::view::MessageView>, Error> {
        if let Some(error) = &self.failure {
            return Err((**error).clone());
        }
        if self.terminated {
            return Ok(TailOutcome::Finished);
        }
        if self.cancelled() {
            return Ok(TailOutcome::Cancelled);
        }
        let Some(expected) = self.expected_seq.filter(|_| self.tags.is_empty()) else {
            return Ok(TailOutcome::WaitExpired);
        };
        if self.upper.is_some_and(|upper| expected > upper) {
            return Ok(TailOutcome::WaitExpired);
        }
        let result = (|| {
            let frame = if let Some((frame, _)) = self.ahead.front() {
                if frame.payload.len() > INLINE_BYTES {
                    return Ok(TailOutcome::WaitExpired);
                }
                let (frame, cursor) = self.ahead.pop_front().expect("checked ahead");
                self.cursor = cursor;
                frame
            } else {
                let Some(_lock) = pool.try_read_lock() else {
                    return Ok(TailOutcome::WaitExpired);
                };
                let header = pool.header_locked()?;
                let Some(frame) =
                    self.cursor
                        .try_next_at_header(pool, header, expected, INLINE_BYTES)?
                else {
                    return Ok(TailOutcome::WaitExpired);
                };
                copy_ahead(
                    &mut self.ahead,
                    pool,
                    &self.cursor,
                    header,
                    &frame,
                    self.upper,
                    INLINE_BYTES,
                );
                frame
            };
            let view = frame.into_view()?;
            self.advance(expected);
            Ok(TailOutcome::Item(view))
        })();
        self.remember_failure(&result);
        result
    }

    pub(crate) fn has_read_ahead(&self) -> bool {
        !self.ahead.is_empty()
    }

    fn advance(&mut self, seq: u64) {
        self.expected_seq = seq.checked_add(1);
        // Sequence space cannot advance after the last u64 value.
        self.terminated = seq == u64::MAX || self.upper == Some(seq);
    }

    pub(super) fn next_wait_current<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        self.next_local_wait(pool, wait, true, select)
    }

    fn next_local_wait<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        check_path: bool,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        let upper = self.upper;
        let unfiltered = self.tags.is_empty();
        // On macOS, immediately taking the shared lock at the end of a burst
        // can stall the next write. The hint only decides whether to yield.
        #[cfg(target_os = "macos")]
        if upper.is_none()
            && wait.is_none()
            && self.ahead.is_empty()
            && let (Some(notify), Some(next)) = (&self.notify, self.expected_seq)
            && notify.caught_up_since_wait(next)
        {
            std::thread::yield_now();
        }
        self.next_wait_using(
            check_path.then_some(pool),
            wait,
            None,
            |cursor, expected, ahead| {
                let _lock = pool.read_lock()?;
                let header = pool.header_locked()?;
                let first = cursor.next_owned_at_header(pool, header, expected)?;
                if unfiltered && let CursorResult::Message(frame) = &first {
                    copy_ahead(ahead, pool, cursor, header, frame, upper, READ_AHEAD_BYTES);
                }
                Ok(first)
            },
            select,
        )
    }

    fn next_wait_using<T>(
        &mut self,
        check_path: Option<&Pool>,
        wait: Option<Duration>,
        max_bytes: Option<usize>,
        acquire: impl FnMut(&mut Cursor, Option<u64>, &mut Ahead) -> Result<CursorResult, Error>,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        if let Some(error) = &self.failure {
            return Err((**error).clone());
        }
        let result = self.poll_cursor(check_path, wait, max_bytes, acquire, select);
        self.remember_failure(&result);
        result
    }

    fn remember_failure<T>(&mut self, result: &Result<T, Error>) {
        // A bad wait or too-small batch budget leaves the reader usable.
        if let Err(error) = result
            && error.kind() != ErrorKind::Usage
        {
            self.failure = Some(Box::new(error.clone()));
        }
    }

    fn poll_cursor<T>(
        &mut self,
        check_path: Option<&Pool>,
        wait: Option<Duration>,
        max_bytes: Option<usize>,
        mut acquire: impl FnMut(&mut Cursor, Option<u64>, &mut Ahead) -> Result<CursorResult, Error>,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        // A poll scans available records but never sleeps. Filters and a
        // requested starting sequence must not conceal an already-ready item.
        let poll_only = wait == Some(Duration::ZERO);
        let wait_deadline = wait
            .map(|duration| {
                Instant::now().checked_add(duration).ok_or_else(|| {
                    Error::new(ErrorKind::Usage).with_message("stream wait is too large")
                })
            })
            .transpose()?;
        if self.terminated {
            return Ok(TailOutcome::Finished);
        }
        let mut polled = false;
        loop {
            if self.cancelled() {
                return Ok(TailOutcome::Cancelled);
            }
            if polled
                && !poll_only
                && wait_deadline.is_some_and(|deadline| Instant::now() >= deadline)
            {
                return Ok(TailOutcome::WaitExpired);
            }
            polled = true;

            let checkpoint = max_bytes.map(|_| self.cursor.clone());
            let acquired = if let Some((frame, _)) = self.ahead.front() {
                let bytes = frame.payload.len();
                if let Some(limit) = max_bytes
                    && bytes > limit
                {
                    return Err(Error::new(ErrorKind::Usage).with_message(format!(
                        "next frame needs {bytes} encoded bytes, above batch budget {limit}"
                    )));
                }
                let (frame, cursor) = self.ahead.pop_front().expect("checked ahead");
                self.cursor = cursor;
                CursorResult::Message(frame)
            } else {
                acquire(&mut self.cursor, self.expected_seq, &mut self.ahead)?
            };
            match acquired {
                CursorResult::Message(frame) => {
                    if self.upper.is_some_and(|upper| frame.seq > upper) {
                        self.terminated = true;
                        return Ok(TailOutcome::Finished);
                    }
                    let seq = frame.seq;
                    if !check_sequence(self.expected_seq, seq)? {
                        continue;
                    }
                    let bytes = frame.payload.len();
                    let item = select(frame, &self.tags)?;
                    if let Some(limit) = max_bytes
                        && bytes > limit
                        && item.is_some()
                    {
                        self.cursor = checkpoint.expect("bounded reads save the cursor");
                        return Err(Error::new(ErrorKind::Usage).with_message(format!(
                            "next frame needs {bytes} encoded bytes, above batch budget {limit}"
                        )));
                    }
                    self.advance(seq);
                    if let Some(item) = item {
                        return Ok(TailOutcome::Item(item));
                    }
                    if self.terminated {
                        return Ok(TailOutcome::Finished);
                    }
                }
                CursorResult::WouldBlock => {
                    if let Some(pool) = check_path {
                        pool.check_current_path()?;
                    }
                    if self.upper.is_some() {
                        self.terminated = true;
                        return Ok(TailOutcome::Finished);
                    }
                    if wait_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        return Ok(TailOutcome::WaitExpired);
                    }
                    let poll_interval = Duration::from_millis(50);
                    if let Some(notify) = &mut self.notify {
                        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                        let wakeable = self.cancel_signal.is_some();
                        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                        let interval =
                            if notify.uses_progress() && (self.cancel.is_none() || wakeable) {
                                crate::core::notify::RECOVERY_CHECK
                            } else {
                                poll_interval
                            };
                        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
                        let interval = poll_interval;
                        let wait_for = wait_interval(wait_deadline, interval);
                        match notify.wait_for_generation(
                            #[cfg(windows)]
                            self.cursor.observed_generation(),
                            wait_for,
                            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                            self.cancel_signal.as_deref(),
                        ) {
                            Ok(WaitOutcome::Signaled) | Ok(WaitOutcome::TimedOut) => continue,
                            Err(NotifyError::Unavailable) => self.notify = None,
                            Err(NotifyError::Io(err)) => {
                                let _ = err.kind();
                            }
                        }
                    }
                    std::thread::sleep(wait_interval(wait_deadline, poll_interval));
                }
                CursorResult::FellBehind => {
                    continue;
                }
            }
        }
    }

    pub(crate) fn next_wait_bounded<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        max_bytes: usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        self.next_wait_bounded_until(pool, wait, max_bytes, None, select)
    }

    fn next_wait_bounded_until<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        max_bytes: usize,
        scan_deadline: Option<Instant>,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<T>, Error> {
        if max_bytes == 0 {
            return Err(Error::new(ErrorKind::Usage).with_message("byte bound must be positive"));
        }
        // A size check at the cursor would reject an oversized record before
        // the selector could discard it. Keep the early check for unfiltered reads.
        let filtered = !self.tags.is_empty();
        self.next_wait_using(
            Some(pool),
            wait,
            Some(max_bytes),
            |cursor, expected, _| {
                if scan_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    return Ok(CursorResult::WouldBlock);
                }
                let _lock = pool.read_lock()?;
                if filtered {
                    cursor.next_owned_locked(pool, expected)
                } else {
                    cursor.next_locked_bounded(pool, max_bytes, expected)
                }
            },
            select,
        )
    }

    /// Return up to the caller's count and byte budgets without waiting for companions.
    pub(crate) fn next_batch_wait<T>(
        &mut self,
        pool: &Pool,
        wait: Option<Duration>,
        max_count: usize,
        max_bytes: usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<TailOutcome<Vec<T>>, Error> {
        if max_count == 0 || max_bytes == 0 {
            return Err(Error::new(ErrorKind::Usage).with_message("batch bounds must be positive"));
        }
        if !self.ahead.is_empty() {
            let remaining = std::cell::Cell::new(max_bytes);
            let select_buffered = |frame: FrameRef, tags: &[String]| {
                let bytes = frame.payload.len();
                let item = select(frame, tags)?;
                if item.is_some() {
                    remaining.set(remaining.get() - bytes);
                }
                Ok(item)
            };
            let first = match self.next_wait_bounded(pool, wait, max_bytes, select_buffered)? {
                TailOutcome::Item(item) => item,
                TailOutcome::WaitExpired => return Ok(TailOutcome::WaitExpired),
                TailOutcome::Finished => return Ok(TailOutcome::Finished),
                TailOutcome::Cancelled => return Ok(TailOutcome::Cancelled),
            };
            let mut items = vec![first];
            while items.len() < max_count
                && self
                    .ahead
                    .front()
                    .is_some_and(|(frame, _)| frame.payload.len() <= remaining.get())
            {
                match self.next_wait_bounded(
                    pool,
                    Some(Duration::ZERO),
                    remaining.get(),
                    select_buffered,
                ) {
                    Ok(TailOutcome::Item(item)) => items.push(item),
                    _ => break,
                }
            }
            return Ok(TailOutcome::Item(items));
        }
        if !self.tags.is_empty() {
            // Filtering happens outside the file lock. Count matching records
            // toward the caller's limit and keep the byte budget for matches.
            let start = Instant::now();
            let finite_wait = wait.filter(|wait| self.upper.is_some() && !wait.is_zero());
            let remaining = std::cell::Cell::new(max_bytes);
            let select = |frame: FrameRef, tags: &[String]| {
                let bytes = frame.payload.len();
                let item = select(frame, tags)?;
                if item.is_some() && bytes <= remaining.get() {
                    remaining.set(remaining.get() - bytes);
                }
                Ok(item)
            };
            let first = match self.next_wait_bounded(pool, wait, max_bytes, select)? {
                TailOutcome::Item(first) => first,
                TailOutcome::WaitExpired => return Ok(TailOutcome::WaitExpired),
                TailOutcome::Finished => return Ok(TailOutcome::Finished),
                TailOutcome::Cancelled => return Ok(TailOutcome::Cancelled),
            };
            let mut items = vec![first];
            // Live batches should return a ready prefix without waiting for
            // another match or scanning an arbitrarily long retained suffix.
            let scan_deadline = self.upper.is_none().then(|| {
                let budget = Duration::from_millis(2);
                let left = wait.filter(|wait| !wait.is_zero()).map_or(budget, |wait| {
                    budget.min(wait.saturating_sub(start.elapsed()))
                });
                Instant::now() + left
            });
            while items.len() < max_count && remaining.get() != 0 {
                let wait = if let Some(budget) = finite_wait {
                    let remaining = budget.saturating_sub(start.elapsed());
                    if remaining.is_zero() {
                        break;
                    }
                    remaining
                } else {
                    Duration::ZERO
                };
                match self.next_wait_bounded_until(
                    pool,
                    Some(wait),
                    remaining.get(),
                    scan_deadline,
                    select,
                ) {
                    Ok(TailOutcome::Item(item)) => items.push(item),
                    _ => break, // A later call reports any saved error.
                }
            }
            return Ok(TailOutcome::Item(items));
        }
        let cancel = self.cancel.clone();
        let upper = self.upper;
        let mut frames = std::collections::VecDeque::new();
        let first = self.next_wait_using(
            Some(pool),
            wait,
            None,
            |cursor, expected, _| {
                // Filtering may reject the first record. Reuse only companions
                // acquired by this explicit call, committing one checkpoint at a time.
                if let Some((frame, checkpoint)) = frames.pop_front() {
                    *cursor = checkpoint;
                    return Ok(CursorResult::Message(frame));
                }
                // One lock covers the first snapshot and all available companions.
                // Conversion never runs inside this lock.
                let _lock = pool.read_lock()?;
                let first = cursor.next_locked_bounded(pool, max_bytes, expected)?;
                if let CursorResult::Message(frame) = &first {
                    if expected.is_some_and(|expected| frame.seq < expected) {
                        return Ok(first);
                    }
                    let mut used = frame.payload.len();
                    let mut ahead = cursor.clone();
                    let header = pool.header_locked()?;
                    while frames.len() + 1 < max_count && used < max_bytes {
                        if cancel
                            .as_ref()
                            .is_some_and(|flag| flag.load(Ordering::Acquire))
                        {
                            break;
                        }
                        match ahead.next_bounded_at_header(pool, header, max_bytes - used, None) {
                            Ok(CursorResult::Message(frame)) => {
                                if upper.is_some_and(|upper| frame.seq > upper) {
                                    break;
                                }
                                used += frame.payload.len();
                                frames.push_back((frame, ahead.clone()));
                            }
                            // Return a valid prefix; the next explicit call sees
                            // this error or retries with a fresh byte budget.
                            Ok(CursorResult::FellBehind | CursorResult::WouldBlock) | Err(_) => {
                                break;
                            }
                        }
                    }
                }
                Ok(first)
            },
            &select,
        )?;
        let first = match first {
            TailOutcome::Item(first) => first,
            TailOutcome::WaitExpired => return Ok(TailOutcome::WaitExpired),
            TailOutcome::Finished => return Ok(TailOutcome::Finished),
            TailOutcome::Cancelled => return Ok(TailOutcome::Cancelled),
        };
        let mut items = vec![first];
        for (frame, checkpoint) in frames {
            if self.terminated || self.cancelled() {
                break;
            }
            let seq = frame.seq;
            let process = match check_sequence(self.expected_seq, seq) {
                Ok(process) => process,
                Err(_) => break,
            };
            let item = if process {
                match select(frame, &self.tags) {
                    Ok(item) => item,
                    Err(_) => break,
                }
            } else {
                None
            };
            self.cursor = checkpoint;
            if process {
                self.expected_seq = seq.checked_add(1);
                self.terminated = seq == u64::MAX || self.upper == Some(seq);
            }
            items.extend(item);
            if self.terminated {
                break;
            }
        }
        Ok(TailOutcome::Item(items))
    }

    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }
}

impl Follow<'_> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[doc(hidden)]
    pub fn with_cli_cancel(mut self, signal: Arc<crate::core::notify::CancelSignal>) -> Self {
        self.0.state = self.0.state.with_cancel_signal(signal);
        self
    }

    #[doc(hidden)]
    pub fn next_cli_json(&mut self, wait: Option<Duration>) -> Result<ReadStatus<Vec<u8>>, Error> {
        match wait {
            Some(wait) => self.0.poll_selected(wait, select_frame_json),
            None => self
                .0
                .next(select_frame_json)
                .map(|message| message.map_or(ReadStatus::Complete, ReadStatus::Message)),
        }
    }

    /// Snapshot a bounded group under one lock and render after releasing it.
    #[doc(hidden)]
    pub fn poll_cli_json_batch(
        &mut self,
        wait: Duration,
        max_count: usize,
        max_bytes: usize,
    ) -> Result<ReadStatus<Vec<Vec<u8>>>, Error> {
        self.0.poll_json_batch(wait, max_count, max_bytes)
    }

    pub fn next_message(&mut self) -> Result<Option<Message>, Error> {
        self.0
            .next(|frame, tags| select_view(frame, tags).map(|view| view.map(Message::from_view)))
    }
}

impl TailReader<'_> {
    fn poll_json_batch(
        &mut self,
        wait: Duration,
        max_count: usize,
        max_bytes: usize,
    ) -> Result<ReadStatus<Vec<Vec<u8>>>, Error> {
        self.poll_batch_selected(wait, max_count, max_bytes, select_frame_json)
    }

    fn poll_batch_selected<T>(
        &mut self,
        wait: Duration,
        max_count: usize,
        max_bytes: usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<ReadStatus<Vec<T>>, Error> {
        Ok(
            match self
                .state
                .next_batch_wait(self.pool, Some(wait), max_count, max_bytes, select)?
            {
                TailOutcome::Item(messages) => ReadStatus::Message(messages),
                TailOutcome::WaitExpired => ReadStatus::Waiting,
                TailOutcome::Finished => ReadStatus::Complete,
                TailOutcome::Cancelled => ReadStatus::Cancelled,
            },
        )
    }

    pub(crate) fn poll_selected<T>(
        &mut self,
        wait: Duration,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<ReadStatus<T>, Error> {
        let result = self.state.next_wait(self.pool, Some(wait), select);
        match result {
            Ok(TailOutcome::Item(frame)) => Ok(ReadStatus::Message(frame)),
            Ok(TailOutcome::WaitExpired) => Ok(ReadStatus::Waiting),
            Ok(TailOutcome::Finished) => Ok(ReadStatus::Complete),
            Ok(TailOutcome::Cancelled) => Ok(ReadStatus::Cancelled),
            Err(err) => Err(err),
        }
    }
}

impl Iterator for Follow<'_> {
    type Item = Result<Message, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_message().transpose()
    }
}

impl ViewFollow<'_> {
    pub fn next_view(&mut self) -> Result<Option<crate::view::MessageView>, Error> {
        self.0.next(select_view)
    }

    #[doc(hidden)]
    pub fn poll_json(&mut self, wait: Duration) -> Result<ReadStatus<Vec<u8>>, Error> {
        self.poll_selected(wait, select_frame_json)
    }

    #[doc(hidden)]
    pub fn poll_json_batch(
        &mut self,
        wait: Duration,
        max_count: usize,
        max_bytes: usize,
    ) -> Result<ReadStatus<Vec<Vec<u8>>>, Error> {
        self.0.poll_json_batch(wait, max_count, max_bytes)
    }

    pub(crate) fn poll_batch_selected<T>(
        &mut self,
        wait: Duration,
        max_count: usize,
        max_bytes: usize,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<ReadStatus<Vec<T>>, Error> {
        self.0
            .poll_batch_selected(wait, max_count, max_bytes, select)
    }

    pub(crate) fn poll_selected<T>(
        &mut self,
        wait: Duration,
        select: impl Fn(FrameRef, &[String]) -> Result<Option<T>, Error>,
    ) -> Result<ReadStatus<T>, Error> {
        self.0.poll_selected(wait, select)
    }

    /// Return the next unexamined sequence and the original end of a finite read.
    #[doc(hidden)]
    pub fn position(&self) -> (Option<u64>, Option<u64>) {
        (self.0.state.expected_seq, self.0.state.upper)
    }
}

impl Iterator for ViewFollow<'_> {
    type Item = Result<crate::view::MessageView, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_view().transpose()
    }
}

#[doc(hidden)]
pub enum ReadStatus<T> {
    Message(T),
    Waiting,
    Complete,
    Cancelled,
}

pub(crate) fn select_view(
    frame: FrameRef,
    tags: &[String],
) -> Result<Option<crate::view::MessageView>, Error> {
    let view = frame.into_view()?;
    Ok(view_matches_tags(&view, tags)?.then_some(view))
}

fn view_matches_tags(view: &crate::view::MessageView, tags: &[String]) -> Result<bool, Error> {
    if tags.is_empty() {
        return Ok(true);
    }
    // Use the checked snapshot's lookup, which honors the last duplicate key.
    let corrupt = || Error::new(ErrorKind::Corrupt).with_message("invalid message tags");
    let labels = view
        .root()
        .get("meta")?
        .ok_or_else(corrupt)?
        .get("tags")?
        .ok_or_else(corrupt)?;
    let labels = labels
        .iter()?
        .map(|item| item?.1.text().ok_or_else(corrupt))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(has_required_tags(&labels, tags))
}

fn check_sequence(expected: Option<u64>, available: u64) -> Result<bool, Error> {
    match expected {
        Some(expected) if available > expected => Err(Error::retention_gap(expected, available)),
        Some(expected) => Ok(available == expected),
        None => Ok(true),
    }
}

fn has_required_tags<T: AsRef<str>>(message_tags: &[T], required_tags: &[String]) -> bool {
    required_tags
        .iter()
        .all(|required| message_tags.iter().any(|tag| tag.as_ref() == required))
}

fn wait_interval(deadline: Option<Instant>, poll_interval: Duration) -> Duration {
    if let Some(deadline) = deadline {
        let now = Instant::now();
        if now >= deadline {
            return Duration::from_millis(0);
        }
        let remaining = deadline - now;
        if remaining < poll_interval {
            remaining
        } else {
            poll_interval
        }
    } else {
        poll_interval
    }
}

#[cfg(test)]
pub(crate) trait PoolApiExt {
    fn append_value<T: serde::Serialize + ?Sized>(
        &mut self,
        data: &T,
        tags: &[&str],
        options: AppendOptions,
    ) -> Result<crate::view::MessageView, Error>;

    fn append_view(
        &mut self,
        view: &crate::view::MessageView,
        options: AppendOptions,
    ) -> Result<crate::view::MessageView, Error>;

    fn get_view(&self, seq: u64) -> Result<crate::view::MessageView, Error>;

    fn append_json(
        &mut self,
        data: &Value,
        tags: &[String],
        options: AppendOptions,
    ) -> Result<MessageEnvelope, Error>;

    fn append_json_now(
        &mut self,
        data: &Value,
        tags: &[String],
        durability: Durability,
    ) -> Result<MessageEnvelope, Error>;

    fn get_message(&self, seq: u64) -> Result<MessageEnvelope, Error>;
}

#[cfg(test)]
impl PoolApiExt for Pool {
    fn append_value<T: serde::Serialize + ?Sized>(
        &mut self,
        data: &T,
        tags: &[&str],
        options: AppendOptions,
    ) -> Result<crate::view::MessageView, Error> {
        let view = crate::view::MessageView::encode(data, tags)?;
        self.append_view(&view, options)
    }

    fn append_view(
        &mut self,
        view: &crate::view::MessageView,
        options: AppendOptions,
    ) -> Result<crate::view::MessageView, Error> {
        let seq = self.append_view_with_options(view, options)?;
        Ok(view.with_identity(
            seq,
            options.timestamp_ns,
            crate::core::cursor::CANONICAL_TEXT,
        ))
    }

    fn get_view(&self, seq: u64) -> Result<crate::view::MessageView, Error> {
        self.get(seq)?.into_view()
    }

    fn append_json(
        &mut self,
        data: &Value,
        tags: &[String],
        options: AppendOptions,
    ) -> Result<MessageEnvelope, Error> {
        let labels = tags.iter().map(String::as_str).collect::<Vec<_>>();
        let seq = self.append_value(data, &labels, options)?.seq;
        Ok(MessageEnvelope {
            seq,
            time: options.timestamp_ns,
            meta: Meta {
                tags: tags.to_vec(),
                sender: None,
                source: None,
            },
            data: data.clone(),
        })
    }

    fn append_json_now(
        &mut self,
        data: &Value,
        tags: &[String],
        durability: Durability,
    ) -> Result<MessageEnvelope, Error> {
        self.append_json(data, tags, AppendOptions::new(now_ns()?, durability))
    }

    fn get_message(&self, seq: u64) -> Result<MessageEnvelope, Error> {
        let view = self.get_view(seq)?;
        Ok(MessageEnvelope {
            seq,
            time: view.time,
            meta: Meta {
                tags: view.tags()?.into_iter().map(str::to_owned).collect(),
                sender: view.sender().map(str::to_owned),
                source: view.source().map(str::to_owned),
            },
            data: view.decoded_data()?.clone(),
        })
    }
}

/// Return a validated copy of the committed JSON line.
#[doc(hidden)]
pub fn message_json_from_frame(frame: &FrameRef) -> Result<Vec<u8>, Error> {
    crate::view::text::text_frame_matches(frame, &[])?;
    Ok(frame.payload.clone())
}

pub(crate) fn select_frame_json(
    frame: FrameRef,
    required: &[String],
) -> Result<Option<Vec<u8>>, Error> {
    let matches = crate::view::text::text_frame_matches(&frame, required)?;
    Ok(matches.then_some(frame.payload))
}

pub(crate) fn now_ns() -> Result<u64, Error> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| {
            Error::new(ErrorKind::Internal)
                .with_message("time went backwards")
                .with_source(err)
        })?;
    u64::try_from(duration.as_nanos()).map_err(|_| {
        Error::new(ErrorKind::Internal).with_message(
            "system clock exceeds the maximum message time of 18446744073709551615 Unix nanoseconds",
        )
    })
}

pub(crate) fn format_ts(timestamp_ns: u64) -> Result<String, Error> {
    let mut bytes = Vec::with_capacity(30);
    write_ts(timestamp_ns, &mut bytes)?;
    Ok(String::from_utf8(bytes).expect("ISO 8601 contains only ASCII"))
}

pub(crate) fn write_ts(timestamp_ns: u64, output: &mut impl std::io::Write) -> Result<(), Error> {
    let ts =
        time::OffsetDateTime::from_unix_timestamp_nanos(timestamp_ns as i128).map_err(|err| {
            Error::new(ErrorKind::Internal)
                .with_message("invalid timestamp")
                .with_source(err)
        })?;
    // The pool always stores UTC with nine fractional digits. Format the
    // integer nanoseconds directly, without a floating-point conversion.
    let (year, month, day) = ts.to_calendar_date();
    let (hour, minute, second, nanos) = ts.to_hms_nano();
    write!(
        output,
        "{year:04}-{:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{nanos:09}Z",
        month as u8,
    )
    .map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("timestamp format failed")
            .with_source(err)
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{LocalPoolTransport, PoolApiExt, Read, ReadStatus, Since, TailOutcome};
    use crate::core::error::ErrorKind;
    use crate::core::pool::{AppendOptions, Durability, Pool, PoolOptions};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use tempfile::tempdir;

    #[cfg(target_os = "macos")]
    #[test]
    fn yield_only_after_catching_up_between_waits() {
        if !crate::core::notify::shared_address_available() {
            return;
        }
        let dir = tempdir().unwrap();
        let mut pool = Pool::create(dir.path().join("burst"), PoolOptions::new(65536)).unwrap();
        let mut notify = super::open_for_pool(&pool).unwrap();
        assert!(!notify.caught_up_since_wait(1));
        pool.append_json(&json!({"n": 1}), &[], AppendOptions::default())
            .unwrap();
        assert!(!notify.caught_up_since_wait(1));
        assert!(notify.caught_up_since_wait(2));
        notify.wait(Duration::ZERO);
        assert!(!notify.caught_up_since_wait(2));
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn follower_parks_after_reading_a_commit_with_a_stale_hint() {
        if !crate::core::notify::shared_address_available() {
            return;
        }
        let dir = tempdir().unwrap();
        let path = dir.path().join("stale-hint.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let mut reader = pool.follow_view(Read::new()).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "core::text_pool::tests::process_interruption_exposes_only_published_plaintext_records",
            ])
            .env("PLASMITE_TEXT_INTERRUPT_TEST_POOL", &path)
            .env("PLASMITE_TEST_INTERRUPT_TEXT_APPEND", "published")
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(93));
        assert_eq!(pool.progress_watch().unwrap().generation(), 0);
        assert_eq!(reader.next_view().unwrap().unwrap().seq, 1);

        let mut scans = 0;
        let outcome = reader
            .0
            .state
            .next_wait_using(
                None,
                Some(Duration::from_millis(50)),
                None,
                |cursor, expected, _| {
                    scans += 1;
                    // Allow occasional spurious wakes, but fail a busy loop at
                    // the read boundary instead of relying on CPU measurements.
                    assert!(scans <= 8, "reader repeatedly woke on an unchanged hint");
                    cursor.next_snapshot(&pool, expected)
                },
                super::select_view,
            )
            .unwrap();
        assert!(matches!(outcome, TailOutcome::WaitExpired));

        let mut writer = Pool::open(&path).unwrap();
        writer
            .feed(&json!({"next": true}), super::Feed::new())
            .unwrap();
        let ReadStatus::Message(message) = reader
            .poll_selected(Duration::from_secs(2), super::select_view)
            .unwrap()
        else {
            panic!("follower missed the next append");
        };
        assert_eq!(message.seq, 2);
    }

    #[test]
    fn time_start_searches_across_chunks_and_a_wrap() {
        let dir = tempdir().unwrap();
        let mut pool = Pool::create(
            dir.path().join("time.plasmite"),
            PoolOptions::new(1024 * 1024),
        )
        .unwrap();
        for seq in 1..=5000 {
            let time = if seq == 4999 { 2 } else { 1 };
            pool.append_json(&json!({}), &[], AppendOptions::new(time, Durability::Fast))
                .unwrap();
        }
        let oldest = pool.bounds().unwrap().oldest_seq.unwrap();
        assert!(oldest > 1 && 4999 - oldest > 1024);
        let messages = pool.fetch(Read::since(Since::At(2))).unwrap();
        let positions = messages
            .map(|message| {
                let message = message.unwrap();
                (message.seq, message.time)
            })
            .collect::<Vec<_>>();
        assert_eq!(positions, [(4999, 2), (5000, 1)]);
    }

    #[test]
    fn v2_time_start_keeps_later_sequences_after_a_clock_step() {
        use super::{Read, ReadStatus, Since, select_view};

        let dir = tempdir().unwrap();
        let path = dir.path().join("clock.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        for time in [10, 30, 20] {
            pool.append_json(
                &json!({"time": time}),
                &[],
                AppendOptions::new(time, Durability::Fast),
            )
            .unwrap();
        }
        let read = Read::since(Since::At(25));
        let messages = pool
            .fetch(read)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|msg| (msg.seq, msg.time))
                .collect::<Vec<_>>(),
            [(2, 30), (3, 20)]
        );

        let reader = Pool::open(&path).unwrap();
        let mut live = reader.follow_view(Read::since(Since::At(100))).unwrap();
        pool.append_json(
            &json!({"live": true}),
            &[],
            AppendOptions::new(21, Durability::Fast),
        )
        .unwrap();
        assert!(matches!(
            live.poll_selected(std::time::Duration::ZERO, select_view).unwrap(),
            ReadStatus::Message(frame) if frame.seq == 4
        ));
    }

    fn batch_pool(path: &std::path::Path) -> Pool {
        let mut pool = Pool::create(path, PoolOptions::new(1024 * 1024)).unwrap();
        for value in 1..=4 {
            pool.append_json_now(&json!({"value": value}), &[], Durability::Fast)
                .unwrap();
        }
        pool
    }

    #[test]
    fn sequence_and_last_starts_work_with_and_without_checkpoints() {
        let dir = tempdir().unwrap();
        for damage_checkpoint in [false, true] {
            let path = dir.path().join("checkpoint.plasmite");
            let mut pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
            for value in 1..=40 {
                pool.append_json_now(&json!({"value": value}), &[], Durability::Fast)
                    .unwrap();
            }
            if damage_checkpoint {
                let header = pool.header();
                drop(pool);
                let mut bytes = std::fs::read(&path).unwrap();
                bytes[header.index_offset as usize..header.ring_offset as usize].fill(b'!');
                std::fs::write(&path, bytes).unwrap();
                pool = Pool::open(&path).unwrap();
            }
            for read in [Read::since(Since::Seq(38)), Read::last(3)] {
                let seqs = pool
                    .fetch(read)
                    .unwrap()
                    .map(|message| message.unwrap().seq)
                    .collect::<Vec<_>>();
                assert_eq!(seqs, [38, 39, 40]);
            }
            drop(pool);
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn follow_selection_uses_one_opening_boundary() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("follow.plasmite");
        let pool = batch_pool(&path);
        let mut writer = Pool::open(&path).unwrap();
        let mut live = pool.follow(Read::new()).unwrap();
        writer
            .append_json_now(&json!({"value": 5}), &[], Durability::Fast)
            .unwrap();
        assert_eq!(live.next_message().unwrap().unwrap().seq, 5);
        let mut finite = pool.fetch(Read::last(2)).unwrap();
        writer
            .append_json_now(&json!({"value": 6}), &[], Durability::Fast)
            .unwrap();
        assert_eq!(
            std::iter::from_fn(|| finite.next_message().transpose())
                .map(|m| m.unwrap().seq)
                .collect::<Vec<_>>(),
            vec![4, 5]
        );
        let all = pool.fetch_view(Read::since(Since::Oldest)).unwrap();
        assert_eq!(
            all.map(|m| m.unwrap().seq).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5, 6]
        );
        let mut empty = pool.fetch(Read::last(0)).unwrap();
        assert!(empty.next_message().unwrap().is_none());
        let mut since = pool.fetch(Read::since(Since::At(u64::MAX))).unwrap();
        assert!(since.next_message().unwrap().is_none());
    }

    #[test]
    fn bounded_fetch_reports_loss_of_its_entire_opening_range() {
        use super::Read;
        let directory = tempdir().unwrap();
        let path = directory.path().join("bounded-gap.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        for _ in 0..3 {
            writer
                .feed(&serde_json::json!({"n": 0}), Default::default())
                .unwrap();
        }
        let pool = Pool::open(&path).unwrap();
        let mut single = pool.read_state(Read::default(), false).unwrap();
        let mut batch = pool.read_state(Read::default(), false).unwrap();
        for _ in 0..40 {
            writer
                .feed(
                    &serde_json::json!({"padding": "x".repeat(1024)}),
                    Default::default(),
                )
                .unwrap();
        }
        let select = |frame: super::FrameRef, _: &[String]| Ok(Some(frame.seq));
        let one = single.next_wait_bounded(&pool, Some(Duration::ZERO), usize::MAX, select);
        let many = batch.next_batch_wait(&pool, Some(Duration::ZERO), 4, usize::MAX, select);
        for error in [one.err().unwrap(), many.err().unwrap()] {
            assert_eq!(error.kind(), ErrorKind::RetentionGap);
            assert_eq!(error.missing(), Some(1));
            assert!(error.next_seq().unwrap() > 3);
        }
    }

    #[test]
    fn filtered_batch_counts_matches_toward_its_limit() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("filtered-batch.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        for number in 1..=7 {
            pool.feed(
                &json!({"n": number}),
                super::Feed::new().tags([if number % 2 == 0 { "keep" } else { "skip" }]),
            )
            .unwrap();
        }
        let mut state = pool.read_state(Read::new().tags(["keep"]), false).unwrap();
        let select = super::select_view;
        let TailOutcome::Item(first) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 2, usize::MAX, select)
            .unwrap()
        else {
            panic!("expected two matching records")
        };
        assert_eq!(
            first.iter().map(|view| view.seq).collect::<Vec<_>>(),
            [2, 4]
        );
        let TailOutcome::Item(second) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 2, usize::MAX, select)
            .unwrap()
        else {
            panic!("expected the remaining match")
        };
        assert_eq!(second.iter().map(|view| view.seq).collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn filtered_live_batch_returns_a_ready_prefix_before_scanning_the_suffix() {
        let directory = tempdir().unwrap();
        let pool = batch_pool(&directory.path().join("batch.plasmite"));
        let mut state = pool
            .read_state(Read::since(Since::Seq(1)).tags(["rare"]), true)
            .unwrap();
        let select = |frame: crate::api::FrameRef, _: &[String]| {
            if frame.seq == 2 {
                std::thread::sleep(Duration::from_millis(20));
                Ok(None)
            } else {
                Ok(Some(frame.seq))
            }
        };
        let TailOutcome::Item(first) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 4, usize::MAX, select)
            .unwrap()
        else {
            panic!("ready prefix");
        };
        assert_eq!(first, [1]);
        assert!(matches!(
            state
                .next_wait(&pool, Some(Duration::ZERO), select)
                .unwrap(),
            TailOutcome::Item(3)
        ));
    }

    #[test]
    fn batch_wait_respects_bytes_and_checkpoints() {
        let directory = tempdir().unwrap();
        let pool = batch_pool(&directory.path().join("batch.plasmite"));
        let size = pool.get_view(1).unwrap().to_json().unwrap().len();
        let mut state = pool.read_state(Read::since(Since::Seq(1)), false).unwrap();
        let select = |frame: crate::api::FrameRef, _: &[String]| Ok(Some(frame.seq));
        let error = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 16, size - 1, select)
            .err()
            .unwrap();
        assert_eq!(error.kind(), ErrorKind::Usage);
        let TailOutcome::Item(first) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 16, size * 2, select)
            .unwrap()
        else {
            panic!("batch")
        };
        assert_eq!(first, vec![1, 2]);
        assert!(matches!(
            state
                .next_wait(&pool, Some(Duration::ZERO), select)
                .unwrap(),
            TailOutcome::Item(3)
        ));
        let TailOutcome::Item(last) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 16, usize::MAX, select)
            .unwrap()
        else {
            panic!("batch")
        };
        assert_eq!(last, vec![4]);
        assert!(matches!(
            state
                .next_wait(&pool, Some(Duration::ZERO), select)
                .unwrap(),
            TailOutcome::Finished
        ));
    }

    #[test]
    fn inline_read_defers_without_advancing_when_pool_is_locked() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("inline.plasmite");
        let pool = batch_pool(&path);
        let mut state = pool.read_state(Read::since(Since::Seq(1)), false).unwrap();

        let snapshot = pool.read_lock().unwrap();
        assert!(matches!(
            state.try_next_view(&pool).unwrap(),
            TailOutcome::WaitExpired
        ));
        drop(snapshot);

        let writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        writer.lock().unwrap();
        assert!(matches!(
            state.try_next_view(&pool).unwrap(),
            TailOutcome::WaitExpired
        ));
        writer.unlock().unwrap();

        let TailOutcome::Item(message) = state.try_next_view(&pool).unwrap() else {
            panic!("first record should still be ready");
        };
        assert_eq!(message.seq, 1);
    }

    #[test]
    fn low_rate_follow_returns_the_only_ready_record_without_waiting_for_companions() {
        let directory = tempdir().unwrap();
        let mut pool =
            Pool::create(directory.path().join("live"), PoolOptions::new(65536)).unwrap();
        let mut reader = pool.read_state(Read::new(), true).unwrap();
        let select = |frame: crate::api::FrameRef, _: &[String]| Ok(Some(frame.seq));
        for expected in 1..=2 {
            pool.append_json(
                &json!({"n": expected}),
                &[],
                AppendOptions::new(1, Durability::Fast),
            )
            .unwrap();
            assert!(matches!(
                reader.next_wait(&pool, Some(Duration::ZERO), select).unwrap(),
                TailOutcome::Item(seq) if seq == expected
            ));
            assert!(reader.ahead.is_empty());
            assert!(matches!(
                reader
                    .next_wait(&pool, Some(Duration::ZERO), select)
                    .unwrap(),
                TailOutcome::WaitExpired
            ));
        }
    }

    #[test]
    fn explicit_batch_can_use_a_copied_prefix_without_crossing_its_budget() {
        let directory = tempdir().unwrap();
        let pool = batch_pool(&directory.path().join("mixed.plasmite"));
        let mut reader = pool.read_state(Read::new(), false).unwrap();
        let select = |frame: crate::api::FrameRef, _: &[String]| Ok(Some(frame.seq));
        assert!(matches!(
            reader.next_wait(&pool, None, select).unwrap(),
            TailOutcome::Item(1)
        ));
        let bytes = reader.ahead[0].0.payload.len();
        assert_eq!(
            reader
                .next_batch_wait(&pool, None, 4, bytes - 1, select)
                .err()
                .unwrap()
                .kind(),
            ErrorKind::Usage
        );
        assert!(matches!(
            reader.next_batch_wait(&pool, None, 4, bytes, select).unwrap(),
            TailOutcome::Item(items) if items == [2]
        ));
        assert!(matches!(
            reader.next_batch_wait(&pool, None, 4, usize::MAX, select).unwrap(),
            TailOutcome::Item(items) if items == [3, 4]
        ));
    }

    #[test]
    fn batch_prefix_leaves_error_record_for_next_call() {
        let directory = tempdir().unwrap();
        let pool = batch_pool(&directory.path().join("batch.plasmite"));
        let mut state = pool.read_state(Read::since(Since::Seq(1)), false).unwrap();
        let select = |frame: crate::api::FrameRef, _: &[String]| {
            if frame.seq == 2 {
                Err(crate::core::error::Error::new(ErrorKind::Corrupt)
                    .with_message("bad second frame"))
            } else {
                Ok(Some(frame.seq))
            }
        };
        let TailOutcome::Item(prefix) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 4, usize::MAX, select)
            .unwrap()
        else {
            panic!("batch")
        };
        assert_eq!(prefix, vec![1]);
        assert_eq!(
            state
                .next_wait(&pool, Some(Duration::ZERO), select)
                .err()
                .unwrap()
                .kind(),
            ErrorKind::Corrupt
        );
        assert_eq!(state.expected_seq, Some(2));
        assert_eq!(
            state
                .next_wait(&pool, Some(Duration::ZERO), select)
                .err()
                .unwrap()
                .kind(),
            ErrorKind::Corrupt
        );
    }

    #[test]
    fn batch_selection_runs_outside_pool_lock() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("batch.plasmite");
        let pool = batch_pool(&path);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let mut state = pool.read_state(Read::since(Since::Seq(1)), false).unwrap();
        let TailOutcome::Item(items) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 4, usize::MAX, |frame, _| {
                file.try_lock()
                    .expect("formatting must release the shared pool lock");
                file.unlock().unwrap();
                Ok(Some(frame.seq))
            })
            .unwrap()
        else {
            panic!("batch")
        };
        assert_eq!(items, vec![1, 2, 3, 4]);
    }

    #[test]
    fn batch_cancellation_stops_available_tail() {
        let directory = tempdir().unwrap();
        let pool = batch_pool(&directory.path().join("batch.plasmite"));
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = pool
            .read_state(Read::since(Since::Seq(1)).cancel(cancel.clone()), false)
            .unwrap();
        let TailOutcome::Item(items) = state
            .next_batch_wait(&pool, Some(Duration::ZERO), 4, usize::MAX, |frame, _| {
                cancel.store(true, Ordering::Release);
                Ok(Some(frame.seq))
            })
            .unwrap()
        else {
            panic!("batch")
        };
        assert_eq!(items, vec![1]);
        assert!(matches!(
            state
                .next_wait(&pool, Some(Duration::ZERO), |frame, _| Ok(Some(frame.seq)))
                .unwrap(),
            TailOutcome::Cancelled
        ));
    }

    #[test]
    fn stored_messages_preserve_nested_data_and_report_malformed_tags() {
        let dir = tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("nested.plasmite"), PoolOptions::new(65536)).unwrap();
        let options = crate::core::pool::AppendOptions::new(123, Durability::Fast);
        let data = json!({"nested": [null, {"x": "α\u{0000}β"}], "large": i64::MAX});
        let tags = vec!["sensor".to_owned(), "north".to_owned()];
        let seq = pool.append_json(&data, &tags, options).unwrap().seq;
        let message = pool.get_message(seq).unwrap();
        assert_eq!(message.time, 123);
        assert_eq!(message.time_rfc3339(), "1970-01-01T00:00:00.000000123Z");
        assert_eq!(message.meta.tags, tags);
        assert_eq!(message.data, data);

        let invalid = br#"{"meta":{"tags":["sensor",7]},"data":{"x":1}}"#;
        let seq = pool.append_stored(invalid, options).unwrap();
        let error = pool.get_message(seq).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Corrupt);
    }

    #[test]
    fn native_feed_preserves_text_message_data() {
        let dir = tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("feed.plasmite"), PoolOptions::new(262144)).unwrap();
        let tags = vec!["room".to_owned(), "温度\0sensor".to_owned()];
        let wide = (0..200)
            .map(|n| (format!("item_{n}"), json!([n, true, null, "温度"])))
            .collect::<serde_json::Map<_, _>>();
        for data in [
            json!({"reading":1,"signed":[i64::MIN,i64::MAX,-0.0,-3.25],"tag":"a\0b"}),
            json!({"values": (0..1000).collect::<Vec<_>>() }),
            json!({"text": "x".repeat(32000), "nested": wide }),
        ] {
            let receipt = pool
                .feed(&data, super::Feed::new().tags(tags.clone()))
                .unwrap();
            let stored = pool.get_message(receipt.seq).unwrap();
            assert_eq!(stored.data, data);
            assert_eq!(stored.meta.tags, tags);
            assert_eq!((receipt.seq, receipt.time), (stored.seq, stored.time));
        }
    }

    #[test]
    fn large_json_messages_and_receipts_match_the_standard_serializer() {
        use super::{format_ts, message_json_from_frame};
        use crate::interface_wire::MessageWire;

        let dir = tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("large.plasmite"), PoolOptions::new(65536)).unwrap();
        let escapes = (0..32)
            .map(|code| char::from(code as u8))
            .collect::<String>();
        for prefix in 0..8 {
            let data = json!({
                "log": format!("{}{}\"\\é🔥\n{}", "x".repeat(prefix), escapes, "y".repeat(4096)),
                "samples": [{"short":"a\nb","number":-0.0}, 0.125, null, true],
            });
            let tags = vec!["line\n💡".to_owned()];
            let seq = pool
                .append_json(&data, &tags, AppendOptions::new(123, Durability::Fast))
                .unwrap()
                .seq;
            let frame = pool.get(seq).unwrap();
            assert!(frame.payload.len() >= 4096);
            let time = format_ts(123).unwrap();
            let expected = serde_json::to_vec(&MessageWire::new(seq, time, &tags, data)).unwrap();
            assert_eq!(message_json_from_frame(&frame).unwrap(), expected);
        }
    }

    #[test]
    fn timestamps_match_the_iso_formatter() {
        use time::format_description::well_known::Iso8601;
        for seconds in [
            0,
            86_399,
            86_400,
            951_782_400,
            1_704_067_200,
            18_446_744_072,
        ] {
            for fraction in [0, 1, 10, 100_000_000, 123_456_789, 999_999_999] {
                let ns = seconds * 1_000_000_000u64 + fraction;
                let ts = time::OffsetDateTime::from_unix_timestamp_nanos(ns.into()).unwrap();
                assert_eq!(
                    super::format_ts(ns).unwrap(),
                    ts.format(&Iso8601::DEFAULT).unwrap()
                );
            }
        }
    }

    #[test]
    fn timestamps_keep_nine_fractional_digits_at_the_storage_boundaries() {
        assert_eq!(
            super::format_ts(0).unwrap(),
            "1970-01-01T00:00:00.000000000Z"
        );
        assert_eq!(
            super::format_ts(u64::MAX).unwrap(),
            "2554-07-21T23:34:33.709551615Z"
        );
    }

    #[test]
    fn json_poll_preserves_wire_bytes_and_checks_filtered_records() {
        use super::{Read, ReadStatus, message_json_from_frame};
        let dir = tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("http.plasmite"), PoolOptions::new(65536)).unwrap();
        let seq = pool
            .append_stored(
                br#"{"meta":{"tags":["keep"]},"data":{"x":"tag-data-probe"}}"#,
                AppendOptions::new(123, Durability::Fast),
            )
            .unwrap();
        let expected = message_json_from_frame(&pool.get(seq).unwrap()).unwrap();
        let mut json = pool.fetch_view(Read::new().tags(["keep"])).unwrap();
        assert!(matches!(
            json.poll_json(Duration::ZERO).unwrap(),
            ReadStatus::Message(bytes) if bytes == expected
        ));
        drop(json);
        let mut corrupt = br#"{"meta":{"tags":["keep"]},"data":{"x":"tag-data-probe"}}"#.to_vec();
        let offset = corrupt
            .windows(14)
            .position(|part| part == b"tag-data-probe")
            .unwrap();
        corrupt[offset] = 0xff;
        pool.append_stored(&corrupt, AppendOptions::new(124, Durability::Fast))
            .unwrap();
        let mut filtered = pool.fetch_view(Read::new().tags(["absent"])).unwrap();
        assert!(matches!(
            filtered.poll_json(Duration::ZERO),
            Err(error) if error.kind() == ErrorKind::Corrupt
        ));
    }

    #[test]
    fn raw_tail_checks_readability_and_tags() {
        let dir = tempfile::tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("raw.plasmite"), PoolOptions::new(65536)).unwrap();
        pool.append_stored(
            br#"{"meta":{"tags":["keep"]},"data":{"nested":[{"text":"original"}]}}"#,
            AppendOptions::new(123, Durability::Fast),
        )
        .unwrap();
        let mut reader = pool.fetch_view(Read::new().tags(["keep"])).unwrap();
        let ReadStatus::Message(line) = reader.poll_json(Duration::ZERO).unwrap() else {
            panic!("expected message")
        };
        let wire: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(wire["seq"], 1);
        assert_eq!(wire["time"], "1970-01-01T00:00:00.000000123Z");
        assert_eq!(wire["data"], json!({"nested": [{"text": "original"}]}));
        drop(reader);
        let corrupt = br#"{"meta":{"tags":[]},"data":{"text":broken}}"#;
        let seq = pool
            .append_stored(corrupt, AppendOptions::new(124, Durability::Fast))
            .unwrap();
        let options = Read::since(Since::Seq(seq)).tags(["never"]);
        assert_eq!(
            pool.fetch_view(options.clone())
                .unwrap()
                .poll_json(Duration::ZERO)
                .err()
                .expect("damaged JSON should fail before filtering")
                .kind(),
            ErrorKind::Corrupt
        );
        assert_eq!(
            pool.fetch(options)
                .unwrap()
                .next_message()
                .unwrap_err()
                .kind(),
            ErrorKind::Corrupt
        );
    }

    #[test]
    fn numeric_receipts_keep_exact_commit_identity_across_writers_and_overwrite() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("identities.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(64 * 1024)).unwrap();
        let mut workers = Vec::new();
        for writer in 0..2_u64 {
            let path = path.clone();
            workers.push(std::thread::spawn(move || {
                let mut pool = Pool::open(path).unwrap();
                let data = json!({"writer": writer, "padding": "x".repeat(4096)});
                let view = crate::view::MessageView::encode(&data, &[]).unwrap();
                (0..32_u64)
                    .map(|i| {
                        let timestamp = u64::MAX - writer * 32 - i;
                        let options = AppendOptions::new(timestamp, Durability::Fast);
                        let seq = if i % 2 == 0 {
                            let receipt = pool.append_json(&data, &[], options).unwrap();
                            assert_eq!(receipt.time, timestamp);
                            receipt.seq
                        } else {
                            pool.append_view_with_options(&view, options).unwrap()
                        };
                        ((seq, timestamp), writer)
                    })
                    .collect::<Vec<_>>()
            }));
        }
        let mut receipts: Vec<_> = workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect();
        receipts.sort_by_key(|((seq, _), _)| *seq);
        let mut overwritten = 0;
        for (index, ((seq, timestamp), writer)) in receipts.into_iter().enumerate() {
            assert_eq!(seq, index as u64 + 1);
            match pool.get_message(seq) {
                Ok(message) => {
                    assert_eq!(message.time, timestamp);
                    assert_eq!(message.data["writer"], writer);
                }
                Err(error) => {
                    assert_eq!(error.kind(), ErrorKind::NotFound);
                    overwritten += 1;
                }
            }
        }
        assert!(overwritten > 0);
    }

    #[test]
    fn receipt_keeps_input_and_exact_identity_after_overwrite() {
        let dir = tempdir().expect("tempdir");
        let mut pool = Pool::create(
            dir.path().join("receipt.plasmite"),
            PoolOptions::new(64 * 1024),
        )
        .expect("create");
        let tags = vec!["original".to_string()];
        let data = json!({"text": "x".repeat(4096)});
        let receipt = pool
            .append_json(
                &data,
                &tags,
                crate::core::pool::AppendOptions::new(123, Durability::Fast),
            )
            .expect("append with receipt");
        assert_eq!(receipt.seq, 1);
        assert_eq!(receipt.time, 123);
        assert_eq!(pool.get_message(1).unwrap().data, data);
        for _ in 0..32 {
            pool.append_json_now(&data, &[], Durability::Fast)
                .expect("overwrite");
        }
        assert_eq!(
            pool.get_message(1).expect_err("overwritten").kind(),
            ErrorKind::NotFound
        );
        assert_eq!(receipt.meta.tags, tags);
        assert_eq!(receipt.data, data);
    }

    #[test]
    fn append_get_and_follow_keep_the_same_json_data() {
        let dir = tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("pool.plasmite"), PoolOptions::new(65536)).unwrap();
        let receipt = pool
            .feed_json(br#"{"x":1}"#, super::Feed::new().tags(["tag"]))
            .unwrap();

        let frame = pool.get(receipt.seq).unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&frame.payload).unwrap();
        assert_eq!(stored["data"], json!({"x": 1}));
        let mut tail = pool
            .fetch_view(Read::since(Since::Seq(receipt.seq)))
            .unwrap();
        let message = tail.next_view().unwrap().unwrap();
        assert_eq!(message.seq, receipt.seq);
        assert_eq!(message.to_json().unwrap(), frame.payload);
    }

    #[test]
    fn tails_keep_independent_positions_with_shared_notifications() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("shared-wakeup.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let first = Pool::open(&path).unwrap();
        let second = Pool::open(&path).unwrap();
        let mut first_tail = first.follow(Read::new()).unwrap();
        let mut second_tail = second.follow(Read::new()).unwrap();
        let ready = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            let one = scope.spawn(|| {
                ready.wait();
                first_tail.next_message().unwrap().unwrap()
            });
            let two = scope.spawn(|| {
                ready.wait();
                second_tail.next_message().unwrap().unwrap()
            });
            ready.wait();
            let receipt = writer
                .append_json_now(&json!({"n": 1}), &[], Durability::Fast)
                .unwrap();
            for message in [one.join().unwrap(), two.join().unwrap()] {
                assert_eq!(message.seq, receipt.seq);
                assert_eq!(message.time, receipt.time);
                assert_eq!(message.data().unwrap(), &receipt.data);
            }
        });
    }

    #[test]
    fn tails_read_new_messages_with_notifications_disabled() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let reader = Pool::open(&path).expect("open reader");

        let mut json = reader.follow(Read::new()).unwrap();
        json.0.state.notify = None;
        let mut views = reader.follow_view(Read::new()).unwrap();
        views.0.state.notify = None;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                writer
                    .append_json_now(&json!({"n": 1}), &[], Durability::Fast)
                    .expect("append after opening tails");
            });
            assert_eq!(json.next_message().unwrap().unwrap().seq, 1);
            assert_eq!(views.next_view().unwrap().unwrap().seq, 1);
        });
    }

    #[test]
    fn cancellation_stops_a_reader_with_messages_available() {
        let dir = tempdir().unwrap();
        let pool = batch_pool(&dir.path().join("cancel.plasmite"));
        let cancel = Arc::new(AtomicBool::new(false));
        let options = Read::since(Since::Oldest).cancel(cancel.clone());
        let mut json = pool.follow(options.clone()).unwrap();
        let mut views = pool.follow_view(options).unwrap();
        assert_eq!(json.next_message().unwrap().unwrap().seq, 1);
        assert_eq!(views.next_view().unwrap().unwrap().seq, 1);
        cancel.store(true, Ordering::Release);
        assert!(json.next_message().unwrap().is_none());
        assert!(views.next_view().unwrap().is_none());
    }

    fn append_until_oldest_after(pool: &mut Pool, seq: u64) {
        for n in 0..10_000_u64 {
            pool.append_json_now(
                &json!({"n": n, "padding": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}),
                &["drop".to_string()],
                Durability::Fast,
            )
            .expect("append while filling pool");
            if pool
                .info()
                .expect("pool info")
                .bounds
                .oldest_seq
                .is_some_and(|oldest| oldest > seq)
            {
                return;
            }
        }
        panic!("pool bounds did not advance beyond sequence {seq}");
    }

    #[test]
    fn mid_follow_gap_cannot_be_hidden_by_tags() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("gap.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        writer
            .append_json_now(&json!({"n":1}), &["keep".into()], Durability::Fast)
            .unwrap();
        let pool = Pool::open(&path).unwrap();
        let mut reader = pool
            .follow_view(Read::since(Since::Oldest).tags(["keep"]))
            .unwrap();
        assert_eq!(reader.next_view().unwrap().unwrap().seq, 1);
        append_until_oldest_after(&mut writer, 2);
        let oldest = writer.info().unwrap().bounds.oldest_seq.unwrap();
        for _ in 0..2 {
            let gap = reader.next_view().err().expect("overwritten position");
            assert_eq!(gap.kind(), ErrorKind::RetentionGap);
            assert_eq!(gap.missing(), Some(2));
            assert_eq!(gap.next_seq(), Some(oldest));
        }
        for position in [Since::At(0), Since::Ago(Duration::from_secs(u64::MAX))] {
            let mut history = pool.fetch_view(Read::since(position)).unwrap();
            assert_eq!(history.next_view().unwrap().unwrap().seq, oldest);
        }
    }

    #[test]
    fn tail_reads_wrapped_messages_in_sequence_order() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");
        let ring_size = pool.header().ring_size;
        let mut wrapped_layout = None;
        for n in 0..1_000_u64 {
            pool.append_json_now(
                &json!({"n": n, "padding": "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}),
                &[],
                Durability::Fast,
            )
            .expect("append");

            let layout = pool.ring_layout(4_096).expect("ring layout");
            let has_padded_wrap = layout.frames.as_ref().is_some_and(|frames| {
                frames
                    .windows(2)
                    .any(|pair| pair[0].offset + pair[0].len < ring_size && pair[1].offset == 0)
            });
            if has_padded_wrap {
                wrapped_layout = Some(layout);
                break;
            }
        }

        let layout = wrapped_layout.expect("pool should retain frames across an uneven wrap");
        let frames = layout.frames.expect("stored frames");
        assert_eq!(frames[0].offset, layout.tail);
        let expected = frames.iter().map(|frame| frame.seq).collect::<Vec<_>>();
        let oldest = expected[0];

        let mut tail = pool.fetch(Read::since(Since::Seq(oldest))).unwrap();
        let mut tailed = Vec::with_capacity(expected.len());
        for _ in 0..expected.len() {
            tailed.push(
                tail.next_message()
                    .expect("tail read")
                    .expect("retained message")
                    .seq,
            );
        }
        assert_eq!(tailed, expected);
    }
}
