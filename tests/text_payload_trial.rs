use plasmite::api::{Feed, Pool, PoolOptions, Read, Since};
use serde_json::json;

#[test]
fn text_payloads_survive_reopen_and_forward_through_the_shared_message_api() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("text.plasmite");
    let mut pool = Pool::create(&path, PoolOptions::new(1 << 20).with_text_payloads()).unwrap();
    let data = json!({"sensor":"kitchen","text":"雪","n":i64::MAX});
    let feed = Feed::default().tags(["handoff"]);
    let published = pool.feed(&data, feed.clone()).unwrap();
    assert_eq!(published.seq, 1);
    drop(pool);

    let file = std::fs::read(&path).unwrap();
    assert!(
        file.windows(b"\"sensor\":\"kitchen\"".len())
            .any(|part| part == b"\"sensor\":\"kitchen\"")
    );
    let mut reopened = Pool::open(&path).unwrap();
    let mut reader = reopened.fetch(Read::since(Since::Seq(1))).unwrap();
    let fetched = reader.next_message().unwrap().unwrap();
    assert_eq!(fetched.data().unwrap(), &data);
    assert_eq!(fetched.tags().unwrap(), ["handoff"]);
    assert_eq!(fetched.time, published.time);
    assert!(reader.next_message().unwrap().is_none());
    drop(reader);

    let mut original = Pool::create(
        directory.path().join("binary.plasmite"),
        PoolOptions::new(1 << 20),
    )
    .unwrap();
    let first = original.feed(&fetched, Feed::default()).unwrap();
    let second = reopened.feed(&first, Feed::default()).unwrap();
    assert_eq!(second.seq, 2);
    assert_eq!(second.data().unwrap(), &data);
    assert_eq!(second.tags().unwrap(), ["handoff"]);

    let same_codec = reopened.feed(&fetched, Feed::default()).unwrap();
    assert_eq!(same_codec.seq, 3);
    assert_eq!(same_codec.data().unwrap(), &data);
    assert_eq!(same_codec.tags().unwrap(), ["handoff"]);
    let rejected = reopened.feed(&same_codec, Feed::default().tags(["other"]));
    assert_eq!(
        rejected.unwrap_err().kind(),
        plasmite::api::ErrorKind::Usage
    );
    assert_eq!(reopened.bounds().unwrap().newest_seq, Some(3));
}
