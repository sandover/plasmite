#![no_main]

use libfuzzer_sys::fuzz_target;
use plasmite::api::{Pool, Read};
use std::sync::LazyLock;

static DIRECTORY: LazyLock<tempfile::TempDir> =
    LazyLock::new(|| tempfile::tempdir().expect("create a disposable pool directory"));

fuzz_target!(|bytes: &[u8]| {
    let path = DIRECTORY.path().join("fuzz.plasmite");
    std::fs::write(&path, bytes).expect("write the corpus file");
    let Ok(pool) = Pool::open(&path) else {
        return;
    };
    let Ok(mut reader) = pool.fetch(Read::new()) else {
        return;
    };
    let mut previous = 0;
    while let Ok(Some(message)) = reader.next_message() {
        assert!(message.seq > previous);
        previous = message.seq;
        let _ = message.to_json();
    }
});
