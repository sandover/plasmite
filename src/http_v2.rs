//! HTTP pool routes and stream endings.

use super::*;
use plasmite::api::internal::LocalPoolTransport;
use plasmite::api::{HostedRead, Read, ReadStatus, Since};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn routes(shutdown: watch::Receiver<bool>) -> Router<Arc<AppState>> {
    Router::new()
        .route("/pools", post(create_pool).get(list_pools))
        .route(
            "/pools/:pool",
            get(pool_info).put(ensure_pool).delete(delete_pool),
        )
        .route(
            "/pools/:pool/description",
            axum::routing::put(set_pool_description),
        )
        .route("/pools/:pool/feed", post(feed))
        .route("/pools/:pool/feed-many", post(feed_many))
        .route("/pools/:pool/fetch", get(read::<false>))
        .route("/pools/:pool/follow", get(read::<true>))
        .layer(Extension(shutdown))
}

pub(super) async fn feed(
    state: State<Arc<AppState>>,
    headers: HeaderMap,
    path: AxumPath<String>,
    body: Bytes,
) -> Result<Response, HttpError> {
    let grant = authorize_write(&headers, &state)?;
    let request: AppendRequest = serde_json::from_slice(&body).map_err(|err| {
        Error::new(ErrorKind::Usage)
            .with_message("invalid feed input")
            .with_source(err)
    })?;
    if !matches!(request.durability.as_deref(), None | Some("fast" | "flush")) {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("durability must be fast or flush")
            .into());
    }
    append_message(state.0, grant, path.0, request).await
}

async fn feed_many(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    body: Bytes,
) -> Result<Response, HttpError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        messages: Vec<AppendRequest>,
        durability: Option<String>,
    }

    let grant = authorize_write(&headers, &state)?;
    let pool_ref = pool_ref_from_request(&name)?;
    let request: Request = serde_json::from_slice(&body).map_err(|error| {
        Error::new(ErrorKind::Usage)
            .with_message("invalid batch feed input")
            .with_source(error)
    })?;
    if !matches!(request.durability.as_deref(), None | Some("fast" | "flush")) {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("durability must be fast or flush")
            .into());
    }
    let durability = durability_from_str(request.durability.as_deref());
    let sender = grant.as_ref().map(|grant| grant.sender().to_owned());
    let client = state.client.clone();
    let receipts = state
        .storage_executor
        .run_authorized(grant, move || {
            let mut pool = client.open_pool(&pool_ref, false)?;
            let messages = request
                .messages
                .into_iter()
                .map(|message| {
                    if message.durability.is_some() {
                        return Err(Error::new(ErrorKind::Usage)
                            .with_message("batch entries share one durability setting"));
                    }
                    message.prepare(sender.clone())
                })
                .collect::<Result<Vec<_>, Error>>()?;
            pool.feed_text_batch(&messages, durability)
        })
        .await?;
    Ok(Json(json!({"receipts": receipts})).into_response())
}

#[derive(Deserialize)]
struct ReadQuery {
    since: Option<String>,
    after: Option<u64>,
    last: Option<u64>,
    until: Option<u64>,
    incarnation: Option<String>,
}

async fn read<const LIVE: bool>(
    State(state): State<Arc<AppState>>,
    Extension(shutdown): Extension<watch::Receiver<bool>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<ReadQuery>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, HttpError> {
    let (pool_ref, grant) = tail_pool_ref_from_request(&state, &headers, &name)?;
    let mut options = match (query.since.as_deref(), query.after, query.last) {
        (Some(since), None, None) => Read::since(since.parse::<Since>()?),
        (None, Some(after), None) => Read::after(after),
        (None, None, Some(last)) => Read::last(last),
        (None, None, None) => Read::new(),
        _ => {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("use only one of since, after, or last")
                .into());
        }
    };
    if query.until.is_some()
        && (LIVE
            || !query
                .since
                .as_ref()
                .is_some_and(|since| since.parse::<u64>().is_ok()))
    {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("until requires an explicit continuation sequence on fetch")
            .into());
    }
    if query.incarnation.is_some() && query.until.is_none() {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("incarnation requires a fetch continuation")
            .into());
    }
    let tags = url::form_urlencoded::parse(raw_query.as_deref().unwrap_or_default().as_bytes())
        .filter_map(|(key, value)| (key == "tag").then(|| value.into_owned()));
    options = options.tags(tags);
    let permit = if LIVE {
        acquire_tail_permit(&state)?
    } else {
        state
            .fetch_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                Error::new(ErrorKind::Busy)
                    .with_message(format!(
                        "the server is at its limit of {FETCH_LIMIT} finite fetches"
                    ))
                    .with_hint("Retry after an in-flight fetch completes.")
            })?
    };
    let client = state.client.clone();
    let timeout = Duration::from_millis(state.max_tail_timeout_ms);
    // Live reads reserve one slot for bounded ready output and one for the
    // terminal record. A large message cannot multiply across a queue.
    let (send, receive) = mpsc::channel(if LIVE { 2 } else { 16 });
    let (opened, opening) = tokio::sync::oneshot::channel();
    let worker = ReadWorker {
        send,
        timeout,
        shutdown,
        revoked: grant.as_ref().map(AccessGrant::cancellation_flag),
    };
    if LIVE {
        let waiters = state.pool_waiters.clone();
        let grant = grant.clone();
        tokio::spawn(async move {
            let _permit = permit;
            worker
                .run_follow(client, pool_ref, options, waiters, grant, opened)
                .await;
        });
    } else {
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            worker.run_fetch(
                client,
                pool_ref,
                options,
                query.until,
                query.incarnation,
                opened,
            );
        });
    }
    let incarnation = tokio::time::timeout(timeout, opening)
        .await
        .map_err(|_| Error::new(ErrorKind::Busy).with_message("stream opening took too long"))?
        .map_err(|_| Error::new(ErrorKind::Io).with_message("stream could not open"))??;
    let mut finished = false;
    let body = ReceiverStream::new(receive)
        .map_while(move |bytes| {
            if finished {
                return None;
            }
            if grant.as_ref().is_some_and(AccessGrant::is_revoked) {
                finished = true;
                let error = Error::new(ErrorKind::Permission).with_message("access key revoked");
                return Some(encode_control(
                    json!({"type":"error","error":error_body(&error)}),
                ));
            }
            Some(bytes)
        })
        .map(Ok::<_, std::convert::Infallible>);
    let mut response = Response::new(Body::from_stream(body));
    response.headers_mut().insert(
        "plasmite-incarnation",
        HeaderValue::from_str(&incarnation).expect("native identity is ASCII"),
    );
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/jsonl"),
    );
    Ok(response)
}

struct ReadWorker {
    send: mpsc::Sender<Bytes>,
    timeout: Duration,
    shutdown: watch::Receiver<bool>,
    revoked: Option<Arc<AtomicBool>>,
}

impl ReadWorker {
    async fn run_follow(
        self,
        client: LocalClient,
        pool_ref: PoolRef,
        options: Read,
        waiters: PoolWaiters,
        grant: Option<AccessGrant>,
        opened: tokio::sync::oneshot::Sender<Result<String, Error>>,
    ) {
        let mut opened = Some(opened);
        let result = tokio::select! {
            biased;
            _ = wait_for_revocation(grant.as_ref()) => {
                Err(Error::new(ErrorKind::Permission).with_message("access key revoked"))
            }
            _ = self.send.closed() => return,
            _ = wait_for_shutdown(self.shutdown.clone()) => {
                Err(Error::new(ErrorKind::Io).with_message("server is shutting down"))
            }
            result = self.follow(client, pool_ref, options, &waiters, &mut opened) => result,
        };
        if let Err(error) = result {
            if let Some(opened) = opened {
                let _ = opened.send(Err(error));
            } else {
                self.error(&error);
            }
        }
    }

    async fn follow(
        &self,
        client: LocalClient,
        pool_ref: PoolRef,
        options: Read,
        waiters: &PoolWaiters,
        opened: &mut Option<tokio::sync::oneshot::Sender<Result<String, Error>>>,
    ) -> Result<(), Error> {
        let registry = waiters.clone();
        let (incarnation, initial) = waiters
            .read(move || {
                let pool = client.open_pool(&pool_ref, false)?;
                let incarnation = pool.incarnation()?;
                let (pool, changes) = registry.subscribe_owned(pool)?;
                let initial = match HostedRead::new(pool, options) {
                    Ok(reader) => Ok((reader, changes)),
                    Err(error) if error.kind() == ErrorKind::RetentionGap => Err(error),
                    Err(error) => return Err(error),
                };
                Ok((incarnation, initial))
            })
            .await?;
        if opened
            .take()
            .expect("opening signal available")
            .send(Ok(incarnation))
            .is_err()
        {
            return Ok(());
        }
        let (mut reader, mut changes) = initial?;
        loop {
            // Wait for the next message slot without holding a storage worker.
            // Reserve two slots so an error still fits after the message.
            if self.send.capacity() <= 1 {
                match tokio::time::timeout(self.timeout, self.send.reserve_many(2)).await {
                    Ok(Ok(available)) => drop(available),
                    Ok(Err(_)) => return Ok(()),
                    Err(_) => {
                        return Err(Error::new(ErrorKind::Io).with_message("follow output stalled"));
                    }
                }
            }
            changes.acknowledge();
            let (returned, batch, ending, remaining) = waiters
                .read(move || {
                    let mut remaining = 32;
                    let mut batch = Vec::new();
                    // Gather only records already available. This avoids a
                    // blocking-task handoff for every message in catch-up.
                    let ending = loop {
                        match reader.turn_json(&mut remaining) {
                            Ok(ReadStatus::Message(bytes)) => {
                                append_record(&mut batch, bytes);
                                if remaining == 0 || batch.len() >= 128 * 1024 {
                                    break Ok(ReadStatus::Message(()));
                                }
                            }
                            Ok(ReadStatus::Waiting) => break Ok(ReadStatus::Waiting),
                            Ok(ReadStatus::Complete) => break Ok(ReadStatus::Complete),
                            Ok(ReadStatus::Cancelled) => break Ok(ReadStatus::Cancelled),
                            Err(error) => break Err(error),
                        }
                    };
                    Ok((reader, batch, ending, remaining))
                })
                .await?;
            reader = returned;
            if !batch.is_empty() {
                if self.revoked() {
                    return Err(
                        Error::new(ErrorKind::Permission).with_message("access key revoked")
                    );
                }
                if self.send.try_send(Bytes::from(batch)).is_err() {
                    return Ok(());
                }
            }
            match ending? {
                ReadStatus::Message(()) => {}
                ReadStatus::Waiting if remaining == 0 => tokio::task::yield_now().await,
                ReadStatus::Waiting => changes.changed().await,
                ReadStatus::Complete => {
                    self.control(json!({"type":"complete"}));
                    return Ok(());
                }
                ReadStatus::Cancelled => return Ok(()),
            }
        }
    }

    fn run_fetch(
        self,
        client: LocalClient,
        pool_ref: PoolRef,
        options: Read,
        until: Option<u64>,
        expected_incarnation: Option<String>,
        opened: tokio::sync::oneshot::Sender<Result<String, Error>>,
    ) {
        let pool = match client.open_pool(&pool_ref, false) {
            Ok(pool) => pool,
            Err(error) => {
                let _ = opened.send(Err(error));
                return;
            }
        };
        let incarnation = match pool.incarnation() {
            Ok(incarnation) => incarnation,
            Err(error) => {
                let _ = opened.send(Err(error));
                return;
            }
        };
        if expected_incarnation.is_some_and(|expected| expected != incarnation) {
            let _ = opened
                .send(Err(Error::new(ErrorKind::NotFound)
                    .with_message("pool was replaced during the read")));
            return;
        }
        let stream = if let Some(until) = until {
            pool.continue_fetch_view(options, until)
        } else {
            pool.fetch_view(options)
        };
        let mut reader = match stream {
            Ok(reader) => reader,
            Err(error) if error.kind() == ErrorKind::RetentionGap => {
                if opened.send(Ok(incarnation)).is_ok() {
                    self.error(&error);
                }
                return;
            }
            Err(error) => {
                let _ = opened.send(Err(error));
                return;
            }
        };
        let started = Instant::now();
        if started.checked_add(self.timeout).is_none() {
            let _ = opened.send(Err(
                Error::new(ErrorKind::Usage).with_message("stream limit is out of range")
            ));
            return;
        }
        if opened.send(Ok(incarnation)).is_err() {
            return;
        }

        const CHECK_INTERVAL: Duration = Duration::from_millis(50);
        loop {
            if self.send.is_closed() {
                return;
            }
            if self.revoked() {
                self.error(&Error::new(ErrorKind::Permission).with_message("access key revoked"));
                return;
            }
            if *self.shutdown.borrow() {
                self.error(&Error::new(ErrorKind::Io).with_message("server is shutting down"));
                return;
            }
            // Keep one channel slot for a terminal record. Advance the read only
            // when there is room to hand off the next matching frame.
            let wait = self.timeout.saturating_sub(started.elapsed());
            if wait.is_zero() {
                self.cutoff(reader.position());
                return;
            }
            let wait = wait.min(CHECK_INTERVAL);
            if self.send.capacity() <= 1 {
                // Check for revocation and shutdown while the client is stalled.
                let room = tokio::runtime::Handle::current().block_on(async {
                    tokio::time::timeout(wait, self.send.reserve_many(2)).await
                });
                if matches!(room, Ok(Err(_))) {
                    return;
                }
                continue;
            }
            let records = match reader.poll_json_batch(wait, 32, 128 * 1024) {
                // Send a large record as its own chunk. The bounded poll leaves
                // its sequence available for the next call.
                Err(error) if error.kind() == ErrorKind::Usage => {
                    reader.poll_json(wait).map(|status| match status {
                        ReadStatus::Message(record) => ReadStatus::Message(vec![record]),
                        ReadStatus::Waiting => ReadStatus::Waiting,
                        ReadStatus::Complete => ReadStatus::Complete,
                        ReadStatus::Cancelled => ReadStatus::Cancelled,
                    })
                }
                status => status,
            };
            match records {
                Ok(ReadStatus::Message(records)) => {
                    if self.revoked() {
                        self.error(
                            &Error::new(ErrorKind::Permission).with_message("access key revoked"),
                        );
                        return;
                    }
                    let mut batch = Vec::new();
                    for record in records {
                        append_record(&mut batch, record);
                    }
                    if self.send.try_send(Bytes::from(batch)).is_err() {
                        return;
                    }
                }
                Ok(ReadStatus::Waiting) => {}
                Ok(ReadStatus::Complete) => {
                    self.control(json!({"type":"complete"}));
                    return;
                }
                Ok(ReadStatus::Cancelled) => return,
                Err(error) => {
                    self.error(&error);
                    return;
                }
            }
        }
    }

    fn revoked(&self) -> bool {
        self.revoked
            .as_ref()
            .is_some_and(|revoked| revoked.load(Ordering::Acquire))
    }

    fn cutoff(&self, position: (Option<u64>, Option<u64>)) {
        match position {
            (Some(next_seq), Some(until)) if next_seq <= until => {
                self.control(json!({"type":"cutoff","next_seq":next_seq,"until":until}));
            }
            _ => self.control(json!({"type":"complete"})),
        }
    }

    fn error(&self, error: &Error) {
        self.control(json!({"type":"error","error":error_body(error)}));
    }

    fn control(&self, record: Value) {
        let _ = self.send.try_send(encode_control(record));
    }
}

fn append_record(batch: &mut Vec<u8>, mut record: Vec<u8>) {
    record.push(b'\n');
    if batch.is_empty() {
        *batch = record;
    } else {
        batch.extend_from_slice(&record);
    }
}

fn encode_control(record: Value) -> Bytes {
    let mut bytes = serde_json::to_vec(&record).expect("JSON control object");
    bytes.push(b'\n');
    bytes.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower_service::Service;

    async fn follow_worker(
        client: LocalClient,
        pool_ref: PoolRef,
        options: Read,
        timeout: Duration,
        grant: Option<AccessGrant>,
        shutdown: watch::Receiver<bool>,
        permit: OwnedSemaphorePermit,
    ) -> (mpsc::Receiver<Bytes>, tokio::task::JoinHandle<()>) {
        let (send, receive) = mpsc::channel(2);
        let (opened, opening) = tokio::sync::oneshot::channel();
        let done = tokio::spawn(async move {
            let _permit = permit;
            ReadWorker {
                send,
                timeout,
                shutdown,
                revoked: grant.as_ref().map(AccessGrant::cancellation_flag),
            }
            .run_follow(
                client,
                pool_ref,
                options,
                PoolWaiters::default(),
                grant,
                opened,
            )
            .await;
        });
        opening.await.unwrap().unwrap();
        (receive, done)
    }

    #[tokio::test]
    async fn quiet_read_releases_its_slot_when_response_closes() {
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let reference = PoolRef::name("quiet");
        client
            .create_pool(&reference, PoolOptions::new(65536))
            .unwrap();
        let permits = Arc::new(Semaphore::new(1));
        let (_stop, shutdown) = watch::channel(false);
        let (receive, done) = follow_worker(
            client,
            reference,
            Read::new(),
            Duration::from_secs(5),
            None,
            shutdown,
            permits.clone().try_acquire_owned().unwrap(),
        )
        .await;
        drop(receive);
        tokio::time::timeout(Duration::from_secs(2), done)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(permits.available_permits(), 1);
    }

    #[tokio::test]
    async fn revoked_quiet_read_sends_an_error_record() {
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let reference = PoolRef::name("revoked");
        client
            .create_pool(&reference, PoolOptions::new(65536))
            .unwrap();
        let access = AccessStore::open(dir.path(), None, None, None).unwrap();
        let key = access
            .issue("reader", crate::access_store::AccessMode::Full)
            .unwrap();
        let grant = access
            .authorize_secret(key.rsplit('.').next().unwrap())
            .unwrap();
        let id = serde_json::to_value(access.list().unwrap()).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (_stop, shutdown) = watch::channel(false);
        let (mut receive, done) = follow_worker(
            client,
            reference,
            Read::new(),
            Duration::from_secs(5),
            Some(grant),
            shutdown,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        )
        .await;
        access.revoke(&id).unwrap();
        let bytes = tokio::time::timeout(Duration::from_secs(2), receive.recv())
            .await
            .unwrap()
            .unwrap();
        let error: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(error["type"], "error");
        assert_eq!(error["error"]["kind"], "Permission");
        done.await.unwrap();
    }

    #[tokio::test]
    async fn quiet_follow_ends_on_server_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let reference = PoolRef::name("quiet");
        client
            .create_pool(&reference, PoolOptions::new(65536))
            .unwrap();
        let (stop, shutdown) = watch::channel(false);
        let (mut receive, done) = follow_worker(
            client,
            reference,
            Read::new(),
            Duration::from_secs(5),
            None,
            shutdown,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        )
        .await;
        stop.send_replace(true);
        tokio::time::timeout(Duration::from_secs(2), done)
            .await
            .unwrap()
            .unwrap();
        let error: Value = serde_json::from_slice(&receive.try_recv().unwrap()).unwrap();
        assert_eq!(error["type"], "error");
        assert_eq!(error["error"]["message"], "server is shutting down");
        assert!(receive.recv().await.is_none());
    }

    #[tokio::test]
    async fn stalled_follow_reports_io_and_releases_its_slot() {
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let pool_ref = PoolRef::name("stalled");
        let mut pool = client
            .create_pool(&pool_ref, PoolOptions::new(1024 * 1024))
            .unwrap();
        for n in 1..=3 {
            pool.feed(
                &json!({"n": n, "text": "x".repeat(128 * 1024)}),
                Default::default(),
            )
            .unwrap();
        }
        let permits = Arc::new(Semaphore::new(1));
        let (_stop, shutdown) = watch::channel(false);
        let (mut receive, done) = follow_worker(
            client,
            pool_ref,
            Read::since(Since::Oldest),
            Duration::from_millis(100),
            None,
            shutdown,
            permits.clone().try_acquire_owned().unwrap(),
        )
        .await;
        tokio::time::timeout(Duration::from_secs(2), done)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(permits.available_permits(), 1);
        let message: Value = serde_json::from_slice(&receive.try_recv().unwrap()).unwrap();
        assert_eq!(message["seq"], 1);
        let error: Value = serde_json::from_slice(&receive.try_recv().unwrap()).unwrap();
        assert_eq!(error["type"], "error");
        assert_eq!(error["error"]["kind"], "Io");
        assert_eq!(error["error"]["message"], "follow output stalled");
        assert!(receive.recv().await.is_none());
    }

    #[tokio::test]
    async fn fetch_and_feed_keep_their_slots_when_a_large_follow_stalls() {
        let dir = tempfile::tempdir().unwrap();
        let reference = PoolRef::name("stalled");
        let mut pool = LocalClient::new()
            .with_pool_dir(dir.path())
            .create_pool(&reference, PoolOptions::new(2 * 1024 * 1024))
            .unwrap();
        for n in 1..=3 {
            pool.feed(
                &json!({"n": n, "text": "x".repeat(256 * 1024)}),
                Default::default(),
            )
            .unwrap();
        }
        let config = ServeConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            pool_dir: dir.path().to_owned(),
            tls_cert: None,
            tls_key: None,
            max_body_bytes: 1024 * 1024,
            max_tail_timeout_ms: 5_000,
            max_concurrent_tails: 1,
        };
        let (_stop, shutdown) = watch::channel(false);
        let mut app = prepare_server_with_access(
            &config,
            None,
            true,
            ActivityRegistry::default(),
            shutdown,
            PoolWaiters::default(),
        )
        .await
        .unwrap()
        .app;
        let get = |uri| {
            Request::builder()
                .uri(uri)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap()
        };
        let follow = app
            .call(get("/pools/stalled/follow?since=oldest"))
            .await
            .unwrap();
        assert_eq!(follow.status(), StatusCode::OK);
        let second = app.call(get("/pools/stalled/follow")).await.unwrap();
        assert_eq!(second.status(), StatusCode::LOCKED);
        let started = Instant::now();
        let fetch = app.call(get("/pools/stalled/fetch?last=1")).await.unwrap();
        assert_eq!(fetch.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(fetch.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let mut lines = bytes.split(|byte| *byte == b'\n');
        let fetched: Value = serde_json::from_slice(lines.next().unwrap()).unwrap();
        assert_eq!(fetched["seq"], 3);
        assert_eq!(lines.next().unwrap(), br#"{"type":"complete"}"#);
        let fetch_elapsed = started.elapsed();
        let started = Instant::now();
        let feed = app
            .call(
                Request::builder()
                    .method("POST")
                    .uri("/pools/stalled/feed")
                    .header("host", "localhost")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"data":{"ok":true}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(feed.status(), StatusCode::OK);
        eprintln!(
            "HTTP with a stalled follow: fetch {fetch_elapsed:?}, feed {:?}",
            started.elapsed()
        );
        drop(follow);
    }

    #[tokio::test]
    async fn full_read_queue_keeps_room_for_cutoff_at_the_next_unsent_record() {
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let pool_ref = PoolRef::name("history");
        let mut pool = client
            .create_pool(&pool_ref, plasmite::api::PoolOptions::new(65536))
            .unwrap();
        for n in 1..=40 {
            pool.feed(&json!({"n": n}), Default::default()).unwrap();
        }

        let (send, mut receive) = mpsc::channel(2);
        let (opened, opening) = tokio::sync::oneshot::channel();
        let done = tokio::task::spawn_blocking(move || {
            let worker = ReadWorker {
                send,
                timeout: Duration::from_millis(250),
                shutdown: watch::channel(false).1,
                revoked: None,
            };
            worker.run_fetch(client, pool_ref, Read::new(), None, None, opened);
        });
        opening.await.unwrap().unwrap();
        done.await.unwrap();

        let batch = receive.try_recv().unwrap();
        let seqs: Vec<_> = batch
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_slice::<Value>(line).unwrap()["seq"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(seqs, (1..=32).collect::<Vec<_>>());
        let cutoff: Value = serde_json::from_slice(&receive.try_recv().unwrap()).unwrap();
        assert_eq!(
            cutoff,
            json!({"type": "cutoff", "next_seq": 33, "until": 40})
        );
        assert!(receive.try_recv().is_err());
    }
}
