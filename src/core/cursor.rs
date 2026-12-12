//! Purpose: Iterate committed frames in the ring with overwrite safety and minimal scanning.
//! Exports: `Cursor`, `CursorResult`, `FrameRef`.
//! Role: Read-side API used by CLI commands (fetch/follow) without exposing raw offsets.
//! Invariants: Never returns `Writing` or invalid frames; retained damage is corruption.
//! Invariants: Detects overwrite (fell-behind) and resynchronizes to the current tail.
use crate::core::error::{Error, ErrorKind};
use crate::core::pool::{Pool, PoolHeader};

#[derive(Debug, PartialEq)]
pub enum CursorResult {
    Message(FrameRef),
    WouldBlock,
    FellBehind,
}

/// A stable, owned snapshot of one committed frame.
///
/// The payload is copied while holding a shared pool lock. The snapshot retains
/// no pool lock or mapping borrow and stays valid after overwrite or pool drop.
#[derive(Debug, PartialEq)]
pub struct FrameRef {
    pub seq: u64,
    pub time: u64,
    pub flags: u32,
    pub payload: Vec<u8>,
}

// This view stays inside a caller's shared pool lock. Copy only the frame that
// crosses the public boundary, rather than every frame skipped by a scan.
pub(crate) struct FrameView<'a> {
    pub seq: u64,
    pub time: u64,
    pub flags: u32,
    pub payload: &'a [u8],
}

impl FrameView<'_> {
    pub(crate) fn into_owned(self) -> FrameRef {
        FrameRef {
            seq: self.seq,
            time: self.time,
            flags: self.flags,
            payload: self.payload.to_vec(),
        }
    }
}

// Marks frames that hold a stored JSON message line.
pub(crate) use crate::view::text::CANONICAL_TEXT;

impl FrameRef {
    pub(crate) fn into_view(self) -> Result<crate::view::MessageView, Error> {
        crate::view::MessageView::from_text_line(self.payload, self.seq, self.time, self.flags)
    }
}

#[derive(Debug, Clone)]
pub struct Cursor {
    next_off: usize,
    last_seq: u64,
    started: bool,
    observed_header: Option<PoolHeader>,
}

impl Cursor {
    pub fn new() -> Self {
        Self {
            next_off: 0,
            last_seq: 0,
            started: false,
            observed_header: None,
        }
    }

    pub fn seek_to(&mut self, offset: usize) {
        self.next_off = offset;
        self.last_seq = 0;
        self.started = true;
        self.observed_header = None;
    }

    #[cfg(windows)]
    pub(crate) fn observed_generation(&self) -> u64 {
        self.observed_header.map_or(0, |header| header.newest_seq)
    }

    /// Return the stored record without changing its encoding.
    pub fn next(&mut self, pool: &Pool) -> Result<CursorResult, Error> {
        self.next_snapshot(pool, None)
    }

    pub(crate) fn next_snapshot(
        &mut self,
        pool: &Pool,
        expected: Option<u64>,
    ) -> Result<CursorResult, Error> {
        let _lock = pool.read_lock()?;
        self.next_owned_locked(pool, expected)
    }

    // The caller retains the shared pool lock through the payload copy.
    pub(crate) fn next_locked(&mut self, pool: &Pool) -> Result<CursorResult, Error> {
        self.next_owned_locked(pool, None)
    }

    pub(crate) fn next_owned_locked(
        &mut self,
        pool: &Pool,
        expected: Option<u64>,
    ) -> Result<CursorResult, Error> {
        let header = pool.header_locked()?;
        self.next_owned_at_header(pool, header, expected)
    }

    pub(crate) fn next_owned_at_header(
        &mut self,
        pool: &Pool,
        header: PoolHeader,
        expected: Option<u64>,
    ) -> Result<CursorResult, Error> {
        self.seek_expected_locked(pool, header, expected)?;
        loop {
            match self.next_view_at_header(pool, header, expected, usize::MAX)? {
                CursorViewResult::Message(frame) => {
                    if expected.is_none_or(|expected| frame.seq >= expected) {
                        return Ok(CursorResult::Message(frame.into_owned()));
                    }
                }
                CursorViewResult::WouldBlock => return Ok(CursorResult::WouldBlock),
                CursorViewResult::FellBehind => return Ok(CursorResult::FellBehind),
                CursorViewResult::TooLarge => unreachable!("unlimited read"),
            }
        }
    }

    pub(crate) fn next_locked_bounded(
        &mut self,
        pool: &Pool,
        bytes: usize,
        minimum_seq: Option<u64>,
    ) -> Result<CursorResult, Error> {
        if bytes == usize::MAX && minimum_seq.is_none() {
            return self.next_locked(pool);
        }
        let header = pool.header_locked()?;
        self.next_bounded_at_header(pool, header, bytes, minimum_seq)
    }

    pub(crate) fn next_bounded_at_header(
        &mut self,
        pool: &Pool,
        header: PoolHeader,
        bytes: usize,
        minimum_seq: Option<u64>,
    ) -> Result<CursorResult, Error> {
        self.seek_expected_locked(pool, header, minimum_seq)?;
        loop {
            let checkpoint = self.clone();
            match self.next_view_at_header(pool, header, minimum_seq, usize::MAX)? {
                CursorViewResult::Message(frame) => {
                    // Older records never cross this stream's requested boundary.
                    // Check their frame headers, then skip without copying payloads.
                    if minimum_seq.is_some_and(|minimum| frame.seq < minimum) {
                        continue;
                    }
                    if frame.payload.len() > bytes {
                        let required = frame.payload.len();
                        *self = checkpoint;
                        return Err(Error::new(ErrorKind::Usage).with_message(format!(
                            "next frame needs {required} encoded bytes, above batch budget {bytes}"
                        )));
                    }
                    return Ok(CursorResult::Message(frame.into_owned()));
                }
                CursorViewResult::WouldBlock => return Ok(CursorResult::WouldBlock),
                CursorViewResult::FellBehind => return Ok(CursorResult::FellBehind),
                CursorViewResult::TooLarge => unreachable!("unlimited read"),
            }
        }
    }

    /// Try the current position without seeking, retrying or reading a large body.
    pub(crate) fn try_next_at_header(
        &mut self,
        pool: &Pool,
        header: PoolHeader,
        expected: u64,
        max_bytes: usize,
    ) -> Result<Option<FrameRef>, Error> {
        // A cursor with no position starts at the oldest retained record.
        if !self.started && expected > header.oldest_seq {
            return Ok(None);
        }
        let mut trial = self.clone();
        if let CursorViewResult::Message(frame) =
            trial.next_view_at_header(pool, header, Some(expected), max_bytes)?
            && frame.seq == expected
        {
            *self = trial;
            return Ok(Some(frame.into_owned()));
        }
        Ok(None)
    }

    /// Copy a consecutive companion under the caller's shared lock.
    pub(crate) fn next_companion(
        &mut self,
        pool: &Pool,
        header: PoolHeader,
        expected: u64,
        bytes: usize,
    ) -> Result<Option<FrameRef>, Error> {
        match self.next_view_at_header(pool, header, Some(expected), bytes)? {
            CursorViewResult::Message(frame) if frame.seq == expected => {
                Ok(Some(frame.into_owned()))
            }
            _ => Ok(None),
        }
    }

    /// Fix the search range at opening and release the lock between chunks.
    #[doc(hidden)]
    pub fn seek_time(
        &mut self,
        pool: &Pool,
        opening: PoolHeader,
        time_ns: u64,
        mut check: impl FnMut() -> Result<(), Error>,
    ) -> Result<Option<u64>, Error> {
        if opening.oldest_seq == 0 {
            return Ok(None);
        }

        const HEADERS_PER_LOCK: usize = 1024;
        let mut expected = opening.oldest_seq;
        let mut offset = opening.tail_off as usize;
        loop {
            check()?;
            {
                let _lock = pool.read_lock()?;
                let header = pool.header_locked()?;
                if let Some(first) = header.earliest()
                    && expected < first
                {
                    return Err(Error::retention_gap(expected, first));
                }
                for _ in 0..HEADERS_PER_LOCK {
                    let read = match pool.read_frame_locked(header, offset, false)? {
                        ReadResult::Wrap if offset != 0 => {
                            offset = 0;
                            pool.read_frame_locked(header, offset, false)?
                        }
                        read => read,
                    };
                    let ReadResult::Message { frame, next_off } = read else {
                        return Err(pool.malformed_frame_error(offset));
                    };
                    if frame.seq != expected || frame.seq > opening.newest_seq {
                        return Err(pool.malformed_frame_error(offset));
                    }
                    if frame.time >= time_ns {
                        self.seek_to(offset);
                        return Ok(Some(frame.seq));
                    }
                    if frame.seq == opening.newest_seq {
                        return Ok(None);
                    }
                    offset = next_off;
                    expected += 1;
                }
            }
            std::thread::yield_now();
        }
    }

    fn seek_expected_locked(
        &mut self,
        pool: &Pool,
        header: PoolHeader,
        expected: Option<u64>,
    ) -> Result<(), Error> {
        if !self.started
            && let Some(seq) = expected
            && seq > header.oldest_seq
            && seq <= header.newest_seq
        {
            pool.seek_index_locked(self, header, seq, None);
            if !self.started
                && let Some((offset, _)) =
                    pool.scan_history_locked(header, None, |frame| frame.seq >= seq)?
            {
                self.seek_to(offset);
            }
        }
        Ok(())
    }

    fn next_view_at_header<'p>(
        &mut self,
        pool: &'p Pool,
        header: PoolHeader,
        expected: Option<u64>,
        max_bytes: usize,
    ) -> Result<CursorViewResult<'p>, Error> {
        if let Some(expected) = expected
            && let Some(first) = header.earliest()
            && expected < first
        {
            return Err(Error::retention_gap(expected, first));
        }
        let position_may_be_stale = self.observed_header != Some(header);
        self.observed_header = Some(header);
        if header.oldest_seq == 0 {
            return Ok(CursorViewResult::WouldBlock);
        }

        if self.last_seq != 0 && self.last_seq >= header.newest_seq {
            return Ok(CursorViewResult::WouldBlock);
        }

        let ring_size = header.ring_size as usize;
        if ring_size == 0 {
            return Err(Error::new(ErrorKind::Corrupt).with_message("ring size is zero"));
        }

        let tail = header.tail_off as usize;
        let head = header.head_off as usize;
        if self.last_seq != 0 && self.last_seq < header.oldest_seq.saturating_sub(1) {
            self.next_off = tail;
            self.last_seq = 0;
            return Ok(CursorViewResult::FellBehind);
        }
        // After a wrap the old head can equal the new head. The tail
        // gives the exact position when we need the oldest record.
        if !self.started || (position_may_be_stale && expected == Some(header.oldest_seq)) {
            self.next_off = tail;
            self.started = true;
        }
        let is_full = head == tail && header.oldest_seq != 0;
        if !is_full && self.next_off == head {
            if expected.is_some_and(|seq| seq <= header.newest_seq) {
                return Err(pool.malformed_frame_error(self.next_off));
            }
            return Ok(CursorViewResult::WouldBlock);
        }

        if self.next_off >= ring_size
            || !offset_in_range(self.next_off, tail, head, ring_size, header.oldest_seq)
        {
            // With the same plaintext publication, rewinding to the same
            // tail cannot repair a record that crossed the published range.
            if !position_may_be_stale {
                return Err(pool.malformed_frame_error(self.next_off));
            }
            self.next_off = tail;
            self.last_seq = 0;
            return Ok(CursorViewResult::FellBehind);
        }

        loop {
            let read = super::text_pool::read_frame_with_limit(
                pool.mmap(),
                header,
                self.next_off,
                true,
                max_bytes,
            )
            .map_err(|err| err.with_path(pool.path()))?;
            match read {
                ReadResult::TooLarge => return Ok(CursorViewResult::TooLarge),
                ReadResult::Wrap => {
                    if self.next_off == 0 {
                        return Err(pool.malformed_frame_error(self.next_off));
                    }
                    self.next_off = 0;
                    continue;
                }
                ReadResult::FellBehind => {
                    if self.next_off == tail || !position_may_be_stale {
                        return Err(pool.malformed_frame_error(self.next_off));
                    }
                    self.next_off = tail;
                    self.last_seq = 0;
                    return Ok(CursorViewResult::FellBehind);
                }
                ReadResult::Message { frame, next_off } => {
                    if expected.is_some_and(|seq| {
                        seq >= header.oldest_seq && seq <= header.newest_seq && frame.seq > seq
                    }) {
                        return Err(pool.malformed_frame_error(self.next_off));
                    }
                    if frame.seq < header.oldest_seq
                        || frame.seq > header.newest_seq
                        || (self.last_seq != 0 && frame.seq <= self.last_seq)
                    {
                        if frame.seq < header.oldest_seq
                            && self.next_off != tail
                            && position_may_be_stale
                        {
                            self.next_off = tail;
                            self.last_seq = 0;
                            return Ok(CursorViewResult::FellBehind);
                        }
                        return Err(pool.malformed_frame_error(self.next_off));
                    }
                    self.next_off = next_off;
                    self.last_seq = frame.seq;
                    return Ok(CursorViewResult::Message(frame));
                }
            }
        }
    }
}

enum CursorViewResult<'a> {
    TooLarge,
    Message(FrameView<'a>),
    WouldBlock,
    FellBehind,
}

impl Default for Cursor {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) enum ReadResult<'a> {
    TooLarge,
    Message {
        frame: FrameView<'a>,
        next_off: usize,
    },
    Wrap,
    FellBehind,
}

fn offset_in_range(
    offset: usize,
    tail: usize,
    head: usize,
    ring_size: usize,
    oldest_seq: u64,
) -> bool {
    if oldest_seq == 0 {
        return false;
    }
    if offset >= ring_size {
        return false;
    }
    if head == tail {
        // Full-ring case: there is no empty "head" boundary to exclude.
        // We rely on seq-based stopping (`last_seq >= newest_seq`) to avoid cycling forever.
        return true;
    }
    if tail < head {
        offset >= tail && offset < head
    } else {
        offset >= tail || offset < head
    }
}

#[cfg(test)]
mod tests {
    use super::{Cursor, CursorResult};
    use crate::api::Feed;
    use crate::core::pool::{Pool, PoolOptions};

    #[test]
    fn time_scan_reports_the_first_unexamined_sequence_after_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pool.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(1024 * 1024)).unwrap();
        for n in 1..=1025 {
            writer
                .feed(&serde_json::json!({"n":n}), Feed::new())
                .unwrap();
        }
        let pool = Pool::open(path).unwrap();
        let mut chunks = 0;
        let error = Cursor::new()
            .seek_time(&pool, pool.header(), u64::MAX, || {
                chunks += 1;
                if chunks == 2 {
                    let large = serde_json::json!({"value":"x".repeat(900_000)});
                    writer.feed(&large, Feed::new())?;
                    writer.feed(&large, Feed::new())?;
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(
            (error.missing(), error.next_seq()),
            (Some(1025), Some(1027))
        );
    }

    #[test]
    fn cursor_resyncs_on_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("pool.plasmite"), PoolOptions::new(32768)).unwrap();
        let data = serde_json::json!({"sample": "x".repeat(1024)});
        pool.feed(&data, Feed::default()).unwrap();
        let mut cursor = Cursor::new();
        assert!(
            matches!(cursor.next(&pool).unwrap(), CursorResult::Message(frame) if frame.seq == 1)
        );
        for _ in 0..25 {
            pool.feed(&data, Feed::default()).unwrap();
        }
        let oldest = pool.bounds().unwrap().oldest_seq.unwrap();
        assert!(oldest > 1);
        assert!(matches!(
            cursor.next(&pool).unwrap(),
            CursorResult::FellBehind
        ));
        assert!(
            matches!(cursor.next(&pool).unwrap(), CursorResult::Message(frame) if frame.seq == oldest)
        );
    }
}
