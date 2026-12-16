//! Plan which plaintext records to retire before writing a contiguous span.
use crate::core::cursor::ReadResult;
use crate::core::error::{Error, ErrorKind};
use crate::core::pool::PoolHeader;
use crate::core::text_pool;

pub(crate) struct AppendPlan {
    pub frame_offset: usize,
    pub frame_len: usize,
    pub wrap_offset: Option<usize>,
    pub retired_bytes: usize,
    pub next_header: PoolHeader,
    pub seq: u64,
}

pub(crate) fn plan_append_span(
    header: PoolHeader,
    storage: &[u8],
    frame_len: usize,
) -> Result<AppendPlan, Error> {
    Ok(
        plan_append_span_with_budget(header, storage, frame_len, None)?
            .expect("unbounded append planning always returns a plan"),
    )
}

pub(crate) fn try_plan_append_span(
    header: PoolHeader,
    storage: &[u8],
    frame_len: usize,
) -> Result<Option<AppendPlan>, Error> {
    // Bound both the number of header checks and the mapped bytes publication
    // may clear, including discarded wrap padding.
    plan_append_span_with_budget(header, storage, frame_len, Some((8, 16 * 1024)))
}

fn plan_append_span_with_budget(
    header: PoolHeader,
    storage: &[u8],
    frame_len: usize,
    mut retirement: Option<(usize, usize)>,
) -> Result<Option<AppendPlan>, Error> {
    let seq = header.newest_seq.checked_add(1).ok_or_else(|| {
        Error::new(ErrorKind::Usage).with_message("sequence space exhausted; create another pool")
    })?;
    let ring_size = header.ring_size as usize;
    if frame_len > ring_size {
        return Err(Error::new(ErrorKind::Usage).with_message(format!(
            "records need {frame_len} bytes but the pool ring holds {ring_size} bytes"
        )));
    }

    let mut head = header.head_off as usize;
    let mut tail = header.tail_off as usize;
    let mut oldest = header.oldest_seq;
    let remaining = ring_size - head;
    let wrap = remaining < frame_len;
    let required = if wrap {
        frame_len + remaining
    } else {
        frame_len
    };
    // Retired bytes form one contiguous span starting at the old tail,
    // possibly crossing the end of the ring. No per-record list is needed.
    let mut retired_bytes = 0;
    while oldest != 0 {
        let needs_space =
            free_space(head, tail, ring_size) < required || (wrap && tail < frame_len);
        if !needs_space && retired_bytes == 0 {
            break;
        }
        // After the final retirement, validate the next tail and absorb any
        // wrap padding. If more space is needed this is already the next drop.
        let next = match text_pool::read_frame(storage, header, tail, false)? {
            ReadResult::Wrap if tail != 0 => 0,
            ReadResult::Message { frame, next_off } if frame.seq == oldest => {
                if !needs_space {
                    break;
                }
                oldest += 1;
                next_off
            }
            _ => {
                return Err(
                    Error::new(ErrorKind::Corrupt).with_message("invalid plaintext tail record")
                );
            }
        };
        let len = if next == 0 {
            ring_size - tail
        } else {
            next - tail
        };
        if let Some((steps, bytes)) = &mut retirement {
            if *steps == 0 || len > *bytes {
                return Ok(None);
            }
            *steps -= 1;
            *bytes -= len;
        }
        retired_bytes += len;
        tail = next;
        if tail == head {
            oldest = 0;
        }
    }

    let wrap_offset = wrap.then_some(head);
    if wrap {
        head = 0;
    }
    if oldest == 0 {
        tail = head;
        oldest = seq;
    }
    let next_header = PoolHeader {
        head_off: ((head + frame_len) % ring_size) as u64,
        tail_off: tail as u64,
        oldest_seq: oldest,
        newest_seq: seq,
        ..header
    };
    Ok(Some(AppendPlan {
        frame_offset: head,
        frame_len,
        wrap_offset,
        retired_bytes,
        next_header,
        seq,
    }))
}

// Equal offsets mean a full ring here. The caller handles empty rings first.
fn free_space(head: usize, tail: usize, ring_size: usize) -> usize {
    if head <= tail {
        tail - head
    } else {
        ring_size - (head - tail)
    }
}
