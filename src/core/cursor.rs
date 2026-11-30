//! Purpose: Iterate committed frames in the ring with overwrite safety and minimal scanning.
//! Exports: `Cursor`, `CursorResult`, `FrameRef`.
//! Role: Read-side API used by CLI commands (fetch/follow) without exposing raw offsets.
//! Invariants: Never returns `Writing` or invalid frames; retained damage is corruption.
//! Invariants: Detects overwrite (fell-behind) and resynchronizes to the current tail.
use crate::core::error::{Error, ErrorKind};
use crate::core::frame::{self, FRAME_HEADER_LEN, FrameHeader, FrameState};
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

// Marks frames that hold a canonical text body. Callers still consume Lite3.
pub(crate) const TEXT_FRAME: u32 = 1 << 31;
pub(crate) use crate::view::text::CANONICAL_TEXT;

impl FrameRef {
    pub(crate) fn into_view(self) -> Result<crate::view::MessageView, Error> {
        if self.flags & TEXT_FRAME != 0 {
            crate::view::MessageView::from_text_line(self.payload, self.seq, self.time, self.flags)
        } else {
            crate::view::MessageView::from_owned(self.payload, self.seq, self.time, self.flags)
        }
    }

    pub(crate) fn into_message_frame(mut self) -> Result<Self, Error> {
        if self.flags & TEXT_FRAME != 0 {
            let view = crate::view::MessageView::from_text_line(
                self.payload,
                self.seq,
                self.time,
                self.flags,
            )?;
            self.payload = view.to_lite3()?.to_vec();
            self.flags &= !(TEXT_FRAME | CANONICAL_TEXT);
        }
        Ok(self)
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

    pub(crate) fn observed_generation(&self) -> u64 {
        self.observed_header.map_or(0, |header| header.newest_seq)
    }

    pub fn next(&mut self, pool: &Pool) -> Result<CursorResult, Error> {
        match self.next_snapshot(pool, None)? {
            CursorResult::Message(frame) => frame.into_message_frame().map(CursorResult::Message),
            other => Ok(other),
        }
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
        self.seek_expected_locked(pool, header, expected)?;
        loop {
            match self.next_view_at_header(pool, header, expected)? {
                CursorViewResult::Message(frame) => {
                    if expected.is_none_or(|expected| frame.seq >= expected) {
                        return Ok(CursorResult::Message(frame.into_owned()));
                    }
                }
                CursorViewResult::WouldBlock => return Ok(CursorResult::WouldBlock),
                CursorViewResult::FellBehind => return Ok(CursorResult::FellBehind),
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
            match self.next_view_at_header(pool, header, minimum_seq)? {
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
            }
        }
    }

    /// Position the cursor at the first matching frame in the opening range.
    pub(crate) fn seek_time(
        &mut self,
        pool: &Pool,
        opening: PoolHeader,
        time_ns: u64,
    ) -> Result<Option<u64>, Error> {
        if opening.oldest_seq == 0 {
            return Ok(None);
        }

        const HEADERS_PER_LOCK: usize = 1024;
        let mut expected = opening.oldest_seq;
        let mut offset = opening.tail_off as usize;
        loop {
            {
                let _lock = pool.read_lock()?;
                let header = pool.header_locked()?;
                if expected < header.oldest_seq {
                    return Err(Error::retention_gap(expected, header.oldest_seq));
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
            if header.is_plaintext() {
                pool.seek_index_locked(self, header, seq, None);
            }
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
    ) -> Result<CursorViewResult<'p>, Error> {
        if let Some(expected) = expected
            && expected < header.oldest_seq
        {
            return Err(Error::retention_gap(expected, header.oldest_seq));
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
        if !self.started {
            self.next_off = tail;
            self.started = true;
        }
        let is_full = head == tail && header.oldest_seq != 0;
        if !is_full && self.next_off == head {
            if header.is_plaintext() && expected.is_some_and(|seq| seq <= header.newest_seq) {
                return Err(pool.malformed_frame_error(self.next_off));
            }
            return Ok(CursorViewResult::WouldBlock);
        }

        if self.next_off >= ring_size
            || !offset_in_range(self.next_off, tail, head, ring_size, header.oldest_seq)
        {
            // With the same plaintext publication, rewinding to the same
            // tail cannot repair a record that crossed the published range.
            if header.is_plaintext() && !position_may_be_stale {
                return Err(pool.malformed_frame_error(self.next_off));
            }
            self.next_off = tail;
            self.last_seq = 0;
            return Ok(CursorViewResult::FellBehind);
        }

        loop {
            let read = pool.read_frame_locked(header, self.next_off, true)?;
            match read {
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
                    if header.is_plaintext()
                        && expected.is_some_and(|seq| {
                            seq >= header.oldest_seq && seq <= header.newest_seq && frame.seq > seq
                        })
                    {
                        return Err(pool.malformed_frame_error(self.next_off));
                    }
                    if frame.seq < header.oldest_seq
                        || frame.seq > header.newest_seq
                        || (self.last_seq != 0 && frame.seq <= self.last_seq)
                    {
                        if frame.seq < header.oldest_seq
                            && self.next_off != tail
                            && (!header.is_plaintext() || position_may_be_stale)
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
    Message {
        frame: FrameView<'a>,
        next_off: usize,
    },
    Wrap,
    FellBehind,
}

pub(crate) fn read_frame_at<'a>(
    mmap: &'a [u8],
    ring_offset: usize,
    ring_size: usize,
    offset: usize,
) -> Result<ReadResult<'a>, Error> {
    if offset >= ring_size {
        return Ok(ReadResult::FellBehind);
    }
    let start = ring_offset + offset;
    let end = start + FRAME_HEADER_LEN;
    if end > ring_offset + ring_size {
        // The planner leaves short end padding when a wrap marker cannot fit.
        return Ok(ReadResult::Wrap);
    }

    let h1 = match FrameHeader::decode(&mmap[start..end]) {
        Ok(header) => header,
        Err(_) => return Ok(ReadResult::FellBehind),
    };

    match h1.state {
        FrameState::Wrap => return Ok(ReadResult::Wrap),
        FrameState::Committed => {}
        // Writers are excluded by the caller's shared lock. A retained frame
        // left Writing/Empty after a crash is invalid, not future publication.
        _ => return Ok(ReadResult::FellBehind),
    }

    if h1.validate(ring_size).is_err() {
        return Ok(ReadResult::FellBehind);
    }

    let frame_len = match frame::frame_total_len(FRAME_HEADER_LEN, h1.payload_len as usize) {
        Some(len) => len,
        None => return Ok(ReadResult::FellBehind),
    };
    if offset + frame_len > ring_size {
        return Ok(ReadResult::FellBehind);
    }

    let payload_start = start + FRAME_HEADER_LEN;
    let payload_end = payload_start + h1.payload_len as usize;
    let payload = &mmap[payload_start..payload_end];

    let marker_start = payload_end;
    let marker_end = marker_start + frame::FRAME_COMMIT_MARKER_LEN;
    if &mmap[marker_start..marker_end] != frame::FRAME_COMMIT_MARKER.as_slice() {
        return Ok(ReadResult::FellBehind);
    }

    let mut next_off = offset + frame_len;
    if next_off == ring_size {
        next_off = 0;
    }

    Ok(ReadResult::Message {
        frame: FrameView {
            seq: h1.seq,
            time: h1.timestamp_ns,
            flags: h1.flags,
            payload,
        },
        next_off,
    })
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
    use super::{Cursor, CursorResult, ReadResult, read_frame_at};
    use crate::core::frame::{self, FRAME_HEADER_LEN, FrameHeader, FrameState};
    use crate::core::lite3;
    use crate::core::pool::{Pool, PoolOptions};
    use serde_json::json;

    #[test]
    fn missing_commit_marker_is_rejected() {
        let payload = lite3::encode_message(&[], &json!({"x": 1})).expect("payload");
        let ring_size = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let mut buf = vec![0u8; ring_size];

        let header = FrameHeader::new(FrameState::Committed, 0, 1, 1, payload.len() as u32, 0);
        buf[0..FRAME_HEADER_LEN].copy_from_slice(&header.encode());
        buf[FRAME_HEADER_LEN..FRAME_HEADER_LEN + payload.len()].copy_from_slice(payload.as_slice());
        // Intentionally omit the commit marker.

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::FellBehind));
    }

    #[test]
    fn wrap_marker_is_reported() {
        let ring_size = FRAME_HEADER_LEN * 2;
        let mut buf = vec![0u8; ring_size];
        let header = FrameHeader::new(FrameState::Wrap, 0, 0, 0, 0, 0);
        buf[0..FRAME_HEADER_LEN].copy_from_slice(&header.encode());

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::Wrap));
    }

    #[test]
    fn invalid_magic_falls_behind() {
        let ring_size = FRAME_HEADER_LEN * 2;
        let mut buf = vec![0u8; ring_size];
        buf[0..4].copy_from_slice(b"NOPE");

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::FellBehind));
    }

    #[test]
    fn writing_state_is_invalid_under_a_snapshot_lock() {
        let payload = lite3::encode_message(&[], &json!({"x": 1})).expect("payload");
        let ring_size = FRAME_HEADER_LEN + payload.len();
        let mut buf = vec![0u8; ring_size];
        let header = FrameHeader::new(FrameState::Writing, 0, 1, 1, payload.len() as u32, 0);
        buf[0..FRAME_HEADER_LEN].copy_from_slice(&header.encode());
        buf[FRAME_HEADER_LEN..FRAME_HEADER_LEN + payload.len()].copy_from_slice(payload.as_slice());

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::FellBehind));
    }

    #[test]
    fn header_length_mismatch_falls_behind() {
        let payload = lite3::encode_message(&[], &json!({"x": 1})).expect("payload");
        let ring_size = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let mut buf = vec![0u8; ring_size];
        let mut header = FrameHeader::new(FrameState::Committed, 0, 1, 1, payload.len() as u32, 0);
        header.header_len = 0;
        buf[0..FRAME_HEADER_LEN].copy_from_slice(&header.encode());
        write_payload_and_marker(&mut buf, payload.as_slice());

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::FellBehind));
    }

    #[test]
    fn payload_length_xor_mismatch_falls_behind() {
        let payload = lite3::encode_message(&[], &json!({"x": 1})).expect("payload");
        let ring_size = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let mut buf = vec![0u8; ring_size];
        let mut header = FrameHeader::new(FrameState::Committed, 0, 1, 1, payload.len() as u32, 0);
        header.payload_len_xor ^= 0xFF;
        buf[0..FRAME_HEADER_LEN].copy_from_slice(&header.encode());
        write_payload_and_marker(&mut buf, payload.as_slice());

        let result = read_frame_at(&buf, 0, ring_size, 0).expect("read");
        assert!(matches!(result, ReadResult::FellBehind));
    }

    #[test]
    fn cursor_resyncs_on_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &json!({"x": 2})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let ring_size = frame_len + FRAME_HEADER_LEN;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");
        pool.append(payload.as_slice()).expect("append 1");
        let mut cursor = Cursor::new();
        let result = cursor.next(&pool).expect("next");
        assert!(matches!(result, CursorResult::Message(_)));

        pool.append(payload.as_slice()).expect("append 2");
        cursor.next_off = ring_size + 8;
        let result = cursor.next(&pool).expect("next");
        assert!(matches!(result, CursorResult::FellBehind));
        let result = cursor.next(&pool).expect("next");
        assert!(matches!(result, CursorResult::Message(_)));
    }

    fn write_payload_and_marker(buf: &mut [u8], payload: &[u8]) {
        let payload_start = FRAME_HEADER_LEN;
        let payload_end = payload_start + payload.len();
        buf[payload_start..payload_end].copy_from_slice(payload);
        let marker_start = payload_end;
        let marker_end = marker_start + frame::FRAME_COMMIT_MARKER_LEN;
        buf[marker_start..marker_end].copy_from_slice(&frame::FRAME_COMMIT_MARKER);
    }
}
