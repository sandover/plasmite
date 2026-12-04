//! Open and continue HTTP readers using explicit terminal records.
use super::*;
use crate::api::message::{Read as Selection, ReadStart, Since, format_ts};
use std::sync::atomic::Ordering;

pub struct RemoteRead(Stream);

impl RemotePool {
    pub fn follow(&self, read: Selection) -> ApiResult<RemoteRead> {
        Stream::open(self, read, true).map(RemoteRead)
    }

    pub fn fetch(&self, read: Selection) -> ApiResult<RemoteRead> {
        Stream::open(self, read, false).map(RemoteRead)
    }

    pub fn feed<'a>(
        &self,
        input: impl Into<crate::api::FeedInput<'a>>,
        options: crate::api::Feed,
    ) -> ApiResult<crate::api::FeedReceipt> {
        let (view, durability) = options.prepare(input.into(), self.source.as_deref())?;
        self.feed_view_receipt(&view, durability)
    }
}

impl RemoteRead {
    pub(crate) fn next_text_frame(&mut self) -> ApiResult<Option<crate::api::FrameRef>> {
        match self.0.next_record()? {
            Some(Record::Json { seq, time, line }) => {
                let mut payload = line.into_bytes();
                payload.pop(); // The decoder already checked the final LF.
                Ok(Some(crate::api::FrameRef {
                    seq,
                    time,
                    flags: crate::core::cursor::CANONICAL_TEXT,
                    payload,
                }))
            }
            Some(_) => unreachable!("JSON reader"),
            None => Ok(None),
        }
    }

    #[doc(hidden)]
    pub fn next_json_line(&mut self) -> ApiResult<Option<String>> {
        match self.0.next_record()? {
            Some(Record::Json { line, .. }) => Ok(Some(line)),
            None => Ok(None),
            Some(Record::Control(_)) => unreachable!("controls are consumed by the stream"),
        }
    }

    pub fn next_message(&mut self) -> ApiResult<Option<Message>> {
        match self.0.next_record()? {
            Some(Record::Json { seq, time, line }) => json_message_view(seq, time, &line)
                .map(Message::from_view)
                .map(Some),
            None => Ok(None),
            Some(Record::Control(_)) => unreachable!("controls are consumed by the stream"),
        }
    }

    pub fn close(&mut self) {
        self.0.reader = None;
        self.0.failure = None;
    }
}

impl Iterator for RemoteRead {
    type Item = ApiResult<Message>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_message().transpose()
    }
}

struct Stream {
    pool: RemotePool,
    selection: Selection,
    live: bool,
    reader: Option<TailReader>,
    incarnation: Option<hyper::header::HeaderValue>,
    resumed: Option<(u64, u64)>,
    last_message: Option<u64>,
    failure: Option<Box<Error>>,
}

enum Record {
    Json { seq: u64, time: u64, line: String },
    Control(Ending),
}

enum RecordAction {
    Message(Record),
    Continue,
    Complete,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Ending {
    Complete,
    Error { error: HttpErrorWire },
    Cutoff { next_seq: u64, until: u64 },
}

impl Stream {
    fn open(pool: &RemotePool, selection: Selection, live: bool) -> ApiResult<Self> {
        let mut stream = Self::new(pool, selection, live);
        stream.reopen()?;
        Ok(stream)
    }

    fn new(pool: &RemotePool, selection: Selection, live: bool) -> Self {
        Self {
            pool: pool.clone(),
            selection,
            live,
            reader: None,
            incarnation: None,
            resumed: None,
            last_message: None,
            failure: None,
        }
    }

    fn request(&self) -> ApiResult<(Url, Option<crate::api::access::AccessKey>)> {
        let route = if self.live { "follow" } else { "fetch" };
        let mut url = build_url(&self.pool.base_url, &["pools", &self.pool.pool, route])?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some((next, end)) = self.resumed {
                pairs.append_pair("since", &next.to_string());
                pairs.append_pair("until", &end.to_string());
                let incarnation = self
                    .incarnation
                    .as_ref()
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| {
                        protocol_error("missing pool identity on stream continuation")
                    })?;
                pairs.append_pair("incarnation", incarnation);
            } else {
                match &self.selection.start {
                    ReadStart::Default => {}
                    ReadStart::After(seq) => {
                        Selection::sequence_after(*seq)?;
                        pairs.append_pair("after", &seq.to_string());
                    }
                    ReadStart::Last(last) => {
                        pairs.append_pair("last", &last.to_string());
                    }
                    ReadStart::Since(since) => {
                        let value = match since {
                            Since::Oldest => "oldest".into(),
                            Since::Seq(seq) => seq.to_string(),
                            Since::At(nanos) => format_ts(*nanos)?,
                            Since::Ago(duration) => {
                                format!("{}ns", duration.as_nanos().min(u64::MAX as u128))
                            }
                        };
                        pairs.append_pair("since", &value);
                    }
                }
            }
            for tag in &self.selection.tags {
                pairs.append_pair("tag", tag);
            }
        }
        if url.query() == Some("") {
            url.set_query(None);
        }
        let key = self
            .pool
            .client
            .key_for_request(&url)?
            .map(std::borrow::Cow::into_owned);
        Ok((url, key))
    }

    fn opened(&mut self, incarnation: Option<hyper::header::HeaderValue>) -> ApiResult<()> {
        if self.resumed.is_some() {
            match (&self.incarnation, &incarnation) {
                (Some(original), Some(current)) if original == current => {}
                (Some(_), Some(_)) => {
                    return Err(Error::new(ErrorKind::NotFound)
                        .with_message("pool was replaced during the read"));
                }
                _ => {
                    return Err(protocol_error(
                        "missing pool identity on stream continuation",
                    ));
                }
            }
        } else {
            self.incarnation = incarnation;
        }
        Ok(())
    }

    fn reopen(&mut self) -> ApiResult<()> {
        let (url, key) = self.request()?;
        if let Some(body) =
            cancellable_read::open(url, "application/jsonl", key, self.selection.cancel.clone())?
        {
            self.opened(body.incarnation.clone())?;
            self.reader = Some(Box::new(body));
        }
        Ok(())
    }

    fn accept(&mut self, record: Record) -> ApiResult<RecordAction> {
        match record {
            Record::Control(Ending::Complete) if self.live => {
                Err(protocol_error("unexpected completion of live read"))
            }
            Record::Control(Ending::Complete) => Ok(RecordAction::Complete),
            Record::Control(Ending::Error { error }) => Err(error_from_remote(error)),
            Record::Control(Ending::Cutoff { next_seq, until }) => {
                if self.live
                    || next_seq == 0
                    || self.last_message.is_some_and(|last| next_seq <= last)
                    || next_seq > until
                {
                    return Err(protocol_error("invalid stream cutoff"));
                }
                if let Some((previous, end)) = self.resumed
                    && (end != until || next_seq < previous)
                {
                    return Err(protocol_error("stream cutoff failed to advance the read"));
                }
                self.resumed = Some((next_seq, until));
                Ok(RecordAction::Continue)
            }
            Record::Json { seq, .. } => {
                self.last_message = Some(seq);
                Ok(RecordAction::Message(record))
            }
        }
    }

    fn next_record(&mut self) -> ApiResult<Option<Record>> {
        if let Some(error) = &self.failure {
            return Err((**error).clone());
        }
        let result = self.advance();
        if let Err(error) = &result {
            self.reader = None;
            self.failure = Some(Box::new(error.clone()));
        }
        result
    }

    fn advance(&mut self) -> ApiResult<Option<Record>> {
        while self.reader.is_some() {
            if self
                .selection
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                self.reader = None;
                return Ok(None);
            }
            let record = self.json_record();
            if self
                .selection
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                self.reader = None;
                return Ok(None);
            }
            match self.accept(record?)? {
                RecordAction::Complete => {
                    self.reader = None;
                    return Ok(None);
                }
                RecordAction::Continue => {
                    self.reader = None;
                    self.reopen()?;
                }
                RecordAction::Message(record) => return Ok(Some(record)),
            }
        }
        Ok(None)
    }

    fn json_record(&mut self) -> ApiResult<Record> {
        let line = read_jsonl_line(&mut self.reader, MAX_REMOTE_RESPONSE_BYTES + 1)?
            .ok_or_else(|| protocol_error("stream ended without a terminal record"))?;
        parse_json_record(line)
    }
}

fn parse_json_record(line: String) -> ApiResult<Record> {
    if !line.ends_with('\n') {
        return Err(protocol_error("incomplete JSON stream record"));
    }
    match serde_json::from_str::<MessageWire<&serde_json::value::RawValue>>(&line) {
        Ok(wire) => {
            if wire.seq == 0 || !wire.data.get().starts_with('{') {
                return Err(protocol_error("invalid JSON message envelope"));
            }
            let time = crate::api::message::parse_timestamp_ns(&wire.time)
                .map_err(|error| protocol_error("invalid JSON message time").with_source(error))?;
            Ok(Record::Json {
                seq: wire.seq,
                time,
                line,
            })
        }
        Err(message_error) => match serde_json::from_str::<Ending>(&line) {
            Ok(ending) => Ok(Record::Control(ending)),
            Err(error) => {
                #[derive(Deserialize)]
                struct ControlMarker {
                    #[serde(rename = "type")]
                    _kind: String,
                }
                if serde_json::from_str::<ControlMarker>(&line).is_ok() {
                    return Err(protocol_error("invalid stream ending").with_source(error));
                }
                Err(protocol_error("invalid JSON stream record").with_source(message_error))
            }
        },
    }
}

fn json_message_view(seq: u64, time: u64, line: &str) -> ApiResult<crate::view::MessageView> {
    let wire: MessageWire<&serde_json::value::RawValue> = serde_json::from_str(line)
        .map_err(|error| protocol_error("invalid message data").with_source(error))?;
    Ok(crate::view::MessageView::from_typed_json_bytes(
        wire.data,
        wire.meta.tags,
        wire.meta.source,
        wire.meta.sender,
        wire.meta.types,
    )?
    .with_identity(seq, time, crate::core::cursor::CANONICAL_TEXT))
}

pub struct AsyncRead {
    stream: Stream,
    body: Option<axum::body::BodyDataStream>,
    chunk: bytes::Bytes,
    line: Vec<u8>,
}

impl AsyncRead {
    pub async fn open(pool: &RemotePool, read: Selection, live: bool) -> ApiResult<Self> {
        let mut reader = Self {
            stream: Stream::new(pool, read, live),
            body: None,
            chunk: bytes::Bytes::new(),
            line: Vec::new(),
        };
        reader.reopen().await?;
        Ok(reader)
    }

    async fn reopen(&mut self) -> ApiResult<()> {
        let (url, key) = self.stream.request()?;
        let (incarnation, body) = tokio::time::timeout(
            REQUEST_TIMEOUT,
            cancellable_read::connect(url, "application/jsonl", key),
        )
        .await
        .map_err(|error| protocol_error("stream opening timed out").with_source(error))??;
        self.stream.opened(incarnation)?;
        self.body = Some(body.into_data_stream());
        self.chunk = bytes::Bytes::new();
        Ok(())
    }

    async fn read_record(&mut self) -> ApiResult<Record> {
        use tokio_stream::StreamExt;
        loop {
            if self.chunk.is_empty() {
                self.chunk = self
                    .body
                    .as_mut()
                    .expect("opened body")
                    .next()
                    .await
                    .ok_or_else(|| protocol_error("stream ended without a terminal record"))?
                    .map_err(|error| {
                        protocol_error("could not read stream record").with_source(error)
                    })?;
            }
            let newline = memchr::memchr(b'\n', &self.chunk);
            let count = newline.map_or(self.chunk.len(), |at| at + 1);
            if self.line.len() + count > MAX_REMOTE_RESPONSE_BYTES + 1 {
                return Err(protocol_error("JSON stream record exceeds size limit"));
            }
            self.line.extend_from_slice(&self.chunk.split_to(count));
            if newline.is_some() {
                let line = String::from_utf8(std::mem::take(&mut self.line)).map_err(|error| {
                    protocol_error("invalid UTF-8 stream record").with_source(error)
                })?;
                return parse_json_record(line);
            }
        }
    }

    pub(crate) async fn next(&mut self) -> ApiResult<Option<crate::view::MessageView>> {
        self.next_selected(|seq, time, line| json_message_view(seq, time, &line))
            .await
    }

    pub async fn next_json_line(&mut self) -> ApiResult<Option<String>> {
        self.next_selected(|_, _, line| Ok(line)).await
    }

    async fn next_selected<T>(
        &mut self,
        select: impl FnOnce(u64, u64, String) -> ApiResult<T>,
    ) -> ApiResult<Option<T>> {
        if let Some(error) = &self.stream.failure {
            return Err((**error).clone());
        }
        let result = self.advance(select).await;
        if let Err(error) = &result {
            self.body = None;
            self.stream.failure = Some(Box::new(error.clone()));
        }
        result
    }

    pub(crate) async fn next_many(
        &mut self,
        max: usize,
    ) -> ApiResult<Vec<crate::view::MessageView>> {
        let Some(first) = self.next().await? else {
            return Ok(Vec::new());
        };
        let mut messages = vec![first];
        while messages.len() < max {
            // Canonical message lines start with seq. Leave a partially
            // buffered line or a terminal record for the next call.
            if !self.chunk.starts_with(br#"{"seq":"#)
                || memchr::memchr(b'\n', &self.chunk).is_none()
            {
                break;
            }
            match self.next().await {
                Ok(Some(message)) => messages.push(message),
                Ok(None) | Err(_) => break,
            }
        }
        Ok(messages)
    }

    async fn advance<T>(
        &mut self,
        select: impl FnOnce(u64, u64, String) -> ApiResult<T>,
    ) -> ApiResult<Option<T>> {
        // Cancellation may have dropped the previous call while it opened
        // this continuation. Resume from the saved cursor on the next read.
        if self.body.is_none() && self.stream.resumed.is_some() {
            self.reopen().await?;
        }
        while self.body.is_some() {
            let record = self.read_record().await?;
            match self.stream.accept(record)? {
                RecordAction::Complete => {
                    self.body = None;
                    self.stream.resumed = None;
                }
                RecordAction::Continue => {
                    self.body = None;
                    self.reopen().await?;
                }
                RecordAction::Message(Record::Json { seq, time, line }) => {
                    return select(seq, time, line).map(Some);
                }
                RecordAction::Message(_) => unreachable!("JSON stream"),
            }
        }
        Ok(None)
    }
}

fn protocol_error(message: &str) -> Error {
    Error::new(ErrorKind::Io).with_message(message)
}

pub(super) fn request_result_v2(
    response: Result<ureq::Response, ureq::Error>,
) -> ApiResult<ureq::Response> {
    match response {
        Err(ureq::Error::Status(404, response))
            if response.header("plasmite-version") != Some("2") =>
        {
            Err(
                protocol_error("server does not support Plasmite HTTP API v2")
                    .with_hint("Upgrade the server to Plasmite 2.0."),
            )
        }
        response => request_result(response),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Write};
    use std::net::TcpListener;

    fn responses<const N: usize, B: AsRef<[u8]> + Send + 'static>(
        scripts: [(&'static str, &'static str, B); N],
    ) -> (RemotePool, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen on loopback");
        listener.set_nonblocking(true).expect("bounded accept");
        let base_url = Url::parse(&format!(
            "http://{}",
            listener.local_addr().expect("address")
        ))
        .expect("loopback URL");
        let client = RemoteClient::new(base_url.to_string()).expect("remote client");
        let pool = RemotePool {
            source: None,
            client,
            base_url,
            pool: "events".into(),
            pool_ref: PoolRef::name("events"),
        };
        let worker = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            for (path, incarnation, body) in scripts {
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => assert!(
                            std::time::Instant::now() < deadline,
                            "no request for {path}"
                        ),
                        Err(error) => panic!("accept request: {error}"),
                    }
                    std::thread::sleep(Duration::from_millis(5));
                };
                socket
                    .set_nonblocking(false)
                    .expect("blocking request socket");
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("request deadline");
                let mut request = BufReader::new(&mut socket);
                let mut line = String::new();
                request.read_line(&mut line).expect("read request path");
                assert_eq!(line.trim_end(), format!("GET {path} HTTP/1.1"));
                loop {
                    line.clear();
                    let count = request.read_line(&mut line).expect("read request headers");
                    if count == 0 || line == "\r\n" {
                        break;
                    }
                }
                let body = body.as_ref();
                write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nPlasmite-Version: 2\r\nPlasmite-Incarnation: {incarnation}\r\n\r\n", body.len())
                    .expect("send response");
                socket.write_all(body).expect("send response body");
            }
        });
        (pool, worker)
    }

    fn open_json(pool: &RemotePool, selection: Selection, live: bool) -> ApiResult<RemoteRead> {
        Stream::open(pool, selection, live).map(RemoteRead)
    }

    #[test]
    fn json_fast_path_preserves_exact_line_and_consumes_the_terminal_record() {
        let line = concat!(
            r#"{"seq":9007199254740993,"time":"2026-11-17T00:00:00.000000123Z","meta":{"tags":[],"types":{"/data/raw":"bytes/base64"}},"data":{"raw":"AP8=","exact":9223372036854775807,"zero":-0.0}}"#,
            "\n"
        );
        let response = format!("{line}{{\"type\":\"complete\"}}\n");
        let (pool, server) = responses([("/pools/events/fetch", "original", response)]);
        let mut reader = pool.fetch(Selection::new()).unwrap();
        assert_eq!(reader.next_json_line().unwrap().as_deref(), Some(line));
        assert!(reader.next_json_line().unwrap().is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn async_fetch_keeps_its_opening_range_after_a_cutoff() {
        let (pool, server) = responses([
            (
                "/pools/events/fetch",
                "original",
                "{\"type\":\"cutoff\",\"next_seq\":2,\"until\":3}\n",
            ),
            (
                "/pools/events/fetch?since=2&until=3&incarnation=original",
                "original",
                concat!(
                    "{\"seq\":2,\"time\":\"1970-01-01T00:00:00.000000123Z\",\"meta\":{\"tags\":[]},\"data\":{\"n\":2}}\n",
                    "{\"seq\":3,\"time\":\"1970-01-01T00:00:00.000000124Z\",\"meta\":{\"tags\":[]},\"data\":{\"n\":3}}\n",
                    "{\"type\":\"complete\"}\n"
                ),
            ),
        ]);
        let mut reader = AsyncRead::open(&pool, Selection::new(), false)
            .await
            .unwrap();
        let mut received = reader.next_many(2).await.unwrap();
        if received.len() == 1 {
            received.push(reader.next().await.unwrap().unwrap());
        }
        assert_eq!((received[0].seq, received[0].time), (2, 123));
        assert_eq!((received[1].seq, received[1].time), (3, 124));
        assert!(reader.next().await.unwrap().is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn cancelled_async_fetch_resumes_its_pending_continuation() {
        use axum::{Router, response::IntoResponse, routing::get};
        use std::sync::{Mutex, atomic::AtomicUsize};
        use tokio::sync::oneshot;

        let requests = Arc::new(AtomicUsize::new(0));
        let (continuation, started) = oneshot::channel();
        let continuation = Arc::new(Mutex::new(Some(continuation)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client =
            RemoteClient::new(format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let pool = client.pool_for_read(&PoolRef::name("events")).unwrap();
        let app = Router::new().route(
            "/pools/events/fetch",
            get(move |uri: hyper::Uri| {
                let request = requests.fetch_add(1, Ordering::Relaxed);
                let continuation = continuation.clone();
                async move {
                    let body = if request == 0 {
                        assert_eq!(uri.query(), None);
                        "{\"type\":\"cutoff\",\"next_seq\":2,\"until\":3}\n"
                    } else {
                        assert_eq!(uri.query(), Some("since=2&until=3&incarnation=original"));
                        if request == 1 {
                            continuation.lock().unwrap().take().unwrap().send(()).unwrap();
                            std::future::pending::<()>().await;
                        }
                        concat!(
                            "{\"seq\":2,\"time\":\"1970-01-01T00:00:00.000000123Z\",\"meta\":{\"tags\":[]},\"data\":{}}\n",
                            "{\"seq\":3,\"time\":\"1970-01-01T00:00:00.000000124Z\",\"meta\":{\"tags\":[]},\"data\":{}}\n",
                            "{\"type\":\"complete\"}\n"
                        )
                    };
                    ([("plasmite-incarnation", "original")], body).into_response()
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut reader = AsyncRead::open(&pool, Selection::new(), false)
            .await
            .unwrap();
        // Drop the read future only after the server sees the continuation request.
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::select! {
                _ = reader.next() => panic!("read returned before cancellation"),
                result = started => result.unwrap(),
            }
        })
        .await
        .expect("continuation request reached the server");

        let message = tokio::time::timeout(Duration::from_secs(2), reader.next())
            .await
            .unwrap()
            .unwrap()
            .expect("continue the fetch after cancellation");
        assert_eq!(message.seq, 2);
        assert_eq!(reader.next().await.unwrap().unwrap().seq, 3);
        assert!(reader.next().await.unwrap().is_none());
        server.abort();
    }

    #[test]
    fn cutoff_continues_from_raw_position_even_without_matching_messages() {
        let (pool, server) = responses([
            (
                "/pools/events/fetch?tag=keep",
                "original",
                "{\"type\":\"cutoff\",\"next_seq\":8,\"until\":10}\n",
            ),
            (
                "/pools/events/fetch?since=8&until=10&incarnation=original&tag=keep",
                "original",
                "{\"type\":\"cutoff\",\"next_seq\":8,\"until\":10}\n",
            ),
            (
                "/pools/events/fetch?since=8&until=10&incarnation=original&tag=keep",
                "original",
                concat!(
                    "{\"seq\":9,\"time\":\"2026-11-17T00:00:00.000000123Z\",\"data\":{},\"meta\":{\"tags\":[\"keep\"]}}\n",
                    "{\"type\":\"complete\"}\n"
                ),
            ),
        ]);
        let messages = open_json(&pool, Selection::new().tags(["keep"]), false)
            .expect("open")
            .collect::<ApiResult<Vec<_>>>()
            .expect("resume finite read");
        assert_eq!(
            messages
                .iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            [9]
        );
        server.join().expect("mock server exit");
    }

    #[test]
    fn fetch_rejects_a_same_name_replacement_after_cutoff() {
        let (pool, server) = responses([
            (
                "/pools/events/fetch",
                "original",
                "{\"type\":\"cutoff\",\"next_seq\":2,\"until\":3}\n",
            ),
            (
                "/pools/events/fetch?since=2&until=3&incarnation=original",
                "replacement",
                "{\"seq\":2,\"time\":\"2026-11-17T00:00:00Z\",\"data\":{},\"meta\":{\"tags\":[]}}\n",
            ),
        ]);
        let mut reader = open_json(&pool, Selection::new(), false).expect("open");
        let error = reader.next_message().expect_err("pool identity changed");
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert_eq!(error.message(), Some("pool was replaced during the read"));
        server.join().expect("mock server exit");
    }

    #[test]
    fn follow_rejects_a_cutoff() {
        for (body, detail) in [
            (
                "{\"type\":\"cutoff\",\"next_seq\":2}\n",
                "invalid stream ending",
            ),
            (
                "{\"type\":\"cutoff\",\"next_seq\":2,\"until\":3}\n",
                "invalid stream cutoff",
            ),
        ] {
            let (pool, server) = responses([("/pools/events/follow", "original", body)]);
            let mut reader = open_json(&pool, Selection::new(), true).expect("open");
            let error = reader.next_message().expect_err("invalid live cutoff");
            assert_eq!(error.kind(), ErrorKind::Io);
            assert_eq!(error.message(), Some(detail));
            server.join().expect("mock server exit");
        }
    }

    #[test]
    fn a_404_without_a_version_reports_an_old_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let client = RemoteClient::new(&origin).unwrap();
        let pool = RemotePool {
            source: None,
            client,
            base_url: Url::parse(&origin).unwrap(),
            pool: "events".into(),
            pool_ref: PoolRef::name("events"),
        };
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&mut socket);
            let mut line = String::new();
            while request.read_line(&mut line).unwrap() != 0 && line != "\r\n" {
                line.clear();
            }
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        });
        let error = pool.fetch(Selection::new()).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::Io);
        assert_eq!(error.hint(), Some("Upgrade the server to Plasmite 2.0."));
        server.join().unwrap();
    }

    #[test]
    fn missing_ending_is_a_terminal_io_error() {
        let (pool, server) = responses([(
            "/pools/events/fetch",
            "original",
            "{\"seq\":1,\"time\":\"2026-11-17T00:00:00Z\",\"data\":{},\"meta\":{\"tags\":[]}}\n",
        )]);
        let mut reader = open_json(&pool, Selection::new(), false).expect("open");
        assert_eq!(
            reader.next_message().expect("read").expect("message").seq,
            1
        );
        assert_eq!(
            reader.next_message().expect_err("incomplete read").kind(),
            ErrorKind::Io
        );
        assert_eq!(reader.next_message().unwrap_err().kind(), ErrorKind::Io);
        server.join().expect("mock server exit");
    }
}
