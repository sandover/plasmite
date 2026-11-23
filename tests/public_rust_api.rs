use plasmite::{Client, ErrorKind, OpenOptions, open_pool};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

#[derive(Deserialize, Eq, PartialEq, Debug)]
struct Greeting<'a> {
    hello: &'a str,
}

#[test]
fn one_handle_follows_feeds_and_verifies_native_time() {
    let directory = tempfile::tempdir().unwrap();
    let client = Client::new().with_pool_dir(directory.path());
    let pool = OpenOptions::new()
        .create(true)
        .source("hello-agent")
        .open_with(&client, "events")
        .unwrap();
    let mut reader = pool.reader().tags(["greeting"]).follow().unwrap();
    assert!(reader.recv_timeout(Duration::ZERO).unwrap().is_none());

    let receipt = pool
        .writer()
        .tags(["greeting"])
        .feed(&json!({"hello": "world"}))
        .unwrap()
        .unwrap();
    let message = reader.recv().unwrap();
    assert_eq!(message.seq(), 1);
    assert_eq!(message.time(), receipt.time());
    assert!(message.time() > UNIX_EPOCH);
    assert_eq!(message.source(), Some("hello-agent"));
    assert_eq!(message.sender(), None);
    assert_eq!(message.tags(), ["greeting"]);
    assert_eq!(
        message.data::<Greeting>().unwrap(),
        Greeting { hello: "world" }
    );

    let mut finite = pool.reader().since(message.seq()).fetch().unwrap();
    drop(pool);
    assert_eq!(
        finite.next().unwrap().unwrap().to_binary().unwrap(),
        message.to_binary().unwrap()
    );
    assert!(finite.next().is_none());
}

#[test]
fn idle_reader_yields_to_another_thread_using_the_same_public_handle() {
    let directory = tempfile::tempdir().unwrap();
    let name = directory.path().join("events.plasmite");
    let shared = Arc::new(
        OpenOptions::new()
            .create(true)
            .open(name.as_path())
            .unwrap(),
    );
    let mut reader = shared.follow().unwrap();
    std::thread::scope(|scope| {
        let writing = Arc::clone(&shared);
        let written = scope.spawn(move || writing.feed_json(br#"{"value":21}"#).unwrap().unwrap());
        let read = reader
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        let receipt = written.join().unwrap();
        assert_eq!(read.seq(), receipt.seq());
        assert_eq!(read.time(), receipt.time());
    });
}

#[cfg(unix)]
#[test]
fn old_pool_and_reader_do_not_switch_to_a_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("events.plasmite");
    let original = OpenOptions::new()
        .create(true)
        .open(path.as_path())
        .unwrap();
    let mut idle = original.follow().unwrap();
    std::fs::rename(&path, directory.path().join("old.plasmite")).unwrap();
    let replacement = OpenOptions::new()
        .create(true)
        .open(path.as_path())
        .unwrap();
    replacement.feed(&json!({"foreign": true})).unwrap();

    let failure = match original.follow() {
        Ok(_) => panic!("old handle opened a reader on a replacement"),
        Err(error) => error,
    };
    assert_eq!(failure.kind(), ErrorKind::NotFound);
    assert_eq!(
        idle.recv_timeout(Duration::ZERO).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn udp_open_checks_options_without_looking_up_pool() {
    let uri = "udp://127.0.0.1:9701/uncreated";
    let pool = open_pool(uri).unwrap();
    assert_eq!(pool.info().unwrap_err().kind(), ErrorKind::Usage);
    let failure = match OpenOptions::new().create(true).open(uri) {
        Ok(_) => panic!("UDP open accepted create"),
        Err(error) => error,
    };
    assert_eq!(failure.kind(), ErrorKind::Usage);
}
