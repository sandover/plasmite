use plasmite::api::{Feed, FeedInput, Pool, Read};
use std::{env, path::Path, time::Instant};

fn main() {
    let args: Vec<_> = env::args().collect();
    let path = Path::new(&args[1]).join("events.plasmite");
    let input = std::fs::read(&args[2]).unwrap();
    let count: u64 = args[3].parse().unwrap();
    let mut writer = Pool::open(&path).unwrap();
    let pool = Pool::open(&path).unwrap();
    let mut reader = pool.follow(Read::default()).unwrap();
    let start = Instant::now();
    for seq in 1..=count {
        let written = writer.feed(FeedInput::Json(&input), Feed::new()).unwrap();
        assert_eq!(written.seq, seq);
        let message = reader.next_message().unwrap().unwrap();
        assert_eq!(message.seq, seq);
        assert_eq!(message.field("value").unwrap().unwrap().integer(), Some(21));
    }
    println!("{}", start.elapsed().as_nanos());
}
