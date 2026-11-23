//! Purpose: Manage pool files (create/open), mmap access, locking, and append application.
//! Exports: `Pool`, `PoolOptions`, `AppendOptions`, `Durability`, `PoolHeader`, `Bounds`,
//! `PoolInfo`, `SeqOffsetCache`.
//! Role: IO boundary for the core: owns file handles/mmap and delegates planning to `plan`.
//! Invariants: All mutations hold an exclusive append lock across processes.
//! Invariants: Append writes mark frames `Writing` -> payload -> `Committed`; header persists last.
//! Invariants: Mapped lengths fit isize; validated headers keep offsets within that mapping.
//! Invariants: Header size is fixed (4096) and validated on open and refresh.
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use libc::{EACCES, EPERM};
use memmap2::MmapMut;

use crate::core::error::{Error, ErrorKind};
use crate::core::format;
use crate::core::frame::{self, FRAME_HEADER_LEN, FrameHeader, FrameState};
use crate::core::notify;
use crate::core::plan;
use crate::core::text_pool;
use crate::core::validate;

const MAGIC: [u8; 4] = *b"PLSM";
const ENDIANNESS_LE: u8 = 1;
const HEADER_SIZE: usize = 4096;
const NEWEST_SEQ_OFFSET: usize = 96;
// Pool descriptions use reserved bytes beyond the append header and wake word.
const DESCRIPTION_OFFSET: usize = 112;
const DESCRIPTION_LIMIT: usize = 1024;
const DESCRIPTION_SIZE: usize = 4 + 2 * DESCRIPTION_LIMIT;
// Native waiters use a reserved word as a disposable wake-up hint.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
const NOTIFY_OFFSET: usize = 104;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
macro_rules! crash_before_wake_for_tests {
    () => {
        #[cfg(test)]
        if std::env::var_os("PLASMITE_TEST_CRASH_BEFORE_WAKE").is_some() {
            std::process::exit(91);
        }
    };
}
const INDEX_SLOT_BYTES: u64 = 16;
const MAX_AUTO_INDEX_CAPACITY: u64 = 65_536;
const MIN_RING_SIZE_FOR_INDEX: u64 = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolHeader {
    pub file_size: u64,
    pub index_offset: u64,
    pub index_capacity: u32,
    pub ring_offset: u64,
    pub ring_size: u64,
    pub flags: u64,
    pub head_off: u64,
    pub tail_off: u64,
    pub tail_next_off: u64,
    pub oldest_seq: u64,
    pub newest_seq: u64,
}

impl PoolHeader {
    fn new(file_size: u64, index_capacity: u32) -> Result<Self, Error> {
        let index_offset = HEADER_SIZE as u64;
        let index_bytes = (index_capacity as u64)
            .checked_mul(INDEX_SLOT_BYTES)
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("index capacity too large"))?;
        let ring_offset = index_offset
            .checked_add(index_bytes)
            .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("index capacity too large"))?;
        if file_size <= ring_offset {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("file_size must exceed header and index size")
                .with_hint(format!(
                    "Choose a file size greater than {ring_offset} bytes."
                )));
        }
        let ring_size = file_size - ring_offset;
        Ok(Self {
            file_size,
            index_offset,
            index_capacity,
            ring_offset,
            ring_size,
            flags: 0,
            head_off: 0,
            tail_off: 0,
            tail_next_off: 0,
            oldest_seq: 0,
            newest_seq: 0,
        })
    }

    fn encode(&self) -> [u8; HEADER_SIZE] {
        let mut buf = [0u8; HEADER_SIZE];
        buf[0..4].copy_from_slice(&MAGIC);
        buf[4..8].copy_from_slice(&format::POOL_FORMAT_VERSION.to_le_bytes());
        buf[8] = ENDIANNESS_LE;

        write_u64(&mut buf, 16, self.file_size);
        write_u64(&mut buf, 24, self.index_offset);
        write_u32(&mut buf, 32, self.index_capacity);
        write_u64(&mut buf, 40, self.ring_offset);
        write_u64(&mut buf, 48, self.ring_size);
        write_u64(&mut buf, 56, self.flags);
        write_u64(&mut buf, 64, self.head_off);
        write_u64(&mut buf, 72, self.tail_off);
        write_u64(&mut buf, 80, self.tail_next_off);
        write_u64(&mut buf, 88, self.oldest_seq);
        write_u64(&mut buf, 96, self.newest_seq);

        buf
    }

    fn decode(buf: &[u8]) -> Result<Self, Error> {
        if buf.len() < HEADER_SIZE {
            return Err(Error::new(ErrorKind::Corrupt).with_message("header too small"));
        }
        if buf[0..4] != MAGIC {
            return Err(Error::new(ErrorKind::Corrupt).with_message("bad magic"));
        }
        let version = u32::from_le_bytes(read_4(buf, 4));
        if !format::SUPPORTED_POOL_FORMAT_VERSIONS.contains(&version) {
            return Err(format::pool_version_error(version));
        }
        if buf[8] != ENDIANNESS_LE {
            return Err(Error::new(ErrorKind::Corrupt).with_message("unsupported endianness"));
        }

        let file_size = read_u64(buf, 16);
        let index_offset = read_u64(buf, 24);
        let index_capacity = read_u32(buf, 32);
        let ring_offset = read_u64(buf, 40);
        let ring_size = read_u64(buf, 48);
        let flags = read_u64(buf, 56);
        let head_off = read_u64(buf, 64);
        let tail_off = read_u64(buf, 72);
        let tail_next_off = read_u64(buf, 80);
        let oldest_seq = read_u64(buf, 88);
        let newest_seq = read_u64(buf, 96);

        Ok(Self {
            file_size,
            index_offset,
            index_capacity,
            ring_offset,
            ring_size,
            flags,
            head_off,
            tail_off,
            tail_next_off,
            oldest_seq,
            newest_seq,
        })
    }

    pub(crate) fn is_plaintext(&self) -> bool {
        self.flags & text_pool::FLAG != 0
    }

    pub(crate) fn validate(&self, actual_file_size: u64) -> Result<(), Error> {
        if self.is_plaintext() {
            let expected = text_pool::geometry(actual_file_size);
            if expected.is_none_or(|expected| {
                expected.file_size != self.file_size
                    || expected.index_offset != self.index_offset
                    || expected.index_capacity != self.index_capacity
                    || expected.ring_offset != self.ring_offset
                    || expected.ring_size != self.ring_size
            }) {
                return Err(
                    Error::new(ErrorKind::Corrupt).with_message("invalid plaintext ring geometry")
                );
            }
            return Ok(());
        }
        if self.file_size == 0 {
            return Err(Error::new(ErrorKind::Corrupt).with_message("invalid file size"));
        }
        if self.file_size != actual_file_size {
            return Err(Error::new(ErrorKind::Corrupt).with_message("invalid file size"));
        }
        if self.index_offset != HEADER_SIZE as u64 {
            return Err(Error::new(ErrorKind::Corrupt).with_message("invalid index offset"));
        }
        let index_bytes = (self.index_capacity as u64)
            .checked_mul(INDEX_SLOT_BYTES)
            .ok_or_else(|| Error::new(ErrorKind::Corrupt).with_message("index size overflow"))?;
        let expected_ring_offset = self
            .index_offset
            .checked_add(index_bytes)
            .ok_or_else(|| Error::new(ErrorKind::Corrupt).with_message("ring offset overflow"))?;
        if self.ring_offset < HEADER_SIZE as u64 {
            return Err(Error::new(ErrorKind::Corrupt).with_message("invalid ring offset"));
        }
        if self.ring_offset != expected_ring_offset {
            return Err(Error::new(ErrorKind::Corrupt).with_message("ring offset mismatch"));
        }
        if self.ring_offset.checked_add(self.ring_size) != Some(self.file_size) {
            return Err(Error::new(ErrorKind::Corrupt).with_message("ring bounds mismatch"));
        }
        if self.ring_size == 0 {
            return Err(Error::new(ErrorKind::Corrupt).with_message("ring size is zero"));
        }
        let ring_size = self.ring_size;
        if self.head_off >= ring_size
            || self.tail_off >= ring_size
            || self.tail_next_off >= ring_size
        {
            return Err(Error::new(ErrorKind::Corrupt).with_message("header offset out of range"));
        }
        if !self.head_off.is_multiple_of(8)
            || !self.tail_off.is_multiple_of(8)
            || !self.tail_next_off.is_multiple_of(8)
        {
            return Err(Error::new(ErrorKind::Corrupt).with_message("header offset not aligned"));
        }
        // Empty pool is indicated by oldest_seq == 0. newest_seq is monotonic and may be non-zero
        // even when the pool is empty (e.g. after overwriting all messages).
        if self.oldest_seq != 0 && self.oldest_seq > self.newest_seq {
            return Err(Error::new(ErrorKind::Corrupt).with_message("seq bounds inverted"));
        }
        if self.oldest_seq == 0
            && (self.head_off != self.tail_off || self.tail_next_off != self.tail_off)
        {
            return Err(
                Error::new(ErrorKind::Corrupt).with_message("empty header offsets mismatch")
            );
        }
        Ok(())
    }
}

// Rust slices and pointer offsets must fit the process's signed address space.
// Check before creating a file or mapping it, so all later u64 -> usize offsets fit.
fn validate_mapped_size(file_size: u64) -> Result<(), Error> {
    let maximum = isize::MAX as u64;
    if file_size > maximum {
        return Err(Error::new(ErrorKind::Usage)
            .with_message(format!(
                "pool size exceeds this process's {maximum}-byte mapping limit"
            ))
            .with_hint("Choose a smaller pool or use a 64-bit Plasmite build."));
    }
    Ok(())
}

fn read_4(buf: &[u8], offset: usize) -> [u8; 4] {
    let mut out = [0u8; 4];
    out.copy_from_slice(&buf[offset..offset + 4]);
    out
}

fn read_u64(buf: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(read_8(buf, offset))
}

fn read_u32(buf: &[u8], offset: usize) -> u32 {
    let mut out = [0u8; 4];
    out.copy_from_slice(&buf[offset..offset + 4]);
    u32::from_le_bytes(out)
}

fn read_8(buf: &[u8], offset: usize) -> [u8; 8] {
    let mut out = [0u8; 8];
    out.copy_from_slice(&buf[offset..offset + 8]);
    out
}

fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Optional text and example that explain how to use a pool.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PoolDescription {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<serde_json::Value>,
}

impl PoolDescription {
    fn encode(&self) -> Result<[u8; DESCRIPTION_SIZE], Error> {
        let about = self.about.as_deref().unwrap_or_default().as_bytes();
        let example = match &self.example {
            Some(example) if example.is_object() => example.to_string(),
            Some(_) => {
                return Err(
                    Error::new(ErrorKind::Usage).with_message("pool example must be a JSON object")
                );
            }
            None => String::new(),
        };
        if about.len() > DESCRIPTION_LIMIT || example.len() > DESCRIPTION_LIMIT {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("pool description and example can each hold up to 1024 bytes"));
        }
        let mut bytes = [0; DESCRIPTION_SIZE];
        bytes[..2].copy_from_slice(&(about.len() as u16).to_le_bytes());
        bytes[2..4].copy_from_slice(&(example.len() as u16).to_le_bytes());
        bytes[4..4 + about.len()].copy_from_slice(about);
        bytes[4 + DESCRIPTION_LIMIT..4 + DESCRIPTION_LIMIT + example.len()]
            .copy_from_slice(example.as_bytes());
        Ok(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let invalid = || Error::new(ErrorKind::Corrupt).with_message("invalid pool description");
        let about_len = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
        let example_len = u16::from_le_bytes([bytes[2], bytes[3]]) as usize;
        if about_len > DESCRIPTION_LIMIT || example_len > DESCRIPTION_LIMIT {
            return Err(invalid());
        }
        let about = (about_len != 0)
            .then(|| {
                std::str::from_utf8(&bytes[4..4 + about_len])
                    .map(str::to_owned)
                    .map_err(|_| invalid())
            })
            .transpose()?;
        let start = 4 + DESCRIPTION_LIMIT;
        let example: Option<serde_json::Value> = (example_len != 0)
            .then(|| {
                serde_json::from_slice(&bytes[start..start + example_len]).map_err(|_| invalid())
            })
            .transpose()?;
        if example.as_ref().is_some_and(|value| !value.is_object()) {
            return Err(invalid());
        }
        Ok(Self { about, example })
    }
}

#[derive(Clone, Debug)]
pub struct PoolOptions {
    pub file_size: u64,
    pub index_capacity: Option<u32>,
    pub description: PoolDescription,
    plaintext: bool,
}

impl PoolOptions {
    pub fn new(file_size: u64) -> Self {
        Self {
            file_size,
            index_capacity: None,
            description: PoolDescription::default(),
            plaintext: false,
        }
    }

    pub fn with_index_capacity(mut self, index_capacity: u32) -> Self {
        self.index_capacity = Some(index_capacity);
        self
    }

    pub fn with_description(mut self, description: PoolDescription) -> Self {
        self.description = description;
        self
    }

    /// Create an independently readable plaintext pool.
    pub fn with_plaintext(mut self) -> Self {
        self.plaintext = true;
        self
    }

    fn resolved_index_capacity(&self) -> u32 {
        if let Some(explicit) = self.index_capacity {
            return explicit;
        }
        let candidate = (self.file_size / 256).min(MAX_AUTO_INDEX_CAPACITY);
        if candidate == 0 {
            return 0;
        }
        let usable_for_index = self
            .file_size
            .saturating_sub(HEADER_SIZE as u64 + MIN_RING_SIZE_FOR_INDEX);
        let max_by_budget = usable_for_index / INDEX_SLOT_BYTES;
        candidate.min(max_by_budget) as u32
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Durability {
    #[default]
    Fast,
    Flush,
}

#[derive(Clone, Copy, Debug)]
pub struct AppendOptions {
    pub timestamp_ns: u64,
    pub durability: Durability,
}

impl AppendOptions {
    pub fn new(timestamp_ns: u64, durability: Durability) -> Self {
        Self {
            timestamp_ns,
            durability,
        }
    }
}

impl Default for AppendOptions {
    fn default() -> Self {
        Self {
            timestamp_ns: 0,
            durability: Durability::Fast,
        }
    }
}

/// Bounded LRU cache mapping sequence numbers to ring offsets.
/// Use with `Pool::get_with_cache`; the cache is optional and must be passed explicitly.
#[derive(Debug, Clone)]
pub struct SeqOffsetCache {
    max_entries: usize,
    entries: HashMap<u64, usize>,
    order: VecDeque<u64>,
}

impl SeqOffsetCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    pub fn get(&mut self, seq: u64) -> Option<usize> {
        let offset = *self.entries.get(&seq)?;
        self.touch(seq);
        Some(offset)
    }

    pub fn insert(&mut self, seq: u64, offset: usize) {
        if self.max_entries == 0 {
            return;
        }
        if let std::collections::hash_map::Entry::Occupied(mut entry) = self.entries.entry(seq) {
            entry.insert(offset);
            self.touch(seq);
            return;
        }

        if self.entries.len() == self.max_entries
            && let Some(evict) = self.order.pop_back()
        {
            self.entries.remove(&evict);
        }

        self.entries.insert(seq, offset);
        self.order.push_front(seq);
    }

    pub fn remove(&mut self, seq: u64) {
        if self.entries.remove(&seq).is_none() {
            return;
        }
        if let Some(index) = self.order.iter().position(|item| *item == seq) {
            self.order.remove(index);
        }
    }

    fn touch(&mut self, seq: u64) {
        if let Some(index) = self.order.iter().position(|item| *item == seq) {
            self.order.remove(index);
        }
        self.order.push_front(seq);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bounds {
    pub oldest_seq: Option<u64>,
    pub newest_seq: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolInfo {
    pub path: PathBuf,
    pub file_size: u64,
    pub index_offset: u64,
    pub index_capacity: u32,
    pub index_size_bytes: u64,
    pub ring_offset: u64,
    pub ring_size: u64,
    pub bounds: Bounds,
    pub metrics: Option<PoolMetrics>,
    pub description: PoolDescription,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolMetrics {
    pub message_count: u64,
    pub seq_span: u64,
    pub utilization: PoolUtilization,
    pub age: PoolAgeMetrics,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolUtilization {
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub used_percent_hundredths: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolAgeMetrics {
    pub oldest_time: Option<String>,
    pub newest_time: Option<String>,
    pub oldest_age_ms: Option<u64>,
    pub newest_age_ms: Option<u64>,
}

pub struct Pool {
    pub(crate) source: Option<String>,
    path: PathBuf,
    // Derive the canonical wake-up name once, outside the append path.
    #[cfg(not(any(target_os = "linux", windows)))]
    notify_name: String,
    #[cfg(not(any(target_os = "linux", windows)))]
    notify_writer: Option<notify::PoolSemaphore>,
    #[cfg(windows)]
    notify_identity: Option<String>,
    file: File,
    #[cfg(unix)]
    file_identity: (u64, u64),
    mmap: MmapMut,
    header: PoolHeader,
    plaintext: Option<text_pool::Layout>,
    snapshot_lock: Mutex<()>,
}

/// Keep an opened file's identity after releasing its pool mapping.
/// Holding the original file prevents native file-ID reuse while this guard lives.
pub struct PoolPathGuard {
    path: PathBuf,
    file: File,
}

impl PoolPathGuard {
    /// Fail if the path no longer names the original opened pool file.
    pub fn check_current_path(&self) -> Result<(), Error> {
        require_current_path(&self.file, &self.path)
    }
}

impl Pool {
    pub fn create(path: impl AsRef<Path>, options: PoolOptions) -> Result<Self, Error> {
        Self::create_with_sequence(path.as_ref(), options, 0)
    }

    fn create_with_sequence(
        path: &Path,
        options: PoolOptions,
        high_water: u64,
    ) -> Result<Self, Error> {
        let path = path.to_path_buf();
        validate_mapped_size(options.file_size).map_err(|err| err.with_path(&path))?;
        let plaintext = options
            .plaintext
            .then(|| text_pool::Layout::create(options.file_size))
            .transpose()?;
        let header = if options.plaintext {
            PoolHeader {
                newest_seq: high_water,
                ..text_pool::geometry(options.file_size).expect("validated geometry")
            }
        } else {
            PoolHeader::new(options.file_size, options.resolved_index_capacity())?
        };
        let description = options.description.encode()?;

        // Creating a pool is a mutating operation; ensure the parent directory exists so
        // API/binding users don't need to `mkdir -p` for common first-run flows.
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|err| {
                let kind = map_io_error_kind(&err);
                let message = match kind {
                    ErrorKind::Permission => "failed to create pool directory (permission denied)",
                    _ => "failed to create pool directory",
                };
                Error::new(kind)
                    .with_message(message)
                    .with_path(parent)
                    .with_source(err)
            })?;
        }

        let mut file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|err| {
                let kind = map_io_error_kind(&err);
                let message = match kind {
                    ErrorKind::NotFound => "parent directory not found",
                    ErrorKind::AlreadyExists => "pool already exists",
                    ErrorKind::Permission => "failed to create pool file (permission denied)",
                    _ => "failed to create pool file",
                };
                let error = Error::new(kind)
                    .with_message(message)
                    .with_path(&path)
                    .with_source(err);
                if kind == ErrorKind::AlreadyExists {
                    error.with_hint("Choose a different name or delete the existing pool first.")
                } else {
                    error
                }
            })?;

        file.set_len(options.file_size).map_err(|err| {
            let kind = map_io_error_kind(&err);
            Error::new(kind)
                .with_message("failed to size pool file")
                .with_path(&path)
                .with_source(err)
        })?;

        if plaintext.is_none() {
            write_header(&mut file, &header, &description, &path)?;
        }
        let mut mmap = unsafe {
            MmapMut::map_mut(&file).map_err(|err| {
                let kind = map_io_error_kind(&err);
                Error::new(kind)
                    .with_message("failed to mmap pool file")
                    .with_path(&path)
                    .with_source(err)
            })?
        };

        if let Some(layout) = &plaintext {
            layout.initialize(&mut mmap, &options.description, high_water)?;
        } else {
            mmap[header.index_offset as usize..header.ring_offset as usize].fill(0);
        }

        let pool = Self {
            #[cfg(unix)]
            file_identity: unix_file_identity(&file, &path)?,
            #[cfg(not(any(target_os = "linux", windows)))]
            notify_name: notify::pool_semaphore_name(&path),
            #[cfg(not(any(target_os = "linux", windows)))]
            notify_writer: None,
            #[cfg(windows)]
            notify_identity: file_incarnation(&file).ok(),
            path,
            file,
            mmap,
            header,
            plaintext,
            snapshot_lock: Mutex::new(()),
            source: None,
        };
        Ok(pool)
    }

    /// Copy a binary pool's retained range into a new plaintext pool.
    /// The CLI exposes this for upgrades. The source remains the backup.
    #[doc(hidden)]
    pub fn migrate_plaintext(&self, destination: &Path, size: Option<u64>) -> Result<(), Error> {
        use crate::core::cursor::{Cursor, CursorResult};
        if self.stores_plaintext() {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("pool already uses plaintext storage")
                .with_path(&self.path));
        }
        let transfer_error = |action, err: std::io::Error| {
            Error::new(map_io_error_kind(&err))
                .with_message(action)
                .with_path(destination)
                .with_source(err)
        };
        match std::fs::symlink_metadata(destination) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(transfer_error(
                    "could not inspect migration destination",
                    err,
                ));
            }
            Ok(_) => {
                return Err(Error::new(ErrorKind::AlreadyExists)
                    .with_message("migration destination already exists")
                    .with_path(destination));
            }
        }
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent)
            .map_err(|err| transfer_error("could not create destination directory", err))?;
        let staging = tempfile::Builder::new()
            .prefix(".plasmite-migrate-")
            .tempdir_in(parent)
            .map_err(|err| transfer_error("could not create migration staging directory", err))?;
        let source_lock = self.read_lock()?;
        self.check_current_path()?;
        let header = self.header_locked()?;
        let description = PoolDescription::decode(
            &self.mmap[DESCRIPTION_OFFSET..DESCRIPTION_OFFSET + DESCRIPTION_SIZE],
        )
        .map_err(|err| err.with_path(&self.path))?;
        let start = if header.oldest_seq == 0 {
            header.newest_seq
        } else {
            header.oldest_seq - 1
        };
        let file = staging.path().join("pool.plasmite");
        let options = PoolOptions::new(size.unwrap_or(header.file_size.max(text_pool::MIN_FILE)))
            .with_plaintext()
            .with_description(description);
        let mut target = Pool::create_with_sequence(&file, options, start)?;
        let mut used = 0_usize;
        let mut cursor = Cursor::new();
        let capacity = target.header.ring_size as usize;
        let needs_capacity = || {
            Error::new(ErrorKind::Usage)
                .with_message("plaintext destination cannot hold all retained records")
                .with_path(destination)
                .with_hint("Run the migration with a larger --size.")
        };
        let retained = (header.oldest_seq != 0).then_some(header.oldest_seq..=header.newest_seq);
        for seq in retained.into_iter().flatten() {
            let CursorResult::Message(frame) =
                cursor.next_bounded_at_header(self, header, usize::MAX, None)?
            else {
                return Err(Error::new(ErrorKind::Corrupt)
                    .with_message("migration source is missing a retained message")
                    .with_path(&self.path)
                    .with_seq(seq));
            };
            if frame.seq != seq {
                return Err(Error::new(ErrorKind::Corrupt)
                    .with_message("migration source has noncontiguous sequences")
                    .with_path(&self.path)
                    .with_seq(seq));
            }
            let time = frame.time;
            let body = frame.into_view()?.encode_text_body()?;
            if body.len() > crate::core::frame::MAX_PAYLOAD_ABS {
                return Err(Error::new(ErrorKind::Usage)
                    .with_message("retained message exceeds the plaintext body limit")
                    .with_path(&self.path)
                    .with_seq(seq));
            }
            let width = text_pool::frame_len(body.len()).ok_or_else(needs_capacity)?;
            used = used
                .checked_add(width)
                .filter(|&bytes| bytes <= capacity)
                .ok_or_else(needs_capacity)?;
            let layout = target
                .plaintext
                .as_ref()
                .expect("migration creates plaintext");
            target.header =
                layout.append(&mut target.mmap, &body, text_pool::body_crc(&body), time)?;
        }
        #[cfg(unix)]
        target
            .file
            .set_permissions(
                self.file
                    .metadata()
                    .map_err(|err| transfer_error("could not read source permissions", err))?
                    .permissions(),
            )
            .map_err(|err| transfer_error("could not preserve source permissions", err))?;
        target
            .mmap
            .flush()
            .and_then(|_| target.file.sync_all())
            .map_err(|err| transfer_error("could not flush converted pool", err))?;
        self.check_current_path()?;
        drop(target);
        // Publish a complete file without replacing any existing path.
        tempfile::TempPath::from_path(file)
            .persist_noclobber(destination)
            .map_err(|err| transfer_error("could not publish converted pool", err.error))?;
        drop(source_lock);
        Ok(())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_file(path.as_ref(), None)
    }

    /// Open an independent file description for a reader on this pool.
    pub(crate) fn reopen(&self) -> Result<Self, Error> {
        Self::open_file(&self.path, Some(&self.file))
    }

    fn open_file(path: &Path, original: Option<&File>) -> Result<Self, Error> {
        let path = path.to_path_buf();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|err| {
                let err_kind = err.kind();
                let mut error = Error::new(map_io_error_kind(&err))
                    .with_path(&path)
                    .with_source(err);
                if err_kind == io::ErrorKind::NotFound {
                    error = error.with_message("not found");
                }
                error
            })?;

        if let Some(original) = original {
            require_same_file(original, &file, &path)?;
        }

        let metadata = file
            .metadata()
            .map_err(|err| Error::new(ErrorKind::Io).with_path(&path).with_source(err))?;
        let actual_size = metadata.len();

        validate_mapped_size(actual_size).map_err(|err| err.with_path(&path))?;
        file.lock_shared().map_err(|err| {
            Error::new(lock_error_kind(&err))
                .with_path(&path)
                .with_source(err)
        })?;
        let snapshot = (|| {
            let mut lead = [0; 1];
            file.read_exact(&mut lead).map_err(|err| {
                Error::new(ErrorKind::Corrupt)
                    .with_message("cannot read pool format")
                    .with_path(&path)
                    .with_source(err)
            })?;
            file.seek(SeekFrom::Start(0))
                .map_err(|err| Error::new(ErrorKind::Io).with_path(&path).with_source(err))?;
            let binary_header = if lead == *b"{" {
                None
            } else {
                Some(read_header(&mut file, &path)?)
            };
            let mmap = unsafe {
                MmapMut::map_mut(&file)
                    .map_err(|err| Error::new(ErrorKind::Io).with_path(&path).with_source(err))?
            };
            let (header, plaintext) = match binary_header {
                Some(header) => (header, None),
                None => {
                    let layout =
                        text_pool::Layout::open(&mmap).map_err(|err| err.with_path(&path))?;
                    let header = layout.header(&mmap).map_err(|err| err.with_path(&path))?;
                    (header, Some(layout))
                }
            };
            header.validate(actual_size)?;
            Ok::<_, Error>((header, mmap, plaintext))
        })();
        let unlock = file.unlock().map_err(|err| {
            Error::new(lock_error_kind(&err))
                .with_path(&path)
                .with_source(err)
        });
        let (header, mmap, plaintext) = snapshot?;
        unlock?;

        Ok(Self {
            #[cfg(unix)]
            file_identity: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
            #[cfg(not(any(target_os = "linux", windows)))]
            notify_name: notify::pool_semaphore_name(&path),
            #[cfg(not(any(target_os = "linux", windows)))]
            notify_writer: None,
            #[cfg(windows)]
            notify_identity: file_incarnation(&file).ok(),
            path,
            file,
            mmap,
            header,
            plaintext,
            snapshot_lock: Mutex::new(()),
            source: None,
        })
    }

    pub fn header(&self) -> PoolHeader {
        self.header
    }

    pub fn header_from_mmap(&self) -> Result<PoolHeader, Error> {
        let _lock = self.read_lock()?;
        self.header_locked()
    }

    pub(crate) fn header_locked(&self) -> Result<PoolHeader, Error> {
        self.header_with_last_locked().map(|(header, _)| header)
    }

    pub(crate) fn header_with_last_locked(&self) -> Result<(PoolHeader, Option<usize>), Error> {
        if let Some(layout) = &self.plaintext {
            return layout
                .header_with_last(&self.mmap)
                .map_err(|err| err.with_path(&self.path));
        }
        let header = PoolHeader::decode(&self.mmap[0..HEADER_SIZE])?;
        header.validate(self.mmap.len() as u64)?;
        Ok((header, None))
    }

    #[doc(hidden)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mmap_len(&self) -> usize {
        self.mmap.len()
    }

    pub(crate) fn mmap(&self) -> &MmapMut {
        &self.mmap
    }

    pub(crate) fn read_frame_locked(
        &self,
        header: PoolHeader,
        offset: usize,
        check_body: bool,
    ) -> Result<crate::core::cursor::ReadResult<'_>, Error> {
        if header.is_plaintext() {
            return text_pool::read_frame(self.mmap(), header, offset, check_body)
                .map_err(|err| err.with_path(&self.path));
        }
        crate::core::cursor::read_frame_at(
            self.mmap(),
            header.ring_offset as usize,
            header.ring_size as usize,
            offset,
        )
    }

    pub(crate) fn malformed_frame_error(&self, offset: usize) -> Error {
        Error::new(ErrorKind::Corrupt)
            .with_message("malformed frame in the retained ring")
            .with_path(&self.path)
            .with_offset(offset as u64)
            .with_hint("Run `plasmite doctor` to inspect the pool.")
    }

    /// Own a header-only mapping so a notification handle can outlive this Pool.
    pub(crate) fn progress_watch(&self) -> Result<ProgressWatch, Error> {
        // SAFETY: Pool creation/open validates a full header in this held file.
        // The read/write alias exposes only atomic accesses to notification state.
        let mmap = unsafe {
            memmap2::MmapOptions::new()
                .len(if self.plaintext.is_some() {
                    text_pool::INDEX
                } else {
                    HEADER_SIZE
                })
                .map_mut(&self.file)
        }
        .map_err(|error| {
            Error::new(map_io_error_kind(&error))
                .with_path(&self.path)
                .with_source(error)
        })?;
        Ok(ProgressWatch {
            mmap,
            plaintext: self.plaintext.is_some(),
            #[cfg(windows)]
            identity: self.notify_identity.clone().ok_or_else(|| {
                Error::new(ErrorKind::Io).with_message("pool notification identity unavailable")
            })?,
        })
    }

    pub(crate) fn read_lock(&self) -> Result<ReadLock<'_>, Error> {
        // flock belongs to the open file description. Serializing snapshots on
        // this handle prevents one thread from unlocking another thread's read.
        let snapshot = self.snapshot_lock.lock().map_err(|_| {
            Error::new(ErrorKind::Internal).with_message("pool snapshot lock is unavailable")
        })?;
        self.file.lock_shared().map_err(|err| {
            Error::new(lock_error_kind(&err))
                .with_path(&self.path)
                .with_source(err)
        })?;
        Ok(ReadLock {
            file: &self.file,
            _snapshot: snapshot,
        })
    }

    /// Fail if the path no longer names this opened pool instance.
    pub fn check_current_path(&self) -> Result<(), Error> {
        require_current_path(&self.file, &self.path)
    }

    /// An opaque native file identity for detecting replacement of an opened pool.
    /// It stays stable across appends and server restarts. A path guard prevents
    /// reuse of the native file ID on filesystems without creation timestamps.
    pub fn incarnation(&self) -> Result<String, Error> {
        file_incarnation(&self.file).map_err(|err| {
            Error::new(map_io_error_kind(&err))
                .with_path(&self.path)
                .with_source(err)
        })
    }

    /// Open a separate mapping for readers while this handle keeps writing.
    pub(crate) fn reopen_same(&self) -> Result<Self, Error> {
        let reader = Self::open(&self.path)?;
        require_same_file(&self.file, &reader.file, &self.path)?;
        Ok(reader)
    }

    /// Release the mapping and keep only the file and path for identity checks.
    pub fn into_path_guard(self) -> PoolPathGuard {
        PoolPathGuard {
            path: self.path,
            file: self.file,
        }
    }

    pub fn bounds(&self) -> Result<Bounds, Error> {
        let header = self.header_from_mmap()?;
        Ok(bounds_from_header(header))
    }

    pub fn set_description(&mut self, description: PoolDescription) -> Result<(), Error> {
        let encoded = description.encode()?;
        let _lock = self.append_lock()?;
        let (offset, len) = if let Some(layout) = &self.plaintext {
            layout
                .header(&self.mmap)
                .map_err(|err| err.with_path(&self.path))?;
            text_pool::write_description(&mut self.mmap, &description)?
        } else {
            self.mmap[DESCRIPTION_OFFSET..DESCRIPTION_OFFSET + DESCRIPTION_SIZE]
                .copy_from_slice(&encoded);
            (DESCRIPTION_OFFSET, DESCRIPTION_SIZE)
        };
        flush_mmap_range(
            &self.mmap,
            offset,
            len,
            &self.path,
            "failed to flush pool description",
        )
    }

    pub fn info(&self) -> Result<PoolInfo, Error> {
        let (header, description) = {
            let _lock = self.read_lock()?;
            let header = self.header_locked()?;
            let description = if header.is_plaintext() {
                text_pool::description(&self.mmap)
            } else {
                PoolDescription::decode(
                    &self.mmap[DESCRIPTION_OFFSET..DESCRIPTION_OFFSET + DESCRIPTION_SIZE],
                )
            }
            .map_err(|err| err.with_path(&self.path))?;
            (header, description)
        };
        let bounds = bounds_from_header(header);
        Ok(PoolInfo {
            path: self.path.clone(),
            file_size: header.file_size,
            index_offset: header.index_offset,
            index_capacity: header.index_capacity,
            index_size_bytes: header.index_capacity as u64
                * if header.is_plaintext() {
                    text_pool::ENTRY as u64
                } else {
                    INDEX_SLOT_BYTES
                },
            ring_offset: header.ring_offset,
            ring_size: header.ring_size,
            bounds,
            metrics: Some(self.metrics_from_header(header, bounds)),
            description,
        })
    }

    pub fn get(&self, seq: u64) -> Result<crate::core::cursor::FrameRef, Error> {
        self.snapshot(seq, None)?.into_message_frame()
    }

    fn get_via_index(
        &self,
        header: PoolHeader,
        seq: u64,
        last: Option<usize>,
        check_body: bool,
    ) -> Option<(usize, crate::core::cursor::FrameView<'_>)> {
        let index_capacity = header.index_capacity as u64;
        if index_capacity == 0 {
            return None;
        }

        if header.is_plaintext() {
            let newest = last.filter(|_| seq == header.newest_seq);
            let (anchor, mut offset) = match newest {
                Some(offset) => (seq, offset),
                None => text_pool::checkpoint(self.mmap(), header, seq)?,
            };
            for expected in anchor..=seq {
                let result = self
                    .read_frame_locked(header, offset, check_body && expected == seq)
                    .ok()?;
                let (frame, next) = match result {
                    crate::core::cursor::ReadResult::Message { frame, next_off } => {
                        (frame, next_off)
                    }
                    crate::core::cursor::ReadResult::Wrap if offset != 0 => {
                        offset = 0;
                        if let crate::core::cursor::ReadResult::Message { frame, next_off } = self
                            .read_frame_locked(header, offset, check_body && expected == seq)
                            .ok()?
                        {
                            (frame, next_off)
                        } else {
                            return None;
                        }
                    }
                    _ => return None,
                };
                if frame.seq != expected || (newest.is_some() && next != header.head_off as usize) {
                    return None;
                }
                if frame.seq == seq {
                    return Some((offset, frame));
                }
                offset = next;
            }
            return None;
        }
        let slot = (seq % index_capacity) as usize;
        let start = header.index_offset as usize + slot * INDEX_SLOT_BYTES as usize;
        let end = start + INDEX_SLOT_BYTES as usize;
        if end > self.mmap.len() {
            return None;
        }
        let stored_seq = read_u64(self.mmap(), start);
        let stored_offset = read_u64(self.mmap(), start + 8);
        if stored_seq != seq {
            return None;
        }
        let ring_size = header.ring_size as usize;
        if stored_offset as usize >= ring_size {
            return None;
        }
        let ring_offset = header.ring_offset as usize;
        match crate::core::cursor::read_frame_at(
            self.mmap(),
            ring_offset,
            ring_size,
            stored_offset as usize,
        ) {
            Ok(crate::core::cursor::ReadResult::Message { frame, .. }) if frame.seq == seq => {
                Some((stored_offset as usize, frame))
            }
            _ => None,
        }
    }

    pub(crate) fn seek_index_locked(
        &self,
        cursor: &mut crate::core::cursor::Cursor,
        header: PoolHeader,
        seq: u64,
        last: Option<usize>,
    ) {
        if let Some((offset, _)) = self.get_via_index(header, seq, last, false) {
            cursor.seek_to(offset);
        }
    }

    /// Fetch a frame using a caller-managed seq->offset cache for faster repeats.
    /// The cache is an optional optimization and must be passed explicitly.
    pub fn get_with_cache(
        &self,
        seq: u64,
        cache: &mut SeqOffsetCache,
    ) -> Result<crate::core::cursor::FrameRef, Error> {
        self.snapshot(seq, Some(cache))?.into_message_frame()
    }

    fn snapshot(
        &self,
        seq: u64,
        cache: Option<&mut SeqOffsetCache>,
    ) -> Result<crate::core::cursor::FrameRef, Error> {
        let _lock = self.read_lock()?;
        Ok(self.lookup_locked(seq, cache)?.into_owned())
    }

    fn lookup_locked(
        &self,
        seq: u64,
        mut cache: Option<&mut SeqOffsetCache>,
    ) -> Result<crate::core::cursor::FrameView<'_>, Error> {
        let (header, last) = self.header_with_last_locked()?;
        let bounds = bounds_from_header(header);
        let (oldest, newest) = match (bounds.oldest_seq, bounds.newest_seq) {
            (Some(oldest), Some(newest)) => (oldest, newest),
            _ => {
                return Err(Error::new(ErrorKind::NotFound)
                    .with_message("message not found")
                    .with_seq(seq));
            }
        };

        if seq < oldest || seq > newest {
            return Err(Error::new(ErrorKind::NotFound)
                .with_message("message not found")
                .with_seq(seq));
        }

        if let Some(cache) = cache.as_deref_mut()
            && let Some(offset) = cache.get(seq)
        {
            let cached = self.read_frame_locked(header, offset, true);
            if let Ok(crate::core::cursor::ReadResult::Message { frame, .. }) = cached
                && frame.seq == seq
            {
                return Ok(frame);
            }
            cache.remove(seq);
        }

        if let Some((offset, frame)) = self.get_via_index(header, seq, last, true) {
            if let Some(cache) = cache {
                cache.insert(seq, offset);
            }
            return Ok(frame);
        }

        self.scan_history_locked(header, cache, |frame| frame.seq >= seq)?
            .map(|(_, frame)| frame)
            .filter(|frame| frame.seq == seq)
            .ok_or_else(|| {
                Error::new(ErrorKind::NotFound)
                    .with_message("message not found")
                    .with_seq(seq)
            })
    }

    // The caller holds the shared lock. Skipped payloads remain private borrowed
    // views; only the selected message is copied across the public boundary.
    pub(crate) fn scan_history_locked(
        &self,
        header: PoolHeader,
        mut cache: Option<&mut SeqOffsetCache>,
        matches: impl Fn(&crate::core::cursor::FrameView<'_>) -> bool,
    ) -> Result<Option<(usize, crate::core::cursor::FrameView<'_>)>, Error> {
        if header.oldest_seq == 0 {
            return Ok(None);
        }
        let mut offset = header.tail_off as usize;
        let mut last_seq = 0;
        loop {
            match self.read_frame_locked(header, offset, false)? {
                crate::core::cursor::ReadResult::Message { frame, next_off } => {
                    if frame.seq < header.oldest_seq
                        || frame.seq > header.newest_seq
                        || (last_seq != 0 && frame.seq <= last_seq)
                        || (header.is_plaintext()
                            && frame.seq
                                != if last_seq == 0 {
                                    header.oldest_seq
                                } else {
                                    last_seq + 1
                                })
                    {
                        return Err(self.malformed_frame_error(offset));
                    }
                    if let Some(cache) = cache.as_deref_mut() {
                        cache.insert(frame.seq, offset);
                    }
                    if matches(&frame) {
                        if header.is_plaintext() {
                            if let crate::core::cursor::ReadResult::Message { frame, .. } =
                                self.read_frame_locked(header, offset, true)?
                            {
                                return Ok(Some((offset, frame)));
                            }
                            return Err(self.malformed_frame_error(offset));
                        }
                        return Ok(Some((offset, frame)));
                    }
                    if frame.seq == header.newest_seq {
                        return Ok(None);
                    }
                    offset = next_off;
                    last_seq = frame.seq;
                }
                crate::core::cursor::ReadResult::Wrap => {
                    if offset == 0 {
                        return Err(self.malformed_frame_error(offset));
                    }
                    offset = 0;
                }
                crate::core::cursor::ReadResult::FellBehind => {
                    return Err(self.malformed_frame_error(offset));
                }
            }
        }
    }

    /// Copy a stable frame directly into caller storage. An undersized buffer
    /// receives only the required length; it never receives a partial payload.
    #[cfg(test)]
    pub(crate) fn get_into(
        &self,
        seq: u64,
        destination: &mut [u8],
    ) -> Result<(usize, u64, u32), Error> {
        let _lock = self.read_lock()?;
        let frame = self.lookup_locked(seq, None)?;
        let len = frame.payload.len();
        if destination.len() >= len {
            destination[..len].copy_from_slice(frame.payload);
        }
        Ok((len, frame.time, frame.flags))
    }

    /// Hold an exclusive pool lock until the returned guard is dropped.
    ///
    /// This guard uses its own file description, so other locks cannot release
    /// it. Do not call a pool read or append while retaining the guard on the
    /// same thread: those operations wait for the exclusive guard to be dropped.
    pub fn append_lock(&self) -> Result<AppendLock, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.path)
            .map_err(|err| {
                Error::new(map_io_error_kind(&err))
                    .with_path(&self.path)
                    .with_source(err)
            })?;
        let lock = lock_for_append(file, &self.path)?;
        require_same_file(&self.file, &lock.file, &self.path)?;
        require_current_path(&lock.file, &self.path)?;
        Ok(lock)
    }

    pub fn append(&mut self, payload: &[u8]) -> Result<u64, Error> {
        self.append_with_options(payload, AppendOptions::default())
    }

    pub fn append_with_timestamp(
        &mut self,
        payload: &[u8],
        timestamp_ns: u64,
    ) -> Result<u64, Error> {
        self.append_with_options(payload, AppendOptions::new(timestamp_ns, Durability::Fast))
    }

    pub fn append_with_options(
        &mut self,
        payload: &[u8],
        options: AppendOptions,
    ) -> Result<u64, Error> {
        if self.stores_plaintext() {
            let view = crate::view::MessageView::from_bytes(payload, 0, options.timestamp_ns)?;
            return self.append_view_with_options(&view, options);
        }
        self.append_stored(payload, options)
    }

    pub(crate) fn append_view_with_options(
        &mut self,
        view: &crate::view::MessageView,
        options: AppendOptions,
    ) -> Result<u64, Error> {
        if self.stores_plaintext() {
            if let Some(body) = view.text_body() {
                return self.append_stored(body, options);
            }
            self.append_stored(&view.encode_text_body()?, options)
        } else {
            self.append_stored(view.to_lite3()?, options)
        }
    }

    pub fn stores_plaintext(&self) -> bool {
        self.plaintext.is_some()
    }

    pub(crate) fn append_stored(
        &mut self,
        payload: &[u8],
        options: AppendOptions,
    ) -> Result<u64, Error> {
        // Exclusive Rust access excludes same-handle snapshots. Borrowing the
        // held file preserves its lock identity without duplicating a descriptor.
        let checksum = self
            .plaintext
            .as_ref()
            .map(|_| text_pool::body_crc(payload));
        let lock = lock_for_append_borrowed(&self.file, &self.path)?;
        #[cfg(unix)]
        require_path_identity(self.file_identity, &self.path)?;
        #[cfg(windows)]
        require_current_path(&self.file, &self.path)?;
        if let Some(layout) = &self.plaintext {
            #[cfg(windows)]
            let previous = layout.header(&self.mmap)?.newest_seq;
            self.header = layout
                .append(
                    &mut self.mmap,
                    payload,
                    checksum.expect("text checksum"),
                    options.timestamp_ns,
                )
                .map_err(|err| err.with_path(&self.path))?;
            if options.durability == Durability::Flush {
                // Retirement may touch both sides of the ring. The OS owns
                // flushing semantics; this path promises no power-loss order.
                self.mmap.flush().map_err(|err| {
                    Error::new(ErrorKind::Io)
                        .with_message("failed to flush published plaintext pool")
                        .with_path(&self.path)
                        .with_source(err)
                })?;
            }
            drop(lock);
            #[cfg(target_os = "linux")]
            notify::linux::wake(text_pool::hint_futex(&self.mmap));
            #[cfg(target_os = "macos")]
            if notify::shared_address_available() {
                notify::wake_sequence(text_pool::hint_word(&self.mmap));
            } else {
                let _ = notify::post_for_name(&self.notify_name, &mut self.notify_writer);
            }
            #[cfg(windows)]
            if let Some(identity) = &self.notify_identity {
                notify::windows::wake(identity, previous);
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
            let _ = notify::post_for_name(&self.notify_name, &mut self.notify_writer);
            return Ok(self.header.newest_seq);
        }
        // Refresh header after acquiring the lock to avoid stale state across processes.
        self.header = self.header_locked()?;
        #[cfg(windows)]
        let previous = self.header.newest_seq;
        let seq = append_locked_with_flush(
            &mut self.mmap,
            &mut self.header,
            &self.path,
            payload,
            options,
            flush_mmap_range,
        )?;
        #[cfg(target_os = "linux")]
        {
            let word = wake_word(&self.mmap);
            let armed = notify::publish(word, seq);
            drop(lock);
            crash_before_wake_for_tests!();
            if armed {
                notify::linux::wake(word);
            }
        }
        #[cfg(windows)]
        {
            let armed = notify::publish(wake_word(&self.mmap), seq);
            drop(lock);
            crash_before_wake_for_tests!();
            if armed && let Some(identity) = &self.notify_identity {
                notify::windows::wake(identity, previous);
            }
        }
        #[cfg(target_os = "macos")]
        if notify::shared_address_available() {
            let armed = notify::publish(wake_word(&self.mmap), seq);
            drop(lock);
            crash_before_wake_for_tests!();
            if armed {
                notify::wake_sequence(progress_word(&self.mmap));
            }
            return Ok(seq);
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            drop(lock);
            let _ = notify::post_for_name(&self.notify_name, &mut self.notify_writer);
        }
        Ok(seq)
    }

    fn metrics_from_header(&self, header: PoolHeader, bounds: Bounds) -> PoolMetrics {
        let message_count = match (bounds.oldest_seq, bounds.newest_seq) {
            (Some(oldest), Some(newest)) => newest.saturating_sub(oldest).saturating_add(1),
            _ => 0,
        };
        let seq_span = message_count;

        let used_bytes = used_ring_bytes(header);
        let free_bytes = header.ring_size.saturating_sub(used_bytes);
        let used_percent_hundredths = used_bytes
            .saturating_mul(10_000)
            .checked_div(header.ring_size)
            .unwrap_or(0);

        let (oldest_timestamp_ns, newest_timestamp_ns) = self.boundary_timestamps(bounds);
        let now_ns = unix_now_ns();
        let oldest_age_ms = oldest_timestamp_ns.map(|ts| now_ns.saturating_sub(ts) / 1_000_000);
        let newest_age_ms = newest_timestamp_ns.map(|ts| now_ns.saturating_sub(ts) / 1_000_000);

        PoolMetrics {
            message_count,
            seq_span,
            utilization: PoolUtilization {
                used_bytes,
                free_bytes,
                used_percent_hundredths,
            },
            age: PoolAgeMetrics {
                oldest_time: oldest_timestamp_ns.and_then(format_timestamp_ns),
                newest_time: newest_timestamp_ns.and_then(format_timestamp_ns),
                oldest_age_ms,
                newest_age_ms,
            },
        }
    }

    fn boundary_timestamps(&self, bounds: Bounds) -> (Option<u64>, Option<u64>) {
        let (Some(oldest), Some(newest)) = (bounds.oldest_seq, bounds.newest_seq) else {
            return (None, None);
        };
        if oldest == newest {
            let ts = self.frame_timestamp_ns_for_seq(oldest);
            return (ts, ts);
        }
        (
            self.frame_timestamp_ns_for_seq(oldest),
            self.frame_timestamp_ns_for_seq(newest),
        )
    }

    fn frame_timestamp_ns_for_seq(&self, seq: u64) -> Option<u64> {
        let frame = self.snapshot(seq, None).ok()?;
        if self.stores_plaintext() {
            // Validate the stored body after releasing the lock.
            return frame.into_view().ok().map(|view| view.time);
        }
        Some(frame.time)
    }
}

fn append_locked_with_flush<F>(
    mmap: &mut MmapMut,
    header: &mut PoolHeader,
    path: &Path,
    payload: &[u8],
    options: AppendOptions,
    mut flush_range: F,
) -> Result<u64, Error>
where
    F: FnMut(&MmapMut, usize, usize, &Path, &'static str) -> Result<(), Error>,
{
    let ring_offset = header.ring_offset as usize;
    let ring_size = header.ring_size as usize;
    let plan = plan::plan_append(*header, mmap, payload.len())?;

    apply_append(mmap, ring_offset, &plan, payload, options.timestamp_ns)?;

    *header = plan.next_header;

    if options.durability == Durability::Flush {
        let frame_offset = ring_offset + plan.frame_offset;
        flush_range(
            mmap,
            frame_offset,
            plan.frame_len,
            path,
            "failed to flush frame",
        )?;
        if let Some(wrap_head) = plan.wrap_offset {
            let wrap_start = ring_offset + wrap_head;
            flush_range(
                mmap,
                wrap_start,
                FRAME_HEADER_LEN,
                path,
                "failed to flush wrap marker",
            )?;
        }
        if plan.next_header.index_capacity > 0 {
            let (index_start, index_len) = index_slot_range(
                plan.next_header.index_offset,
                plan.next_header.index_capacity,
                plan.seq,
            )
            .ok_or_else(|| {
                Error::new(ErrorKind::Corrupt).with_message("index slot calculation overflow")
            })?;
            flush_range(
                mmap,
                index_start,
                index_len,
                path,
                "failed to flush index slot",
            )?;
        }
        flush_range(mmap, 0, HEADER_SIZE, path, "failed to flush header")?;
    }

    validate::debug_assert_tail_committed(
        mmap,
        ring_offset,
        ring_size,
        header.tail_off as usize,
        header.tail_next_off as usize,
        header.oldest_seq,
    );

    Ok(plan.seq)
}

pub(crate) struct ProgressWatch {
    mmap: MmapMut,
    plaintext: bool,
    #[cfg(windows)]
    identity: String,
}

impl ProgressWatch {
    pub(crate) fn generation(&self) -> u64 {
        if self.plaintext {
            return text_pool::hint_generation(&self.mmap);
        }
        u64::from_le(progress_word(&self.mmap).load(Ordering::Acquire))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn wait(
        &self,
        expected: u64,
        timeout: std::time::Duration,
        cancel: Option<&notify::CancelSignal>,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        if self.plaintext {
            let expected = text_pool::hint_bits(expected).to_ne_bytes();
            let expected = u32::from_ne_bytes(expected[4..].try_into().expect("four hint bytes"));
            return notify::linux::wait_word(
                text_pool::hint_futex(&self.mmap),
                expected,
                timeout,
                cancel,
            );
        }
        notify::linux::wait(
            wake_word(&self.mmap),
            progress_word(&self.mmap),
            expected,
            timeout,
            cancel,
        )
    }

    #[cfg(windows)]
    pub(crate) fn wait(
        &self,
        expected: u64,
        timeout: std::time::Duration,
        cancel: Option<&notify::CancelSignal>,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        if self.plaintext {
            return notify::windows::wait_for_event(
                &self.identity,
                expected,
                timeout,
                cancel,
                || {
                    text_pool::hint_word(&self.mmap).load(Ordering::Acquire)
                        == text_pool::hint_bits(expected)
                },
            );
        }
        notify::windows::wait(
            &self.identity,
            wake_word(&self.mmap),
            progress_word(&self.mmap),
            expected,
            timeout,
            cancel,
        )
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn wait(
        &self,
        expected: u64,
        timeout: std::time::Duration,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        if self.plaintext {
            return notify::wait_address(
                text_pool::hint_word(&self.mmap),
                text_pool::hint_bits(expected),
                timeout,
            );
        }
        notify::wait_for_sequence(
            wake_word(&self.mmap),
            progress_word(&self.mmap),
            expected,
            timeout,
        )
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub(crate) fn wait(
        &self,
        _expected: u64,
        _timeout: std::time::Duration,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        Err(notify::NotifyError::Unavailable)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn wake_word(mmap: &MmapMut) -> &std::sync::atomic::AtomicU32 {
    // SAFETY: A validated header starts at a page boundary. This aligned,
    // reserved word has no other live accesses in this version.
    unsafe {
        std::sync::atomic::AtomicU32::from_ptr(mmap.as_ptr().add(NOTIFY_OFFSET).cast_mut().cast())
    }
}

fn progress_word(mmap: &MmapMut) -> &AtomicU64 {
    // SAFETY: Mappings start at a page boundary and the validated header contains
    // this eight-byte aligned word. All live stores use this atomic access;
    // ordinary header reads hold the pool lock and cannot overlap those stores.
    unsafe { AtomicU64::from_ptr(mmap.as_ptr().add(NEWEST_SEQ_OFFSET).cast_mut().cast()) }
}

pub struct AppendLock {
    file: File,
}

struct AppendOperationLock<'a> {
    file: &'a File,
}

impl Drop for AppendOperationLock<'_> {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub(crate) struct ReadLock<'a> {
    file: &'a File,
    _snapshot: MutexGuard<'a, ()>,
}

impl Drop for ReadLock<'_> {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

impl Drop for AppendLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

// Deletion uses the writer lock even for damaged pools, so users can still
// remove corrupt storage without racing an append to the same file.
pub(crate) fn delete_pool_file(path: &Path) -> Result<(), Error> {
    let file = File::open(path).map_err(|err| {
        Error::new(map_io_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    let lock = lock_for_append(file, path)?;
    require_current_path(&lock.file, path)?;
    std::fs::remove_file(path).map_err(|err| {
        Error::new(map_io_error_kind(&err))
            .with_message("failed to delete pool")
            .with_path(path)
            .with_source(err)
    })
}

#[cfg(unix)]
fn require_current_path(file: &File, path: &Path) -> Result<(), Error> {
    require_path_identity(unix_file_identity(file, path)?, path)
}

#[cfg(unix)]
fn unix_file_identity(file: &File, path: &Path) -> Result<(u64, u64), Error> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file
        .metadata()
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(unix)]
fn require_path_identity(expected: (u64, u64), path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::MetadataExt;
    // Check the path under the writer lock without opening another descriptor
    // inside every append's critical section. metadata follows symlinks, as open does.
    let current = std::fs::metadata(path).map_err(|err| {
        Error::new(map_io_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    require_identity_matches(expected == (current.dev(), current.ino()), path)
}

#[cfg(windows)]
fn require_current_path(file: &File, path: &Path) -> Result<(), Error> {
    let current = File::open(path).map_err(|err| {
        Error::new(map_io_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    require_same_file(file, &current, path)
}

fn require_same_file(expected: &File, current: &File, path: &Path) -> Result<(), Error> {
    let same = same_file_identity(expected, current)
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    require_identity_matches(same, path)
}

fn require_identity_matches(same: bool, path: &Path) -> Result<(), Error> {
    if !same {
        return Err(Error::new(ErrorKind::NotFound)
            .with_message("pool path now refers to a different file")
            .with_path(path)
            .with_hint("Open the pool again."));
    }
    Ok(())
}

fn lock_for_append_borrowed<'a>(
    file: &'a File,
    path: &Path,
) -> Result<AppendOperationLock<'a>, Error> {
    file.lock().map_err(|err| {
        Error::new(lock_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    Ok(AppendOperationLock { file })
}

fn lock_for_append(file: File, path: &Path) -> Result<AppendLock, Error> {
    file.lock().map_err(|err| {
        Error::new(lock_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    Ok(AppendLock { file })
}

#[cfg(unix)]
fn same_file_identity(first: &File, second: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let first = first.metadata()?;
    let second = second.metadata()?;
    Ok(first.dev() == second.dev() && first.ino() == second.ino())
}

fn file_incarnation(file: &File) -> io::Result<String> {
    let info = file.metadata()?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{:x}:{:x}", info.dev(), info.ino())
    };
    #[cfg(windows)]
    let identity = {
        let (volume, high, low) = windows_file_identity(file)?;
        format!("{volume:x}:{high:x}:{low:x}")
    };
    // A cutoff releases the original file. Include its creation time when the
    // filesystem supplies one so reusing the native file ID changes the token.
    let Ok(created) = info.created() else {
        return Ok(identity);
    };
    let stamp = match created.duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => since.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    };
    Ok(format!("{identity}:{stamp}"))
}

#[cfg(windows)]
fn windows_file_identity(file: &File) -> io::Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

#[cfg(windows)]
fn same_file_identity(first: &File, second: &File) -> io::Result<bool> {
    Ok(windows_file_identity(first)? == windows_file_identity(second)?)
}

fn lock_error_kind(err: &io::Error) -> ErrorKind {
    let errno = err.raw_os_error().unwrap_or_default();
    if errno == EACCES || errno == EPERM {
        return ErrorKind::Permission;
    }
    match err.kind() {
        io::ErrorKind::WouldBlock => ErrorKind::Busy,
        io::ErrorKind::PermissionDenied => ErrorKind::Permission,
        _ => ErrorKind::Io,
    }
}

fn map_io_error_kind(err: &io::Error) -> ErrorKind {
    match err.kind() {
        io::ErrorKind::NotFound => ErrorKind::NotFound,
        io::ErrorKind::AlreadyExists => ErrorKind::AlreadyExists,
        io::ErrorKind::PermissionDenied => ErrorKind::Permission,
        _ => ErrorKind::Io,
    }
}

fn read_header(file: &mut File, path: &Path) -> Result<PoolHeader, Error> {
    let mut buf = [0u8; HEADER_SIZE];
    file.seek(SeekFrom::Start(0))
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    file.read_exact(&mut buf).map_err(|err| {
        let kind = if err.kind() == io::ErrorKind::UnexpectedEof {
            ErrorKind::Corrupt
        } else {
            ErrorKind::Io
        };
        Error::new(kind).with_path(path).with_source(err)
    })?;
    PoolHeader::decode(&buf)
}

fn write_header(
    file: &mut File,
    header: &PoolHeader,
    description: &[u8; DESCRIPTION_SIZE],
    path: &Path,
) -> Result<(), Error> {
    let mut buf = header.encode();
    buf[DESCRIPTION_OFFSET..DESCRIPTION_OFFSET + DESCRIPTION_SIZE].copy_from_slice(description);
    file.seek(SeekFrom::Start(0))
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    file.write_all(&buf)
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    file.flush()
        .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
    Ok(())
}

fn write_pool_header(mmap: &mut MmapMut, header: &PoolHeader) {
    mmap[0..4].copy_from_slice(&MAGIC);
    mmap[4..8].copy_from_slice(&format::POOL_FORMAT_VERSION.to_le_bytes());
    mmap[8] = ENDIANNESS_LE;
    write_u64(mmap, 16, header.file_size);
    write_u64(mmap, 24, header.index_offset);
    write_u32(mmap, 32, header.index_capacity);
    write_u64(mmap, 40, header.ring_offset);
    write_u64(mmap, 48, header.ring_size);
    write_u64(mmap, 56, header.flags);
    write_u64(mmap, 64, header.head_off);
    write_u64(mmap, 72, header.tail_off);
    write_u64(mmap, 80, header.tail_next_off);
    write_u64(mmap, 88, header.oldest_seq);
    progress_word(mmap).store(header.newest_seq.to_le(), Ordering::Release);
}

fn flush_mmap_range(
    mmap: &MmapMut,
    offset: usize,
    len: usize,
    path: &Path,
    message: &str,
) -> Result<(), Error> {
    mmap.flush_range(offset, len).map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message(message)
            .with_path(path)
            .with_source(err)
    })
}

fn bounds_from_header(header: PoolHeader) -> Bounds {
    if header.oldest_seq == 0 {
        Bounds {
            oldest_seq: None,
            newest_seq: None,
        }
    } else {
        Bounds {
            oldest_seq: Some(header.oldest_seq),
            newest_seq: Some(header.newest_seq),
        }
    }
}

fn used_ring_bytes(header: PoolHeader) -> u64 {
    let head = header.head_off;
    let tail = header.tail_off;
    if head == tail {
        return if header.oldest_seq == 0 {
            0
        } else {
            header.ring_size
        };
    }
    if head > tail {
        head - tail
    } else {
        header.ring_size.saturating_sub(tail - head)
    }
}

fn unix_now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0)
}

fn format_timestamp_ns(timestamp_ns: u64) -> Option<String> {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::from_unix_timestamp_nanos(timestamp_ns as i128)
        .ok()?
        .format(&Rfc3339)
        .ok()
}

#[cfg(test)]
fn read_frame_header(
    mmap: &MmapMut,
    ring_offset: usize,
    head: usize,
) -> Result<FrameHeader, Error> {
    let start = ring_offset + head;
    let end = start + FRAME_HEADER_LEN;
    FrameHeader::decode(&mmap[start..end])
}

fn write_frame_header(
    mmap: &mut MmapMut,
    ring_offset: usize,
    head: usize,
    header: &FrameHeader,
) -> Result<(), Error> {
    let start = ring_offset + head;
    let end = start + FRAME_HEADER_LEN;
    mmap[start..end].copy_from_slice(&header.encode());
    Ok(())
}

fn write_frame(
    mmap: &mut MmapMut,
    ring_offset: usize,
    head: usize,
    header: &FrameHeader,
    payload: &[u8],
) -> Result<(), Error> {
    write_frame_header(mmap, ring_offset, head, header)?;
    let payload_start = ring_offset + head + FRAME_HEADER_LEN;
    let payload_end = payload_start + payload.len();
    mmap[payload_start..payload_end].copy_from_slice(payload);
    let marker_start = payload_end;
    let marker_end = marker_start + frame::FRAME_COMMIT_MARKER_LEN;
    mmap[marker_start..marker_end].copy_from_slice(&frame::FRAME_COMMIT_MARKER);
    Ok(())
}

fn write_wrap(mmap: &mut MmapMut, ring_offset: usize, head: usize) -> Result<(), Error> {
    let header = FrameHeader::new(FrameState::Wrap, 0, 0, 0, 0, 0);
    write_frame_header(mmap, ring_offset, head, &header)
}

fn apply_append(
    mmap: &mut MmapMut,
    ring_offset: usize,
    plan: &plan::AppendPlan,
    payload: &[u8],
    timestamp_ns: u64,
) -> Result<(), Error> {
    let expected_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len())
        .ok_or_else(|| Error::new(ErrorKind::Corrupt).with_message("frame length overflow"))?;
    if expected_len != plan.frame_len {
        return Err(Error::new(ErrorKind::Corrupt).with_message("append plan length mismatch"));
    }

    if let Some(wrap_offset) = plan.wrap_offset {
        write_wrap(mmap, ring_offset, wrap_offset)?;
    }

    let header = FrameHeader::new(
        FrameState::Writing,
        0,
        plan.seq,
        timestamp_ns,
        payload.len() as u32,
        0,
    );
    write_frame(mmap, ring_offset, plan.frame_offset, &header, payload)?;

    let mut committed = header;
    committed.state = FrameState::Committed;
    write_frame_header(mmap, ring_offset, plan.frame_offset, &committed)?;

    write_index_slot(
        mmap,
        plan.next_header.index_offset,
        plan.next_header.index_capacity,
        plan.seq,
        plan.frame_offset as u64,
    )?;

    write_pool_header(mmap, &plan.next_header);

    Ok(())
}

fn write_index_slot(
    mmap: &mut [u8],
    index_offset: u64,
    index_capacity: u32,
    seq: u64,
    ring_relative_offset: u64,
) -> Result<(), Error> {
    if index_capacity == 0 {
        return Ok(());
    }
    let (start, slot_bytes) =
        index_slot_range(index_offset, index_capacity, seq).ok_or_else(|| {
            Error::new(ErrorKind::Corrupt).with_message("index slot calculation overflow")
        })?;
    let end = start + slot_bytes;
    if end > mmap.len() {
        return Err(Error::new(ErrorKind::Corrupt).with_message("index slot out of bounds"));
    }
    mmap[start..start + 8].copy_from_slice(&seq.to_le_bytes());
    mmap[start + 8..end].copy_from_slice(&ring_relative_offset.to_le_bytes());
    Ok(())
}

fn index_slot_range(index_offset: u64, index_capacity: u32, seq: u64) -> Option<(usize, usize)> {
    if index_capacity == 0 {
        return None;
    }
    let slot = usize::try_from(seq % index_capacity as u64).ok()?;
    let index_offset = usize::try_from(index_offset).ok()?;
    let slot_bytes = usize::try_from(INDEX_SLOT_BYTES).ok()?;
    let start = index_offset.checked_add(slot.checked_mul(slot_bytes)?)?;
    Some((start, slot_bytes))
}

#[cfg(test)]
mod tests {
    use super::{
        AppendOptions, Durability, HEADER_SIZE, Pool, PoolHeader, PoolOptions, SeqOffsetCache,
        append_locked_with_flush, apply_append,
    };
    use crate::api::internal::LocalPoolTransport;
    use crate::core::error::{Error, ErrorKind};
    use crate::core::frame::{self, FRAME_HEADER_LEN, FrameHeader, FrameState};
    use crate::core::lite3;
    use crate::core::lite3::Lite3DocRef;
    use crate::core::plan;
    use std::fs;
    use std::fs::OpenOptions;
    use std::io::{Seek, SeekFrom, Write};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn migration_keeps_an_empty_pool_high_water_mark() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.plasmite");
        let destination = directory.path().join("destination.plasmite");
        let mut old = Pool::create(&source, PoolOptions::new(64 * 1024)).unwrap();
        let mut header = old.header_from_mmap().unwrap();
        header.newest_seq = 40;
        old.mmap[..HEADER_SIZE].copy_from_slice(&header.encode());
        old.mmap.flush().unwrap();
        old.migrate_plaintext(&destination, None).unwrap();
        let mut converted = Pool::open(&destination).unwrap();
        let header = converted.header_from_mmap().unwrap();
        assert_eq!(header.oldest_seq, 0);
        assert_eq!(header.newest_seq, 40);
        let sent = converted
            .feed(
                &serde_json::json!({"ready":true}),
                crate::api::Feed::default(),
            )
            .unwrap();
        assert_eq!(sent.seq, 41);
    }

    #[test]
    fn oversized_creation_has_no_filesystem_side_effects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let parent = dir.path().join("not-created");
        let path = parent.join("pool.plasmite");
        let err = Pool::create(&path, PoolOptions::new(isize::MAX as u64 + 1))
            .err()
            .expect("oversized pool must fail");
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert_eq!(err.path(), Some(path.as_path()));
        assert!(err.message().expect("message").contains("mapping limit"));
        assert!(!parent.exists());
    }

    #[test]
    fn overflowing_ring_extent_returns_corrupt() {
        let mut header = PoolHeader::new(1024 * 1024, 64).expect("header");
        header.ring_size = u64::MAX;
        assert_eq!(
            header
                .validate(header.file_size)
                .expect_err("overflow")
                .kind(),
            ErrorKind::Corrupt
        );
    }

    #[test]
    fn header_refresh_rejects_invalid_extent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("pool");
        let mut header = pool.header();
        header.ring_size = u64::MAX;
        pool.mmap[..HEADER_SIZE].copy_from_slice(&header.encode());
        assert_eq!(
            pool.bounds().expect_err("invalid extent").kind(),
            ErrorKind::Corrupt
        );
    }

    #[cfg(target_pointer_width = "32")]
    #[test]
    fn oversized_open_preserves_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("oversized.plasmite");
        let original = b"unchanged";
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .expect("file");
        file.write_all(original).expect("sentinel");
        let size = isize::MAX as u64 + 1;
        file.set_len(size).expect("sparse size");
        drop(file);
        let err = Pool::open(&path).err().expect("oversized open must fail");
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert_eq!(fs::metadata(&path).expect("metadata").len(), size);
        let mut file = std::fs::File::open(&path).expect("read file");
        let mut bytes = [0u8; 9];
        std::io::Read::read_exact(&mut file, &mut bytes).expect("read sentinel");
        assert_eq!(&bytes, original);
    }

    #[test]
    fn create_and_open_pool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create pool");
        let header = pool.header();
        assert_eq!(header.file_size, 1024 * 1024);

        let reopened = Pool::open(&path).expect("open pool");
        assert_eq!(reopened.header().file_size, 1024 * 1024);
    }

    #[test]
    fn create_existing_pool_returns_already_exists_without_truncating() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool =
            Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create original pool");
        pool.append(b"preserve-me").expect("append");
        drop(pool);

        let err = match Pool::create(&path, PoolOptions::new(2 * 1024 * 1024)) {
            Ok(_) => panic!("existing pool must not be replaced"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert!(err.hint().is_some());

        let reopened = Pool::open(&path).expect("reopen original pool");
        assert_eq!(
            reopened.get(1).expect("original message").payload,
            b"preserve-me"
        );
        assert_eq!(reopened.header().file_size, 1024 * 1024);
    }

    #[test]
    fn invalid_layout_does_not_create_pool_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");

        let err = match Pool::create(&path, PoolOptions::new(1024)) {
            Ok(_) => panic!("invalid layout must fail"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert!(!path.exists());
    }

    #[test]
    fn create_auto_creates_parent_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("missing").join("nested");
        let path = nested.join("pool.plasmite");
        assert!(!nested.exists());

        let _pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create pool");
        assert!(nested.exists());
    }

    #[cfg(unix)]
    #[test]
    fn create_reports_permission_when_parent_dir_is_not_writable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let readonly = dir.path().join("readonly");
        fs::create_dir_all(&readonly).expect("mkdir");
        fs::set_permissions(&readonly, fs::Permissions::from_mode(0o555)).expect("chmod");

        let path = readonly.join("child").join("pool.plasmite");
        let err = match Pool::create(&path, PoolOptions::new(1024 * 1024)) {
            Ok(_) => panic!("expected error"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), ErrorKind::Permission);
        assert!(
            err.message()
                .unwrap_or_default()
                .contains("failed to create pool directory"),
            "unexpected message: {:?}",
            err.message()
        );
    }

    #[test]
    fn corrupt_header_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .read(true)
            .open(&path)
            .expect("create");
        file.set_len(1024 * 1024).expect("len");
        file.seek(SeekFrom::Start(0)).expect("seek");
        file.write_all(b"NOPE").expect("write");
        file.flush().expect("flush");

        let result = Pool::open(&path);
        match result {
            Ok(_) => panic!("expected corrupt header error"),
            Err(err) => assert_eq!(err.kind(), ErrorKind::Corrupt),
        }
    }

    #[test]
    fn unsupported_version_is_usage_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .read(true)
            .open(&path)
            .expect("create");
        file.set_len(1024 * 1024).expect("len");

        let header = super::PoolHeader::new(1024 * 1024, 0).expect("header");
        let mut buf = header.encode();
        buf[4..8].copy_from_slice(&42u32.to_le_bytes());
        file.seek(SeekFrom::Start(0)).expect("seek");
        file.write_all(&buf).expect("write");
        file.flush().expect("flush");

        let err = match Pool::open(&path) {
            Ok(_) => panic!("expected unsupported version error"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), ErrorKind::Usage);
        let message = err.message().unwrap_or("");
        assert!(message.contains("42"));
        assert!(message.contains("3"));
    }

    #[test]
    fn validator_accepts_wrap_and_seq_range() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let ring_size = frame_len * 4;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        for _ in 0..20 {
            pool.append(payload.as_slice()).expect("append");
        }

        let header = pool.header_from_mmap().expect("header");
        crate::core::validate::validate_pool_state(header, &pool.mmap).expect("validate");
    }

    #[test]
    fn validator_rejects_invalid_tail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let ring_size = frame_len * 4;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        for _ in 0..4 {
            pool.append(payload.as_slice()).expect("append");
        }

        let mut header = pool.header_from_mmap().expect("header");
        header.tail_off = (header.head_off + 8) % header.ring_size;
        super::write_pool_header(&mut pool.mmap, &header);

        let err =
            crate::core::validate::validate_pool_state(header, &pool.mmap).expect_err("invalid");
        assert_eq!(err.kind(), ErrorKind::Corrupt);
    }

    #[test]
    fn validator_rejects_seq_discontinuity() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let ring_size = frame_len * 4;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        for _ in 0..3 {
            pool.append(payload.as_slice()).expect("append");
        }

        let header = pool.header_from_mmap().expect("header");
        let ring_offset = header.ring_offset as usize;
        let tail = header.tail_off as usize;
        let mut second_header =
            super::read_frame_header(&pool.mmap, ring_offset, tail + frame_len).expect("frame");
        second_header.seq = header.oldest_seq + 2;
        super::write_frame_header(
            &mut pool.mmap,
            ring_offset,
            tail + frame_len,
            &second_header,
        )
        .expect("write");

        let err =
            crate::core::validate::validate_pool_state(header, &pool.mmap).expect_err("invalid");
        assert_eq!(err.kind(), ErrorKind::Corrupt);
    }

    #[test]
    fn append_uses_tail_only_validator() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let ring_size = frame_len * 8;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        for _ in 0..3 {
            pool.append(payload.as_slice()).expect("append");
        }

        let header = pool.header_from_mmap().expect("header");
        let ring_offset = header.ring_offset as usize;
        let tail = header.tail_off as usize;
        let mut second_header =
            super::read_frame_header(&pool.mmap, ring_offset, tail + frame_len).expect("frame");
        second_header.seq = header.oldest_seq + 2;
        super::write_frame_header(
            &mut pool.mmap,
            ring_offset,
            tail + frame_len,
            &second_header,
        )
        .expect("write");

        let append_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.append(payload.as_slice())
        }));
        assert!(append_result.is_ok());
        assert!(append_result.unwrap().is_ok());
    }

    #[test]
    fn mismatched_file_size_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .read(true)
            .open(&path)
            .expect("create");
        file.set_len(1024 * 1024).expect("len");
        file.seek(SeekFrom::Start(0)).expect("seek");

        let header = super::PoolHeader::new(512 * 1024, 0).expect("header");
        let buf = header.encode();
        file.write_all(&buf).expect("write");
        file.flush().expect("flush");

        let result = Pool::open(&path);
        match result {
            Ok(_) => panic!("expected mismatch error"),
            Err(err) => assert_eq!(err.kind(), ErrorKind::Corrupt),
        }
    }

    #[test]
    #[cfg(unix)]
    fn lock_errors_map_to_expected_kinds() {
        let err = std::io::Error::from_raw_os_error(libc::EAGAIN);
        assert_eq!(super::lock_error_kind(&err), ErrorKind::Busy);

        let err = std::io::Error::from_raw_os_error(libc::EWOULDBLOCK);
        assert_eq!(super::lock_error_kind(&err), ErrorKind::Busy);

        let err = std::io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(super::lock_error_kind(&err), ErrorKind::Permission);

        let err = std::io::Error::from_raw_os_error(libc::EPERM);
        assert_eq!(super::lock_error_kind(&err), ErrorKind::Permission);

        let err = std::io::Error::from_raw_os_error(libc::EBADF);
        assert_eq!(super::lock_error_kind(&err), ErrorKind::Io);
    }

    fn collect_seqs(pool: &Pool) -> Vec<u64> {
        let header = pool.header();
        if header.oldest_seq == 0 {
            return Vec::new();
        }
        let ring_offset = header.ring_offset as usize;
        let ring_size = header.ring_size as usize;
        let mut offset = header.tail_off as usize;
        let mut seqs = Vec::new();

        loop {
            let frame = super::read_frame_header(&pool.mmap, ring_offset, offset).expect("frame");
            match frame.state {
                FrameState::Wrap => {
                    offset = 0;
                    continue;
                }
                FrameState::Committed => {
                    seqs.push(frame.seq);
                    let frame_len =
                        frame::frame_total_len(FRAME_HEADER_LEN, frame.payload_len as usize)
                            .expect("frame len");
                    offset += frame_len;
                    if offset == ring_size {
                        offset = 0;
                    }
                    if offset == header.head_off as usize {
                        break;
                    }
                }
                _ => panic!("unexpected frame state"),
            }
        }
        seqs
    }

    fn apply_model(storage: &mut [u8], plan: &plan::AppendPlan, payload_len: usize) {
        let ring_offset = plan.next_header.ring_offset as usize;
        if let Some(wrap_offset) = plan.wrap_offset {
            let wrap = FrameHeader::new(FrameState::Wrap, 0, 0, 0, 0, 0);
            write_frame_bytes(storage, ring_offset, wrap_offset, &wrap, 0);
        }
        let header = FrameHeader::new(FrameState::Committed, 0, plan.seq, 0, payload_len as u32, 0);
        write_frame_bytes(
            storage,
            ring_offset,
            plan.frame_offset,
            &header,
            payload_len,
        );
        super::write_index_slot(
            storage,
            plan.next_header.index_offset,
            plan.next_header.index_capacity,
            plan.seq,
            plan.frame_offset as u64,
        )
        .expect("write index");
        let encoded = plan.next_header.encode();
        storage[0..HEADER_SIZE].copy_from_slice(&encoded);
    }

    fn write_frame_bytes(
        storage: &mut [u8],
        ring_offset: usize,
        offset: usize,
        header: &FrameHeader,
        payload_len: usize,
    ) {
        let start = ring_offset + offset;
        let end = start + FRAME_HEADER_LEN;
        storage[start..end].copy_from_slice(&header.encode());
        let payload_start = end;
        let payload_end = payload_start + payload_len;
        storage[payload_start..payload_end].fill(0u8);
        let marker_start = payload_end;
        let marker_end = marker_start + frame::FRAME_COMMIT_MARKER_LEN;
        storage[marker_start..marker_end].copy_from_slice(&frame::FRAME_COMMIT_MARKER);
    }

    fn read_index_entry(mmap: &[u8], index_offset: usize, slot: usize) -> (u64, u64) {
        let start = index_offset + slot * 16;
        let mut seq_bytes = [0u8; 8];
        let mut off_bytes = [0u8; 8];
        seq_bytes.copy_from_slice(&mmap[start..start + 8]);
        off_bytes.copy_from_slice(&mmap[start + 8..start + 16]);
        (u64::from_le_bytes(seq_bytes), u64::from_le_bytes(off_bytes))
    }

    fn scan_frames(mmap: &[u8], header: PoolHeader) -> Vec<(usize, u64, u32)> {
        if header.oldest_seq == 0 {
            return Vec::new();
        }
        let ring_offset = header.ring_offset as usize;
        let ring_size = header.ring_size as usize;
        let mut offset = header.tail_off as usize;
        let mut expected_seq = header.oldest_seq;
        let mut frames = Vec::new();

        loop {
            if ring_size - offset < FRAME_HEADER_LEN {
                offset = 0;
                continue;
            }
            let start = ring_offset + offset;
            let end = start + FRAME_HEADER_LEN;
            let frame = FrameHeader::decode(&mmap[start..end]).expect("frame");
            match frame.state {
                FrameState::Wrap => {
                    offset = 0;
                    continue;
                }
                FrameState::Committed => {}
                _ => panic!("unexpected frame state"),
            }
            frames.push((offset, frame.seq, frame.payload_len));

            let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, frame.payload_len as usize)
                .expect("frame len");
            offset += frame_len;
            if offset == ring_size {
                offset = 0;
            }
            if expected_seq == header.newest_seq {
                break;
            }
            expected_seq += 1;
        }

        frames
    }

    #[test]
    fn append_wraps_at_ring_end() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("frame len");
        let ring_size = frame_len * 3 + FRAME_HEADER_LEN;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");
        pool.append(payload.as_slice()).expect("append 1");
        pool.append(payload.as_slice()).expect("append 2");
        pool.append(payload.as_slice()).expect("append 3");
        pool.append(payload.as_slice()).expect("append 4");

        let seqs = collect_seqs(&pool);
        assert_eq!(seqs, vec![2, 3, 4]);

        let wrap_offset = frame_len * 3;
        let frame =
            super::read_frame_header(&pool.mmap, pool.header().ring_offset as usize, wrap_offset)
                .expect("wrap frame");
        assert_eq!(frame.state, FrameState::Wrap);
    }

    #[test]
    fn append_drops_oldest_when_full() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 2})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("frame len");
        let ring_size = frame_len * 2 + FRAME_HEADER_LEN;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");
        pool.append(payload.as_slice()).expect("append 1");
        pool.append(payload.as_slice()).expect("append 2");
        pool.append(payload.as_slice()).expect("append 3");

        let seqs = collect_seqs(&pool);
        assert_eq!(seqs, vec![2, 3]);
        assert_eq!(pool.header().oldest_seq, 2);
        assert_eq!(pool.header().newest_seq, 3);
    }

    #[test]
    fn append_succeeds_when_notify_unavailable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 2048).with_index_capacity(0))
            .expect("create");

        crate::core::notify::force_unavailable_for_tests(true);
        let result = pool.append(payload.as_slice());
        crate::core::notify::force_unavailable_for_tests(false);

        assert!(result.is_ok());
    }

    #[test]
    fn model_apply_matches_plan_on_wrap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let ring_size = 512;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        let payload_a = vec![1u8; 100];
        pool.append(payload_a.as_slice()).expect("append 1");
        pool.append(payload_a.as_slice()).expect("append 2");

        let payload_b = vec![2u8; 200];
        let header = pool.header_from_mmap().expect("header");
        let plan = plan::plan_append(header, &pool.mmap, payload_b.len()).expect("plan");

        let mut model = pool.mmap.to_vec();
        apply_model(&mut model, &plan, payload_b.len());

        apply_append(
            &mut pool.mmap,
            header.ring_offset as usize,
            &plan,
            payload_b.as_slice(),
            0,
        )
        .expect("apply");

        let actual_header = super::PoolHeader::decode(&pool.mmap[0..HEADER_SIZE]).expect("header");
        let model_header = super::PoolHeader::decode(&model[0..HEADER_SIZE]).expect("header");
        assert_eq!(actual_header, plan.next_header);
        assert_eq!(model_header, plan.next_header);
        assert_eq!(
            scan_frames(&model, plan.next_header),
            scan_frames(&pool.mmap, plan.next_header)
        );
    }

    #[test]
    fn model_apply_matches_plan_on_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let ring_size = 512;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        let payload_a = vec![1u8; 100];
        for _ in 0..3 {
            pool.append(payload_a.as_slice()).expect("append");
        }

        let payload_b = vec![3u8; 120];
        let header = pool.header_from_mmap().expect("header");
        let plan = plan::plan_append(header, &pool.mmap, payload_b.len()).expect("plan");

        let mut model = pool.mmap.to_vec();
        apply_model(&mut model, &plan, payload_b.len());

        apply_append(
            &mut pool.mmap,
            header.ring_offset as usize,
            &plan,
            payload_b.as_slice(),
            0,
        )
        .expect("apply");

        let actual_header = super::PoolHeader::decode(&pool.mmap[0..HEADER_SIZE]).expect("header");
        let model_header = super::PoolHeader::decode(&model[0..HEADER_SIZE]).expect("header");
        assert_eq!(actual_header, plan.next_header);
        assert_eq!(model_header, plan.next_header);
        assert_eq!(
            scan_frames(&model, plan.next_header),
            scan_frames(&pool.mmap, plan.next_header)
        );
    }

    #[test]
    fn bounds_and_get_scan_by_seq() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 2048).with_index_capacity(0))
            .expect("create");

        for value in 1..=3 {
            let payload =
                lite3::encode_message(&[], &serde_json::json!({"x": value})).expect("payload");
            pool.append(payload.as_slice()).expect("append");
        }

        let bounds = pool.bounds().expect("bounds");
        assert_eq!(bounds.oldest_seq, Some(1));
        assert_eq!(bounds.newest_seq, Some(3));

        let frame = pool.get(2).expect("get");
        let doc = Lite3DocRef::new(&frame.payload);
        let json = doc.to_json(false).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse");
        assert_eq!(value["data"]["x"], 2);

        let err = pool.get(4).expect_err("missing");
        assert_eq!(err.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn get_falls_back_when_index_slot_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024).with_index_capacity(2))
            .expect("create");

        for value in 1..=3 {
            let payload =
                lite3::encode_message(&[], &serde_json::json!({"x": value})).expect("payload");
            pool.append(payload.as_slice()).expect("append");
        }

        let frame = pool.get(1).expect("fallback get");
        let doc = Lite3DocRef::new(&frame.payload);
        let json = doc.to_json(false).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse");
        assert_eq!(value["data"]["x"], 1);
    }

    #[test]
    fn get_falls_back_when_index_slot_offset_is_stale() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024).with_index_capacity(8))
            .expect("create");

        for value in 1..=3 {
            let payload =
                lite3::encode_message(&[], &serde_json::json!({"x": value})).expect("payload");
            pool.append(payload.as_slice()).expect("append");
        }

        let header = pool.header_from_mmap().expect("header");
        let slot = (2 % header.index_capacity as u64) as usize;
        let slot_start = header.index_offset as usize + slot * 16;
        pool.mmap[slot_start..slot_start + 8].copy_from_slice(&2u64.to_le_bytes());
        pool.mmap[slot_start + 8..slot_start + 16].copy_from_slice(&0u64.to_le_bytes());

        let frame = pool.get(2).expect("fallback get");
        assert_eq!(frame.seq, 2);
    }

    #[test]
    fn write_pool_header_partial_updates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 2048).with_index_capacity(0))
            .expect("create");
        let mut header = pool.header_from_mmap().expect("header");
        header.flags = 1;
        header.head_off = 128;
        header.tail_off = 64;
        header.oldest_seq = 10;
        header.newest_seq = 12;

        pool.mmap[0..HEADER_SIZE].fill(0);
        super::write_pool_header(&mut pool.mmap, &header);

        let decoded = super::PoolHeader::decode(&pool.mmap[0..HEADER_SIZE]).expect("decode");
        assert_eq!(decoded, header);
    }

    #[test]
    fn append_writes_index_slot_with_seq_and_offset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024).with_index_capacity(8))
            .expect("create");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");

        let seq = pool.append(payload.as_slice()).expect("append");
        let header = pool.header_from_mmap().expect("header");
        let slot = (seq % header.index_capacity as u64) as usize;
        let (stored_seq, stored_off) =
            read_index_entry(&pool.mmap, header.index_offset as usize, slot);
        assert_eq!(stored_seq, seq);

        let frame =
            super::read_frame_header(&pool.mmap, header.ring_offset as usize, stored_off as usize)
                .expect("frame");
        assert_eq!(frame.seq, seq);
        assert_eq!(frame.state, FrameState::Committed);
    }

    #[test]
    fn sequence_exhaustion_preserves_last_frame_and_storage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 2048).with_index_capacity(0))
            .expect("create");
        pool.append(b"before").expect("first append");
        let mut header = pool.header_from_mmap().expect("header");
        let start = header.ring_offset as usize + header.tail_off as usize;
        let mut frame =
            FrameHeader::decode(&pool.mmap[start..start + FRAME_HEADER_LEN]).expect("frame header");
        frame.seq = u64::MAX - 1;
        pool.mmap[start..start + FRAME_HEADER_LEN].copy_from_slice(&frame.encode());
        header.oldest_seq = u64::MAX - 1;
        header.newest_seq = u64::MAX - 1;
        super::write_pool_header(&mut pool.mmap, &header);

        assert_eq!(pool.append(b"last").expect("final sequence"), u64::MAX);
        assert_eq!(pool.get(u64::MAX).expect("last frame").payload, b"last");
        let before = pool.mmap.to_vec();
        let before_header = pool.header_from_mmap().expect("final header");
        let err = pool
            .append(b"cannot append")
            .expect_err("sequence exhausted");
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert!(
            err.message()
                .expect("message")
                .contains("sequence space exhausted")
        );
        assert_eq!(
            pool.header_from_mmap().expect("unchanged header"),
            before_header
        );
        assert_eq!(&pool.mmap[..], before.as_slice());
        assert_eq!(
            pool.get(u64::MAX).expect("retained last frame").payload,
            b"last"
        );
    }

    #[test]
    fn reads_cross_short_ring_padding_after_wrap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 1024).with_index_capacity(0))
            .expect("create");
        // 64-byte header + 128-byte payload + 8-byte marker = 200 bytes.
        // Five frames leave 24 padding bytes, too short for a wrap marker.
        for _ in 0..6 {
            pool.append(&[b'x'; 128]).expect("append");
        }
        assert_eq!(pool.get(6).expect("scan across padding").seq, 6);
        let mut cache = SeqOffsetCache::new(8);
        assert_eq!(
            pool.get_with_cache(6, &mut cache).expect("cached scan").seq,
            6
        );
        let mut cursor = crate::core::cursor::Cursor::new();
        for seq in 2..=6 {
            let crate::core::cursor::CursorResult::Message(frame) =
                cursor.next(&pool).expect("cursor")
            else {
                panic!("expected retained message {seq}")
            };
            assert_eq!(frame.seq, seq);
        }
        assert_eq!(
            cursor.next(&pool).expect("at head"),
            crate::core::cursor::CursorResult::WouldBlock
        );
        assert_eq!(
            pool.ring_layout(8)
                .expect("layout")
                .frames
                .expect("frames")
                .len(),
            5
        );
    }

    #[test]
    fn progress_mapping_survives_pool_drop_and_observes_prior_publication() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("progress.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        let watch = pool.progress_watch().unwrap();
        assert_eq!(watch.generation(), 0);
        let mut notify = crate::api::notify::open_for_pool(&pool);
        drop(pool);
        let mut writer = Pool::open(&path).unwrap();
        writer.append(b"published before wait").unwrap();
        assert_eq!(watch.generation(), 1);
        if crate::core::notify::shared_address_available()
            && let Some(notify) = &mut notify
        {
            use crate::api::notify::NotifyWait;
            assert_eq!(notify.wait(Duration::from_secs(1)), NotifyWait::Signaled);
            assert_eq!(notify.wait(Duration::from_millis(1)), NotifyWait::TimedOut);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn commit_without_notification_is_recovered() {
        use crate::api::{Read, ReadPoll};
        use std::sync::atomic::Ordering;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quiet-crash.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        if !crate::core::notify::shared_address_available() {
            return;
        }
        let mut reader = pool.follow_lite3(Read::new()).unwrap();
        thread::scope(|scope| {
            let crash = scope.spawn(|| {
                let word = super::wake_word(&pool.mmap);
                let deadline = Instant::now() + Duration::from_secs(2);
                while word.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(1));
                }
                assert_ne!(word.load(Ordering::Acquire), 0, "reader did not arm");
                // Give the armed reader time to enter the wait before the child commits.
                thread::sleep(Duration::from_millis(20));
                Command::new(std::env::current_exe().unwrap())
                    .args(["core::pool::tests::crash_before_wake_child", "--exact"])
                    .env("PLASMITE_TEST_CRASH_BEFORE_WAKE", &path)
                    .status()
                    .unwrap()
            });
            match reader.poll(Duration::from_secs(3)).unwrap() {
                ReadPoll::Message(frame) => assert_eq!(frame.seq, 1),
                _ => panic!("reader failed to discover a committed message"),
            }
            assert_eq!(crash.join().unwrap().code(), Some(91));
        });
        assert!(matches!(
            reader.poll(Duration::ZERO).unwrap(),
            ReadPoll::Waiting
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn crash_before_wake_child() {
        let Some(path) = std::env::var_os("PLASMITE_TEST_CRASH_BEFORE_WAKE") else {
            return;
        };
        let mut pool = Pool::open(std::path::Path::new(&path)).unwrap();
        pool.feed(&serde_json::json!({"n": 1}), crate::api::Feed::new())
            .unwrap();
        panic!("the writer must exit before signalling readers");
    }

    #[test]
    fn notify_reader_child() {
        use crate::api::{Read, Since};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let Some(path) = std::env::var_os("PLASMITE_NOTIFY_READER_PATH") else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        let reader_id = std::env::var("PLASMITE_NOTIFY_READER_ID").unwrap_or_default();
        let marker = |kind: &str| path.with_extension(format!("{reader_id}{kind}"));
        let reader = Pool::open(&path).expect("independent reader");
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tail = reader
            .follow(Read::since(Since::Oldest).cancel(Arc::clone(&cancelled)))
            .expect("open reader");
        // The separate process registers its waiter before any append.
        fs::write(marker("ready"), b"ready").expect("ready");
        for expected in 1..=128 {
            let message = tail.next_message().expect("tail").expect("message");
            assert_eq!(message.seq, expected);
            assert_eq!(message.data().unwrap()["n"].as_u64(), Some(expected));
        }
        fs::write(marker("received"), b"received").expect("received");
        let cancel_path = marker("cancel");
        let cancel_flag = Arc::clone(&cancelled);
        let watcher = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !cancel_path.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            assert!(
                cancel_path.exists(),
                "parent must cancel the waiting reader"
            );
            cancel_flag.store(true, Ordering::Release);
        });
        assert!(tail.next_message().expect("cancelled wait").is_none());
        watcher.join().expect("cancel watcher");
        assert!(cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn independent_process_readers_keep_positions_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fanout.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(1048576)).unwrap();
        let mut children = (0..3)
            .map(|id| {
                Command::new(std::env::current_exe().unwrap())
                    .args(["core::pool::tests::notify_reader_child", "--exact"])
                    .env("PLASMITE_NOTIFY_READER_PATH", &path)
                    .env("PLASMITE_NOTIFY_READER_ID", format!("{id}."))
                    .spawn()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let wait_for = |kind: &str| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if (0..3).all(|id| path.with_extension(format!("{id}.{kind}")).exists()) {
                    return true;
                }
                thread::sleep(Duration::from_millis(1));
            }
            false
        };
        assert!(wait_for("ready"));
        for seq in 1..=128 {
            let payload = lite3::encode_message(&[], &serde_json::json!({"n": seq})).unwrap();
            assert_eq!(writer.append(payload.as_slice()).unwrap(), seq);
        }
        assert!(wait_for("received"));
        for id in 0..3 {
            fs::write(path.with_extension(format!("{id}.cancel")), b"cancel").unwrap();
        }
        for child in &mut children {
            assert!(child.wait().unwrap().success());
        }
    }

    #[test]
    fn independent_registered_tail_reads_publications_and_cancels() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notify.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("writer");
        let mut child = Command::new(std::env::current_exe().expect("test executable"))
            .args(["core::pool::tests::notify_reader_child", "--exact"])
            .env("PLASMITE_NOTIFY_READER_PATH", &path)
            .spawn()
            .expect("reader process");
        let wait_for = |suffix: &str| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !path.with_extension(suffix).exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            path.with_extension(suffix).exists()
        };
        if !wait_for("ready") {
            let _ = child.kill();
            panic!("reader did not register");
        }
        for seq in 1..=128 {
            let payload =
                lite3::encode_message(&[], &serde_json::json!({"n": seq})).expect("encode");
            assert_eq!(writer.append(payload.as_slice()).expect("publish"), seq);
        }
        if !wait_for("received") {
            let _ = child.kill();
            panic!("reader missed published messages");
        }
        fs::write(path.with_extension("cancel"), b"cancel").expect("cancel");
        assert!(child.wait().expect("reader exit").success());
    }

    #[test]
    fn append_overwrites_index_slot_on_collision() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024).with_index_capacity(2))
            .expect("create");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");

        for _ in 0..3 {
            pool.append(payload.as_slice()).expect("append");
        }
        let header = pool.header_from_mmap().expect("header");
        let (slot0_seq, slot0_off) = read_index_entry(&pool.mmap, header.index_offset as usize, 0);
        let (slot1_seq, slot1_off) = read_index_entry(&pool.mmap, header.index_offset as usize, 1);
        assert_eq!(slot0_seq, 2);
        assert_eq!(slot1_seq, 3);

        let frame0 =
            super::read_frame_header(&pool.mmap, header.ring_offset as usize, slot0_off as usize)
                .expect("frame");
        let frame1 =
            super::read_frame_header(&pool.mmap, header.ring_offset as usize, slot1_off as usize)
                .expect("frame");
        assert_eq!(frame0.seq, slot0_seq);
        assert_eq!(frame1.seq, slot1_seq);
    }

    #[test]
    fn get_with_cache_hits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 2048).with_index_capacity(0))
            .expect("create");

        for value in 1..=3 {
            let payload =
                lite3::encode_message(&[], &serde_json::json!({"x": value})).expect("payload");
            pool.append(payload.as_slice()).expect("append");
        }

        let mut cache = SeqOffsetCache::new(8);
        let frame = pool.get_with_cache(2, &mut cache).expect("get");
        assert_eq!(frame.seq, 2);
        assert!(cache.get(2).is_some());

        let cached = pool.get_with_cache(2, &mut cache).expect("cached get");
        assert_eq!(cached.seq, 2);
    }

    #[test]
    fn cold_or_invalid_caller_cache_uses_index_without_scanning_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("indexed.plasmite"), PoolOptions::new(65536)).unwrap();
        pool.append(b"first").unwrap();
        pool.append(b"target").unwrap();
        let header = pool.header_from_mmap().unwrap();
        // Damage an earlier frame so a scan would fail before reaching seq 2.
        // A valid direct lookup must remain independent of skipped history.
        let start = header.ring_offset as usize + header.tail_off as usize;
        pool.mmap[start..start + 4].copy_from_slice(b"NOPE");
        for stale in [None, Some(usize::MAX), Some(header.tail_off as usize)] {
            let mut cache = SeqOffsetCache::new(4);
            if let Some(offset) = stale {
                cache.insert(2, offset);
            }
            let frame = pool.get_with_cache(2, &mut cache).unwrap();
            assert_eq!(frame.payload, b"target");
            assert_eq!(cache.len(), 1, "index hit caches only the target");
            let offset = cache.get(2).unwrap();
            assert_ne!(offset, header.tail_off as usize);
            assert_eq!(pool.get_with_cache(2, &mut cache).unwrap(), frame);
        }
    }

    #[test]
    fn get_with_cache_ignores_out_of_bounds_caller_offset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        pool.append(b"original").expect("append");
        let mut cache = SeqOffsetCache::new(4);
        cache.insert(1, usize::MAX);
        let frame = pool.get_with_cache(1, &mut cache).expect("fallback");
        assert_eq!(frame.seq, 1);
        assert_eq!(frame.payload, b"original");
    }

    #[test]
    fn malformed_retained_frames_fail_reads_without_retrying_forever() {
        use crate::core::cursor::Cursor;

        for damage in [
            "magic",
            "payload-length",
            "commit-marker",
            "wrap-at-zero",
            "writing",
            "empty",
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("pool.plasmite");
            let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024).with_index_capacity(0))
                .expect("create");
            let payload = b"original".to_vec();
            pool.append(&payload).expect("append");
            let start = pool.header.ring_offset as usize;
            match damage {
                "magic" => pool.mmap[start..start + 4].copy_from_slice(b"NOPE"),
                "payload-length" => pool.mmap[start + 36] ^= 1,
                "commit-marker" => pool.mmap[start + FRAME_HEADER_LEN + payload.len()] ^= 1,
                "wrap-at-zero" => {
                    let wrap = FrameHeader::new(FrameState::Wrap, 0, 0, 0, 0, 0);
                    pool.mmap[start..start + FRAME_HEADER_LEN].copy_from_slice(&wrap.encode());
                }
                "writing" => pool.mmap[start + 4] = FrameState::Writing as u8,
                "empty" => pool.mmap[start + 4] = FrameState::Empty as u8,
                _ => unreachable!(),
            }
            let mut cursor = Cursor::new();
            assert_eq!(
                cursor.next(&pool).expect_err(damage).kind(),
                ErrorKind::Corrupt
            );
            assert_eq!(pool.get(1).expect_err(damage).kind(), ErrorKind::Corrupt);
            let mut cache = SeqOffsetCache::new(4);
            assert_eq!(
                pool.get_with_cache(1, &mut cache).expect_err(damage).kind(),
                ErrorKind::Corrupt
            );
        }
    }

    #[test]
    fn unpublished_frame_at_head_is_not_visible() {
        use crate::core::cursor::{Cursor, CursorResult};
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024).with_index_capacity(0))
            .expect("create");
        pool.append(b"first").expect("append");
        let start = (pool.header.ring_offset + pool.header.head_off) as usize;
        let unpublished = FrameHeader::new(FrameState::Writing, 0, 2, 2, 0, 0);
        pool.mmap[start..start + FRAME_HEADER_LEN].copy_from_slice(&unpublished.encode());
        let mut cursor = Cursor::new();
        assert!(
            matches!(cursor.next(&pool).expect("retained"), CursorResult::Message(frame) if frame.seq == 1)
        );
        assert_eq!(cursor.next(&pool).expect("head"), CursorResult::WouldBlock);
        assert_eq!(
            pool.get(2).expect_err("unpublished get").kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            pool.get_with_cache(2, &mut SeqOffsetCache::new(4))
                .expect_err("unpublished cached get")
                .kind(),
            ErrorKind::NotFound
        );
    }

    #[test]
    fn append_rejects_damaged_sequence_when_advancing_tail() {
        for damaged_seq in [u64::MAX, 0, 3] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("damaged-tail.plasmite");
            let mut pool = Pool::create(
                &path,
                PoolOptions::new((HEADER_SIZE + 240) as u64).with_index_capacity(0),
            )
            .expect("create");
            for _ in 0..3 {
                pool.append(b"original").expect("append");
            }
            let second = pool.header.ring_offset as usize + 80;
            let mut frame = FrameHeader::decode(&pool.mmap[second..second + FRAME_HEADER_LEN])
                .expect("second frame");
            frame.seq = damaged_seq;
            pool.mmap[second..second + FRAME_HEADER_LEN].copy_from_slice(&frame.encode());
            let before = pool.mmap.to_vec();

            let error = pool.append(&[b'x'; 88]).expect_err("damaged sequence");
            assert_eq!(error.kind(), ErrorKind::Corrupt);
            assert_eq!(&pool.mmap[..], before.as_slice());
            assert_eq!(
                pool.get(1).expect("first retained frame").payload,
                b"original"
            );
        }
    }

    #[test]
    fn public_append_guard_is_not_downgraded_by_same_pool_reads() {
        use std::sync::{Arc, mpsc};
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        pool.append(b"first").expect("append");
        let mut writer = Pool::open(&path).expect("writer");
        let pool = Arc::new(pool);
        let guard = pool.append_lock().expect("explicit guard");
        let (read_tx, read_rx) = mpsc::channel();
        let reader = Arc::clone(&pool);
        let read_thread = thread::spawn(move || {
            read_tx.send(reader.get(1)).expect("send read");
        });
        let (write_tx, write_rx) = mpsc::channel();
        let write_thread = thread::spawn(move || {
            write_tx
                .send(writer.append(b"second"))
                .expect("send append");
        });
        assert!(matches!(
            read_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(matches!(
            write_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        drop(guard);
        assert_eq!(
            read_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("read completed")
                .expect("read")
                .payload,
            b"first"
        );
        assert_eq!(
            write_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("append completed")
                .expect("append"),
            2
        );
        read_thread.join().expect("reader thread");
        write_thread.join().expect("writer thread");
    }

    #[test]
    fn open_waits_for_header_publication() {
        use std::sync::mpsc;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        pool.append(b"first").expect("append");
        let guard = pool.append_lock().expect("guard");
        pool.mmap[0..4].copy_from_slice(b"NOPE");
        let (tx, rx) = mpsc::channel();
        let opener = thread::spawn(move || tx.send(Pool::open(&path)).expect("send open"));
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        pool.mmap[0..HEADER_SIZE].copy_from_slice(&pool.header.encode());
        drop(guard);
        let opened = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("open completed")
            .expect("open");
        assert_eq!(opened.get(1).expect("get").payload, b"first");
        opener.join().expect("opener");
    }

    #[test]
    fn public_append_guard_rejects_a_replaced_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        std::fs::rename(&path, dir.path().join("old.plasmite")).expect("rename");
        let _replacement = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("replacement");
        assert!(matches!(pool.append_lock(), Err(error) if error.kind() == ErrorKind::NotFound));
    }

    #[test]
    fn frame_snapshot_waits_for_writer_to_publish() {
        use crate::core::cursor::{Cursor, CursorResult};
        use std::sync::mpsc;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = b"original".to_vec();
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("len");
        let mut writer = Pool::create(
            &path,
            PoolOptions::new(HEADER_SIZE as u64 + frame_len as u64).with_index_capacity(0),
        )
        .expect("create");
        writer.append(&payload).expect("append first");
        let reader = Pool::open(&path).expect("open reader");
        let (damaged_tx, damaged_rx) = mpsc::channel();
        let (publish_tx, publish_rx) = mpsc::channel();
        let writer_thread = thread::spawn(move || {
            let _lock = writer.append_lock().expect("lock");
            let plan = plan::plan_append(writer.header, &writer.mmap, payload.len()).expect("plan");
            let start = writer.header.ring_offset as usize;
            writer.mmap[start..start + 4].copy_from_slice(b"NOPE");
            damaged_tx.send(()).expect("signal damage");
            publish_rx.recv().expect("wait to publish");
            apply_append(&mut writer.mmap, start, &plan, &payload, 2).expect("publish");
        });
        damaged_rx.recv().expect("wait for damage");
        let (result_tx, result_rx) = mpsc::channel();
        let reader_thread = thread::spawn(move || {
            let mut cursor = Cursor::new();
            let first = cursor
                .next(&reader)
                .map(|result| matches!(result, CursorResult::Message(frame) if frame.seq == 2 && frame.payload == b"original"));
            result_tx.send(first).expect("signal recovery");
        });
        assert!(matches!(
            result_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        publish_tx.send(()).expect("publish overwrite");
        assert!(
            result_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("recovery result")
                .expect("read")
        );
        writer_thread.join().expect("writer thread");
        reader_thread.join().expect("reader thread");
    }

    #[test]
    fn returned_frames_keep_their_payload_after_overwrite_and_pool_drop() {
        use crate::core::cursor::{Cursor, CursorResult};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut writer = Pool::create(
            &path,
            PoolOptions::new(HEADER_SIZE as u64 + 80).with_index_capacity(0),
        )
        .expect("create");
        writer.append(b"original").expect("append first");
        let reader = Pool::open(&path).expect("open reader");
        let frame = reader.get(1).expect("get");
        let cached = reader
            .get_with_cache(1, &mut SeqOffsetCache::new(4))
            .expect("cached get");
        let cursor_frame = match Cursor::new().next(&reader).expect("cursor") {
            CursorResult::Message(frame) => frame,
            other => panic!("expected first frame, got {other:?}"),
        };
        writer
            .append(b"replaced")
            .expect("overwrite while snapshots exist");
        drop(reader);
        drop(writer);
        for snapshot in [frame, cached, cursor_frame] {
            assert_eq!(snapshot.seq, 1);
            assert_eq!(snapshot.payload, b"original");
        }
    }

    #[test]
    fn corrupt_middle_frame_and_repeated_sequences_terminate_reads() {
        use crate::core::cursor::{Cursor, CursorResult};

        for damage in ["magic", "sequence"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("pool.plasmite");
            let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024).with_index_capacity(0))
                .expect("create");
            pool.append(b"original").expect("first");
            pool.append(b"original").expect("second");
            let mut cursor = Cursor::new();
            assert!(matches!(
                cursor.next(&pool).expect("first frame"),
                CursorResult::Message(_)
            ));
            let second = pool.header.ring_offset as usize + 80;
            match damage {
                "magic" => pool.mmap[second..second + 4].copy_from_slice(b"NOPE"),
                "sequence" => {
                    pool.mmap[second + 16..second + 24].copy_from_slice(&1u64.to_le_bytes())
                }
                _ => unreachable!(),
            }
            assert_eq!(
                cursor.next(&pool).expect_err(damage).kind(),
                ErrorKind::Corrupt
            );
            assert_eq!(pool.get(2).expect_err(damage).kind(), ErrorKind::Corrupt);
            assert_eq!(
                pool.get_with_cache(2, &mut SeqOffsetCache::new(4))
                    .expect_err(damage)
                    .kind(),
                ErrorKind::Corrupt
            );
        }
    }

    #[test]
    fn get_with_cache_stale_entry_falls_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        let frame_len = frame::frame_total_len(FRAME_HEADER_LEN, payload.len()).expect("frame len");
        let ring_size = frame_len * 2 + FRAME_HEADER_LEN;
        let mut pool = Pool::create(
            &path,
            PoolOptions::new(4096 + ring_size as u64).with_index_capacity(0),
        )
        .expect("create");

        pool.append(payload.as_slice()).expect("append 1");
        pool.append(payload.as_slice()).expect("append 2");

        let mut cache = SeqOffsetCache::new(8);
        let frame = pool.get_with_cache(1, &mut cache).expect("get");
        assert_eq!(frame.seq, 1);

        pool.append(payload.as_slice()).expect("append 3");

        let err = pool.get_with_cache(1, &mut cache).expect_err("stale");
        assert_eq!(err.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn multi_writer_child() {
        let role = std::env::var("PLASMITE_TEST_ROLE").ok();
        let Some(role) = role else {
            return;
        };
        let path = std::env::var("PLASMITE_TEST_POOL").expect("pool path");
        match role.as_str() {
            "snapshot-writer" => {
                let mut pool = Pool::open(&path).expect("open");
                for seq in 2u64..=1001 {
                    let written = pool
                        .append_with_options(
                            &seq.to_le_bytes(),
                            AppendOptions::new(seq, Durability::Fast),
                        )
                        .expect("append snapshot fixture");
                    assert_eq!(written, seq);
                }
            }
            "writer" => {
                let count: usize = std::env::var("PLASMITE_TEST_COUNT")
                    .expect("count")
                    .parse()
                    .expect("parse count");
                let mut pool = Pool::open(&path).expect("open");
                let payload =
                    lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
                for _ in 0..count {
                    pool.append(payload.as_slice()).expect("append");
                }
            }
            "reader" => {
                let loops: usize = std::env::var("PLASMITE_TEST_LOOPS")
                    .expect("loops")
                    .parse()
                    .expect("parse loops");
                let pool = Pool::open(&path).expect("open");
                let mut cursor = crate::core::cursor::Cursor::new();
                for _ in 0..loops {
                    match cursor.next(&pool) {
                        Ok(crate::core::cursor::CursorResult::WouldBlock) => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Ok(_) => {}
                        Err(err) => panic!("cursor error: {err}"),
                    }
                }
            }
            "flush-ack" => {
                let ack_path = std::env::var("PLASMITE_TEST_ACK").expect("ack path");
                let mut pool = Pool::open(&path).expect("open");
                let seq = pool
                    .append_with_options(b"flush-ack", AppendOptions::new(1, Durability::Flush))
                    .expect("flush append");
                // Write then rename, so the parent sees no file or the whole number,
                // never a file created but not yet written.
                let staged = format!("{ack_path}.tmp");
                fs::write(&staged, seq.to_string()).expect("stage acknowledgement");
                fs::rename(&staged, &ack_path).expect("publish acknowledgement");
                // Wait to be killed, but exit on our own if the parent failed first and
                // will never kill us. The parent gives up after five seconds.
                thread::sleep(Duration::from_secs(60));
                std::process::exit(0);
            }
            "crash-phase" => {
                let phase = std::env::var("PLASMITE_TEST_PHASE").expect("crash phase");
                let mut pool = Pool::open(&path).expect("open");
                let payload = vec![9u8; 240];
                let header = pool.header_from_mmap().expect("header");
                let plan = plan::plan_append(header, &pool.mmap, payload.len()).expect("plan");
                simulate_append_phase(&mut pool, &plan, payload.as_slice(), &phase)
                    .expect("apply crash phase");
                pool.mmap.flush().expect("flush crash phase");
                std::process::exit(91);
            }
            _ => panic!("unknown role"),
        }
    }

    #[test]
    fn owned_snapshots_remain_coherent_with_an_independent_writer_process() {
        use crate::core::cursor::{Cursor, CursorResult};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut initial = Pool::create(
            &path,
            PoolOptions::new(HEADER_SIZE as u64 + 80).with_index_capacity(0),
        )
        .expect("create");
        initial
            .append_with_options(&1u64.to_le_bytes(), AppendOptions::new(1, Durability::Fast))
            .expect("first");
        drop(initial);
        let reader = Pool::open(&path).expect("open reader");
        let retained_snapshot = reader.get(1).expect("snapshot before overwrite");
        let mut child = Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                "core::pool::tests::multi_writer_child",
                "--nocapture",
            ])
            .env("PLASMITE_TEST_ROLE", "snapshot-writer")
            .env("PLASMITE_TEST_POOL", &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn writer");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut cursor = Cursor::new();
        loop {
            if let Some(status) = child.try_wait().expect("writer status") {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("snapshot writer did not finish");
            }
            match cursor
                .next(&reader)
                .expect("coherent snapshot while writing")
            {
                CursorResult::Message(frame) => {
                    let payload_seq =
                        u64::from_le_bytes(frame.payload.as_slice().try_into().expect("payload"));
                    assert_eq!(frame.seq, payload_seq);
                    assert_eq!(frame.time, payload_seq);
                }
                CursorResult::WouldBlock => thread::yield_now(),
                CursorResult::FellBehind => {}
            }
        }
        let latest = reader.get(1001).expect("final snapshot");
        assert_eq!(latest.payload, 1001u64.to_le_bytes());
        assert_eq!(retained_snapshot.seq, 1);
        assert_eq!(retained_snapshot.payload, 1u64.to_le_bytes());
    }

    #[test]
    fn multi_writer_stress() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        drop(pool);

        let exe = std::env::current_exe().expect("exe");
        let path_str = path.to_string_lossy().to_string();
        let mut children = Vec::new();

        for _ in 0..3 {
            let mut cmd = Command::new(&exe);
            cmd.arg("--exact")
                .arg("core::pool::tests::multi_writer_child")
                .arg("--nocapture")
                .env("PLASMITE_TEST_ROLE", "writer")
                .env("PLASMITE_TEST_POOL", &path_str)
                .env("PLASMITE_TEST_COUNT", "50");
            children.push(cmd.spawn().expect("spawn writer"));
        }

        let mut reader = Command::new(&exe);
        reader
            .arg("--exact")
            .arg("core::pool::tests::multi_writer_child")
            .arg("--nocapture")
            .env("PLASMITE_TEST_ROLE", "reader")
            .env("PLASMITE_TEST_POOL", &path_str)
            .env("PLASMITE_TEST_LOOPS", "200");
        children.push(reader.spawn().expect("spawn reader"));

        for mut child in children {
            let status = child.wait().expect("wait");
            assert!(status.success());
        }

        let pool = Pool::open(&path).expect("open");
        let header = pool.header_from_mmap().expect("header");
        crate::core::validate::validate_pool_state(header, &pool.mmap).expect("validate");
    }

    #[test]
    fn crash_append_phases_preserve_invariants() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base_path = dir.path().join("base.plasmite");
        let mut base = Pool::create(
            &base_path,
            PoolOptions::new(4096 + 1024).with_index_capacity(0),
        )
        .expect("create");
        let payload_a = vec![7u8; 100];
        base.append(payload_a.as_slice()).expect("append 1");
        base.append(payload_a.as_slice()).expect("append 2");
        drop(base);

        let phases = ["write", "commit", "header"];

        for phase in phases {
            let path = dir.path().join(format!("phase-{phase}.plasmite"));
            fs::copy(&base_path, &path).expect("copy");
            let status = Command::new(std::env::current_exe().expect("test executable"))
                .arg("--exact")
                .arg("core::pool::tests::multi_writer_child")
                .arg("--nocapture")
                .env("PLASMITE_TEST_ROLE", "crash-phase")
                .env("PLASMITE_TEST_POOL", &path)
                .env("PLASMITE_TEST_PHASE", phase)
                .status()
                .expect("run crash child");
            assert_eq!(status.code(), Some(91));

            let reopened = Pool::open(&path).expect("reopen");
            let header = reopened.header_from_mmap().expect("header");
            crate::core::validate::validate_pool_state(header, &reopened.mmap).expect("validate");
            assert_eq!(header.newest_seq, if phase == "header" { 3 } else { 2 });
        }
    }

    fn simulate_append_phase(
        pool: &mut Pool,
        plan: &plan::AppendPlan,
        payload: &[u8],
        phase: &str,
    ) -> Result<(), Error> {
        let ring_offset = plan.next_header.ring_offset as usize;
        if let Some(wrap_offset) = plan.wrap_offset {
            super::write_wrap(&mut pool.mmap, ring_offset, wrap_offset)?;
        }

        let header = FrameHeader::new(FrameState::Writing, 0, plan.seq, 0, payload.len() as u32, 0);
        super::write_frame(
            &mut pool.mmap,
            ring_offset,
            plan.frame_offset,
            &header,
            payload,
        )?;
        if phase == "write" {
            return Ok(());
        }

        let mut committed = header;
        committed.state = FrameState::Committed;
        super::write_frame_header(&mut pool.mmap, ring_offset, plan.frame_offset, &committed)?;
        if phase == "commit" {
            return Ok(());
        }

        super::write_index_slot(
            &mut pool.mmap,
            plan.next_header.index_offset,
            plan.next_header.index_capacity,
            plan.seq,
            plan.frame_offset as u64,
        )?;

        super::write_pool_header(&mut pool.mmap, &plan.next_header);
        if phase == "header" {
            return Ok(());
        }
        Err(Error::new(ErrorKind::Usage).with_message("unknown crash phase"))
    }

    #[test]
    fn flush_acknowledgement_survives_forced_child_termination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let ack_path = dir.path().join("ack");
        drop(Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create"));

        let mut child = Command::new(std::env::current_exe().expect("test executable"))
            .arg("--exact")
            .arg("core::pool::tests::multi_writer_child")
            .arg("--nocapture")
            .env("PLASMITE_TEST_ROLE", "flush-ack")
            .env("PLASMITE_TEST_POOL", &path)
            .env("PLASMITE_TEST_ACK", &ack_path)
            .spawn()
            .expect("spawn flush child");

        let deadline = Instant::now() + Duration::from_secs(5);
        let acknowledged_seq = loop {
            match fs::read_to_string(&ack_path) {
                Ok(raw) => break raw.parse::<u64>().expect("ack sequence"),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    assert!(Instant::now() < deadline, "flush acknowledgement timed out");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(err) => panic!("read acknowledgement: {err}"),
            }
        };
        child.kill().expect("force terminate child");
        child.wait().expect("reap child");

        let reopened = Pool::open(&path).expect("reopen");
        assert_eq!(
            reopened
                .get(acknowledged_seq)
                .expect("acknowledged frame")
                .payload,
            b"flush-ack"
        );
    }

    #[test]
    fn flush_failure_is_returned_without_false_acknowledgement() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");

        let err = append_locked_with_flush(
            &mut pool.mmap,
            &mut pool.header,
            &pool.path,
            b"not-acknowledged",
            AppendOptions::new(1, Durability::Flush),
            |_mmap, _offset, _len, path, _message| {
                Err(Error::new(ErrorKind::Io)
                    .with_message("injected flush failure")
                    .with_source(std::io::Error::from(std::io::ErrorKind::Interrupted))
                    .with_path(path))
            },
        )
        .expect_err("flush failure must be returned");
        assert_eq!(err.kind(), ErrorKind::Io);
        assert!(err.to_string().contains("injected flush failure"));
        // The failed flush does not roll back publication. Retrying the append
        // would create another message even though the caller saw an I/O error.
        assert_eq!(
            pool.get(1).expect("published frame").payload,
            b"not-acknowledged"
        );
        drop(pool);

        let reopened = Pool::open(&path).expect("pool remains reopenable");
        let header = reopened.header_from_mmap().expect("header");
        crate::core::validate::validate_pool_state(header, &reopened.mmap).expect("valid state");
    }

    #[test]
    fn pool_incarnation_tracks_file_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("identity.plasmite");
        let mut original = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        let identity = original.incarnation().expect("identity");
        original.append(b"one").expect("append");
        assert_eq!(original.incarnation().unwrap(), identity);
        assert_eq!(Pool::open(&path).unwrap().incarnation().unwrap(), identity);
        let guard = original.into_path_guard();
        std::fs::remove_file(&path).expect("remove");
        let replacement = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("replace");
        assert_ne!(replacement.incarnation().unwrap(), identity);
        assert!(guard.check_current_path().is_err());
    }

    #[test]
    fn path_guard_keeps_original_identity_after_releasing_pool() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).unwrap();
        let guard = pool.into_path_guard();
        guard.check_current_path().unwrap();
        std::fs::rename(&path, directory.path().join("old.plasmite")).unwrap();
        assert_eq!(
            guard.check_current_path().unwrap_err().kind(),
            ErrorKind::NotFound
        );
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).unwrap();
        assert_eq!(
            guard.check_current_path().unwrap_err().kind(),
            ErrorKind::NotFound
        );
        replacement.check_current_path().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn deleted_and_replaced_paths_reject_stale_writers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut old = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        super::delete_pool_file(&path).expect("delete while handle remains open");
        assert_eq!(
            old.append(b"lost").expect_err("deleted").kind(),
            ErrorKind::NotFound
        );
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("replace");
        assert_eq!(
            old.append(b"lost").expect_err("replaced").kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            old.append_lock().err().expect("stale guard").kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            replacement.bounds().expect("replacement bounds").newest_seq,
            None
        );
        assert_eq!(old.bounds().expect("old bounds").newest_seq, None);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_writers_follow_identity_and_reject_replaced_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let link = dir.path().join("pool-link.plasmite");
        let original = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        std::os::unix::fs::symlink(&path, &link).expect("symlink");
        let mut writer = Pool::open(&link).expect("open through symlink");
        assert_eq!(writer.append(b"first").expect("append through symlink"), 1);
        super::delete_pool_file(&path).expect("delete target");
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("replace");
        assert_eq!(
            writer
                .append(b"lost")
                .expect_err("stale symlink writer")
                .kind(),
            ErrorKind::NotFound
        );
        assert_eq!(original.bounds().expect("old bounds").newest_seq, Some(1));
        assert_eq!(replacement.bounds().expect("new bounds").newest_seq, None);
    }

    #[cfg(unix)]
    #[test]
    fn path_identity_checks_preserve_lookup_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let missing_parent = dir.path().join("missing/pool.plasmite");
        let error =
            super::require_current_path(&pool.file, &missing_parent).expect_err("missing parent");
        assert_eq!(error.kind(), ErrorKind::NotFound);
        let loop_path = dir.path().join("loop.plasmite");
        std::os::unix::fs::symlink(&loop_path, &loop_path).expect("self symlink");
        assert_eq!(
            super::require_current_path(&pool.file, &loop_path)
                .expect_err("symlink loop")
                .kind(),
            ErrorKind::Io
        );
        // Existing writable descriptors keep their Unix rights after chmod.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0)).expect("chmod");
        assert_eq!(pool.append(b"retained rights").expect("open descriptor"), 1);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("restore");
    }

    #[cfg(unix)]
    #[test]
    fn path_replacement_is_checked_after_waiting_for_writer_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let original = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let mut waiter = Pool::open(&path).expect("open before writer lock");
        let guard = original.append_lock().expect("writer lock");
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            started_tx.send(()).expect("started");
            done_tx.send(waiter.append(b"lost")).expect("done");
        });
        started_rx.recv().expect("waiter started");
        assert!(matches!(
            done_rx.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        // Model an external replacement that does not participate in Plasmite's lock.
        std::fs::rename(&path, dir.path().join("old.plasmite")).expect("move old path");
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("replace");
        drop(guard);
        assert_eq!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("waiter finishes")
                .expect_err("stale path")
                .kind(),
            ErrorKind::NotFound
        );
        thread.join().expect("join");
        assert_eq!(original.bounds().expect("old bounds").newest_seq, None);
        assert_eq!(replacement.bounds().expect("new bounds").newest_seq, None);
    }

    #[test]
    fn deletion_waits_for_the_writer_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let guard = pool.append_lock().expect("writer lock");
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let delete_path = path.clone();
        let deletion = std::thread::spawn(move || {
            started_tx.send(()).expect("started");
            done_tx
                .send(super::delete_pool_file(&delete_path))
                .expect("done");
        });
        started_rx.recv().expect("deletion started");
        assert!(matches!(
            done_rx.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(path.exists());
        drop(guard);
        done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("deletion finishes")
            .expect("delete");
        deletion.join().expect("join");
        assert!(!path.exists());
    }

    #[test]
    fn bounds_empty_pool_returns_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(4096 + 1024).with_index_capacity(0))
            .expect("create");

        let bounds = pool.bounds().expect("bounds");
        assert_eq!(bounds.oldest_seq, None);
        assert_eq!(bounds.newest_seq, None);
    }

    #[test]
    fn info_metrics_empty_pool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(4096 + 1024).with_index_capacity(0))
            .expect("create");

        let info = pool.info().expect("info");
        let metrics = info.metrics.expect("metrics");
        assert_eq!(metrics.message_count, 0);
        assert_eq!(metrics.seq_span, 0);
        assert_eq!(metrics.utilization.used_bytes, 0);
        assert_eq!(metrics.utilization.free_bytes, info.ring_size);
        assert_eq!(metrics.age.oldest_time, None);
        assert_eq!(metrics.age.newest_time, None);
        assert_eq!(metrics.age.oldest_age_ms, None);
        assert_eq!(metrics.age.newest_age_ms, None);
    }

    #[test]
    fn info_metrics_non_empty_pool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(4096 + 4096).with_index_capacity(0))
            .expect("create");
        let payload = lite3::encode_message(&[], &serde_json::json!({"x": 1})).expect("payload");
        pool.append(payload.as_slice()).expect("append 1");
        pool.append(payload.as_slice()).expect("append 2");

        let info = pool.info().expect("info");
        let metrics = info.metrics.expect("metrics");
        assert_eq!(metrics.message_count, 2);
        assert_eq!(metrics.seq_span, 2);
        assert!(metrics.utilization.used_bytes > 0);
        assert!(metrics.utilization.free_bytes < info.ring_size);
        assert!(metrics.age.oldest_time.is_some());
        assert!(metrics.age.newest_time.is_some());
        assert!(metrics.age.oldest_age_ms.is_some());
        assert!(metrics.age.newest_age_ms.is_some());
    }
}
