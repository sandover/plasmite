//! Purpose: Manage pool files (create/open), mmap access, locking, and append application.
//! Exports: `Pool`, `PoolOptions`, `AppendOptions`, `Durability`, `PoolHeader`, `Bounds`,
//! `PoolInfo`, `SeqOffsetCache`.
//! Role: IO boundary for the core: owns file handles/mmap and delegates planning to `plan`.
//! Invariants: All mutations hold an exclusive append lock across processes.
//! Invariants: The plaintext layout publishes appends through a checksummed control record.
//! Invariants: Mapped lengths fit isize and validated geometry keeps offsets in the mapping.
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use libc::{EACCES, EPERM};
use memmap2::MmapMut;

use crate::core::error::{Error, ErrorKind};
use crate::core::notify;
use crate::core::text_pool;

#[cfg(windows)]
mod windows_path;

const MAGIC: [u8; 4] = *b"PLSM";
const LEGACY_POOL_MESSAGE: &str = "this is a Plasmite 1.x pool";
const LEGACY_POOL_HINT: &str = "Read it with Plasmite 1.3, or delete it and create a new pool.";

fn legacy_pool_error(path: &Path) -> Error {
    Error::new(ErrorKind::Usage)
        .with_message(LEGACY_POOL_MESSAGE)
        .with_path(path)
        .with_hint(LEGACY_POOL_HINT)
        .with_legacy_pool()
}
const DESCRIPTION_LIMIT: usize = 1024;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
macro_rules! crash_before_wake_for_tests {
    () => {
        #[cfg(test)]
        if std::env::var_os("PLASMITE_TEST_CRASH_BEFORE_WAKE").is_some() {
            std::process::exit(91);
        }
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolHeader {
    pub file_size: u64,
    pub index_offset: u64,
    pub index_capacity: u32,
    pub ring_offset: u64,
    pub ring_size: u64,
    pub head_off: u64,
    pub tail_off: u64,
    pub oldest_seq: u64,
    pub newest_seq: u64,
}

impl PoolHeader {
    // A writer can retire the whole ring before publishing its next record.
    pub(crate) fn earliest(&self) -> Option<u64> {
        if self.oldest_seq == 0 {
            self.newest_seq.checked_add(1)
        } else {
            Some(self.oldest_seq)
        }
    }

    pub(crate) fn validate(&self, actual_file_size: u64) -> Result<(), Error> {
        let matches_file = text_pool::geometry(actual_file_size).is_some_and(|expected| {
            expected.file_size == self.file_size
                && expected.index_offset == self.index_offset
                && expected.index_capacity == self.index_capacity
                && expected.ring_offset == self.ring_offset
                && expected.ring_size == self.ring_size
        });
        if !matches_file {
            return Err(
                Error::new(ErrorKind::Corrupt).with_message("invalid plaintext ring geometry")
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
                "pool size {file_size} bytes exceeds this process's {maximum}-byte mapping limit"
            ))
            .with_hint("Choose a smaller pool or use a 64-bit Plasmite build."));
    }
    Ok(())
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
    fn validate(&self) -> Result<(), Error> {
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
        for (label, len) in [("about", about.len()), ("example", example.len())] {
            if len > DESCRIPTION_LIMIT {
                return Err(Error::new(ErrorKind::Usage).with_message(format!(
                    "pool {label} uses {len} bytes and the limit is {DESCRIPTION_LIMIT} bytes"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct PoolOptions {
    pub file_size: u64,
    pub description: PoolDescription,
}

impl PoolOptions {
    pub fn new(file_size: u64) -> Self {
        Self {
            file_size,
            description: PoolDescription::default(),
        }
    }

    pub fn with_description(mut self, description: PoolDescription) -> Self {
        self.description = description;
        self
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
    /// A pool list may report a 1.x file with a warning and no retained bounds.
    pub warning: Option<String>,
}

impl PoolInfo {
    pub(crate) fn legacy_entry(path: PathBuf, error: &Error) -> Option<Self> {
        if !error.is_legacy_pool() {
            return None;
        }
        Some(Self {
            file_size: std::fs::metadata(&path).ok()?.len(),
            path,
            index_offset: 0,
            index_capacity: 0,
            index_size_bytes: 0,
            ring_offset: 0,
            ring_size: 0,
            bounds: Bounds {
                oldest_seq: None,
                newest_seq: None,
            },
            metrics: None,
            description: PoolDescription::default(),
            warning: Some(format!("Plasmite 1.x pool. {LEGACY_POOL_HINT}")),
        })
    }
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
    #[cfg(windows)]
    file_path: windows_path::FilePath,
    mmap: MmapMut,
    header: PoolHeader,
    layout: text_pool::Layout,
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

    pub(crate) fn reopen(&self) -> Result<Pool, Error> {
        Pool::open_file(&self.path, Some(&self.file))
    }
}

impl Pool {
    pub fn create(path: impl AsRef<Path>, options: PoolOptions) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        validate_mapped_size(options.file_size).map_err(|err| err.with_path(&path))?;
        let layout = text_pool::Layout::create(options.file_size)?;
        let header = text_pool::geometry(options.file_size).expect("validated geometry");
        options.description.validate()?;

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

        let create_error = |err: io::Error| {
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
        };
        // Avoid allocating a second full pool for an existing name. Only
        // persist_noclobber below decides which concurrent creator wins.
        if path.symlink_metadata().is_ok() {
            return Err(create_error(io::ErrorKind::AlreadyExists.into()));
        }
        let mut staging = tempfile::Builder::new();
        staging.prefix(".plasmite-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Match OpenOptions::create_new and respect the user's umask.
            staging.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let mut staged = staging
            .tempfile_in(path.parent().unwrap_or(Path::new(".")))
            .map_err(create_error)?;
        let file = staged.as_file_mut();

        // Write the initial padding through the file handle. A write to an
        // unallocated mapped page can instead terminate the process when the
        // file system runs out of space.
        let mut padding = io::repeat(b' ').take(options.file_size);
        let allocated = file
            .set_len(options.file_size)
            .and_then(|()| io::copy(&mut padding, file));
        if let Err(error) = allocated {
            return Err(Error::new(map_io_error_kind(&error))
                .with_message("failed to allocate pool file")
                .with_path(&path)
                .with_source(error));
        }

        let mut mmap = unsafe {
            MmapMut::map_mut(&*file).map_err(|err| {
                let kind = map_io_error_kind(&err);
                Error::new(kind)
                    .with_message("failed to mmap pool file")
                    .with_path(&path)
                    .with_source(err)
            })?
        };

        layout.initialize(&mut mmap, &options.description, 0)?;
        let file = staged
            .persist_noclobber(&path)
            .map_err(|err| create_error(err.error))?;

        let pool = Self {
            #[cfg(unix)]
            file_identity: unix_file_identity(&file, &path)?,
            #[cfg(windows)]
            file_path: windows_path::FilePath::new(&file, &path),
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
            layout,
            snapshot_lock: Mutex::new(()),
            source: None,
        };
        Ok(pool)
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
                if matches!(
                    err_kind,
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                ) {
                    let mut lead = [0; MAGIC.len()];
                    if File::open(&path)
                        .and_then(|mut file| file.read_exact(&mut lead))
                        .is_ok()
                        && lead == MAGIC
                    {
                        return legacy_pool_error(&path);
                    }
                }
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

        file.lock_shared().map_err(|err| {
            Error::new(lock_error_kind(&err))
                .with_path(&path)
                .with_source(err)
        })?;
        let snapshot = (|| {
            let mut lead = [0; MAGIC.len()];
            file.read_exact(&mut lead).map_err(|err| {
                Error::new(ErrorKind::Corrupt)
                    .with_message("cannot read pool format")
                    .with_path(&path)
                    .with_source(err)
            })?;
            if lead == MAGIC {
                return Err(legacy_pool_error(&path));
            }
            validate_mapped_size(actual_size).map_err(|err| err.with_path(&path))?;
            if actual_size > text_pool::MAX_FILE {
                text_pool::checked_geometry(actual_size).map_err(|err| err.with_path(&path))?;
            }
            let mmap = unsafe {
                MmapMut::map_mut(&file)
                    .map_err(|err| Error::new(ErrorKind::Io).with_path(&path).with_source(err))?
            };
            let layout = text_pool::Layout::open(&mmap).map_err(|err| err.with_path(&path))?;
            let header = layout.header(&mmap).map_err(|err| err.with_path(&path))?;
            header.validate(actual_size)?;
            Ok::<_, Error>((header, mmap, layout))
        })();
        let unlock = file.unlock().map_err(|err| {
            Error::new(lock_error_kind(&err))
                .with_path(&path)
                .with_source(err)
        });
        let (header, mmap, layout) = snapshot?;
        unlock?;

        Ok(Self {
            #[cfg(unix)]
            file_identity: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
            #[cfg(windows)]
            file_path: windows_path::FilePath::new(&file, &path),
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
            layout,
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
        self.layout
            .header_with_last(&self.mmap)
            .map_err(|err| err.with_path(&self.path))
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
        text_pool::read_frame(&self.mmap, header, offset, check_body)
            .map_err(|err| err.with_path(&self.path))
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
                .len(text_pool::INDEX)
                .map_mut(&self.file)
        }
        .map_err(|error| {
            Error::new(map_io_error_kind(&error))
                .with_path(&self.path)
                .with_source(error)
        })?;
        Ok(ProgressWatch {
            mmap,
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

    pub(crate) fn try_read_lock(&self) -> Option<ReadLock<'_>> {
        let snapshot = self.snapshot_lock.try_lock().ok()?;
        // The regular read handles both contention and reporting errors.
        self.file.try_lock_shared().ok()?;
        Some(ReadLock {
            file: &self.file,
            _snapshot: snapshot,
        })
    }

    /// Fail if the path no longer names this opened pool instance.
    pub fn check_current_path(&self) -> Result<(), Error> {
        #[cfg(unix)]
        {
            // The open file keeps its cached device and inode alive.
            require_path_identity(self.file_identity, &self.path)
        }
        #[cfg(windows)]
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

    /// Release the mapping and keep only the file and path for identity checks.
    pub fn into_path_guard(self) -> PoolPathGuard {
        PoolPathGuard {
            path: self.path,
            file: self.file,
        }
    }

    pub(crate) fn clone_path_guard(&self) -> Result<PoolPathGuard, Error> {
        let file = self.file.try_clone().map_err(|err| {
            Error::new(map_io_error_kind(&err))
                .with_path(&self.path)
                .with_source(err)
        })?;
        Ok(PoolPathGuard {
            path: self.path.clone(),
            file,
        })
    }

    pub fn bounds(&self) -> Result<Bounds, Error> {
        let header = self.header_from_mmap()?;
        Ok(bounds_from_header(header))
    }

    pub fn set_description(&mut self, description: PoolDescription) -> Result<(), Error> {
        description.validate()?;
        let _lock = self.append_lock()?;
        self.layout
            .header(&self.mmap)
            .map_err(|err| err.with_path(&self.path))?;
        let (offset, len) = text_pool::write_description(&mut self.mmap, &description)?;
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
            let description =
                text_pool::description(&self.mmap).map_err(|err| err.with_path(&self.path))?;
            (header, description)
        };
        let bounds = bounds_from_header(header);
        Ok(PoolInfo {
            path: self.path.clone(),
            file_size: header.file_size,
            index_offset: header.index_offset,
            index_capacity: header.index_capacity,
            index_size_bytes: header.index_capacity as u64 * text_pool::ENTRY as u64,
            ring_offset: header.ring_offset,
            ring_size: header.ring_size,
            bounds,
            metrics: Some(self.metrics_from_header(header, bounds)),
            description,
            warning: None,
        })
    }

    pub fn get(&self, seq: u64) -> Result<crate::core::cursor::FrameRef, Error> {
        self.snapshot(seq, None)
    }

    fn get_via_index(
        &self,
        header: PoolHeader,
        seq: u64,
        last: Option<usize>,
        check_body: bool,
    ) -> Option<(usize, crate::core::cursor::FrameView<'_>)> {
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
                crate::core::cursor::ReadResult::Message { frame, next_off } => (frame, next_off),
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
        None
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
        self.snapshot(seq, Some(cache))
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
                        || frame.seq
                            != if last_seq == 0 {
                                header.oldest_seq
                            } else {
                                last_seq + 1
                            }
                    {
                        return Err(self.malformed_frame_error(offset));
                    }
                    if let Some(cache) = cache.as_deref_mut() {
                        cache.insert(frame.seq, offset);
                    }
                    if matches(&frame) {
                        if let crate::core::cursor::ReadResult::Message { frame, .. } =
                            self.read_frame_locked(header, offset, true)?
                        {
                            return Ok(Some((offset, frame)));
                        }
                        return Err(self.malformed_frame_error(offset));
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
                crate::core::cursor::ReadResult::TooLarge => unreachable!("unlimited read"),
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

    /// Append a checked message with caller-provided storage options.
    #[doc(hidden)]
    pub fn append_view_with_options(
        &mut self,
        view: &crate::view::MessageView,
        options: AppendOptions,
    ) -> Result<u64, Error> {
        view.validate_feed_tags()?;
        if let Some(body) = view.text_body() {
            return self.append_stored(body, options);
        }
        self.append_stored(&view.encode_text_body()?, options)
    }

    pub(crate) fn append_text_records(
        &mut self,
        messages: &[(&[u8], u64)],
        durability: Durability,
    ) -> Result<u64, Error> {
        Ok(self
            .append_text_records_inner(messages, durability, false)?
            .expect("unbounded append always publishes or returns an error"))
    }

    pub(crate) fn try_append_stored(
        &mut self,
        body: &[u8],
        time: u64,
    ) -> Result<Option<u64>, Error> {
        if body.len() > text_pool::MAX_INLINE_RECORD_BYTES {
            return Ok(None);
        }
        self.append_text_records_inner(&[(body, time)], Durability::Fast, true)
    }

    fn append_text_records_inner(
        &mut self,
        messages: &[(&[u8], u64)],
        durability: Durability,
        bounded: bool,
    ) -> Result<Option<u64>, Error> {
        let layout = &self.layout;
        let lock = if bounded {
            match self.file.try_lock() {
                Ok(()) => AppendOperationLock { file: &self.file },
                Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
                Err(std::fs::TryLockError::Error(err)) => {
                    return Err(Error::new(lock_error_kind(&err))
                        .with_path(&self.path)
                        .with_source(err));
                }
            }
        } else {
            lock_for_append_borrowed(&self.file, &self.path)?
        };
        #[cfg(unix)]
        require_path_identity(self.file_identity, &self.path)?;
        #[cfg(windows)]
        self.file_path.check(&self.file, &self.path)?;
        #[cfg(windows)]
        let previous = layout.header(&self.mmap)?.newest_seq;
        let header = match messages {
            [(payload, time)] => layout.append(&mut self.mmap, payload, *time, bounded),
            _ => layout.append_many(&mut self.mmap, messages).map(Some),
        }
        .map_err(|err| err.with_path(&self.path))?;
        let Some(header) = header else {
            return Ok(None);
        };
        self.header = header;
        if durability == Durability::Flush {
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
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        crash_before_wake_for_tests!();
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
        Ok(Some(self.header.newest_seq))
    }

    pub(crate) fn append_stored(
        &mut self,
        payload: &[u8],
        options: AppendOptions,
    ) -> Result<u64, Error> {
        self.append_text_records(&[(payload, options.timestamp_ns)], options.durability)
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
        frame.into_view().ok().map(|view| view.time)
    }
}

#[cfg_attr(target_os = "macos", derive(Debug))]
pub(crate) struct ProgressWatch {
    mmap: MmapMut,
    #[cfg(windows)]
    identity: String,
}

impl ProgressWatch {
    pub(crate) fn generation(&self) -> u64 {
        text_pool::hint_generation(&self.mmap)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn wait(
        &self,
        expected: u64,
        timeout: std::time::Duration,
        cancel: Option<&notify::CancelSignal>,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        let expected = text_pool::hint_bits(expected).to_ne_bytes();
        let word = u32::from_ne_bytes(expected[4..].try_into().expect("four hint bytes"));
        notify::linux::wait_word(text_pool::hint_futex(&self.mmap), word, timeout, cancel)
    }

    #[cfg(windows)]
    pub(crate) fn wait(
        &self,
        sequence: u64,
        expected: u64,
        timeout: std::time::Duration,
        cancel: Option<&notify::CancelSignal>,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        notify::windows::wait_for_event(&self.identity, sequence, timeout, cancel, || {
            text_pool::hint_word(&self.mmap).load(Ordering::Acquire)
                == text_pool::hint_bits(expected)
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn wake(&self) {
        notify::wake_sequence(text_pool::hint_word(&self.mmap));
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn wait(
        &self,
        expected: u64,
        timeout: std::time::Duration,
    ) -> Result<notify::WaitOutcome, notify::NotifyError> {
        notify::wait_address(
            text_pool::hint_word(&self.mmap),
            text_pool::hint_bits(expected),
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
    require_windows_path(file, path, None)
}

#[cfg(windows)]
fn require_windows_path(
    file: &File,
    path: &Path,
    expected: Option<(u32, u32, u32)>,
) -> Result<(), Error> {
    let current = File::open(path).map_err(|err| {
        Error::new(map_io_error_kind(&err))
            .with_path(path)
            .with_source(err)
    })?;
    if let Some(expected) = expected {
        let actual = windows_file_identity(&current)
            .map_err(|err| Error::new(ErrorKind::Io).with_path(path).with_source(err))?;
        require_identity_matches(expected == actual, path)
    } else {
        require_same_file(file, &current, path)
    }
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
fn ntfs_file_identity(file: &File) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;

    // NTFS keeps the ID stable while the file exists. FAT can change it on rename.
    const NTFS: [u16; 5] = [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0];
    let mut name = [0; NTFS.len()];
    // SAFETY: The name buffer has the supplied capacity. All other outputs are optional.
    let found = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if found != 0 && name == NTFS {
        windows_file_identity(file).ok()
    } else {
        None
    }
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
mod tests {
    use super::{AppendOptions, Durability, Pool, PoolOptions, SeqOffsetCache, text_pool};
    use crate::api::internal::LocalPoolTransport;
    use crate::core::error::{Error, ErrorKind};
    use crate::view::MessageView;
    use serde_json::json;
    use std::fs;
    use std::fs::OpenOptions;
    use std::io::{Seek, SeekFrom, Write};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    fn append_json(pool: &mut Pool, data: &serde_json::Value) -> Result<u64, Error> {
        let message = MessageView::encode(data, &[])?;
        pool.append_view_with_options(&message, AppendOptions::default())
    }

    fn append_value(
        pool: &mut Pool,
        value: impl serde::Serialize,
        options: AppendOptions,
    ) -> Result<u64, Error> {
        let body = serde_json::to_vec(
            &serde_json::json!({"meta": {"tags": []}, "data": {"value": value}}),
        )
        .expect("fixture body");
        pool.append_stored(&body, options)
    }

    fn frame_value(frame: &crate::core::cursor::FrameRef) -> serde_json::Value {
        let json = crate::api::message_json_from_frame(frame).expect("message JSON");
        serde_json::from_slice::<serde_json::Value>(&json).expect("message")["data"]["value"]
            .clone()
    }

    #[test]
    fn legacy_empty_tag_is_readable_but_cannot_be_appended() {
        let dir = tempfile::tempdir().unwrap();
        let mut pool =
            Pool::create(dir.path().join("destination"), PoolOptions::new(65536)).unwrap();
        let legacy = MessageView::from_text_body(
            br#"{"meta":{"tags":[""]},"data":{}}"#.to_vec(),
            1,
            1,
            crate::core::cursor::CANONICAL_TEXT,
        )
        .unwrap();
        assert_eq!(legacy.tags().unwrap(), [""]);
        let err = pool
            .append_view_with_options(&legacy, AppendOptions::default())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert_eq!(pool.bounds().unwrap().newest_seq, None);
    }

    #[test]
    fn bounded_append_declines_a_held_file_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("busy.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        let body = br#"{"meta":{"tags":[]},"data":{"value":"first"}}"#;
        let before = fs::read(&path).unwrap();
        let guard = pool.append_lock().unwrap();
        let (done, finished) = std::sync::mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| done.send(pool.try_append_prepared_text(body)).unwrap());
            let attempt = finished.recv_timeout(Duration::from_secs(3));
            drop(guard);
            assert_eq!(
                attempt.expect("bounded append must not wait").unwrap(),
                None
            );
        });
        assert_eq!(fs::read(&path).unwrap(), before);
        let receipt = pool.try_append_prepared_text(body).unwrap().unwrap();
        let frame = pool.get(receipt.seq).unwrap();
        assert_eq!((receipt.seq, receipt.time), (1, frame.time));
        assert_eq!(frame_value(&frame), json!("first"));
    }

    #[test]
    fn bounded_append_declines_expensive_retirement_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("retire.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(48 * 1024)).unwrap();
        let body = |size| {
            serde_json::to_vec(&json!({"meta":{"tags":[]},"data":{"value":"x".repeat(size)}}))
                .unwrap()
        };
        let large = body(20 * 1024);
        let small = body(12 * 1024);
        assert_eq!(pool.try_append_prepared_text(&large).unwrap(), None);
        assert_eq!(
            pool.append_prepared_text(&large, Durability::Fast)
                .unwrap()
                .seq,
            1
        );
        let before = fs::read(&path).unwrap();
        let header = pool.header();
        assert_eq!(pool.try_append_prepared_text(&small).unwrap(), None);
        assert_eq!(pool.header(), header);
        assert_eq!(fs::read(&path).unwrap(), before);
        let receipt = pool.append_prepared_text(&small, Durability::Fast).unwrap();
        assert_eq!(receipt.seq, 2);
        assert_eq!(pool.bounds().unwrap().oldest_seq, Some(2));
    }

    #[test]
    fn bounded_append_wraps_and_retires_small_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wrap.plasmite");
        let mut pool = Pool::create(path, PoolOptions::new(32768)).unwrap();
        let body = br#"{"meta":{"tags":[]},"data":{"value":"small"}}"#;
        let capacity = pool.header().ring_size / text_pool::MIN_RECORD as u64;
        for seq in 1..=capacity * 2 {
            assert_eq!(
                pool.try_append_prepared_text(body).unwrap().unwrap().seq,
                seq
            );
        }
        let bounds = pool.bounds().unwrap();
        assert!(bounds.oldest_seq.unwrap() > 1);
        assert_eq!(bounds.newest_seq, Some(capacity * 2));
        let wider =
            serde_json::to_vec(&json!({"meta":{"tags":[]},"data":{"value":"x".repeat(4 * 1024)}}))
                .unwrap();
        assert_eq!(pool.try_append_prepared_text(&wider).unwrap(), None);
        assert_eq!(pool.bounds().unwrap().oldest_seq, bounds.oldest_seq);
        assert_eq!(pool.bounds().unwrap().newest_seq, bounds.newest_seq);
    }

    #[test]
    fn description_limits_count_encoded_utf8_bytes() {
        let mut description = super::PoolDescription {
            about: Some("é".repeat(512)),
            example: Some(serde_json::json!({"v": "x".repeat(1016)})),
        };
        description.validate().unwrap();
        description.about.as_mut().unwrap().push('x');
        assert_eq!(
            description.validate().unwrap_err().message(),
            Some("pool about uses 1025 bytes and the limit is 1024 bytes")
        );
        description.about = None;
        description.example = Some(serde_json::json!({"v": "x".repeat(1017)}));
        assert_eq!(
            description.validate().unwrap_err().message(),
            Some("pool example uses 1025 bytes and the limit is 1024 bytes")
        );
    }

    #[test]
    fn oversized_creation_has_no_filesystem_side_effects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let parent = dir.path().join("not-created");
        let path = parent.join("pool.plasmite");
        let maximum = isize::MAX as u64;
        let requested = maximum + 1;
        let err = Pool::create(&path, PoolOptions::new(requested))
            .err()
            .expect("oversized pool must fail");
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert_eq!(err.path(), Some(path.as_path()));
        assert_eq!(
            err.message(),
            Some(format!(
                "pool size {requested} bytes exceeds this process's {maximum}-byte mapping limit"
            ).as_str()),
        );
        assert!(!parent.exists());
    }

    #[test]
    fn plaintext_geometry_rejects_invalid_ring_extent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("pool");
        let mut invalid = pool.header();
        invalid.ring_size = u64::MAX;
        assert_eq!(
            invalid.validate(invalid.file_size).unwrap_err().kind(),
            ErrorKind::Corrupt,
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
        append_value(&mut pool, "preserve-me", AppendOptions::default()).expect("append");
        drop(pool);

        let err = match Pool::create(&path, PoolOptions::new(2 * 1024 * 1024)) {
            Ok(_) => panic!("existing pool must not be replaced"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert!(err.hint().is_some());

        let reopened = Pool::open(&path).expect("reopen original pool");
        assert_eq!(
            frame_value(&reopened.get(1).expect("original message")),
            "preserve-me"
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
    fn mismatched_file_size_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        drop(Pool::create(&path, PoolOptions::new(1024 * 1024)).unwrap());
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(512 * 1024)
            .unwrap();

        match Pool::open(&path) {
            Ok(_) => panic!("opened a pool with a truncated file"),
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

    #[test]
    fn append_succeeds_when_notify_unavailable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let message = MessageView::encode(&json!({"x": 1}), &[]).expect("message");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");

        crate::core::notify::force_unavailable_for_tests(true);
        let result = pool.append_view_with_options(&message, AppendOptions::default());
        crate::core::notify::force_unavailable_for_tests(false);

        assert!(result.is_ok());
    }

    #[test]
    fn bounds_and_get_scan_by_seq() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");

        for value in 1..=3 {
            append_json(&mut pool, &json!({"x": value})).expect("append");
        }

        let bounds = pool.bounds().expect("bounds");
        assert_eq!(bounds.oldest_seq, Some(1));
        assert_eq!(bounds.newest_seq, Some(3));

        let frame = pool.get(2).expect("get");
        let value: serde_json::Value = serde_json::from_slice(&frame.payload).expect("parse");
        assert_eq!(value["data"]["x"], 2);

        let err = pool.get(4).expect_err("missing");
        assert_eq!(err.kind(), ErrorKind::NotFound);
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
        append_value(
            &mut writer,
            "published before wait",
            AppendOptions::default(),
        )
        .unwrap();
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
        use crate::api::{Read, ReadStatus, select_view};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quiet-crash.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        if !crate::core::notify::shared_address_available() {
            return;
        }
        let mut reader = pool.follow_view(Read::new()).unwrap();
        thread::scope(|scope| {
            let crash = scope.spawn(|| {
                // Give the reader time to park before the child commits.
                thread::sleep(Duration::from_millis(20));
                Command::new(std::env::current_exe().unwrap())
                    .args(["core::pool::tests::crash_before_wake_child", "--exact"])
                    .env("PLASMITE_TEST_CRASH_BEFORE_WAKE", &path)
                    .status()
                    .unwrap()
            });
            match reader
                .poll_selected(Duration::from_secs(3), select_view)
                .unwrap()
            {
                ReadStatus::Message(frame) => assert_eq!(frame.seq, 1),
                _ => panic!("reader failed to discover a committed message"),
            }
            assert_eq!(crash.join().unwrap().code(), Some(91));
        });
        assert!(matches!(
            reader.poll_selected(Duration::ZERO, select_view).unwrap(),
            ReadStatus::Waiting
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
            assert_eq!(append_json(&mut writer, &json!({"n": seq})).unwrap(), seq);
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
            assert_eq!(
                append_json(&mut writer, &json!({"n": seq})).expect("publish"),
                seq
            );
        }
        if !wait_for("received") {
            let _ = child.kill();
            panic!("reader missed published messages");
        }
        fs::write(path.with_extension("cancel"), b"cancel").expect("cancel");
        assert!(child.wait().expect("reader exit").success());
    }

    #[test]
    fn get_with_cache_hits() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");

        for value in 1..=3 {
            append_json(&mut pool, &json!({"x": value})).expect("append");
        }

        let mut cache = SeqOffsetCache::new(8);
        let frame = pool.get_with_cache(2, &mut cache).expect("get");
        assert_eq!(frame.seq, 2);
        assert!(cache.get(2).is_some());

        let cached = pool.get_with_cache(2, &mut cache).expect("cached get");
        assert_eq!(cached.seq, 2);
    }

    #[test]
    fn get_with_cache_ignores_out_of_bounds_caller_offset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        append_value(&mut pool, "original", AppendOptions::default()).expect("append");
        let mut cache = SeqOffsetCache::new(4);
        cache.insert(1, usize::MAX);
        let frame = pool.get_with_cache(1, &mut cache).expect("fallback");
        assert_eq!(frame.seq, 1);
        assert_eq!(frame_value(&frame), "original");
    }

    #[test]
    fn public_append_guard_is_not_downgraded_by_same_pool_reads() {
        use std::sync::{Arc, mpsc};
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        append_value(&mut pool, "first", AppendOptions::default()).expect("append");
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
                .send(append_value(
                    &mut writer,
                    "second",
                    AppendOptions::default(),
                ))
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
            frame_value(
                &read_rx
                    .recv_timeout(Duration::from_secs(2))
                    .expect("read completed")
                    .expect("read")
            ),
            "first"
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
        append_value(&mut pool, "first", AppendOptions::default()).expect("append");
        let guard = pool.append_lock().expect("guard");
        let first_bytes: [u8; 4] = pool.mmap[..4].try_into().unwrap();
        pool.mmap[..4].copy_from_slice(b"NOPE");
        let (tx, rx) = mpsc::channel();
        let opener = thread::spawn(move || tx.send(Pool::open(&path)).expect("send open"));
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        pool.mmap[..4].copy_from_slice(&first_bytes);
        drop(guard);
        let opened = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("open completed")
            .expect("open");
        assert_eq!(frame_value(&opened.get(1).expect("get")), "first");
        opener.join().expect("opener");
    }

    #[test]
    fn public_append_guard_rejects_a_replaced_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        pool.check_current_path().expect("original path");
        std::fs::rename(&path, dir.path().join("old.plasmite")).expect("rename");
        let _replacement = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("replacement");
        assert!(
            matches!(pool.check_current_path(), Err(error) if error.kind() == ErrorKind::NotFound)
        );
        assert!(matches!(pool.append_lock(), Err(error) if error.kind() == ErrorKind::NotFound));
        let body = br#"{"meta":{"tags":[]},"data":{}}"#;
        assert!(
            matches!(pool.try_append_prepared_text(body), Err(error) if error.kind() == ErrorKind::NotFound)
        );
    }

    #[test]
    fn returned_frames_keep_their_payload_after_overwrite_and_pool_drop() {
        use crate::core::cursor::{Cursor, CursorResult};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut writer = Pool::create(&path, PoolOptions::new(32768)).expect("create");
        append_value(&mut writer, "original", AppendOptions::default()).expect("append first");
        let reader = Pool::open(&path).expect("open reader");
        let frame = reader.get(1).expect("get");
        let cached = reader
            .get_with_cache(1, &mut SeqOffsetCache::new(4))
            .expect("cached get");
        let cursor_frame = match Cursor::new().next(&reader).expect("cursor") {
            CursorResult::Message(frame) => frame,
            other => panic!("expected first frame, got {other:?}"),
        };
        for _ in 0..128 {
            append_value(&mut writer, "replaced", AppendOptions::default()).unwrap();
        }
        assert!(writer.bounds().unwrap().oldest_seq.unwrap() > 1);
        drop(reader);
        drop(writer);
        for snapshot in [frame, cached, cursor_frame] {
            assert_eq!(snapshot.seq, 1);
            assert_eq!(frame_value(&snapshot), "original");
        }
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
                    let written =
                        append_value(&mut pool, seq, AppendOptions::new(seq, Durability::Fast))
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
                let message = MessageView::encode(&json!({"x": 1}), &[]).expect("message");
                for _ in 0..count {
                    pool.append_view_with_options(&message, AppendOptions::default())
                        .expect("append");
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
                let seq = append_value(
                    &mut pool,
                    "flush-ack",
                    AppendOptions::new(1, Durability::Flush),
                )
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
            _ => panic!("unknown role"),
        }
    }

    #[test]
    fn owned_snapshots_remain_coherent_with_an_independent_writer_process() {
        use crate::core::cursor::{Cursor, CursorResult};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let mut initial = Pool::create(&path, PoolOptions::new(32768)).expect("create");
        append_value(&mut initial, 1, AppendOptions::new(1, Durability::Fast)).expect("first");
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
                    let payload_seq = frame_value(&frame).as_u64().expect("payload");
                    assert_eq!(frame.seq, payload_seq);
                    assert_eq!(frame.time, payload_seq);
                }
                CursorResult::WouldBlock => thread::yield_now(),
                CursorResult::FellBehind => {}
            }
        }
        let latest = reader.get(1001).expect("final snapshot");
        assert_eq!(frame_value(&latest), 1001);
        assert_eq!(retained_snapshot.seq, 1);
        assert_eq!(frame_value(&retained_snapshot), 1);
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
        let (header, last) = pool.header_with_last_locked().expect("header");
        text_pool::validate_records(header, last, &pool.mmap).expect("validate");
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
            frame_value(&reopened.get(acknowledged_seq).expect("acknowledged frame")),
            "flush-ack"
        );
    }

    #[test]
    fn pool_incarnation_tracks_file_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("identity.plasmite");
        let mut original = Pool::create(&path, PoolOptions::new(64 * 1024)).expect("create");
        let identity = original.incarnation().expect("identity");
        append_value(&mut original, "one", AppendOptions::default()).expect("append");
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
            append_value(&mut old, "lost", AppendOptions::default())
                .expect_err("deleted")
                .kind(),
            ErrorKind::NotFound
        );
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("replace");
        assert_eq!(
            old.try_append_prepared_text(br#"{"meta":{"tags":[]},"data":{}}"#)
                .expect_err("bounded append must reject a stale writer")
                .kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            append_value(&mut old, "lost", AppendOptions::default())
                .expect_err("replaced")
                .kind(),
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
        assert_eq!(
            append_value(&mut writer, "first", AppendOptions::default())
                .expect("append through symlink"),
            1
        );
        super::delete_pool_file(&path).expect("delete target");
        let replacement = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("replace");
        assert_eq!(
            append_value(&mut writer, "lost", AppendOptions::default())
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
        assert_eq!(
            append_value(&mut pool, "retained rights", AppendOptions::default())
                .expect("open descriptor"),
            1
        );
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
            done_tx
                .send(append_value(&mut waiter, "lost", AppendOptions::default()))
                .expect("done");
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
        let pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");

        let bounds = pool.bounds().expect("bounds");
        assert_eq!(bounds.oldest_seq, None);
        assert_eq!(bounds.newest_seq, None);
    }

    #[test]
    fn info_metrics_empty_pool() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");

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
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).expect("create");
        let message = MessageView::encode(&json!({"x": 1}), &[]).expect("message");
        pool.append_view_with_options(&message, AppendOptions::default())
            .expect("append 1");
        pool.append_view_with_options(&message, AppendOptions::default())
            .expect("append 2");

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
