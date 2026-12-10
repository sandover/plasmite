//! Bridge the cancellable HTTP body into the shared synchronous frame decoder.
use super::{ApiResult, Error, ErrorKind, REQUEST_TIMEOUT, error_response_body};
use crate::api::Read;
use crate::api::access::{AccessKey, access_tls_config};
use axum::body::{Body, to_bytes};
use bytes::{Buf, Bytes};
use hyper::client::conn::http1;
use hyper::{Request, header};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioIo;
use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc as async_mpsc, oneshot};
use tokio_stream::StreamExt;
use tower_service::Service;
use url::{Host, Position, Url};

pub(super) struct Reader {
    consumed: async_mpsc::Sender<()>,
    chunks: Mutex<mpsc::Receiver<io::Result<Bytes>>>,
    buffered: Bytes,
    pub(super) incarnation: Option<header::HeaderValue>,
    // Dropping the sender interrupts network I/O even with no active read.
    _stop: oneshot::Sender<()>,
}

impl io::Read for Reader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        use io::BufRead;
        let count = self.fill_buf()?.read(output)?;
        self.consume(count);
        Ok(count)
    }
}

impl io::BufRead for Reader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.buffered.is_empty() {
            let result = self
                .chunks
                .get_mut()
                .map_err(|_| io::Error::other("stream channel poisoned"))?
                .recv();
            let Ok(chunk) = result else { return Ok(&[]) };
            self.buffered = chunk?;
            // Let the network task fetch the next chunk while this one decodes.
            let _ = self.consumed.try_send(());
        }
        Ok(&self.buffered)
    }

    fn consume(&mut self, count: usize) {
        self.buffered.advance(count);
    }
}

pub(super) fn open(
    url: Url,
    accept: &'static str,
    key: Option<AccessKey>,
    selection: &Read,
) -> ApiResult<Option<Reader>> {
    let cancel = &selection.cancel;
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Ok(None);
    }
    let (stop, stopped) = oneshot::channel();
    let (consumed, mut acknowledgments) = async_mpsc::channel(1);
    let (deliver, chunks) = mpsc::channel();
    let (ready, opened) = mpsc::channel();
    let flag = cancel.clone();
    let signal = selection.cancel_signal.clone();
    stream_runtime()?.spawn(async move {
        tokio::select! {
            biased;
            _ = stopped => {},
            _ = async {
                if let Some(signal) = signal {
                    signal.cancelled().await;
                } else if let Some(flag) = flag {
                    while !flag.load(Ordering::Acquire) {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                } else {
                    std::future::pending::<()>().await;
                }
            } => {},
            _ = async move {
                let response = match tokio::time::timeout(
                    REQUEST_TIMEOUT, connect(url, accept, key),
                ).await {
                    Ok(result) => result,
                    Err(error) => Err(transport_error("stream opening timed out", error)),
                };
                let (incarnation, body) = match response {
                    Ok(response) => response,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(incarnation)).is_err() {
                    return;
                }
                let mut body = body.into_data_stream();
                while let Some(chunk) = body.next().await {
                    // Keep at most one unread chunk in the handoff channel.
                    if deliver.send(chunk.map_err(io::Error::other)).is_err()
                        || acknowledgments.recv().await.is_none()
                    {
                        break;
                    }
                }
            } => {},
        }
    });

    match opened.recv() {
        Ok(result) => result.map(|incarnation| {
            Some(Reader {
                consumed,
                chunks: Mutex::new(chunks),
                buffered: Bytes::new(),
                incarnation,
                _stop: stop,
            })
        }),
        Err(_)
            if cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire)) =>
        {
            Ok(None)
        }
        Err(error) => Err(transport_error("stream could not open", error)),
    }
}

// The synchronous reader may run inside any caller runtime. A dedicated
// worker drives the outstanding HTTP bodies without a thread per reader.
pub fn stream_runtime() -> ApiResult<&'static Runtime> {
    static RUNTIME: OnceLock<Result<Runtime, io::Error>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("plasmite-http-read")
                .enable_all()
                .build()
        })
        .as_ref()
        .map_err(|error| {
            Error::new(ErrorKind::Io)
                .with_message(format!("could not start stream runtime: {error}"))
        })
}

pub(super) async fn connect(
    url: Url,
    accept: &'static str,
    key: Option<AccessKey>,
) -> ApiResult<(Option<header::HeaderValue>, Body)> {
    let (headers, body, _) = request(url, accept, key, None, None, &mut false).await?;
    Ok((headers.get("plasmite-incarnation").cloned(), body))
}

pub(super) struct Connection {
    sender: http1::SendRequest<Body>,
    origin: url::Origin,
    pin: Option<[u8; 32]>,
    certificate_validity: Option<(i64, i64)>,
}

impl Connection {
    fn eligible(&self, origin: &url::Origin, pin: Option<[u8; 32]>) -> bool {
        if &self.origin != origin || self.pin != pin || self.sender.is_closed() {
            return false;
        }
        let now = rustls::pki_types::UnixTime::now().as_secs() as i64;
        match self.certificate_validity {
            Some((start, end)) => (start..=end).contains(&now),
            None => matches!(origin, url::Origin::Tuple(scheme, _, _) if scheme == "http"),
        }
    }

    async fn open(url: &Url, pin: Option<[u8; 32]>, for_feed: bool) -> ApiResult<Self> {
        let host = match url.host().expect("validated server URL") {
            Host::Domain(name) => name.to_owned(),
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => ip.to_string(),
        };
        let origin = url.origin();
        let destination = origin
            .ascii_serialization()
            .parse()
            .map_err(|error| transport_error("invalid stream server address", error))?;
        // Let the other address family connect while the preferred one stalls.
        let mut connector = HttpConnector::new();
        connector.enforce_http(false);
        let socket = connector
            .call(destination)
            .await
            .map_err(|error| transport_error("could not connect to stream server", error))?
            .into_inner();
        let (sender, certificate_validity) = if url.scheme() == "https" {
            let name = rustls::pki_types::ServerName::try_from(host)
                .map_err(|error| transport_error("invalid TLS server name", error))?;
            let connector = tokio_rustls::TlsConnector::from(Arc::new(access_tls_config(pin)));
            let socket = connector
                .connect(name, socket)
                .await
                .map_err(|error| transport_error("could not verify the stream server", error))?;
            // Record the already verified leaf's validity for future POSTs. Streaming
            // GETs only use this socket once and need no further certificate checks.
            let validity = if for_feed {
                socket
                    .get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|chain| chain.first())
                    .and_then(|leaf| crate::api::access::certificate_validity(leaf.as_ref()).ok())
            } else {
                None
            };
            (handshake(socket).await?, validity)
        } else {
            (handshake(socket).await?, None)
        };
        Ok(Self {
            sender,
            certificate_validity,
            origin,
            pin,
        })
    }
}

pub(super) async fn request(
    url: Url,
    accept: &'static str,
    key: Option<AccessKey>,
    payload: Option<Bytes>,
    idle: Option<Connection>,
    submitted: &mut bool,
) -> ApiResult<(hyper::HeaderMap, Body, Connection)> {
    if key.is_some() && url.scheme() != "https" {
        return Err(
            Error::new(ErrorKind::Corrupt).with_message("saved native connections must use HTTPS")
        );
    }
    let pin = key.as_ref().map(|key| *key.spki_fingerprint());
    let mut connection = match idle {
        Some(mut idle) if idle.eligible(&url.origin(), pin) => {
            // Readiness can fail after the peer closes an idle socket. No POST has been sent.
            if idle.sender.ready().await.is_ok() {
                idle
            } else {
                Connection::open(&url, pin, payload.is_some()).await?
            }
        }
        _ => Connection::open(&url, pin, payload.is_some()).await?,
    };
    let target = &url[Position::BeforePath..Position::AfterQuery];
    let mut request = if payload.is_some() {
        Request::post(target).header(header::CONTENT_TYPE, "application/json")
    } else {
        Request::get(target).header(header::CONNECTION, "close")
    };
    request = request
        .header(
            header::HOST,
            &url[Position::BeforeHost..Position::AfterPort],
        )
        .header(header::ACCEPT, accept);
    if let Some(key) = key {
        request = request.header(
            header::AUTHORIZATION,
            format!("Bearer {}", key.secret_hex()),
        );
    }
    let is_feed = payload.is_some();
    let request = request
        .body(payload.map_or_else(Body::empty, Body::from))
        .map_err(|error| transport_error("could not construct stream request", error))?;
    // A send error can follow a committed write. Never replay the request.
    *submitted = is_feed;
    let response = connection
        .sender
        .send_request(request)
        .await
        .map_err(|error| {
            let error = transport_error("stream request failed", error);
            if is_feed {
                super::uncertain_feed(error)
            } else {
                error
            }
        })?;
    let status = response.status();
    let version_is_2 = response
        .headers()
        .get("plasmite-version")
        .is_some_and(|value| value == "2");
    let (parts, incoming) = response.into_parts();
    let body = Body::new(incoming);
    if status.is_success() {
        return Ok((parts.headers, body, connection));
    }
    if status.as_u16() == 404 && !version_is_2 {
        return Err(Error::new(ErrorKind::Io)
            .with_message("server does not support Plasmite HTTP API v2")
            .with_hint("Upgrade the server to Plasmite 2.0."));
    }
    let bytes = to_bytes(body, 1024 * 1024).await.unwrap_or_default();
    Err(error_response_body(status.as_u16(), &bytes))
}

async fn handshake(
    socket: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
) -> ApiResult<http1::SendRequest<Body>> {
    let (sender, connection) = http1::handshake(TokioIo::new(socket))
        .await
        .map_err(|error| transport_error("could not open HTTP stream", error))?;
    tokio::spawn(connection);
    Ok(sender)
}

fn transport_error(message: &str, error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::new(ErrorKind::Io)
        .with_message(message)
        .with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Durability, PoolRef, RemoteClient, RemotePool};
    use crate::view::MessageView;
    use hyper::{Response, service::service_fn};
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn owned_signal_interrupts_remote_open_read_and_drop() {
        use std::io::BufRead;

        for phase in ["open", "read", "drop"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            let entered = Arc::new(Notify::new());
            let (hold, body) = async_mpsc::channel::<Result<Bytes, io::Error>>(1);
            let server = {
                let entered = entered.clone();
                tokio::spawn(async move {
                    let (socket, _) = listener.accept().await.unwrap();
                    let body = Mutex::new(Some(body));
                    let service = service_fn(|_: Request<hyper::body::Incoming>| async {
                        entered.notify_one();
                        if phase == "open" {
                            std::future::pending::<()>().await;
                        }
                        let body = body.lock().unwrap().take().unwrap();
                        Ok::<_, io::Error>(Response::new(Body::from_stream(
                            tokio_stream::wrappers::ReceiverStream::new(body),
                        )))
                    });
                    hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(socket), service)
                        .await
                })
            };
            let signal = Arc::new(crate::core::notify::CancelSignal::default());
            let read = Read::new().with_cancel_signal(signal.clone());
            let opening =
                tokio::task::spawn_blocking(move || open(url, "application/jsonl", None, &read));
            tokio::time::timeout(Duration::from_secs(2), entered.notified())
                .await
                .unwrap();
            if phase == "open" {
                signal.cancel();
                assert!(
                    tokio::time::timeout(Duration::from_secs(2), opening)
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap()
                        .is_none()
                );
                server.abort();
                continue;
            }
            let mut reader = opening.await.unwrap().unwrap().unwrap();
            if phase == "read" {
                let (reading, started) = oneshot::channel();
                let waiting = tokio::task::spawn_blocking(move || {
                    reading.send(()).unwrap();
                    assert!(reader.fill_buf().unwrap().is_empty());
                });
                started.await.unwrap();
                signal.cancel();
                tokio::time::timeout(Duration::from_secs(2), waiting)
                    .await
                    .unwrap()
                    .unwrap();
            } else {
                drop(reader);
            }
            tokio::time::timeout(Duration::from_secs(2), hold.closed())
                .await
                .unwrap();
            server.abort();
        }
    }

    #[tokio::test]
    async fn warmed_feed_reuses_only_eligible_connections_and_never_replays() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let client = RemoteClient::for_access_probe(base_url.clone());
        let pool = RemotePool {
            source: None,
            client,
            base_url,
            pool: "events".into(),
            pool_ref: PoolRef::name("events"),
        };
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let received = Arc::new(Notify::new());
        let accept = {
            let connections = connections.clone();
            let requests = requests.clone();
            let received = received.clone();
            tokio::spawn(async move {
                loop {
                    let (socket, _) = listener.accept().await.unwrap();
                    connections.fetch_add(1, Ordering::SeqCst);
                    let requests = requests.clone();
                    let received = received.clone();
                    tokio::spawn(async move {
                        let service = service_fn(|request: Request<hyper::body::Incoming>| {
                            let requests = requests.clone();
                            let received = received.clone();
                            async move {
                                assert_eq!(
                                    request.headers()[header::CONTENT_TYPE],
                                    "application/json"
                                );
                                let payload = to_bytes(Body::new(request.into_body()), 4096)
                                    .await
                                    .unwrap();
                                let seq = requests.fetch_add(1, Ordering::SeqCst) + 1;
                                match seq {
                                    // The server has consumed this publication. The response is lost.
                                    5 => return Err(io::Error::other("lost receipt")),
                                    7 => {
                                        received.notify_one();
                                        std::future::pending::<()>().await;
                                    }
                                    _ => {}
                                }
                                let input: serde_json::Value =
                                    serde_json::from_slice(&payload).unwrap();
                                assert!(input["data"]["id"].as_u64().is_some());
                                assert_eq!(input["durability"], "fast");
                                let receipt = crate::api::FeedReceipt {
                                    seq: seq as u64,
                                    time: 123,
                                };
                                Ok(Response::new(Body::from(
                                    serde_json::to_vec(&receipt).unwrap(),
                                )))
                            }
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .serve_connection(TokioIo::new(socket), service)
                            .await;
                    });
                }
            })
        };
        let view = MessageView::encode(&serde_json::json!({"id": 1}), &[]).unwrap();
        let feed = || pool.feed_view_async(view.clone(), Durability::Fast, false);
        assert_eq!(feed().await.unwrap().seq, 1);
        let text = MessageView::from_text_json(br#"{"id":2}"#, &["from-text"], None).unwrap();
        let receipt = pool
            .feed_view_async(text, Durability::Fast, false)
            .await
            .unwrap();
        assert_eq!(receipt.seq, 2);
        assert_eq!(receipt.time, 123);
        assert_eq!(connections.load(Ordering::SeqCst), 1);

        // Simulate a pin change and the old leaf reaching its expiry on an idle connection.
        pool.client
            .inner
            .idle_feed
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .pin = Some([1; 32]);
        assert_eq!(feed().await.unwrap().seq, 3);
        assert_eq!(connections.load(Ordering::SeqCst), 2);
        pool.client
            .inner
            .idle_feed
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .certificate_validity = Some((0, 1));
        assert_eq!(feed().await.unwrap().seq, 4);
        assert_eq!(connections.load(Ordering::SeqCst), 3);

        let error = feed().await.expect_err("lost receipt");
        assert_eq!(error.kind(), ErrorKind::Io);
        assert!(error.hint().unwrap().contains("already be stored"));
        assert_eq!(requests.load(Ordering::SeqCst), 5);
        assert_eq!(feed().await.unwrap().seq, 6);
        assert_eq!(connections.load(Ordering::SeqCst), 4);

        {
            let pending = feed();
            tokio::pin!(pending);
            tokio::select! {
                _ = &mut pending => panic!("cancelled feed unexpectedly finished"),
                _ = received.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(3)) => panic!("server never received feed"),
            }
        }
        assert_eq!(feed().await.unwrap().seq, 8);
        assert_eq!(connections.load(Ordering::SeqCst), 5);
        accept.abort();
    }
}
