//! Plan which plaintext records to retire before writing a contiguous span.
use crate::core::cursor::ReadResult;
use crate::core::error::{Error, ErrorKind};
use crate::core::pool::PoolHeader;
use crate::core::text_pool;

pub(crate) struct DropStep {
    pub offset: usize,
    pub len: usize,
    is_record: bool,
}

pub(crate) struct AppendPlan {
    pub frame_offset: usize,
    pub frame_len: usize,
    pub wrap_offset: Option<usize>,
    pub drops: Vec<DropStep>,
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
    let mut drops = Vec::new();
    let mut record_drop = |drop: DropStep| {
        if let Some((steps, bytes)) = &mut retirement {
            if *steps == 0 || drop.len > *bytes {
                return false;
            }
            *steps -= 1;
            *bytes -= drop.len;
        }
        drops.push(drop);
        true
    };
    while oldest != 0
        && (free_space(head, tail, ring_size) < required || (wrap && tail < frame_len))
    {
        let (drop, next_tail, next_oldest) = drop_step(storage, header, tail, oldest)?;
        if !record_drop(drop) {
            return Ok(None);
        }
        tail = next_tail;
        oldest = next_oldest;

        // The next tail must point at a retained record. Account for any wrap
        // padding immediately after the record we just retired.
        if tail != head {
            let (drop, next_tail, next_oldest) = drop_step(storage, header, tail, oldest)?;
            if !drop.is_record {
                if !record_drop(drop) {
                    return Ok(None);
                }
                tail = next_tail;
                oldest = next_oldest;
            }
        }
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
        drops,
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

fn drop_step(
    storage: &[u8],
    header: PoolHeader,
    tail: usize,
    oldest: u64,
) -> Result<(DropStep, usize, u64), Error> {
    let (len, next_tail, next_oldest, is_record) =
        match text_pool::read_frame(storage, header, tail, false)? {
            ReadResult::Wrap if tail != 0 => (header.ring_size as usize - tail, 0, oldest, false),
            ReadResult::Message { frame, next_off } if frame.seq == oldest => (
                text_pool::frame_len(frame.payload.len()).expect("checked record length"),
                next_off,
                oldest + 1,
                true,
            ),
            _ => {
                return Err(
                    Error::new(ErrorKind::Corrupt).with_message("invalid plaintext tail record")
                );
            }
        };
    Ok((
        DropStep {
            offset: tail,
            len,
            is_record,
        },
        next_tail,
        next_oldest,
    ))
}
