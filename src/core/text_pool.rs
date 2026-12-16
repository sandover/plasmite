//! The self-describing text pool file. All positions in the file are byte addresses.
//! Pool owns locking and wakeups; this module encodes and checks stored bytes.

use crate::core::cursor::{CANONICAL_TEXT, FrameView, ReadResult};
use crate::core::error::{Error, ErrorKind};
use crate::core::pool::{PoolDescription, PoolHeader};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::Write as _;
#[cfg(not(target_os = "linux"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

pub(crate) use crate::core::json::MAX_JSON_BYTES as MAX_PAYLOAD_ABS;
pub(crate) const MAX_INLINE_RECORD_BYTES: usize = 20 * 1024;
pub(crate) const MAGIC: &str = "plasmite-text-2";
const GUIDE: usize = 8192;
const DESCRIPTION: usize = 8192;
const CONTROL: usize = 256;
const CONTROLS: usize = GUIDE + DESCRIPTION;
const WAKE: usize = CONTROLS + 2 * CONTROL;
pub(crate) const WAKE_WORD: usize = WAKE + b"{\"kind\":\"wake\",\"value\":\"".len();
pub(crate) const INDEX: usize = WAKE + 64;
pub(crate) const ENTRY: usize = 128;
pub(crate) const STRIDE: u64 = 32;
pub(crate) const PREFIX: usize = 168;
pub(crate) const MIN_RECORD: usize = 256;
pub(crate) const MIN_FILE: u64 = 32768;
const CHECKPOINT_SPAN: u64 = STRIDE * MIN_RECORD as u64 + ENTRY as u64;
pub(crate) const MAX_FILE: u64 = INDEX as u64 + (u32::MAX as u64 - 1) * CHECKPOINT_SPAN;
const FORMAT_GUIDE: &str = include_str!("text_pool_guide.txt");

fn corrupt(message: &'static str) -> Error {
    Error::new(ErrorKind::Corrupt).with_message(message)
}

fn unsupported() -> Error {
    Error::new(ErrorKind::Usage)
        .with_message("unsupported plaintext pool format or required feature")
}

const fn make_crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut n = i as u32;
        let mut bit = 0;
        while bit < 8 {
            n = (n >> 1) ^ (0x82f6_3b78 & (0u32.wrapping_sub(n & 1)));
            bit += 1;
        }
        table[i] = n;
        i += 1;
    }
    table
}

pub(crate) fn crc32c(bytes: &[u8]) -> u32 {
    !extend_crc32c(!0, bytes)
}

fn extend_crc32c(crc: u32, bytes: &[u8]) -> u32 {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("crc") {
        // The runtime feature check covers every instruction in crc_arm.
        return unsafe { crc_arm(crc, bytes) };
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.2") {
        // The runtime feature check covers every instruction in crc_x86.
        return unsafe { crc_x86(crc, bytes) };
    }
    crc_software(crc, bytes)
}

fn crc_software(mut crc: u32, bytes: &[u8]) -> u32 {
    // Each table accounts for one byte and the zero bytes that follow it.
    // Four independent lookups replace four dependent byte updates.
    static SHIFT: [[u32; 256]; 4] = make_crc_shift(4);
    let (words, tail) = bytes.as_chunks::<4>();
    for word in words {
        crc = shift_crc(&SHIFT, crc ^ u32::from_le_bytes(*word));
    }
    let table = &SHIFT[3];
    tail.iter().fold(crc, |crc, &byte| {
        table[((crc as u8) ^ byte) as usize] ^ (crc >> 8)
    })
}

#[cfg(target_arch = "aarch64")]
const CRC_BLOCK: usize = 1024;

// Build the linear transform for appending len zero bytes.
const fn make_crc_shift(len: usize) -> [[u32; 256]; 4] {
    let byte_table = make_crc_table();
    let mut shift = [[0; 256]; 4];
    let mut byte = 0;
    while byte < 4 {
        let mut bit = 0;
        while bit < 8 {
            let mut crc = 1 << (8 * byte + bit);
            let mut n = 0;
            while n < len {
                crc = byte_table[(crc & 255) as usize] ^ (crc >> 8);
                n += 1;
            }
            let mut value = 0;
            while value < 256 {
                if value & (1 << bit) != 0 {
                    shift[byte][value] ^= crc;
                }
                value += 1;
            }
            bit += 1;
        }
        byte += 1;
    }
    shift
}

fn shift_crc(shift: &[[u32; 256]; 4], crc: u32) -> u32 {
    let [a, b, c, d] = crc.to_le_bytes();
    shift[0][usize::from(a)]
        ^ shift[1][usize::from(b)]
        ^ shift[2][usize::from(c)]
        ^ shift[3][usize::from(d)]
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "crc")]
fn crc_arm(mut crc: u32, bytes: &[u8]) -> u32 {
    use std::arch::aarch64::{__crc32cb, __crc32cd};
    let (blocks, tail) = bytes.as_chunks::<{ CRC_BLOCK * 3 }>();
    for block in blocks {
        let (groups, _) = block.as_chunks::<CRC_BLOCK>();
        let (a, _) = groups[0].as_chunks::<8>();
        let (b, _) = groups[1].as_chunks::<8>();
        let (c, _) = groups[2].as_chunks::<8>();
        let mut second = 0;
        let mut third = 0;
        // Independent checksums fill the gaps between dependent CRC instructions.
        for ((a, b), c) in a.iter().zip(b).zip(c) {
            crc = __crc32cd(crc, u64::from_le_bytes(*a));
            second = __crc32cd(second, u64::from_le_bytes(*b));
            third = __crc32cd(third, u64::from_le_bytes(*c));
        }
        // Appending a block shifts the previous checksum, then XORs the
        // block's checksum computed from zero.
        static SHIFT: [[u32; 256]; 4] = make_crc_shift(CRC_BLOCK);
        crc = shift_crc(&SHIFT, shift_crc(&SHIFT, crc) ^ second) ^ third;
    }
    let (words, tail) = tail.as_chunks::<8>();
    let crc = words
        .iter()
        .fold(crc, |crc, word| __crc32cd(crc, u64::from_le_bytes(*word)));
    tail.iter().fold(crc, |crc, &byte| __crc32cb(crc, byte))
}

#[test]
fn crc_paths_match_byte_checksums() {
    let bytes: Vec<_> = (0..65_537u32)
        .map(|index| (index.wrapping_mul(419) ^ (index >> 7)) as u8)
        .collect();
    let table = make_crc_table();
    for start in 0..9 {
        for length in [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 255, 256, 3071, 3072, 3073, 16_384, 65_528,
        ] {
            let input = &bytes[start..start + length];
            for seed in [!0, 0xe306_9283] {
                let expected = input.iter().fold(seed, |crc, &byte| {
                    table[((crc as u8) ^ byte) as usize] ^ (crc >> 8)
                });
                assert_eq!(crc_software(seed, input), expected);
                assert_eq!(
                    extend_crc32c(seed, input),
                    expected,
                    "seed {seed:x}, offset {start}, length {length}"
                );
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.2")]
fn crc_x86(crc: u32, bytes: &[u8]) -> u32 {
    use std::arch::x86_64::{_mm_crc32_u8, _mm_crc32_u64};
    let (words, tail) = bytes.as_chunks::<8>();
    let crc = words.iter().fold(u64::from(crc), |crc, word| {
        _mm_crc32_u64(crc, u64::from_le_bytes(*word))
    });
    tail.iter()
        .fold(crc as u32, |crc, &byte| _mm_crc32_u8(crc, byte))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Decimal(u64);

impl Serialize for Decimal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:020}", self.0))
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <&str>::deserialize(deserializer)?;
        if value.len() != 20 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(serde::de::Error::custom(
                "expected a 20-digit decimal string",
            ));
        }
        value.parse().map(Self).map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
struct Guide<'a> {
    format: &'a str,
    pool_id: &'a str,
    file_bytes: Decimal,
    description_at: Decimal,
    description_bytes: Decimal,
    control_at: Decimal,
    control_bytes: Decimal,
    wake_at: Decimal,
    wake_word: Decimal,
    index_start: Decimal,
    index_entries: Decimal,
    entry_bytes: Decimal,
    checkpoint_stride: Decimal,
    ring_start: Decimal,
    ring_bytes: Decimal,
    prefix_bytes: Decimal,
    minimum_record_bytes: Decimal,
    #[serde(default)]
    requires: Vec<&'a str>,
    readme: &'a str,
    crc32c: Checksum,
}

pub(crate) struct Layout {
    header: PoolHeader,
    pub(crate) id: String,
}

impl Layout {
    pub(crate) fn create(file_size: u64) -> Result<Self, Error> {
        let header = checked_geometry(file_size)?;
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|err| {
            Error::new(ErrorKind::Io).with_message(format!("cannot allocate pool identity: {err}"))
        })?;
        let mut id = String::with_capacity(32);
        for byte in bytes {
            write!(id, "{byte:02x}").expect("write to String");
        }
        Ok(Self { header, id })
    }

    pub(crate) fn open(raw: &[u8]) -> Result<Self, Error> {
        let guide = raw
            .get(..GUIDE)
            .ok_or_else(|| corrupt("truncated plaintext pool guide"))?;
        // This projection does not borrow readme. A JSON string with escapes
        // needs to be decoded, and normal reads never need the guide prose.
        #[derive(Deserialize)]
        struct Fields {
            format: String,
            pool_id: String,
            file_bytes: Decimal,
            description_at: Decimal,
            description_bytes: Decimal,
            control_at: Decimal,
            control_bytes: Decimal,
            wake_at: Decimal,
            wake_word: Decimal,
            index_start: Decimal,
            index_entries: Decimal,
            entry_bytes: Decimal,
            checkpoint_stride: Decimal,
            ring_start: Decimal,
            ring_bytes: Decimal,
            prefix_bytes: Decimal,
            minimum_record_bytes: Decimal,
            #[serde(default)]
            requires: Vec<String>,
        }
        let fields: Fields = checked_object::<_, GUIDE>(guide)
            .ok_or_else(|| corrupt("plaintext pool guide checksum or syntax is invalid"))?;
        if fields.format != MAGIC || !fields.requires.is_empty() {
            return Err(unsupported());
        }
        let header =
            geometry(raw.len() as u64).ok_or_else(|| corrupt("invalid plaintext pool geometry"))?;
        let valid_id = fields.pool_id.len() == 32
            && fields
                .pool_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !valid_id
            || fields.file_bytes.0 != header.file_size
            || fields.description_at.0 != GUIDE as u64
            || fields.description_bytes.0 != DESCRIPTION as u64
            || fields.control_at.0 != CONTROLS as u64
            || fields.control_bytes.0 != CONTROL as u64
            || fields.wake_at.0 != WAKE as u64
            || fields.wake_word.0 != WAKE_WORD as u64
            || fields.index_start.0 != INDEX as u64
            || fields.index_entries.0 != u64::from(header.index_capacity)
            || fields.entry_bytes.0 != ENTRY as u64
            || fields.checkpoint_stride.0 != STRIDE
            || fields.ring_start.0 != header.ring_offset
            || fields.ring_bytes.0 != header.ring_size
            || fields.prefix_bytes.0 != PREFIX as u64
            || fields.minimum_record_bytes.0 != MIN_RECORD as u64
        {
            return Err(corrupt(
                "plaintext pool guide has inconsistent geometry or identity",
            ));
        }
        Ok(Self {
            header,
            id: fields.pool_id,
        })
    }

    pub(crate) fn initialize(
        &self,
        raw: &mut [u8],
        description: &PoolDescription,
        high_water: u64,
    ) -> Result<(), Error> {
        let header = self.header;
        let guide = Guide {
            format: MAGIC,
            pool_id: &self.id,
            file_bytes: Decimal(header.file_size),
            description_at: Decimal(GUIDE as u64),
            description_bytes: Decimal(DESCRIPTION as u64),
            control_at: Decimal(CONTROLS as u64),
            control_bytes: Decimal(CONTROL as u64),
            wake_at: Decimal(WAKE as u64),
            wake_word: Decimal(WAKE_WORD as u64),
            index_start: Decimal(INDEX as u64),
            index_entries: Decimal(u64::from(header.index_capacity)),
            entry_bytes: Decimal(ENTRY as u64),
            checkpoint_stride: Decimal(STRIDE),
            ring_start: Decimal(header.ring_offset),
            ring_bytes: Decimal(header.ring_size),
            prefix_bytes: Decimal(PREFIX as u64),
            minimum_record_bytes: Decimal(MIN_RECORD as u64),
            requires: Vec::new(),
            readme: FORMAT_GUIDE,
            crc32c: Checksum(0),
        };
        let guide = checked_fixed::<GUIDE>(&guide)?;
        let description = encode_description(description)?;
        let control = Control::from_header(
            PoolHeader {
                newest_seq: high_water,
                ..header
            },
            0,
            None,
        )
        .encode();
        let wake = fixed::<64>(&serde_json::json!({"kind":"wake","value":"AAAAAAAA"}))?;
        let checkpoint = encode_checkpoint(0, 0)?;
        raw[..GUIDE].copy_from_slice(&guide);
        raw[GUIDE..CONTROLS].copy_from_slice(&description);
        write_control(raw, 0, &control);
        write_control(raw, 1, &control);
        raw[WAKE..INDEX].copy_from_slice(&wake);
        if high_water != 0 {
            publish_hint(raw, high_water);
        }
        for entry in raw[INDEX..header.ring_offset as usize]
            .as_chunks_mut::<ENTRY>()
            .0
        {
            *entry = checkpoint;
        }
        Ok(())
    }

    pub(crate) fn header(&self, raw: &[u8]) -> Result<PoolHeader, Error> {
        self.header_with_last(raw).map(|(header, _)| header)
    }

    pub(crate) fn header_with_last(
        &self,
        raw: &[u8],
    ) -> Result<(PoolHeader, Option<usize>), Error> {
        let (_, control, header) = self.controls(raw)?;
        let last = control
            .last
            .0
            .checked_sub(header.ring_offset)
            .map(|at| at as usize);
        Ok((header, last))
    }

    fn controls(&self, raw: &[u8]) -> Result<(usize, Control, PoolHeader), Error> {
        let load = |slot| {
            let block = raw.get(CONTROLS + slot * CONTROL..CONTROLS + (slot + 1) * CONTROL)?;
            let control = Control::decode(block)?;
            Some((control, self.to_header(control).ok()?))
        };
        match (load(0), load(1)) {
            (Some((a, header)), Some((b, _)))
                if a.generation.0 > b.generation.0 && a.newest.0 >= b.newest.0 =>
            {
                Ok((0, a, header))
            }
            (Some((a, _)), Some((b, header)))
                if a.generation.0 < b.generation.0 && a.newest.0 <= b.newest.0 =>
            {
                Ok((1, b, header))
            }
            (Some((a, header)), Some((b, _))) if a == b => Ok((0, a, header)),
            (Some(_), Some(_)) => Err(corrupt("conflicting plaintext pool controls")),
            (Some(_), None) | (None, Some(_)) => Err(corrupt(
                "plaintext pool has one valid control; export verified history into a new pool",
            )),
            (None, None) => Err(corrupt("plaintext pool has no valid control")),
        }
    }

    fn to_header(&self, control: Control) -> Result<PoolHeader, Error> {
        let base = self.header.ring_offset;
        let convert = |address: Decimal| {
            address
                .0
                .checked_sub(base)
                .filter(|offset| *offset < self.header.ring_size && offset.is_multiple_of(64))
                .ok_or_else(|| corrupt("plaintext control points outside the ring"))
        };
        let head = convert(control.head)?;
        let tail = if control.oldest.0 == 0 {
            if control.tail.0 != 0 || control.last.0 != 0 {
                return Err(corrupt("empty plaintext control has retained addresses"));
            }
            head
        } else {
            if control.oldest.0 > control.newest.0
                || control.newest.0 - control.oldest.0 >= self.header.ring_size / MIN_RECORD as u64
            {
                return Err(corrupt("invalid plaintext sequence range"));
            }
            convert(control.last)?;
            convert(control.tail)?
        };
        Ok(PoolHeader {
            head_off: head,
            tail_off: tail,
            oldest_seq: control.oldest.0,
            newest_seq: control.newest.0,
            ..self.header
        })
    }

    fn validated_controls(&self, raw: &[u8]) -> Result<(usize, Control, PoolHeader), Error> {
        let (active, control, header) = self.controls(raw)?;
        if header.oldest_seq != 0 {
            let last = (control.last.0 - header.ring_offset) as usize;
            if !matches!(read_frame(raw, header, last, false)?,
                ReadResult::Message { frame, next_off } if frame.seq == header.newest_seq && next_off == header.head_off as usize)
            {
                return Err(corrupt(
                    "plaintext newest record disagrees with published control",
                ));
            }
        }
        Ok((active, control, header))
    }

    pub(crate) fn append(
        &self,
        raw: &mut [u8],
        payload: &[u8],
        time: u64,
        bounded: bool,
    ) -> Result<Option<PoolHeader>, Error> {
        let opening = self.validated_controls(raw)?;
        let header = opening.2;
        let seq = header
            .newest_seq
            .checked_add(1)
            .ok_or_else(sequence_exhausted)?;
        let record = PreparedRecord::new(seq, time, payload)?;
        let plan = if bounded {
            if record.width > MAX_INLINE_RECORD_BYTES {
                return Ok(None);
            }
            let Some(plan) = super::plan::try_plan_append_span(header, raw, record.width)? else {
                return Ok(None);
            };
            plan
        } else {
            super::plan::plan_append_span(header, raw, record.width)?
        };
        publish_records(raw, opening, plan, &[record]).map(Some)
    }

    pub(crate) fn append_many(
        &self,
        raw: &mut [u8],
        messages: &[(&[u8], u64)],
    ) -> Result<PoolHeader, Error> {
        let opening = self.validated_controls(raw)?;
        let header = opening.2;
        if messages.is_empty() {
            return Ok(header);
        }
        let first = header
            .newest_seq
            .checked_add(1)
            .ok_or_else(sequence_exhausted)?;
        let last = header
            .newest_seq
            .checked_add(messages.len() as u64)
            .ok_or_else(sequence_exhausted)?;
        let records = (first..=last)
            .zip(messages)
            .map(|(seq, &(body, time))| PreparedRecord::new(seq, time, body))
            .collect::<Result<Vec<_>, _>>()?;
        let total = records.iter().try_fold(0usize, |size, record| {
            size.checked_add(record.width)
                .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("batch size overflow"))
        })?;
        let mut plan = super::plan::plan_append_span(header, raw, total)?;
        plan.next_header.newest_seq = last;
        publish_records(raw, opening, plan, &records)
    }
}

fn sequence_exhausted() -> Error {
    Error::new(ErrorKind::Usage).with_message(format!(
        "sequence space exhausted at the limit of {}; create another pool",
        u64::MAX
    ))
}

struct PreparedRecord<'a> {
    seq: u64,
    time: u64,
    identity: LinePrefix,
    body: &'a [u8],
    width: usize,
}

impl<'a> PreparedRecord<'a> {
    fn new(seq: u64, time: u64, body: &'a [u8]) -> Result<Self, Error> {
        let identity = line_prefix(seq, time)?;
        let body = body
            .strip_prefix(b"{")
            .ok_or_else(|| corrupt("invalid message body"))?;
        let length = identity.as_bytes().len() + body.len();
        let width = frame_len(length).ok_or_else(|| {
            Error::new(ErrorKind::Usage).with_message(format!(
                "message line uses {length} bytes and the limit is {MAX_PAYLOAD_ABS} bytes"
            ))
        })?;
        Ok(Self {
            seq,
            time,
            identity,
            body,
            width,
        })
    }

    fn len(&self) -> usize {
        self.identity.as_bytes().len() + self.body.len()
    }

    fn write(&self, record: &mut [u8]) {
        let identity = self.identity.as_bytes();
        let checksum = !extend_crc32c(extend_crc32c(!0, identity), self.body);
        record[..PREFIX].copy_from_slice(&encode_prefix(self.seq, self.time, self.len(), checksum));
        let end = record.len();
        let line_start = end - 1 - self.len();
        let data_start = line_start + identity.len();
        record[PREFIX..line_start - 1].fill(b' ');
        record[line_start - 1] = b'\n';
        record[line_start..data_start].copy_from_slice(identity);
        record[data_start..end - 1].copy_from_slice(self.body);
        record[end - 1] = b'\n';
    }
}

fn publish_records(
    raw: &mut [u8],
    (active, control, header): (usize, Control, PoolHeader),
    plan: super::plan::AppendPlan,
    records: &[PreparedRecord<'_>],
) -> Result<PoolHeader, Error> {
    let mut generation = control.generation.0;
    let mut retired = None;
    if plan.retired_bytes != 0 {
        let remaining = (plan.next_header.oldest_seq != plan.seq).then_some(control.last.0);
        let tail = if remaining.is_some() {
            plan.next_header.tail_off
        } else {
            header.head_off
        };
        let reduced = PoolHeader {
            oldest_seq: if remaining.is_some() {
                plan.next_header.oldest_seq
            } else {
                0
            },
            tail_off: tail,
            ..header
        };
        let first = next_generation(generation)?;
        let second = next_generation(first)?;
        let mut block = Control::from_header(reduced, first, remaining).fields();
        let first_block = seal_control(block);
        // Only the generation and checksum differ between the two slots.
        let at = CONTROL_FIELDS[0];
        write_decimal(&mut block[at..at + 20], second);
        retired = Some((first_block, seal_control(block)));
        generation = second;
    }
    let ring = header.ring_offset as usize;
    let start = ring + plan.frame_offset;
    let end = start + plan.frame_len;
    let mut offset = start;
    let mut checkpoints = Vec::new();
    for record in records {
        if record.seq.is_multiple_of(STRIDE) {
            let address = checkpoint_address(header, record.seq);
            checkpoints.push((address, encode_checkpoint(record.seq, offset as u64)?));
        }
        offset += record.width;
    }
    let last = records.last().expect("nonempty record span");
    let published = Control::from_header(
        plan.next_header,
        next_generation(generation)?,
        Some((end - last.width) as u64),
    )
    .encode();

    // Publish both reduced controls before overwriting any previously
    // published bytes. All remaining work is bounded mapped writes.
    if let Some((first, second)) = retired {
        write_control(raw, 1 - active, &first);
        write_control(raw, active, &second);
        #[cfg(test)]
        interrupt_append("retired");
    }
    // Clear only the parts of the retired span the new records do not cover.
    let mut left = plan.retired_bytes;
    let mut from = ring + header.tail_off as usize;
    while left > 0 {
        let len = left.min(ring + header.ring_size as usize - from);
        let until = from + len;
        if from < start {
            raw[from..until.min(start)].fill(b' ');
        }
        if until > end {
            raw[from.max(end)..until].fill(b' ');
        }
        left -= len;
        from = ring;
    }
    if let Some(wrap) = plan.wrap_offset {
        raw[ring + wrap..ring + header.ring_size as usize].fill(b' ');
    }
    let mut offset = start;
    for record in records {
        let after = offset + record.width;
        record.write(&mut raw[offset..after]);
        #[cfg(test)]
        interrupt_append("record");
        offset = after;
    }
    for (address, checkpoint) in checkpoints {
        raw[address..address + ENTRY].copy_from_slice(&checkpoint);
    }
    #[cfg(test)]
    interrupt_append("written");
    write_control(raw, 1 - active, &published);
    #[cfg(test)]
    interrupt_append("published");
    publish_hint(raw, plan.next_header.newest_seq);
    Ok(plan.next_header)
}

#[cfg(test)]
fn interrupt_append(stage: &str) {
    if std::env::var("PLASMITE_TEST_INTERRUPT_TEXT_APPEND").as_deref() == Ok(stage) {
        std::process::exit(93);
    }
}

pub(crate) fn geometry(file_size: u64) -> Option<PoolHeader> {
    if !(MIN_FILE..=MAX_FILE).contains(&file_size) {
        return None;
    }
    let entries = (file_size - INDEX as u64).div_ceil(CHECKPOINT_SPAN) + 1;
    let index_capacity = u32::try_from(entries).ok()?;
    let ring_offset = INDEX as u64 + entries * ENTRY as u64;
    let ring_size = file_size.checked_sub(ring_offset)? / 64 * 64;
    Some(PoolHeader {
        file_size,
        index_offset: INDEX as u64,
        index_capacity,
        ring_offset,
        ring_size,
        head_off: 0,
        tail_off: 0,
        oldest_seq: 0,
        newest_seq: 0,
    })
}

pub(crate) fn checked_geometry(file_size: u64) -> Result<PoolHeader, Error> {
    geometry(file_size).ok_or_else(|| {
        Error::new(ErrorKind::Usage).with_message(format!(
            "plaintext pool size {file_size} bytes is outside {MIN_FILE}..={MAX_FILE} bytes"
        ))
    })
}

const CONTROL_JSON: &[u8; 228] = br#"{"kind":"control","generation":"00000000000000000000","oldest":"00000000000000000000","newest":"00000000000000000000","head":"00000000000000000000","tail":"00000000000000000000","last":"00000000000000000000","crc32c":"00000000"}"#;
const CONTROL_FIELDS: [usize; 6] = [32, 64, 96, 126, 156, 186];
const CONTROL_CRC: usize = 218;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Control {
    generation: Decimal,
    oldest: Decimal,
    newest: Decimal,
    head: Decimal,
    tail: Decimal,
    last: Decimal,
}

impl Control {
    fn from_header(header: PoolHeader, generation: u64, last: Option<u64>) -> Self {
        Self {
            generation: Decimal(generation),
            oldest: Decimal(header.oldest_seq),
            newest: Decimal(header.newest_seq),
            head: Decimal(header.ring_offset + header.head_off),
            tail: Decimal(last.map_or(0, |_| header.ring_offset + header.tail_off)),
            last: Decimal(last.unwrap_or(0)),
        }
    }

    fn encode(self) -> [u8; CONTROL] {
        seal_control(self.fields())
    }

    fn fields(self) -> [u8; CONTROL] {
        let mut block = [b' '; CONTROL];
        block[..CONTROL_JSON.len()].copy_from_slice(CONTROL_JSON);
        block[CONTROL - 1] = b'\n';
        let values = [
            self.generation,
            self.oldest,
            self.newest,
            self.head,
            self.tail,
            self.last,
        ];
        for (at, value) in CONTROL_FIELDS.into_iter().zip(values) {
            write_decimal(&mut block[at..at + 20], value.0);
        }
        block
    }

    fn decode(raw: &[u8]) -> Option<Self> {
        if raw.last() != Some(&b'\n')
            || !raw[CONTROL_JSON.len()..CONTROL - 1]
                .iter()
                .all(|b| *b == b' ')
        {
            return None;
        }
        if !fixed_fields(raw, CONTROL_JSON, &CONTROL_FIELDS, &[CONTROL_CRC]) {
            return None;
        }
        let block = raw.try_into().ok()?;
        verify_fixed_crc::<CONTROL>(block, CONTROL_CRC)?;
        let [generation, oldest, newest, head, tail, last] =
            CONTROL_FIELDS.map(|at| read_decimal(&raw[at..at + 20]).map(Decimal));
        Some(Self {
            generation: generation?,
            oldest: oldest?,
            newest: newest?,
            head: head?,
            tail: tail?,
            last: last?,
        })
    }
}

fn seal_control(mut block: [u8; CONTROL]) -> [u8; CONTROL] {
    let crc = crc32c(&block);
    write_hex(&mut block[CONTROL_CRC..CONTROL_CRC + 8], crc);
    block
}

fn write_control(raw: &mut [u8], slot: usize, bytes: &[u8; CONTROL]) {
    raw[CONTROLS + slot * CONTROL..CONTROLS + (slot + 1) * CONTROL].copy_from_slice(bytes);
}

fn next_generation(generation: u64) -> Result<u64, Error> {
    generation.checked_add(1).ok_or_else(|| {
        Error::new(ErrorKind::Usage)
            .with_message("plaintext control generation exhausted; create a new pool")
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Checksum(u32);

impl Serialize for Checksum {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:08x}", self.0))
    }
}

impl<'de> Deserialize<'de> for Checksum {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = <&str>::deserialize(deserializer)?;
        if source.len() != 8
            || !source
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(serde::de::Error::custom(
                "expected eight lowercase hexadecimal digits",
            ));
        }
        u32::from_str_radix(source, 16)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

fn fixed<const N: usize>(value: &impl Serialize) -> Result<[u8; N], Error> {
    let json = serde_json::to_vec(value)
        .map_err(|err| corrupt("cannot encode plaintext metadata").with_source(err))?;
    if json.len() >= N {
        return Err(
            Error::new(ErrorKind::Usage).with_message("plaintext metadata exceeds its record")
        );
    }
    let mut block = [b' '; N];
    block[..json.len()].copy_from_slice(&json);
    block[N - 1] = b'\n';
    Ok(block)
}

fn crc_field(raw: &[u8], name: &[u8]) -> Option<usize> {
    let at = raw.windows(name.len()).rposition(|window| window == name)? + name.len();
    (raw.get(at + 8) == Some(&b'"')).then_some(at)
}

fn checked_fixed<const N: usize>(value: &impl Serialize) -> Result<[u8; N], Error> {
    let mut block = fixed(value)?;
    let field = crc_field(&block, b"\"crc32c\":\"")
        .ok_or_else(|| corrupt("encoded record has no checksum"))?;
    let crc = crc32c(&block);
    block[field..field + 8].copy_from_slice(format!("{crc:08x}").as_bytes());
    Ok(block)
}

fn verify_block(raw: &[u8], scratch: &mut [u8], name: &[u8]) -> Option<()> {
    let at = crc_field(raw, name)?;
    let expected = u32::from_str_radix(std::str::from_utf8(&raw[at..at + 8]).ok()?, 16).ok()?;
    scratch.get_mut(..raw.len())?.copy_from_slice(raw);
    scratch[at..at + 8].fill(b'0');
    (crc32c(&scratch[..raw.len()]) == expected).then_some(())
}

fn checked_object<T: serde::de::DeserializeOwned, const N: usize>(raw: &[u8]) -> Option<T> {
    if raw.last() != Some(&b'\n') {
        return None;
    }
    let mut scratch = [0; N];
    verify_block(raw, &mut scratch, b"\"crc32c\":\"")?;
    serde_json::from_slice(raw).ok()
}

#[derive(Serialize, Deserialize)]
struct Description {
    kind: String,
    #[serde(flatten)]
    pool: PoolDescription,
    crc32c: Checksum,
}

fn encode_description(description: &PoolDescription) -> Result<[u8; DESCRIPTION], Error> {
    checked_fixed(&Description {
        kind: "description".into(),
        pool: description.clone(),
        crc32c: Checksum(0),
    })
}

pub(crate) fn write_description(
    raw: &mut [u8],
    description: &PoolDescription,
) -> Result<(usize, usize), Error> {
    raw[GUIDE..CONTROLS].copy_from_slice(&encode_description(description)?);
    Ok((GUIDE, DESCRIPTION))
}

pub(crate) fn description(raw: &[u8]) -> Result<PoolDescription, Error> {
    let description: Description = checked_object::<_, DESCRIPTION>(&raw[GUIDE..CONTROLS])
        .ok_or_else(|| corrupt("plaintext pool description checksum or syntax is invalid"))?;
    if description.kind != "description" {
        return Err(corrupt("invalid plaintext pool description record"));
    }
    Ok(description.pool)
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    kind: String,
    seq: Decimal,
    at: Decimal,
    crc32c: Checksum,
}

fn encode_checkpoint(seq: u64, at: u64) -> Result<[u8; ENTRY], Error> {
    checked_fixed(&Checkpoint {
        kind: "checkpoint".into(),
        seq: Decimal(seq),
        at: Decimal(at),
        crc32c: Checksum(0),
    })
}

fn checkpoint_address(header: PoolHeader, seq: u64) -> usize {
    INDEX + ((seq / STRIDE) % u64::from(header.index_capacity)) as usize * ENTRY
}

pub(crate) fn checkpoint(raw: &[u8], header: PoolHeader, seq: u64) -> Option<(u64, usize)> {
    let anchor = seq / STRIDE * STRIDE;
    if anchor == 0 || anchor < header.oldest_seq {
        return None;
    }
    let start = checkpoint_address(header, anchor);
    let checkpoint: Checkpoint = checked_object::<_, ENTRY>(raw.get(start..start + ENTRY)?)?;
    let offset = checkpoint.at.0.checked_sub(header.ring_offset)?;
    if checkpoint.kind != "checkpoint" || checkpoint.seq.0 != anchor || offset >= header.ring_size {
        return None;
    }
    Some((anchor, offset as usize))
}

pub(crate) fn frame_len(payload: usize) -> Option<usize> {
    if payload > MAX_PAYLOAD_ABS {
        return None;
    }
    Some(
        PREFIX
            .checked_add(payload)?
            .checked_add(2)?
            .checked_add(63)?
            & !63,
    )
}

// Twenty sequence digits and a thirty-byte timestamp, plus the JSON syntax.
const MAX_LINE_PREFIX: usize = 68;

pub(crate) struct LinePrefix {
    bytes: [u8; MAX_LINE_PREFIX],
    len: usize,
}

impl LinePrefix {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

pub(crate) fn line_prefix(seq: u64, time: u64) -> Result<LinePrefix, Error> {
    let mut bytes = [0; MAX_LINE_PREFIX];
    let mut output = bytes.as_mut_slice();
    write!(output, r#"{{"seq":{seq},"time":""#).expect("sequence fits in line prefix");
    crate::api::write_ts(time, &mut output)?;
    output
        .write_all(b"\",")
        .expect("suffix fits in line prefix");
    let len = MAX_LINE_PREFIX - output.len();
    Ok(LinePrefix { bytes, len })
}

pub(crate) fn max_record_len(body: &[u8]) -> Option<usize> {
    // The stored prefix replaces the opening brace of the body.
    frame_len(MAX_LINE_PREFIX.checked_add(body.len().checked_sub(1)?)?)
}

const PREFIX_JSON: &[u8; PREFIX] = br#"{"kind":"message","seq":"00000000000000000000","time_ns":"00000000000000000000","body_bytes":"00000000000000000000","body_crc32c":"00000000","header_crc32c":"00000000"}"#;
const PREFIX_FIELDS: [usize; 3] = [25, 58, 94];
const BODY_CRC: usize = 131;
const HEADER_CRC: usize = 158;

fn write_decimal(bytes: &mut [u8], mut value: u64) {
    bytes.fill(b'0');
    for byte in bytes.iter_mut().rev() {
        if value == 0 {
            break;
        }
        *byte = b'0' + (value % 10) as u8;
        value /= 10;
    }
}

fn read_decimal(bytes: &[u8]) -> Option<u64> {
    let (leading, last) = bytes.split_first()?;
    let high = match leading {
        b'0' => 0,
        b'1' => 10_000_000_000_000_000_000,
        _ => return None,
    };
    // Nineteen remaining decimal digits always fit into u64.
    let mut value = 0u64;
    // Most offsets and sequences occupy only the last few digits.
    let mut digits = last;
    if high == 0 {
        while let Some(rest) = digits.strip_prefix(b"0000") {
            digits = rest;
        }
    }
    for &byte in digits {
        let n = byte.wrapping_sub(b'0');
        if n > 9 {
            return None;
        }
        value = value * 10 + u64::from(n);
    }
    value.checked_add(high)
}

fn write_hex(bytes: &mut [u8], mut value: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes.iter_mut().rev() {
        *byte = HEX[(value & 15) as usize];
        value >>= 4;
    }
}

fn read_hex(bytes: &[u8]) -> Option<u32> {
    let mut value = 0;
    for &byte in bytes {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => return None,
        };
        value = (value << 4) | u32::from(digit);
    }
    Some(value)
}

fn verify_fixed_crc<const N: usize>(raw: &[u8; N], at: usize) -> Option<()> {
    let mut scratch = *raw;
    scratch[at..at + 8].fill(b'0');
    // Match the canonical lowercase bytes without branching on each hex digit.
    let mut expected = [0; 8];
    write_hex(&mut expected, crc32c(&scratch));
    (raw[at..at + 8] == expected).then_some(())
}

// Let the compiler specialize the comparisons for the two fixed layouts.
#[inline]
fn fixed_fields(raw: &[u8], template: &[u8], decimals: &[usize], checksums: &[usize]) -> bool {
    let mut start = 0;
    for (at, width) in decimals
        .iter()
        .map(|&at| (at, 20))
        .chain(checksums.iter().map(|&at| (at, 8)))
    {
        if raw[start..at] != template[start..at] {
            return false;
        }
        start = at + width;
    }
    raw[start..template.len()] == template[start..]
}

fn encode_prefix(seq: u64, time: u64, len: usize, body_crc: u32) -> [u8; PREFIX] {
    let mut prefix = *PREFIX_JSON;
    for (at, value) in PREFIX_FIELDS.into_iter().zip([seq, time, len as u64]) {
        write_decimal(&mut prefix[at..at + 20], value);
    }
    write_hex(&mut prefix[BODY_CRC..BODY_CRC + 8], body_crc);
    let crc = crc32c(&prefix);
    write_hex(&mut prefix[HEADER_CRC..HEADER_CRC + 8], crc);
    prefix
}

pub(crate) fn read_frame(
    raw: &[u8],
    header: PoolHeader,
    offset: usize,
    check_body: bool,
) -> Result<ReadResult<'_>, Error> {
    read_frame_with_limit(raw, header, offset, check_body, usize::MAX)
}

pub(crate) fn read_frame_with_limit(
    raw: &[u8],
    header: PoolHeader,
    offset: usize,
    check_body: bool,
    max_bytes: usize,
) -> Result<ReadResult<'_>, Error> {
    let ring = header.ring_offset as usize;
    if offset >= header.ring_size as usize || !offset.is_multiple_of(64) {
        return Ok(ReadResult::FellBehind);
    }
    let end = ring + header.ring_size as usize;
    let start = ring + offset;
    if end - start < MIN_RECORD || raw[start] == b' ' {
        // A torn write can leave the start of the wrap blank but old
        // records in its final sector. Only skip a complete run of spaces.
        if !raw[start..end].iter().all(|&byte| byte == b' ') {
            return Ok(ReadResult::FellBehind);
        }
        return Ok(ReadResult::Wrap);
    }
    let prefix = raw[start..start + PREFIX].as_array::<PREFIX>().unwrap();
    if !fixed_fields(prefix, PREFIX_JSON, &PREFIX_FIELDS, &[BODY_CRC, HEADER_CRC])
        || verify_fixed_crc(prefix, HEADER_CRC).is_none()
    {
        return Ok(ReadResult::FellBehind);
    }
    let [seq, time, len] = PREFIX_FIELDS.map(|at| read_decimal(&prefix[at..at + 20]));
    let (Some(seq), Some(time), Some(len)) = (seq, time, len) else {
        return Err(corrupt("invalid plaintext frame decimal"));
    };
    let len = usize::try_from(len)
        .ok()
        .filter(|&len| len <= MAX_PAYLOAD_ABS && len > 0)
        .ok_or_else(|| corrupt("invalid plaintext frame size"))?;
    let width = frame_len(len)
        .filter(|&width| width <= end - start)
        .ok_or_else(|| corrupt("plaintext record exceeds ring bounds"))?;
    if len > max_bytes {
        return Ok(ReadResult::TooLarge);
    }
    let record_end = start + width;
    let line_start = record_end - 1 - len;
    let payload = &raw[line_start..record_end - 1];
    if raw[line_start - 1] != b'\n' || raw[record_end - 1] != b'\n' {
        return Err(corrupt("invalid plaintext record line ending").with_seq(seq));
    }
    if check_body {
        if !raw[start + PREFIX..line_start - 1]
            .iter()
            .all(|&b| b == b' ')
        {
            return Err(corrupt("invalid plaintext record padding").with_seq(seq));
        }
        let checksum = read_hex(&prefix[BODY_CRC..BODY_CRC + 8])
            .ok_or_else(|| corrupt("invalid plaintext frame body checksum").with_seq(seq))?;
        if crc32c(payload) != checksum || !payload.starts_with(line_prefix(seq, time)?.as_bytes()) {
            return Err(
                corrupt("plaintext frame body checksum or identity mismatch")
                    .with_seq(seq)
                    .with_offset(start as u64),
            );
        }
    }
    Ok(ReadResult::Message {
        frame: FrameView {
            seq,
            time,
            flags: CANONICAL_TEXT,
            payload,
        },
        next_off: (offset + width) % header.ring_size as usize,
    })
}

pub(crate) fn hint_bits(seq: u64) -> u64 {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0; 8];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = ALPHABET[((seq >> (42 - index * 6)) & 63) as usize];
    }
    u64::from_ne_bytes(bytes)
}

pub(crate) fn hint_generation(raw: &[u8]) -> u64 {
    load_hint(raw).to_ne_bytes().into_iter().fold(0, |n, byte| {
        let bits = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return n << 6,
        };
        (n << 6) | u64::from(bits)
    })
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn hint_word(raw: &[u8]) -> &AtomicU64 {
    // Mappings start at a page boundary. The eight ASCII hint bytes are
    // aligned and only atomically accessed once the file is published.
    unsafe { AtomicU64::from_ptr(raw.as_ptr().add(WAKE_WORD).cast_mut().cast()) }
}

#[cfg(target_os = "linux")]
fn hint_half(raw: &[u8], offset: usize) -> &std::sync::atomic::AtomicU32 {
    // Use the futex word's access width for every live access to those bytes.
    unsafe {
        std::sync::atomic::AtomicU32::from_ptr(
            raw.as_ptr().add(WAKE_WORD + offset).cast_mut().cast(),
        )
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn hint_futex(raw: &[u8]) -> &std::sync::atomic::AtomicU32 {
    hint_half(raw, 4)
}

#[cfg(target_os = "linux")]
fn publish_hint(raw: &[u8], seq: u64) {
    let bytes = hint_bits(seq).to_ne_bytes();
    hint_half(raw, 0).store(
        u32::from_ne_bytes(bytes[..4].try_into().expect("four hint bytes")),
        Ordering::Release,
    );
    hint_futex(raw).store(
        u32::from_ne_bytes(bytes[4..].try_into().expect("four hint bytes")),
        Ordering::Release,
    );
}

#[cfg(target_os = "linux")]
fn load_hint(raw: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    bytes[4..].copy_from_slice(&hint_futex(raw).load(Ordering::Acquire).to_ne_bytes());
    bytes[..4].copy_from_slice(&hint_half(raw, 0).load(Ordering::Acquire).to_ne_bytes());
    u64::from_ne_bytes(bytes)
}

#[cfg(not(target_os = "linux"))]
fn publish_hint(raw: &[u8], seq: u64) {
    hint_word(raw).store(hint_bits(seq), Ordering::Release);
}

#[cfg(not(target_os = "linux"))]
fn load_hint(raw: &[u8]) -> u64 {
    hint_word(raw).load(Ordering::Acquire)
}

pub(crate) fn validate_records(
    header: PoolHeader,
    last_offset: Option<usize>,
    raw: &[u8],
) -> Result<Option<u64>, Error> {
    header.validate(raw.len() as u64)?;
    if header.oldest_seq == 0 {
        return Ok(None);
    }
    let mut offset = header.tail_off as usize;
    let mut last = None;
    for expected in header.oldest_seq..=header.newest_seq {
        let result =
            if offset != 0 && matches!(read_frame(raw, header, offset, false)?, ReadResult::Wrap) {
                offset = 0;
                read_frame(raw, header, offset, true)
            } else {
                read_frame(raw, header, offset, true)
            };
        match result {
            Ok(ReadResult::Message { frame, next_off }) if frame.seq == expected => {
                frame.into_owned().into_view().map_err(|err| {
                    err.with_seq(last.unwrap_or_default())
                        .with_offset(offset as u64)
                })?;
                if expected == header.newest_seq && Some(offset) != last_offset {
                    return Err(corrupt("plaintext newest record does not start at last")
                        .with_seq(last.unwrap_or_default())
                        .with_offset(offset as u64));
                }
                last = Some(expected);
                offset = next_off;
            }
            Err(error) => {
                return Err(error
                    .with_seq(last.unwrap_or_default())
                    .with_offset(offset as u64));
            }
            _ => {
                return Err(corrupt("plaintext retained sequence mismatch")
                    .with_seq(last.unwrap_or_default())
                    .with_offset(offset as u64));
            }
        }
    }
    if offset != header.head_off as usize {
        return Err(
            corrupt("plaintext head does not follow newest record").with_seq(header.newest_seq)
        );
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Feed, Pool, PoolOptions, Read};
    use serde_json::json;

    #[test]
    fn validation_rejects_a_checksummed_control_with_the_wrong_last_address() {
        use crate::api::{LocalClient, PoolRef, ValidationStatus};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("events");
        let mut pool = Pool::create(&path, PoolOptions::new(MIN_FILE)).unwrap();
        for n in 1..=2 {
            pool.feed(&json!({"n":n}), Feed::new()).unwrap();
        }
        drop(pool);
        let mut raw = std::fs::read(&path).unwrap();
        let (slot, mut control, _) = Layout::open(&raw).unwrap().controls(&raw).unwrap();
        control.last = control.tail;
        write_control(&mut raw, slot, &control.encode());
        std::fs::write(&path, raw).unwrap();

        let report = LocalClient::new()
            .validate_pool(&PoolRef::path(path))
            .unwrap();
        assert_eq!(report.status, ValidationStatus::Corrupt);
        assert!(report.issues[0].message.contains("last"));
    }

    #[test]
    fn process_interruption_exposes_only_published_plaintext_records() {
        const CHILD_PATH: &str = "PLASMITE_TEXT_INTERRUPT_TEST_POOL";
        const CHILD_BATCH: &str = "PLASMITE_TEXT_INTERRUPT_TEST_BATCH";
        let large = json!({"data":"z".repeat(14000)});
        let batch = [
            json!({"part":1,"data":"z".repeat(7000)}),
            json!({"part":2,"data":"z".repeat(7000)}),
        ];
        if let Some(path) = std::env::var_os(CHILD_PATH) {
            let mut pool = Pool::open(path).unwrap();
            if std::env::var_os(CHILD_BATCH).is_some() {
                let bodies = batch
                    .iter()
                    .map(|data| {
                        crate::view::MessageView::from_text_value(data, &[], None, None)
                            .unwrap()
                            .text_body()
                            .unwrap()
                            .to_vec()
                    })
                    .collect::<Vec<_>>();
                pool.append_prepared_text_batch(&bodies, crate::api::Durability::Fast)
                    .unwrap();
            } else {
                pool.feed(&large, Feed::default()).unwrap();
            }
            panic!("append should have exited at the selected stage");
        }

        let directory = tempfile::tempdir().unwrap();
        for (stage, batched, committed) in [
            ("retired", false, 0),
            ("written", false, 0),
            ("published", false, 1),
            ("record", true, 0),
            ("written", true, 0),
            ("published", true, 2),
        ] {
            let path = directory.path().join(format!("{stage}-{batched}"));
            let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
            for n in 1..=180 {
                writer.feed(&json!({"n":n}), Feed::default()).unwrap();
            }
            let last = writer.bounds().unwrap().newest_seq.unwrap();
            let listener = Pool::open(&path).unwrap();
            let mut snapshot = listener.fetch(Read::last(1)).unwrap();
            drop(writer);
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            if batched {
                child.env(CHILD_BATCH, "1");
            }
            let child = child.args([
                    "--exact",
                    "core::text_pool::tests::process_interruption_exposes_only_published_plaintext_records",
                ])
                .env(CHILD_PATH, &path)
                .env("PLASMITE_TEST_INTERRUPT_TEXT_APPEND", stage)
                .output()
                .unwrap();
            assert_eq!(child.status.code(), Some(93), "{stage}: {child:?}");

            let mut writer = Pool::open(path).unwrap();
            let expected_last = last + committed;
            let bounds = writer.bounds().unwrap();
            if let Some(first) = bounds.oldest_seq {
                assert_eq!(bounds.newest_seq, Some(expected_last), "{stage}");
                let mut reader = writer.fetch(Read::default()).unwrap();
                for expected in first..=expected_last {
                    let message = reader.next_message().unwrap().unwrap();
                    assert_eq!(message.seq, expected, "{stage}");
                    let data = if expected > last && batched {
                        batch[(expected - last - 1) as usize].clone()
                    } else if expected > last {
                        large.clone()
                    } else {
                        json!({"n":expected})
                    };
                    assert_eq!(message.data().unwrap(), &data, "{stage}");
                }
                assert!(reader.next_message().unwrap().is_none(), "{stage}");
            } else {
                let gap = snapshot.next_message().unwrap_err();
                assert_eq!(
                    (gap.missing(), gap.next_seq()),
                    (Some(last), Some(last + 1))
                );
                assert!(
                    committed == 0,
                    "{stage}: committed records must be readable"
                );
            }
            let next = writer
                .feed(&json!({"n":expected_last + 1}), Feed::default())
                .unwrap();
            assert_eq!(next.seq, expected_last + 1, "{stage}");
        }
    }

    #[test]
    fn follow_reads_a_replacement_that_ends_at_the_previous_head() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("events");
        let mut writer = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        let large = json!({"data":"z".repeat(10000)});
        writer.feed(&large, Feed::default()).unwrap();
        let listener = Pool::open(&path).unwrap();
        let mut live = listener.follow(Read::default()).unwrap();
        writer.feed(&large, Feed::default()).unwrap();
        assert_eq!(writer.bounds().unwrap().oldest_seq, Some(2));
        assert_eq!(live.next_message().unwrap().unwrap().seq, 2);
    }

    #[test]
    fn history_reads_start_at_the_next_sequence_after_every_record_was_retired() {
        use crate::api::Since;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("events");
        let layout = Layout::create(MIN_FILE).unwrap();
        let mut raw = vec![b' '; MIN_FILE as usize];
        layout
            .initialize(&mut raw, &PoolDescription::default(), 180)
            .unwrap();
        std::fs::write(&path, raw).unwrap();

        let pool = Pool::open(&path).unwrap();
        let mut writer = Pool::open(&path).unwrap();
        let mut oldest = pool.follow(Read::since(Since::Oldest)).unwrap();
        let mut last = pool.follow(Read::last(1)).unwrap();
        assert!(pool.fetch(Read::default()).unwrap().next().is_none());

        let missed = pool
            .follow(Read::after(179))
            .err()
            .expect("sequence 180 was retired");
        assert_eq!(
            (missed.missing(), missed.next_seq()),
            (Some(180), Some(181))
        );

        let message = writer.feed(&json!({"new":true}), Feed::default()).unwrap();
        assert_eq!(message.seq, 181);
        assert_eq!(oldest.next_message().unwrap().unwrap().seq, 181);
        assert_eq!(last.next_message().unwrap().unwrap().seq, 181);
    }

    #[test]
    fn info_checks_boundary_message_data() {
        use crate::core::pool::{AppendOptions, Durability};
        let dir = tempfile::tempdir().unwrap();
        let mut pool = Pool::create(dir.path().join("events"), PoolOptions::new(32768)).unwrap();
        pool.feed(&json!({"n":1}), Feed::default()).unwrap();
        let first = pool.info().unwrap().metrics.unwrap().age;
        assert!(first.oldest_time.is_some());
        assert_eq!(first.oldest_time, first.newest_time);

        // A valid frame checksum does not make an invalid typed body readable.
        let bad = br#"{"meta":{"tags":[],"types":{"/data/missing":"bytes/base64"}},"data":{}}"#;
        pool.append_stored(bad, AppendOptions::new(2, Durability::Fast))
            .unwrap();
        let age = pool.info().unwrap().metrics.unwrap().age;
        assert_eq!(age.oldest_time, first.oldest_time);
        assert!(age.newest_time.is_none());
        let mut reader = pool.fetch(Read::last(1)).unwrap();
        assert_eq!(
            reader.next().unwrap().unwrap_err().kind(),
            ErrorKind::Corrupt
        );
    }

    #[test]
    fn final_sequence_remains_readable_after_appends_exhaust_sequence_space() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("last.plasmite");
        let layout = Layout::create(MIN_FILE).unwrap();
        let mut bytes = vec![b' '; MIN_FILE as usize];
        layout
            .initialize(&mut bytes, &PoolDescription::default(), u64::MAX - 1)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();

        let mut pool = Pool::open(&path).unwrap();
        let receipt = pool.feed(&json!({"final": true}), Feed::default()).unwrap();
        assert_eq!(receipt.seq, u64::MAX);
        let published = std::fs::read(&path).unwrap();
        let error = pool
            .feed(&json!({"extra": true}), Feed::default())
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Usage);
        assert!(
            error
                .message()
                .unwrap()
                .contains("sequence space exhausted")
        );
        assert_eq!(std::fs::read(&path).unwrap(), published);

        let mut reader = pool.fetch(Read::default()).unwrap();
        let last = reader.next().unwrap().unwrap();
        assert_eq!(last.seq, u64::MAX);
        assert_eq!(last.data().unwrap(), &json!({"final": true}));
        assert!(reader.next().is_none());
    }

    #[test]
    fn repeated_stored_envelope_or_metadata_fields_are_corrupt() {
        for (field, body) in [
            ("data", &br#"{"meta":{"tags":[]},"data":{},"data":{}}"#[..]),
            (
                "meta",
                &br#"{"meta":{"tags":[]},"meta":{"tags":[]},"data":{}}"#[..],
            ),
            (
                "meta.tags",
                &br#"{"meta":{"tags":["other"],"tags":[]},"data":{}}"#[..],
            ),
            // Storage prepends the committed sequence when it writes the line.
            ("seq", &br#"{"meta":{"tags":[]},"data":{},"seq":1}"#[..]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("duplicates.plasmite");
            let mut pool = Pool::create(&path, PoolOptions::new(MIN_FILE)).unwrap();
            // Publish valid checksums around deliberately invalid JSON fields.
            pool.append_stored(
                body,
                crate::api::AppendOptions::new(0, crate::api::Durability::Fast),
            )
            .unwrap();
            let pool = Pool::open(&path).unwrap();
            let error = pool
                .fetch(Read::new())
                .unwrap()
                .next()
                .unwrap()
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Corrupt, "{field}");
            let mut reader = pool
                .follow(Read::since(crate::api::Since::Oldest).tags(["absent"]))
                .unwrap();
            let error = reader
                .next_cli_json(Some(std::time::Duration::ZERO))
                .err()
                .unwrap();
            assert_eq!(error.kind(), ErrorKind::Corrupt, "{field}");
        }
    }

    #[test]
    fn repeated_fields_in_stored_data_keep_the_last_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("duplicates-in-data.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(MIN_FILE)).unwrap();
        pool.append_stored(
            br#"{"meta":{"tags":[]},"data":{"value":1,"value":2}}"#,
            crate::api::AppendOptions::new(0, crate::api::Durability::Fast),
        )
        .unwrap();
        let pool = Pool::open(&path).unwrap();
        let message = pool.fetch(Read::new()).unwrap().next().unwrap().unwrap();
        assert_eq!(message.data().unwrap(), &json!({"value": 2}));
    }

    #[test]
    fn plaintext_format_geometry_bounds() {
        assert!(geometry(MIN_FILE - 1).is_none());
        assert!(geometry(MIN_FILE).is_some());
        let largest = geometry(MAX_FILE).unwrap();
        assert_eq!(largest.index_capacity, u32::MAX);
        assert!(geometry(MAX_FILE + 1).is_none());

        for size in [MIN_FILE - 1, MAX_FILE + 1] {
            let Err(error) = Layout::create(size) else {
                panic!("accepted an out-of-range plaintext pool size");
            };
            assert_eq!(error.kind(), ErrorKind::Usage);
            let message = error.message().unwrap();
            assert!(message.contains(&size.to_string()));
            assert!(message.contains(&format!("{MIN_FILE}..={MAX_FILE}")));
        }
    }

    #[test]
    fn message_line_limit_includes_storage_alignment() {
        let width = frame_len(MAX_PAYLOAD_ABS).unwrap();
        assert!(width.is_multiple_of(64));
        assert_eq!(width, MAX_PAYLOAD_ABS + 192);
        assert!(frame_len(MAX_PAYLOAD_ABS + 1).is_none());
        assert!(frame_len(usize::MAX).is_none());
    }

    #[test]
    fn retirement_crosses_padding_and_clears_the_partial_record() {
        let layout = Layout::create(MIN_FILE).unwrap();
        let mut raw = vec![b' '; MIN_FILE as usize];
        layout
            .initialize(&mut raw, &PoolDescription::default(), 0)
            .unwrap();
        let small = br#"{"meta":{"tags":[]},"data":{"value":"small"}}"#;
        let time = 1_797_366_000_000_000_000;
        let width = PreparedRecord::new(1, time, small).unwrap().width;
        let capacity = layout.header.ring_size as usize / width;
        // Leave one old record before the wrap padding, with the rest at zero.
        for _ in 0..2 * capacity - 1 {
            layout.append(&mut raw, small, time, false).unwrap();
        }
        let old = layout.header(&raw).unwrap();
        assert_eq!(old.head_off, old.tail_off);
        let larger =
            serde_json::to_vec(&json!({"meta":{"tags":[]},"data":{"value":"x".repeat(128)}}))
                .unwrap();
        let header = layout
            .append(&mut raw, &larger, time, true)
            .unwrap()
            .unwrap();
        assert_eq!(header.oldest_seq, old.oldest_seq + 3);
        let ring = &raw[header.ring_offset as usize..];
        assert!(ring[old.tail_off as usize..].iter().all(|&b| b == b' '));
        assert!(header.head_off < header.tail_off);
        assert!(
            ring[header.head_off as usize..header.tail_off as usize]
                .iter()
                .all(|&b| b == b' ')
        );
        let (_, last) = layout.header_with_last(&raw).unwrap();
        validate_records(header, last, &raw).unwrap();
    }

    #[test]
    fn wrap_requires_spaces_to_the_end_of_the_ring() {
        let mut file = vec![b' '; 32768];
        let header = geometry(file.len() as u64).unwrap();
        let end = (header.ring_offset + header.ring_size) as usize;
        for remaining in [64, 4096] {
            let offset = header.ring_size as usize - remaining;
            file[end - 1] = b' ';
            assert!(matches!(
                read_frame(&file, header, offset, true),
                Ok(ReadResult::Wrap)
            ));
            file[end - 1] = b'x';
            for check_body in [false, true] {
                assert!(matches!(
                    read_frame(&file, header, offset, check_body),
                    Ok(ReadResult::FellBehind)
                ));
            }
        }
    }

    #[test]
    fn corrupt_length_is_rejected_even_with_a_valid_prefix_checksum() {
        let mut file = vec![b' '; 32768];
        let header = geometry(file.len() as u64).unwrap();
        let start = header.ring_offset as usize;
        let len_at = PREFIX_FIELDS[2];
        for len in [
            0,
            header.ring_size + 1,
            MAX_PAYLOAD_ABS as u64 + 1,
            u64::MAX,
        ] {
            let mut prefix = encode_prefix(1, 0, 1, crc32c(b"x"));
            write_decimal(&mut prefix[len_at..len_at + 20], len);
            prefix[HEADER_CRC..HEADER_CRC + 8].fill(b'0');
            let check = crc32c(&prefix);
            write_hex(&mut prefix[HEADER_CRC..HEADER_CRC + 8], check);
            file[start..start + PREFIX].copy_from_slice(&prefix);
            for check_body in [false, true] {
                let Err(error) = read_frame(&file, header, 0, check_body) else {
                    panic!("accepted impossible frame length {len}");
                };
                assert_eq!(error.kind(), ErrorKind::Corrupt);
            }
        }
    }

    #[test]
    fn longest_identity_matches_the_batch_size_bound() {
        let prefix = line_prefix(u64::MAX, u64::MAX).unwrap();
        assert_eq!(prefix.as_bytes().len(), MAX_LINE_PREFIX);
        for len in 1..=128 {
            assert_eq!(
                max_record_len(&[0; 128][..len]),
                frame_len(prefix.as_bytes().len() + len - 1)
            );
        }
    }

    #[test]
    fn decimal_fields_reject_invalid_digits_and_overflow() {
        for i in 0..20 {
            let mut field = [b'0'; 20];
            field[i] = b'x';
            assert_eq!(read_decimal(&field), None);
        }
        assert_eq!(read_decimal(b"18446744073709551616"), None);
        assert_eq!(read_decimal(b"20000000000000000000"), None);
    }

    #[test]
    fn decimal_fields_replace_all_twenty_digits() {
        let mut field = [b'9'; 20];
        for value in [0, 1, 10, 12345, u64::MAX, 42] {
            write_decimal(&mut field, value);
            assert_eq!(field, format!("{value:020}").as_bytes());
            assert_eq!(read_decimal(&field), Some(value));
        }
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc32c(b"123456789"), 0xe306_9283);
        assert_eq!(
            !extend_crc32c(extend_crc32c(!0, b"12345678"), b"9"),
            0xe306_9283
        );
    }
}
