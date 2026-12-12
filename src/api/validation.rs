//! Purpose: Provide a stable, serializable validation report model.
//! Exports: `ValidationReport`, `ValidationStatus`, `ValidationIssue`.
//! Role: Shared contract for CLI diagnostics, API users, and future servers.
//! Invariants: Reports are additive-only in v0; no heavy payloads are embedded.
//! Invariants: Snapshot paths are optional and only provided on request.

use crate::core::pool::PoolHeader;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ValidationStatus {
    Ok,
    Corrupt,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationIssue {
    pub code: String,
    pub message: String,
    pub seq: Option<u64>,
    pub offset: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationReport {
    pub pool_ref: Option<String>,
    pub path: PathBuf,
    pub status: ValidationStatus,
    pub last_good_seq: Option<u64>,
    pub issues: Vec<ValidationIssue>,
    pub issue_count: usize,
    pub remediation_hints: Vec<String>,
    pub snapshot_path: Option<PathBuf>,
}

/// Facts captured while validation holds the pool's shared lock.
/// The report layout and its machine representation remain unchanged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationObservation {
    pub report: ValidationReport,
    /// Retained bounds/count, available only after a successful validation scan.
    pub messages: Option<ValidationMessageStats>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ValidationMessageStats {
    pub count: u64,
    pub oldest_seq: Option<u64>,
    pub newest_seq: Option<u64>,
}

impl ValidationReport {
    pub fn ok(path: PathBuf) -> Self {
        Self {
            pool_ref: None,
            path,
            status: ValidationStatus::Ok,
            last_good_seq: None,
            issues: Vec::new(),
            issue_count: 0,
            remediation_hints: Vec::new(),
            snapshot_path: None,
        }
    }

    pub fn corrupt(path: PathBuf, issue: ValidationIssue, last_good_seq: Option<u64>) -> Self {
        let remediation_hints = vec![
            "Pool appears corrupt. Consider recreating it or running diagnostics.".to_string(),
        ];
        Self {
            pool_ref: None,
            path,
            status: ValidationStatus::Corrupt,
            last_good_seq,
            issues: vec![issue],
            issue_count: 1,
            remediation_hints,
            snapshot_path: None,
        }
    }

    pub fn with_pool_ref(mut self, pool_ref: impl Into<String>) -> Self {
        self.pool_ref = Some(pool_ref.into());
        self
    }

    pub fn with_snapshot(mut self, path: impl Into<PathBuf>) -> Self {
        self.snapshot_path = Some(path.into());
        self
    }

    pub fn set_issues(mut self, issues: Vec<ValidationIssue>) -> Self {
        self.issue_count = issues.len();
        self.issues = issues;
        self.status = if self.issue_count == 0 {
            ValidationStatus::Ok
        } else {
            ValidationStatus::Corrupt
        };
        self
    }

    fn set_last_good(mut self, seq: Option<u64>) -> Self {
        self.last_good_seq = seq;
        self
    }
}

pub(crate) fn validate_pool_state_report(
    header: PoolHeader,
    last: Option<usize>,
    mmap: &[u8],
    path: &Path,
) -> ValidationReport {
    if let Err(error) = crate::core::text_pool::description(mmap) {
        return ValidationReport::corrupt(
            path.to_path_buf(),
            issue(
                "corrupt",
                error
                    .message()
                    .unwrap_or("invalid plaintext pool description"),
                None,
                None,
            ),
            None,
        );
    }
    match crate::core::text_pool::validate_records(header, last, mmap) {
        Ok(last_good_seq) => ValidationReport::ok(path.to_path_buf()).set_last_good(last_good_seq),
        Err(err) => ValidationReport::corrupt(
            path.to_path_buf(),
            issue(
                "corrupt",
                err.message().unwrap_or("pool state is invalid"),
                err.seq(),
                err.offset(),
            ),
            err.seq(),
        ),
    }
}

fn issue(code: &str, message: &str, seq: Option<u64>, offset: Option<u64>) -> ValidationIssue {
    ValidationIssue {
        code: code.to_string(),
        message: message.to_string(),
        seq,
        offset,
    }
}

#[cfg(test)]
mod tests {
    use super::{ValidationStatus, validate_pool_state_report};
    use crate::api::Feed;
    use crate::core::pool::{Pool, PoolOptions};

    #[test]
    fn validation_report_ok_for_empty_pool() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("empty.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let (header, last) = pool.header_with_last_locked().expect("header");

        let report = validate_pool_state_report(header, last, pool.mmap(), &path);
        assert_eq!(report.status, ValidationStatus::Ok);
        assert_eq!(report.issue_count, 0);
        assert!(report.issues.is_empty());
        assert_eq!(report.last_good_seq, None);
        assert_eq!(report.path, path);
    }

    #[test]
    fn validation_report_marks_corrupt_header() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("corrupt.plasmite");
        let pool = Pool::create(&path, PoolOptions::new(1024 * 1024)).expect("create");
        let (mut header, last) = pool.header_with_last_locked().expect("header");
        header.ring_size = 0;

        let report = validate_pool_state_report(header, last, pool.mmap(), &path);
        assert_eq!(report.status, ValidationStatus::Corrupt);
        assert_eq!(report.issue_count, 1);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.last_good_seq, None);
        assert_eq!(report.path, path);
    }

    #[test]
    fn validation_report_locates_damage_after_a_good_record() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("damaged.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        for text in ["first message", "second message"] {
            pool.feed(&serde_json::json!({"text": text}), Feed::default())
                .unwrap();
        }
        let (header, last) = pool.header_with_last_locked().unwrap();
        let mut bytes = pool.mmap().to_vec();
        let marker = b"second message";
        let body_offset = bytes
            .windows(marker.len())
            .position(|part| part == marker)
            .unwrap();
        bytes[body_offset] ^= 1;

        let report = validate_pool_state_report(header, last, &bytes, &path);
        assert_eq!(report.status, ValidationStatus::Corrupt);
        assert_eq!(report.last_good_seq, Some(1));
        assert!(report.issues[0].message.contains("checksum"));
        let spans = pool.ring_layout(2).unwrap().frames.unwrap();
        assert_eq!(report.issues[0].offset, Some(spans[1].offset));
    }

    #[test]
    fn validation_report_rejects_wrong_head_offset() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("head.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(32768)).unwrap();
        pool.feed(&serde_json::json!({}), Feed::default()).unwrap();
        let (mut header, last) = pool.header_with_last_locked().unwrap();
        header.head_off = 0;
        let report = validate_pool_state_report(header, last, pool.mmap(), &path);
        assert_eq!(report.status, ValidationStatus::Corrupt);
        assert!(
            report.issues[0]
                .message
                .contains("head does not follow newest record")
        );
    }

    #[test]
    fn damaged_checkpoint_keeps_retained_messages_readable() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("checkpoint.plasmite");
        let mut pool = Pool::create(&path, PoolOptions::new(65536)).unwrap();
        for n in 1..=40 {
            pool.feed(&serde_json::json!({"n": n}), Feed::default())
                .unwrap();
        }
        let (header, last) = pool.header_with_last_locked().unwrap();
        drop(pool);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[header.index_offset as usize..header.ring_offset as usize].fill(b'!');
        std::fs::write(&path, bytes).unwrap();

        let pool = Pool::open(&path).unwrap();
        let report = validate_pool_state_report(header, last, pool.mmap(), &path);
        assert_eq!(report.status, ValidationStatus::Ok);
        assert_eq!(report.last_good_seq, Some(40));
        assert_eq!(pool.get(32).unwrap().seq, 32);
    }
}
