//! Purpose: Provide the HTTP/JSON remote server for Plasmite.
//! Exports: `ServeConfig`, `serve_secure_pair`.
//! Role: Axum-based local and TLS remote servers implementing the HTTP section of spec/v2/SPEC.md.
//! Invariants: JSON envelopes and stream endings match spec/v2/SPEC.md; error kinds remain stable.
//! Invariants: Local administration stays on loopback; remote access requires TLS and an access key.
//! Notes: Streaming uses JSON lines; follow and fetch streams resume after a cutoff.

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{
    ConnectInfo, DefaultBodyLimit, FromRequestParts, MatchedPath, Path as AxumPath, Query,
    RawQuery, State,
};
use axum::http::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as AutoBuilder;
use hyper_util::service::TowerToHyperService;
use plasmite::api::internal::LocalPoolTransport;
use rustls::ServerConfig;
use rustls::pki_types::pem::{Error as PemError, PemObject};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::future::IntoFuture;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Duration;
use tokio_rustls::TlsAcceptor;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;
use tower_http::timeout::RequestBodyTimeoutLayer;
use tower_http::trace::TraceLayer;
use tower_service::Service;
use tracing_subscriber::EnvFilter;
use url::{Host, Url};

use crate::access_store::{AccessGrant, AccessMode, AccessStore};
#[path = "activity.rs"]
mod activity;
#[path = "share_addresses.rs"]
mod share_addresses;
use activity::{ActivityRegistry, RequestActivity};
#[path = "browser_session.rs"]
mod browser_session;
use crate::interface_error_kind;
use crate::interface_wire::error_policy;
use crate::pool_info_json::pool_info_json;
use crate::pool_wait::PoolWaiters;
use browser_session::{BrowserSessions, COOKIE_NAME, LIFETIME};
#[path = "http_v2.rs"]
mod http_v2;
#[path = "mcp_events.rs"]
mod mcp_events;
#[path = "oauth.rs"]
mod oauth;
use oauth::OauthService;
use plasmite::api::{
    Durability, Error, ErrorKind, Feed, LocalClient, Pool, PoolInfo, PoolOptions, PoolRef,
};
use plasmite::mcp::{
    DispatchOutcome, FollowTurn, HostedFollow, HostedFollowRequest,
    JsonRpcError as McpJsonRpcError, LEGACY_MCP_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION,
    McpDispatcher, McpHandler, McpResource, McpTool, McpToolAccess, PlasmiteMcpHandler,
    ResourceReadRequest, ResourceReadResult, ToolCallRequest, ToolCallResult,
    request_protocol_version, uses_modern_mcp,
};

const UI_INDEX_HTML: &str = include_str!("../ui/index.html");
const UI_ACCESS_HTML: &str = include_str!("../ui/access.html");
const UI_MAP_HTML: &str = include_str!("../ui/map.html");
const UI_POOL_HTML: &str = include_str!("../ui/pool.html");
const UI_COMMON_JS: &str = include_str!("../ui/common.js");
const UI_INCONSOLATA_WOFF2: &[u8] =
    include_bytes!("../ui/fonts/inconsolata-latin-wght-normal.woff2");
// Leave room for agents to open a second connection while their streams stay open.
// This bound includes incomplete TLS handshakes.
const MAX_TLS_CONNECTIONS: usize = 2048;
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const LIVE_READ_LIMIT: usize = 1536;
const SHORT_STORAGE_LIMIT: usize = 64;
const MCP_REQUEST_LIMIT: usize = 64;
const FETCH_LIMIT: usize = 64;
const SHORT_REQUEST_WAIT: Duration = Duration::from_secs(2);
const UDP_SUBSCRIPTION_LIMIT: usize = 64;
const READ_TIMEOUT_MS: u64 = 30_000;

pub(crate) fn read_timeout_ms() -> u64 {
    test_limit("PLASMITE_TEST_READ_TIMEOUT_MS", READ_TIMEOUT_MS)
}

pub(crate) fn live_read_limit() -> usize {
    test_limit("PLASMITE_TEST_LIVE_READ_LIMIT", LIVE_READ_LIMIT)
}

fn test_limit<T: Copy + Default + PartialEq + std::str::FromStr>(name: &str, default: T) -> T {
    if cfg!(debug_assertions)
        && let Some(value) = std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<T>().ok())
        && value != T::default()
    {
        return value;
    }
    default
}

const REQUEST_BODY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct ServeConfig {
    pub bind: SocketAddr,
    pub pool_dir: PathBuf,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub max_body_bytes: u64,
    pub max_tail_timeout_ms: u64,
    pub max_concurrent_tails: usize,
}

#[derive(Clone)]
struct StorageExecutor {
    capacity: usize,
    permits: Arc<Semaphore>,
}

impl StorageExecutor {
    fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            permits: Arc::new(Semaphore::new(capacity)),
        }
    }

    async fn run<T, F>(&self, operation: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Error> + Send + 'static,
    {
        let permit = acquire_short_permit(&self.permits, || {
            Error::new(ErrorKind::Busy)
                .with_message(format!(
                    "server storage executor is saturated at its limit of {} concurrent operations",
                    self.capacity
                ))
                .with_hint("Retry after an in-flight storage request completes.")
        })
        .await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .map_err(|err| {
            Error::new(ErrorKind::Internal)
                .with_message("server storage task failed")
                .with_source(err)
        })?
    }

    async fn run_authorized<T, F>(
        &self,
        grant: Option<AccessGrant>,
        operation: F,
    ) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, Error> + Send + 'static,
    {
        self.run(move || {
            check_grant(grant.as_ref())?;
            operation()
        })
        .await
    }
}

async fn acquire_short_permit(
    semaphore: &Arc<Semaphore>,
    busy: impl FnOnce() -> Error,
) -> Result<OwnedSemaphorePermit, Error> {
    match tokio::time::timeout(SHORT_REQUEST_WAIT, semaphore.clone().acquire_owned()).await {
        Ok(Ok(permit)) => Ok(permit),
        _ => Err(busy()),
    }
}

fn check_grant(grant: Option<&AccessGrant>) -> Result<(), Error> {
    if grant.is_some_and(AccessGrant::is_revoked) {
        Err(Error::new(ErrorKind::Permission).with_message("access key was revoked"))
    } else {
        Ok(())
    }
}

// Apply the default error policy; explicit status overrides stay at their call sites.
struct HttpError(Error);

impl From<Error> for HttpError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        error_response(self.0)
    }
}

struct AppState {
    client: LocalClient,
    secure_access: Option<Arc<AccessStore>>,
    oauth: Option<Arc<OauthService>>,
    browser_sessions: BrowserSessions,
    local_admin: bool,
    max_tail_timeout_ms: u64,
    max_concurrent_tails: usize,
    tail_semaphore: Arc<Semaphore>,
    fetch_semaphore: Arc<Semaphore>,
    mcp_semaphore: Arc<Semaphore>,
    storage_executor: StorageExecutor,
    pool_waiters: PoolWaiters,
    ui_pool_watch: Mutex<Option<watch::Sender<Value>>>,
    activity: ActivityRegistry,
}

pub(crate) async fn serve_secure_pair(
    local: ServeConfig,
    remote: ServeConfig,
    access: Arc<AccessStore>,
    udp_bind: Option<SocketAddr>,
    udp_follow: bool,
    ready_file: Option<&std::path::Path>,
) -> Result<(), Error> {
    validate_config(&local)?;
    validate_config(&remote)?;
    if !local.bind.ip().is_loopback() {
        return Err(
            Error::new(ErrorKind::Usage).with_message("local administration must bind to loopback")
        );
    }
    if local.bind == remote.bind && local.bind.port() != 0 {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("local and remote listeners need different addresses"));
    }
    if remote.tls_cert.is_none() || remote.tls_key.is_none() {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("remote sharing requires a TLS certificate and key"));
    }
    let activity = ActivityRegistry::default();
    let pool_waiters = PoolWaiters::default();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let local_server = prepare_server_with_access(
        &local,
        Some(access.clone()),
        true,
        activity.clone(),
        shutdown_rx.clone(),
        pool_waiters.clone(),
    )
    .await?;
    let remote_server = prepare_server_with_access(
        &remote,
        Some(access.clone()),
        false,
        activity,
        shutdown_rx.clone(),
        pool_waiters.clone(),
    )
    .await?;
    let local_listener = tokio::net::TcpListener::bind(local.bind)
        .await
        .map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to bind local administration listener")
                .with_source(err)
        })?;
    let remote_listener = tokio::net::TcpListener::bind(remote.bind)
        .await
        .map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to bind remote HTTPS listener")
                .with_source(err)
        })?;
    let udp_listener = match udp_bind {
        Some(address) => Some(crate::udp_input::bind(address).await?),
        None => None,
    };
    let process_shutdown = shutdown_signal();
    access.write_local_bind(local_listener.local_addr().map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message("failed to inspect local listener")
            .with_source(err)
    })?)?;
    let remote_address = remote_listener.local_addr().map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message("failed to inspect HTTPS listener")
            .with_source(err)
    })?;
    let remote_url = access.shared_address().map(str::to_owned).or_else(|| {
        remote_address
            .ip()
            .is_loopback()
            .then(|| format!("https://{remote_address}"))
    });
    let registered = crate::serve_registry::register(
        &local.pool_dir,
        local_listener.local_addr().map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to inspect local listener")
                .with_source(err)
        })?,
        remote_url,
    )?;
    let registration = registered.registration.clone();
    let status_route = Router::new()
        .route(
            crate::serve_registry::STATUS_PATH,
            get(move || {
                let registration = registration.clone();
                async move { Json(registration) }
            }),
        )
        .layer(middleware::from_fn(local_request_guard));
    let local_app = local_server.app.merge(status_route);
    let remote_tls = remote_server.tls_config.ok_or_else(|| {
        Error::new(ErrorKind::Internal).with_message("remote TLS was not configured")
    })?;
    let local_address = local_listener.local_addr().map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message("failed to inspect local listener")
            .with_source(err)
    })?;
    eprintln!(
        "Serving {}",
        crate::cli::output_support::human_literal(&local.pool_dir.display().to_string())
    );
    eprintln!("Local: http://{local_address}/ui");
    eprintln!("Remote listener: {remote_address}");
    if remote_address.ip().is_unspecified() {
        eprintln!(
            "Remote listener accepts connections on all interfaces; use --remote-bind to select an interface."
        );
    }
    if let Some(address) = access.shared_address() {
        eprintln!("Remote HTTPS: {address}");
    } else if remote_address.ip().is_unspecified() {
        eprintln!("Remote address: pass SERVER as the HTTPS URL clients will use");
    } else {
        eprintln!("Remote HTTPS: https://{remote_address}");
    }
    if let Some(socket) = &udp_listener {
        let address = socket.local_addr().map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to inspect UDP listener")
                .with_source(err)
        })?;
        eprintln!("UDP input: {address} (JSON or raw bytes, served pool directory)");
        eprintln!("UDP delivery may lose, duplicate, or reorder messages.");
        eprintln!(
            "Maximum UDP message size: 65507 bytes including routing. Larger messages are discarded."
        );
        eprintln!("Sending does not confirm storage. UDP has no authentication or encryption.");
        if udp_follow {
            eprintln!(
                "UDP follow is enabled: anyone who can reach this socket can read served pools."
            );
        }
        if !address.ip().is_loopback() {
            eprintln!("Allow only trusted senders through a protected network.");
        }
        if address.ip().is_unspecified() {
            eprintln!(
                "UDP input accepts messages on all interfaces; use --udp=ADDRESS to select an interface."
            );
        }
    }
    eprintln!(
        "Create access: plasmite --dir {} access invite NAME",
        crate::cli::output_support::human_literal(&local.pool_dir.display().to_string())
    );
    let mut listeners = JoinSet::new();
    listeners.spawn(serve_plain(
        local_listener,
        local_app,
        wait_for_shutdown(shutdown_rx.clone()),
    ));
    listeners.spawn(serve_tls(
        remote_listener,
        remote_server.app,
        remote_tls,
        wait_for_shutdown(shutdown_rx.clone()),
    ));
    if let Some(socket) = udp_listener {
        listeners.spawn(crate::udp_input::run(
            socket,
            LocalClient::new().with_pool_dir(&local.pool_dir),
            shutdown_rx,
            udp_follow,
            test_limit(
                "PLASMITE_TEST_UDP_SUBSCRIPTION_LIMIT",
                UDP_SUBSCRIPTION_LIMIT,
            ),
            pool_waiters,
        ));
    }
    // Publish readiness only after every listener has bound and started.
    // Keep the existing ready-file value (the HTTPS address).
    let readiness_error = notify_ready_address(ready_file, remote_address).err();
    await_listeners(listeners, shutdown_tx, process_shutdown, readiness_error).await
}

// A failed listener still gives its peers time to finish their ordinary shutdown.
async fn await_listeners(
    mut listeners: JoinSet<Result<(), Error>>,
    shutdown_tx: watch::Sender<bool>,
    process_shutdown: impl Future<Output = ()>,
    mut error: Option<Error>,
) -> Result<(), Error> {
    tokio::pin!(process_shutdown);
    let mut stopping = error.is_some();
    if stopping {
        shutdown_tx.send_replace(true);
    }
    while !listeners.is_empty() {
        tokio::select! {
            _ = &mut process_shutdown, if !stopping => {
                stopping = true;
                shutdown_tx.send_replace(true);
            }
            outcome = listeners.join_next() => {
                let failure = match outcome {
                    Some(Ok(result)) => result.err(),
                    Some(Err(err)) => Some(Error::new(ErrorKind::Internal)
                        .with_message("server listener task failed").with_source(err)),
                    None => None,
                };
                if error.is_none() { error = failure; }
                stopping = true;
                shutdown_tx.send_replace(true);
            }
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    Ok(())
}

fn notify_ready_address(path: Option<&std::path::Path>, addr: SocketAddr) -> Result<(), Error> {
    let Some(path) = path else {
        return Ok(());
    };
    use std::io::Write;
    tempfile::NamedTempFile::new_in(path.parent().unwrap_or(std::path::Path::new(".")))
        .and_then(|mut file| {
            write!(file, "{addr}")?;
            file.persist(path).map_err(|err| err.error)?;
            Ok(())
        })
        .map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to publish bound server address")
                .with_path(path)
                .with_source(err)
        })
}

#[test]
fn readiness_keeps_unrelated_sibling_files() {
    let dir = tempfile::tempdir().unwrap();
    let sibling = dir.path().join("ready.tmp");
    std::fs::write(&sibling, "keep").unwrap();
    let path = dir.path().join("ready.json");
    notify_ready_address(Some(&path), "127.0.0.1:1234".parse().unwrap()).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "127.0.0.1:1234");
    assert_eq!(std::fs::read_to_string(sibling).unwrap(), "keep");
}

struct PreparedServer {
    app: Router,
    tls_config: Option<Arc<ServerConfig>>,
}

async fn prepare_server_with_access(
    config: &ServeConfig,
    secure_access: Option<Arc<AccessStore>>,
    local_admin: bool,
    activity: ActivityRegistry,
    shutdown: watch::Receiver<bool>,
    pool_waiters: PoolWaiters,
) -> Result<PreparedServer, Error> {
    validate_config(config)?;

    init_tracing();

    let max_body_bytes: usize = config
        .max_body_bytes
        .try_into()
        .map_err(|_| Error::new(ErrorKind::Usage).with_message("--max-body-bytes is too large"))?;

    let tls_config = build_tls_config(config).await?;

    let oauth = if local_admin {
        None
    } else {
        secure_access
            .as_ref()
            .map(|access| OauthService::open(access.clone()))
            .transpose()?
            .flatten()
    };
    let browser_sessions = BrowserSessions::new(if local_admin {
        None
    } else {
        secure_access.clone()
    })?;
    let state = Arc::new(AppState {
        client: LocalClient::new().with_pool_dir(config.pool_dir.clone()),
        secure_access,
        oauth: oauth.clone(),
        browser_sessions,
        local_admin,
        max_tail_timeout_ms: config.max_tail_timeout_ms,
        max_concurrent_tails: config.max_concurrent_tails,
        tail_semaphore: Arc::new(Semaphore::new(config.max_concurrent_tails)),
        mcp_semaphore: Arc::new(Semaphore::new(MCP_REQUEST_LIMIT)),
        fetch_semaphore: Arc::new(Semaphore::new(FETCH_LIMIT)),
        storage_executor: StorageExecutor::new(SHORT_STORAGE_LIMIT),
        pool_waiters,
        ui_pool_watch: Mutex::new(None),
        activity,
    });

    let mut app = Router::new()
        .route("/", get(ui_index))
        .route("/healthz", get(healthz))
        .route("/v0/access/invite", post(access_invite))
        .route("/v0/access/keys", get(access_keys))
        .route("/v0/access/revoke", post(access_revoke))
        .route("/v0/access/check", get(access_check))
        .route("/v0/access/status", get(access_status))
        .route(
            "/browser/session",
            get(browser_session_status)
                .post(browser_login)
                .delete(browser_logout),
        )
        .route(
            "/mcp",
            post(mcp_post)
                .get(mcp_get)
                .layer(Extension(shutdown.clone())),
        )
        .route("/ui", get(ui_index))
        .route("/ui/map", get(ui_map))
        .route("/ui/assets/inconsolata.woff2", get(ui_inconsolata))
        .route("/ui/assets/common.js", get(ui_common_js))
        .route("/ui/pools/:pool", get(ui_pool))
        .route("/access", get(ui_access))
        .route("/v0/pools", axum::routing::any(upgrade_pool_protocol))
        .route(
            "/v0/pools/*legacy",
            axum::routing::any(upgrade_pool_protocol),
        )
        .route("/v0/ui/*legacy", axum::routing::any(upgrade_pool_protocol))
        .route(
            "/v0/browser/session",
            axum::routing::any(upgrade_pool_protocol),
        )
        .route("/v2", axum::routing::any(upgrade_pool_protocol))
        .route("/v2/*legacy", axum::routing::any(upgrade_pool_protocol))
        .route("/ui/activity", get(ui_activity))
        .merge(http_v2::routes(shutdown))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            observe_activity,
        ))
        .with_state(state.clone())
        .layer(TraceLayer::new_for_http());

    if let Some(oauth) = oauth {
        app = app.merge(oauth.router());
    }
    app = app.fallback(|| async { StatusCode::NOT_FOUND });

    if local_admin {
        app = app.layer(middleware::from_fn(local_request_guard));
    } else {
        app = app.layer(middleware::from_fn_with_state(state, remote_browser_guard));
    }

    app = app
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .layer(RequestBodyTimeoutLayer::new(REQUEST_BODY_TIMEOUT))
        .layer(middleware::from_fn_with_state(
            max_body_bytes,
            report_body_limit,
        ))
        .layer(middleware::map_response(|mut response: Response| async {
            response
                .headers_mut()
                .insert("plasmite-version", HeaderValue::from_static("2"));
            response
        }));

    Ok(PreparedServer { app, tls_config })
}

async fn report_body_limit(
    State(limit): State<usize>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let length = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let response = next.run(request).await;
    if response.status() != StatusCode::PAYLOAD_TOO_LARGE {
        return response;
    }
    let message = match length {
        Some(length) if length > limit as u64 => {
            format!("request declares {length} bytes and the limit is {limit} bytes")
        }
        _ => format!(
            "request body uses at least {} bytes and the limit is {limit} bytes",
            limit.saturating_add(1)
        ),
    };
    error_response_with_status(
        Error::new(ErrorKind::Usage).with_message(message),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
}

async fn observe_activity(
    State(state): State<Arc<AppState>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned())
        .unwrap_or_default();
    if route != "/mcp" && !observes_pool_route(&route) {
        return next.run(request).await;
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let kind = if route == "/mcp" {
        "mcp"
    } else if request.headers().contains_key("sec-fetch-site")
        || request.headers().contains_key(header::ORIGIN)
        || request
            .headers()
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value.split(';').any(|part| {
                    part.trim()
                        .split_once('=')
                        .is_some_and(|(name, _)| name == COOKIE_NAME)
                })
            })
    {
        "browser"
    } else {
        "native"
    };
    let activity = state.activity.request(peer, request.headers(), kind);
    let method = request.method().to_string();
    let (mut parts, body) = request.into_parts();
    if observes_pool_route(&route)
        && let Ok(AxumPath(params)) =
            AxumPath::<BTreeMap<String, String>>::from_request_parts(&mut parts, &()).await
        && let Some(pool) = params.get("pool")
    {
        activity.pool(pool.clone(), format!("{method} {route}"));
    }
    parts.extensions.insert(activity.clone());
    let response = next.run(Request::from_parts(parts, body)).await;
    if !response.status().is_success() {
        return response;
    }
    activity.retain_for_response(response)
}

fn observes_pool_route(route: &str) -> bool {
    route.starts_with("/pools/:pool/")
}

async fn local_request_guard(request: Request<Body>, next: Next) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let Some(host) = host else {
        return reject_after_body(
            request,
            Error::new(ErrorKind::Permission).with_message("local request requires a Host header"),
        )
        .await;
    };
    let parsed_host = Url::parse(&format!("http://{host}/"));
    let host_is_local = parsed_host.as_ref().is_ok_and(|url| {
        let loopback = match url.host() {
            Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        loopback && url.username().is_empty() && url.password().is_none()
    });
    let origin_matches = match headers.get(header::ORIGIN) {
        None => true,
        Some(origin) => parsed_host.as_ref().is_ok_and(|host_url| {
            origin.to_str().is_ok_and(|origin| {
                Url::parse(origin).is_ok_and(|origin_url| origin_url.origin() == host_url.origin())
            })
        }),
    };
    if !host_is_local || !origin_matches {
        return reject_after_body(
            request,
            Error::new(ErrorKind::Permission).with_message("untrusted local request origin"),
        )
        .await;
    }
    next.run(request).await
}

async fn remote_browser_guard(
    State(state): State<Arc<AppState>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let browser_login =
        request.uri().path() == "/browser/session" && request.method() != Method::GET;
    let cookie_write = !matches!(*request.method(), Method::GET | Method::HEAD)
        && cookie_token(request.headers()).is_some()
        && !request.headers().contains_key(header::AUTHORIZATION);
    if (browser_login || cookie_write) && !same_origin(request.headers(), request.uri(), "https") {
        return reject_after_body(
            request,
            Error::new(ErrorKind::Permission).with_message("untrusted browser request origin"),
        )
        .await;
    }
    // Check permission before the extractors buffer or parse the body.
    let path = request.uri().path();
    let protected_pool = path == "/pools" || path.starts_with("/pools/");
    if protected_pool && let Err(err) = authorize(request.headers(), &state) {
        drain_rejected_body(request).await;
        return error_response(err);
    }
    if path == "/mcp"
        && request.method() == Method::POST
        && let Some(oauth) = &state.oauth
    {
        let bearer = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        if bearer.and_then(|value| oauth.grant(value)).is_none() {
            drain_rejected_body(request).await;
            return oauth.challenge();
        }
    }
    next.run(request).await
}

/// Largest request body a guard reads before it rejects the request.
const REJECTED_BODY_DRAIN_BYTES: usize = 64 * 1024;

/// Rejects a request with 403 after reading its body.
///
/// When a response goes out before the request body arrives, hyper closes the
/// connection, and body bytes that arrive after the close make the kernel reset
/// it. The reset can destroy the response before the client reads it. Reading
/// the body first keeps the connection open. Bodies over the cap still close it.
async fn reject_after_body(request: Request<Body>, err: Error) -> Response {
    drain_rejected_body(request).await;
    error_response_with_status(err, StatusCode::FORBIDDEN)
}

async fn drain_rejected_body(request: Request<Body>) {
    // A client must not keep a rejected request alive by withholding its body.
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        axum::body::to_bytes(request.into_body(), REJECTED_BODY_DRAIN_BYTES),
    )
    .await;
}

fn same_origin(headers: &HeaderMap, uri: &Uri, scheme: &str) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next().and_then(|value| value.to_str().ok());
    if hosts.next().is_some() {
        return false;
    }
    let authority = uri.authority().map(|value| value.as_str());
    let host = match (host, authority) {
        (Some(host), Some(authority)) if host.eq_ignore_ascii_case(authority) => host,
        (Some(host), None) => host,
        (None, Some(authority)) => authority,
        _ => return false,
    };
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    if origins.next().is_some() {
        return false;
    }
    let expected = Url::parse(&format!("{scheme}://{host}/"));
    let actual = Url::parse(origin);
    expected.as_ref().is_ok_and(|expected| {
        actual.as_ref().is_ok_and(|actual| {
            expected.username().is_empty()
                && expected.password().is_none()
                && actual.username().is_empty()
                && actual.password().is_none()
                && expected.origin() == actual.origin()
        })
    })
}

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers.get_all(header::COOKIE).iter().find_map(|header| {
        header.to_str().ok()?.split(';').find_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            (name == COOKIE_NAME
                && value.len() == 64
                && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then_some(value)
        })
    })
}

fn validate_config(config: &ServeConfig) -> Result<(), Error> {
    if config.tls_cert.is_some() != config.tls_key.is_some() {
        return Err(
            Error::new(ErrorKind::Usage).with_message("TLS requires both --tls-cert and --tls-key")
        );
    }
    if config.max_body_bytes == 0 || config.max_body_bytes > usize::MAX as u64 {
        return Err(Error::new(ErrorKind::Usage).with_message(format!(
            "--max-body-bytes {} must be greater than zero and at most {}",
            config.max_body_bytes,
            usize::MAX
        )));
    }
    if config.max_tail_timeout_ms == 0 {
        return Err(
            Error::new(ErrorKind::Usage).with_message("read timeout must be greater than zero")
        );
    }
    if config.max_concurrent_tails == 0 {
        return Err(
            Error::new(ErrorKind::Usage).with_message("live read limit must be greater than zero")
        );
    }
    Ok(())
}

async fn build_tls_config(config: &ServeConfig) -> Result<Option<Arc<ServerConfig>>, Error> {
    if let (Some(cert), Some(key)) = (&config.tls_cert, &config.tls_key) {
        let tls = load_tls_config_from_pem(cert, key)?;
        return Ok(Some(Arc::new(tls)));
    }

    Ok(None)
}

fn load_tls_config_from_pem(cert_path: &Path, key_path: &Path) -> Result<ServerConfig, Error> {
    let certs = load_certificates_from_pem(cert_path)?;
    let key_bytes = std::fs::read(key_path).map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message("failed to read TLS key")
            .with_path(key_path)
            .with_source(err)
    })?;

    let key = PrivateKeyDer::from_pem_reader(key_bytes.as_slice()).map_err(|err| match err {
        PemError::NoItemsFound => Error::new(ErrorKind::Usage)
            .with_message("TLS key file contains no private key")
            .with_path(key_path),
        _ => Error::new(ErrorKind::Io)
            .with_message("failed to parse TLS key")
            .with_path(key_path)
            .with_source(err),
    })?;

    build_server_config(certs, key)
}

pub(crate) fn validate_tls_files(cert_path: &Path, key_path: &Path) -> Result<(), Error> {
    load_tls_config_from_pem(cert_path, key_path).map(|_| ())
}

fn load_certificates_from_pem(cert_path: &Path) -> Result<Vec<CertificateDer<'static>>, Error> {
    let cert_bytes = std::fs::read(cert_path).map_err(|err| {
        Error::new(ErrorKind::Io)
            .with_message("failed to read TLS certificate")
            .with_path(cert_path)
            .with_source(err)
    })?;

    let certs = CertificateDer::pem_slice_iter(&cert_bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| {
            Error::new(ErrorKind::Io)
                .with_message("failed to parse TLS certificate")
                .with_path(cert_path)
                .with_source(err)
        })?;
    if certs.is_empty() {
        return Err(Error::new(ErrorKind::Usage)
            .with_message("TLS certificate file contains no certificates")
            .with_path(cert_path));
    }
    Ok(certs)
}

fn build_server_config(
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<ServerConfig, Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| {
            Error::new(ErrorKind::Usage)
                .with_message("invalid TLS certificate or key")
                .with_source(err)
        })?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

async fn serve_plain(
    listener: tokio::net::TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()>,
) -> Result<(), Error> {
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = shutdown_rx.await;
    })
    .into_future();
    tokio::pin!(server);

    tokio::select! {
        result = &mut server => {
            result.map_err(|err| {
                Error::new(ErrorKind::Io)
                    .with_message("server failed")
                    .with_source(err)
            })?;
        }
        _ = shutdown => {
            let _ = shutdown_tx.send(());
            match tokio::time::timeout(Duration::from_secs(10), &mut server).await {
                Ok(result) => result.map_err(|err| {
                    Error::new(ErrorKind::Io)
                        .with_message("server failed")
                        .with_source(err)
                })?,
                Err(_) => {
                    return Err(Error::new(ErrorKind::Io).with_message("server shutdown timed out"));
                }
            }
        }
    };
    Ok(())
}

#[cfg(unix)]
fn tls_connection_limit_from_descriptors(open_file_limit: libc::rlim_t) -> usize {
    // Leave half the descriptors for files, local requests, and other sockets.
    (open_file_limit / 2).clamp(1, MAX_TLS_CONNECTIONS as libc::rlim_t) as usize
}

fn tls_connection_limit() -> usize {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // Both calls use an initialized rlimit value owned by this thread.
        unsafe {
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
                let requested = limit
                    .rlim_max
                    .min((2 * MAX_TLS_CONNECTIONS) as libc::rlim_t);
                if limit.rlim_cur < requested {
                    let raised = libc::rlimit {
                        rlim_cur: requested,
                        ..limit
                    };
                    if libc::setrlimit(libc::RLIMIT_NOFILE, &raised) == 0 {
                        limit = raised;
                    }
                }
                return tls_connection_limit_from_descriptors(limit.rlim_cur);
            }
        }
    }
    MAX_TLS_CONNECTIONS
}

async fn serve_tls(
    listener: tokio::net::TcpListener,
    app: Router,
    tls_config: Arc<ServerConfig>,
    shutdown: impl Future<Output = ()>,
) -> Result<(), Error> {
    let acceptor = TlsAcceptor::from(tls_config);
    let mut builder = AutoBuilder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(REQUEST_HEADER_TIMEOUT);
    builder
        .http2()
        .timer(TokioTimer::new())
        .keep_alive_interval(Duration::from_secs(15))
        .keep_alive_timeout(Duration::from_secs(10));
    let mut make_service = app.into_make_service_with_connect_info::<SocketAddr>();
    let connection_limit = tls_connection_limit();
    let mut tasks = JoinSet::new();

    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = tasks.join_next(), if !tasks.is_empty() => {},
            accept = listener.accept() => {
                let (stream, peer_addr) = match accept {
                    Ok(result) => result,
                    Err(err) => {
                        tracing::warn!("failed to accept TLS connection: {err}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };

                if tasks.len() >= connection_limit {
                    drop(stream);
                    continue;
                }

                // Send small stream frames without waiting to coalesce TCP writes.
                if let Err(error) = stream.set_nodelay(true) {
                    tracing::debug!(%error, "could not disable Nagle on a TLS socket");
                }

                let service = match make_service.call(peer_addr).await {
                    Ok(service) => service,
                    Err(_) => continue,
                };

                let acceptor = acceptor.clone();
                let builder = builder.clone();
                tasks.spawn(async move {
                    let tls_stream = match tokio::time::timeout(
                        TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream),
                    ).await {
                        Ok(Ok(stream)) => stream,
                        _ => return,
                    };
                    let io = TokioIo::new(tls_stream);
                    let service = TowerToHyperService::new(service);
                    let _ = builder.serve_connection_with_upgrades(io, service).await;
                });
            }
        }
    }

    let drain = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(Duration::from_secs(10), drain)
        .await
        .is_err()
    {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }

    Ok(())
}

fn init_tracing() {
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .try_init();
}

#[cfg(unix)]
fn shutdown_signal() -> impl Future<Output = ()> {
    use tokio::signal::unix::{SignalKind, signal};
    // A supervisor can interrupt us as soon as it sees the ready file,
    // before the runtime polls this future for the first time.
    let mut interrupt = signal(SignalKind::interrupt()).expect("install SIGINT handler");
    let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    }
}

#[cfg(windows)]
async fn shutdown_signal() {
    if crate::serve_service::windows::registry_directory().is_some() {
        crate::serve_service::windows::shutdown_requested().await;
        return;
    }
    let mut ctrl_break = tokio::signal::windows::ctrl_break().expect("install Ctrl+Break handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = ctrl_break.recv() => {}
    }
}

#[cfg(not(any(unix, windows)))]
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn wait_for_revocation(grant: Option<&AccessGrant>) {
    match grant {
        Some(grant) => grant.revoked().await,
        None => std::future::pending().await,
    }
}

pub(crate) async fn wait_for_shutdown(mut shutdown: watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow_and_update() {
            return;
        }
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

fn authorize(headers: &HeaderMap, state: &AppState) -> Result<Option<AccessGrant>, Error> {
    if state.local_admin {
        return Ok(None);
    }
    if let Some(token) = cookie_token(headers)
        && !headers.contains_key(header::AUTHORIZATION)
    {
        return state
            .browser_sessions
            .grant(token)
            .map(Some)
            .ok_or_else(|| {
                Error::new(ErrorKind::Permission).with_message("browser session ended")
            });
    }
    authorize_bearer(headers, state)
}

fn authorize_write(headers: &HeaderMap, state: &AppState) -> Result<Option<AccessGrant>, Error> {
    let grant = authorize(headers, state)?;
    if grant.as_ref().is_some_and(AccessGrant::read_only) {
        return Err(Error::new(ErrorKind::Permission).with_message("access key is read-only"));
    }
    Ok(grant)
}

fn authorize_bearer(headers: &HeaderMap, state: &AppState) -> Result<Option<AccessGrant>, Error> {
    if state.local_admin {
        return Ok(None);
    }
    if let Some(access) = &state.secure_access {
        let Some(value) = headers.get(axum::http::header::AUTHORIZATION) else {
            return Err(Error::new(ErrorKind::Permission).with_message("missing access key"));
        };
        let secret = value
            .to_str()
            .ok()
            .and_then(|value| value.strip_prefix("Bearer "));
        return secret
            .and_then(|secret| access.authorize_secret(secret))
            .map(Some)
            .ok_or_else(|| Error::new(ErrorKind::Permission).with_message("invalid access key"));
    }
    Err(Error::new(ErrorKind::Permission).with_message("secure access is unavailable"))
}

#[derive(Deserialize)]
struct InviteRequest {
    name: String,
    server_fingerprint: String,
    #[serde(default)]
    mode: AccessMode,
}

async fn access_invite(
    State(state): State<Arc<AppState>>,
    Json(request): Json<InviteRequest>,
) -> Response {
    let access = match local_access(&state, &request.server_fingerprint) {
        Ok(access) => access,
        Err(err) => return error_response(err),
    };
    match access.issue(&request.name, request.mode) {
        Ok(access_key) => json_response(json!({"access_key": access_key})),
        Err(err) => error_response(err),
    }
}

fn local_access<'a>(state: &'a AppState, fingerprint: &str) -> Result<&'a AccessStore, Error> {
    if !state.local_admin {
        return Err(
            Error::new(ErrorKind::Permission).with_message("access administration is local only")
        );
    }
    let access = state
        .secure_access
        .as_deref()
        .ok_or_else(|| Error::new(ErrorKind::Usage).with_message("secure sharing is not active"))?;
    if fingerprint != access.fingerprint() {
        return Err(Error::new(ErrorKind::Permission)
            .with_message("local server does not own the selected pool directory"));
    }
    Ok(access)
}

async fn access_keys(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let fingerprint = headers
        .get("x-plasmite-server-fingerprint")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let access = match local_access(&state, fingerprint) {
        Ok(access) => access,
        Err(err) => return error_response(err),
    };
    match access.list() {
        Ok(keys) => json_response(json!({"keys": keys})),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
struct RevokeRequest {
    id: String,
    server_fingerprint: String,
}

async fn access_revoke(
    State(state): State<Arc<AppState>>,
    Json(request): Json<RevokeRequest>,
) -> Response {
    let access = match local_access(&state, &request.server_fingerprint) {
        Ok(access) => access,
        Err(err) => return error_response(err),
    };
    match access.revoke(&request.id) {
        Ok(()) => json_response(json!({"revoked": true, "id": request.id})),
        Err(err) => error_response(err),
    }
}

async fn access_check(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    match authorize_bearer(&headers, &state) {
        Ok(_) => json_response(json!({"accepted": true})),
        Err(err) => error_response(err),
    }
}

async fn access_status(State(state): State<Arc<AppState>>) -> Response {
    if !state.local_admin {
        return error_response(
            Error::new(ErrorKind::Permission).with_message("access administration is local only"),
        );
    }
    let directory = match state.client.pool_dir() {
        Ok(directory) => directory,
        Err(err) => return error_response(err),
    };
    let pool_dir_identity = match crate::serve_registry::directory_identity(directory) {
        Ok(identity) => identity,
        Err(err) => return error_response(err),
    };
    // The pool directory and this machine's addresses let the page show the
    // exact command to start sharing.
    let pool_dir = directory.display().to_string();
    let addresses = share_addresses::candidates();
    let Some(access) = &state.secure_access else {
        return json_response(json!({
            "ready": false,
            "pool_dir": pool_dir,
        "pool_dir_identity": pool_dir_identity,
            "addresses": addresses,
            "next_action": "Start secure serving with --shared-address to invite others."
        }));
    };
    json_response(json!({
        "ready": access.shared_address().is_some(),
        "pool_dir": pool_dir,
        "pool_dir_identity": pool_dir_identity,
        "addresses": addresses,
        "server_fingerprint": access.fingerprint(),
        "read_only_keys": true,
        "shared_address": access.shared_address(),
        "next_action": if access.shared_address().is_none() {
            Some("Restart with --shared-address to tell recipients where to connect.")
        } else {
            None
        }
    }))
}

#[derive(Deserialize)]
struct BrowserLoginRequest {
    access_key: String,
}

async fn browser_login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<BrowserLoginRequest>,
) -> Response {
    if state.local_admin {
        return error_response(
            Error::new(ErrorKind::Permission)
                .with_message("browser key login is available on the HTTPS listener"),
        );
    }
    let Some(access) = &state.secure_access else {
        return error_response(
            Error::new(ErrorKind::Permission).with_message("secure access is unavailable"),
        );
    };
    let Some((key_id, _)) = access.authorize_key(&request.access_key) else {
        return error_response(
            Error::new(ErrorKind::Permission).with_message("invalid access key"),
        );
    };
    let token = match state.browser_sessions.create(&key_id) {
        Ok(token) => token,
        Err(err) => return error_response(err),
    };
    let mut response = json_response(json!({"authenticated": true}));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!(
            "{COOKIE_NAME}={token}; Path=/; Max-Age={}; Secure; HttpOnly; SameSite=Strict",
            LIFETIME.as_secs()
        ))
        .expect("session cookie is ASCII"),
    );
    response
}

async fn browser_session_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if state.local_admin {
        return json_response(json!({"authenticated": true, "local": true, "read_only": false}));
    }
    match cookie_token(&headers).and_then(|token| state.browser_sessions.grant(token)) {
        Some(grant) => {
            let mut response = json_response(json!({
                "authenticated": true, "local": false, "read_only": grant.read_only()
            }));
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        None => {
            error_response(Error::new(ErrorKind::Permission).with_message("browser session ended"))
        }
    }
}

async fn browser_logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie_token(&headers)
        && let Err(err) = state.browser_sessions.remove(token)
    {
        return error_response(err);
    }
    let mut response = json_response(json!({"authenticated": false}));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "plasmite_session=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Strict",
        ),
    );
    response
}

#[derive(Debug, Deserialize)]
struct CreatePoolRequest {
    pool: String,
    size_bytes: Option<u64>,
    #[serde(flatten)]
    description: plasmite::api::PoolDescription,
}

#[derive(Debug, Deserialize)]
struct AppendRequest {
    data: Box<serde_json::value::RawValue>,
    source: Option<String>,
    tags: Option<Vec<String>>,
    durability: Option<String>,
    #[serde(default)]
    meta: AppendMetadata,
}

impl AppendRequest {
    fn prepare(self, sender: Option<String>) -> Result<plasmite::view::MessageView, Error> {
        if self.source.is_some() && self.meta.source.is_some() {
            return Err(Error::new(ErrorKind::Usage)
                .with_message("send source in one place, either source or meta.source"));
        }
        plasmite::view::MessageView::from_typed_json_bytes(
            &self.data,
            self.tags.unwrap_or_default(),
            self.source.or(self.meta.source),
            sender,
            self.meta.types,
        )
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppendMetadata {
    #[serde(default)]
    types: std::collections::BTreeMap<String, String>,
    source: Option<String>,
}

async fn healthz() -> Response {
    json_response(json!({ "ok": true }))
}

async fn mcp_get() -> Response {
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

async fn mcp_post(
    State(state): State<Arc<AppState>>,
    Extension(shutdown): Extension<watch::Receiver<bool>>,
    uri: Uri,
    headers: HeaderMap,
    activity: Option<Extension<RequestActivity>>,
    payload: Result<Json<Box<serde_json::value::RawValue>>, JsonRejection>,
) -> Response {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let grant = if state.local_admin {
        None
    } else if let Some(oauth) = &state.oauth {
        match bearer.and_then(|token| oauth.grant(token)) {
            Some(grant) => Some(grant),
            None => return oauth.challenge(),
        }
    } else {
        return error_response_with_status(
            Error::new(ErrorKind::Permission)
                .with_message("direct MCP requires a configured shared HTTPS address"),
            StatusCode::SERVICE_UNAVAILABLE,
        );
    };
    if let Err(err) = validate_mcp_origin_header(&headers) {
        return error_response_with_status(err, StatusCode::FORBIDDEN);
    }
    if headers.contains_key(header::ORIGIN)
        && !same_origin(
            &headers,
            &uri,
            if state.local_admin { "http" } else { "https" },
        )
    {
        return error_response_with_status(
            Error::new(ErrorKind::Permission)
                .with_message("forbidden: MCP Origin does not match Host"),
            StatusCode::FORBIDDEN,
        );
    }
    let (payload, feed_error) = match payload {
        Ok(Json(payload)) => match plasmite::mcp::parse_jsonrpc_line(payload.get()) {
            Ok(request) => request,
            Err(_) => {
                return mcp_request_error(
                    &Value::Null,
                    StatusCode::BAD_REQUEST,
                    -32700,
                    "invalid JSON",
                );
            }
        },
        Err(JsonRejection::JsonSyntaxError(_)) => {
            return mcp_request_error(
                &Value::Null,
                StatusCode::BAD_REQUEST,
                -32700,
                "invalid JSON",
            );
        }
        Err(rejection) => return rejection.into_response(),
    };
    if is_jsonrpc_response_payload(&payload) {
        return mcp_request_error(
            &payload,
            StatusCode::BAD_REQUEST,
            -32600,
            "JSON-RPC responses are not accepted",
        );
    }
    let modern = match validate_mcp_request_headers(&headers, &payload) {
        Ok(modern) => modern,
        Err(response) => return response,
    };
    if modern && payload.get("id").is_none() {
        return mcp_request_error(
            &payload,
            StatusCode::BAD_REQUEST,
            -32600,
            "HTTP MCP only accepts requests",
        );
    }

    if modern && payload["method"] == "events/stream" {
        let authorization = grant.zip(state.oauth.clone().zip(bearer.map(str::to_owned)));
        return mcp_events::open(state, shutdown, authorization, activity, payload).await;
    }

    if let Some(request) = HostedFollowRequest::parse(&payload, modern) {
        if let Some(Extension(activity)) = &activity
            && let Some((pool, operation)) = mcp_activity_pool(&payload)
        {
            activity.pool(pool, operation);
        }
        let result = tokio::select! {
            biased;
            _ = wait_for_revocation(grant.as_ref()) => mcp_revoked_tool_result(),
            _ = wait_for_shutdown(shutdown) => HostedFollow::error(
                Error::new(ErrorKind::Io).with_message("server is shutting down"),
            ),
            result = wait_for_mcp_messages(&state, &request) => result,
        };
        return json_response(request.response(result, modern));
    }

    let permit = match acquire_short_permit(&state.mcp_semaphore, || {
        Error::new(ErrorKind::Busy)
            .with_message(format!(
                "too many concurrent MCP requests at the server limit of {MCP_REQUEST_LIMIT}"
            ))
            .with_hint("Retry after an in-flight MCP request completes.")
    })
    .await
    {
        Ok(permit) => permit,
        Err(err) => return error_response(err),
    };
    if let Err(err) = check_grant(grant.as_ref()) {
        return error_response(err);
    }
    let dispatch_state = state.clone();
    if let Some(Extension(activity)) = &activity
        && let Some((pool, operation)) = mcp_activity_pool(&payload)
    {
        activity.pool(pool, operation);
    }
    let dispatch = tokio::task::spawn_blocking(move || {
        let _activity = activity;
        let _permit = permit;
        let handler = ServeMcpHandler::new(dispatch_state.client.clone()).with_grant(grant);
        let mut dispatcher = McpDispatcher::new(handler);
        dispatcher.dispatch_checked_value(payload, !modern, feed_error)
    })
    .await;
    let outcome = match dispatch {
        Ok(outcome) => outcome,
        Err(err) => {
            return error_response(
                Error::new(ErrorKind::Internal)
                    .with_message("MCP request task failed")
                    .with_source(err),
            );
        }
    };

    match outcome {
        DispatchOutcome::NoResponse => StatusCode::ACCEPTED.into_response(),
        DispatchOutcome::Response(response) => {
            let status = match response.error.as_ref().map(|error| error.code) {
                Some(-32601) if modern => StatusCode::NOT_FOUND,
                Some(-32022..=-32020) => StatusCode::BAD_REQUEST,
                Some(-32602 | -32600) if modern => StatusCode::BAD_REQUEST,
                _ => StatusCode::OK,
            };
            let mut reply = json_response(response);
            *reply.status_mut() = status;
            reply
        }
    }
}

fn mcp_activity_pool(payload: &Value) -> Option<(String, String)> {
    match payload.get("method")?.as_str()? {
        "tools/call" => {
            let name = payload.pointer("/params/name")?.as_str()?;
            if !matches!(
                name,
                "plasmite_pool_delete" | "plasmite_feed" | "plasmite_fetch" | "plasmite_follow"
            ) {
                return None;
            }
            let pool = payload.pointer("/params/arguments/pool")?.as_str()?;
            pool_ref_from_request(pool).ok()?;
            Some((pool.to_owned(), name.to_owned()))
        }
        "resources/read" => {
            let uri = payload.pointer("/params/uri")?.as_str()?;
            let pool = uri.strip_prefix("plasmite:///pools/")?;
            pool_ref_from_request(pool).ok()?;
            Some((pool.to_owned(), "resources/read".to_owned()))
        }
        _ => None,
    }
}

async fn wait_for_mcp_messages(state: &AppState, request: &HostedFollowRequest) -> ToolCallResult {
    let _permit = match acquire_tail_permit(state) {
        Ok(permit) => permit,
        Err(error) => return mcp_wait_busy_tool_result(error),
    };
    let selection = match request.selection() {
        Ok(selection) => selection,
        Err(error) => return error,
    };
    let wait = selection.wait();
    let client = state.client.clone();
    let waiters = state.pool_waiters.clone();
    let (mut follow, mut changes) = match state
        .pool_waiters
        .read(move || {
            let (pool, changes) = waiters.subscribe_owned(selection.open_pool(&client)?)?;
            Ok((selection.open(pool)?, changes))
        })
        .await
    {
        Ok(opened) => opened,
        Err(error) => return HostedFollow::error(error),
    };
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        changes.acknowledge();
        let (returned, outcome) = match state
            .pool_waiters
            .read(move || {
                let outcome = follow.turn()?;
                Ok((follow, outcome))
            })
            .await
        {
            Ok(turn) => turn,
            Err(error) => return HostedFollow::error(error),
        };
        follow = returned;
        match outcome {
            FollowTurn::Done => return follow.finish(),
            FollowTurn::More => {}
            FollowTurn::Waiting => {
                if tokio::time::timeout_at(deadline, changes.changed())
                    .await
                    .is_err()
                {
                    return follow.finish();
                }
            }
        }
    }
}

struct ServeMcpHandler {
    inner: PlasmiteMcpHandler,
    grant: Option<AccessGrant>,
}

impl ServeMcpHandler {
    fn new(client: LocalClient) -> Self {
        Self {
            inner: PlasmiteMcpHandler::with_client(client),
            grant: None,
        }
    }

    fn with_grant(mut self, grant: Option<AccessGrant>) -> Self {
        self.inner = self
            .inner
            .with_cancel(grant.as_ref().map(AccessGrant::cancellation_flag))
            .with_sender(grant.as_ref().map(|grant| grant.sender().to_owned()));
        self.grant = grant;
        self
    }

    fn revoked(&self) -> bool {
        self.grant.as_ref().is_some_and(AccessGrant::is_revoked)
    }
}

impl McpHandler for ServeMcpHandler {
    fn event_catalog(&self) -> Option<&'static Value> {
        Some(mcp_events::catalog())
    }

    fn list_tools(&mut self) -> Result<Vec<McpTool>, McpJsonRpcError> {
        let mut tools = self.inner.list_tools()?;
        if self.grant.as_ref().is_some_and(AccessGrant::read_only) {
            tools.retain(|tool| {
                PlasmiteMcpHandler::tool_access(&tool.name) != Some(McpToolAccess::Write)
            });
        }
        Ok(tools)
    }

    fn call_tool(&mut self, request: ToolCallRequest) -> Result<ToolCallResult, McpJsonRpcError> {
        if self.revoked() {
            return Ok(mcp_revoked_tool_result());
        }
        let is_write = PlasmiteMcpHandler::tool_access(&request.name) == Some(McpToolAccess::Write);
        if is_write && self.grant.as_ref().is_some_and(AccessGrant::read_only) {
            return Ok(ToolCallResult::execution_error_with_structured(
                "access key is read-only",
                Some(json!({"error_kind": "Permission"})),
            ));
        }
        let result = self.inner.call_tool(request);
        if !is_write && self.revoked() {
            Ok(mcp_revoked_tool_result())
        } else {
            result
        }
    }

    fn list_resources(&mut self) -> Result<Vec<McpResource>, McpJsonRpcError> {
        if self.revoked() {
            return Err(McpJsonRpcError::invalid_request("access key was revoked"));
        }
        let result = self.inner.list_resources();
        if self.revoked() {
            Err(McpJsonRpcError::invalid_request("access key was revoked"))
        } else {
            result
        }
    }

    fn read_resource(
        &mut self,
        request: ResourceReadRequest,
    ) -> Result<ResourceReadResult, McpJsonRpcError> {
        if self.revoked() {
            return Err(McpJsonRpcError::invalid_request("access key was revoked"));
        }
        let result = self.inner.read_resource(request);
        if self.revoked() {
            Err(McpJsonRpcError::invalid_request("access key was revoked"))
        } else {
            result
        }
    }
}

fn mcp_revoked_tool_result() -> ToolCallResult {
    ToolCallResult::execution_error_with_structured(
        "access key was revoked",
        Some(json!({"error_kind": "Permission"})),
    )
}

fn mcp_wait_busy_tool_result(error: Error) -> ToolCallResult {
    ToolCallResult::execution_error_with_structured(
        format!("busy: {}", error.message().unwrap_or("the server is busy")),
        Some(json!({
            "error_kind": "Busy",
            "tool": "plasmite_follow",
            "hint": "Try again after a live read closes.",
        })),
    )
}

fn validate_mcp_request_headers(headers: &HeaderMap, payload: &Value) -> Result<bool, Response> {
    let method = payload.get("method").and_then(Value::as_str);
    let header_version = single_mcp_header(headers, "MCP-Protocol-Version")
        .map_err(|_| mcp_header_mismatch(payload, "invalid MCP-Protocol-Version header"))?;
    let modern = header_version == Some(MCP_PROTOCOL_VERSION)
        || headers.contains_key("Mcp-Method")
        || headers.contains_key("Mcp-Name")
        || method.is_some_and(|method| uses_modern_mcp(method, payload.get("params")));
    if !modern {
        return match header_version {
            Some(LEGACY_MCP_PROTOCOL_VERSION) => Ok(false),
            None if matches!(method, Some("initialize" | "notifications/initialized")) => Ok(false),
            Some(version) => Err(mcp_protocol_error(
                payload,
                StatusCode::BAD_REQUEST,
                McpJsonRpcError::unsupported_version(version),
            )),
            None => Err(mcp_header_mismatch(
                payload,
                "missing MCP-Protocol-Version header",
            )),
        };
    }
    let header_version = header_version
        .ok_or_else(|| mcp_header_mismatch(payload, "missing MCP-Protocol-Version header"))?;
    let Some(body_version) = request_protocol_version(payload) else {
        return Err(mcp_request_error(
            payload,
            StatusCode::BAD_REQUEST,
            -32602,
            "missing or invalid protocol version in params._meta",
        ));
    };
    if header_version != body_version {
        return Err(mcp_header_mismatch(
            payload,
            "MCP-Protocol-Version header must match params._meta",
        ));
    }
    if body_version != MCP_PROTOCOL_VERSION {
        return Err(mcp_protocol_error(
            payload,
            StatusCode::BAD_REQUEST,
            McpJsonRpcError::unsupported_version(body_version),
        ));
    }
    let header_method = single_mcp_header(headers, "Mcp-Method")
        .map_err(|_| mcp_header_mismatch(payload, "invalid Mcp-Method header"))?;
    if header_method.is_none() || header_method != method {
        return Err(mcp_header_mismatch(
            payload,
            "Mcp-Method header must match method",
        ));
    }
    let name_field = match method {
        Some(
            "tools/call" | "prompts/get" | "events/poll" | "events/stream" | "events/subscribe"
            | "events/unsubscribe",
        ) => Some("name"),
        Some("resources/read") => Some("uri"),
        _ => None,
    };
    if let Some(field) = name_field {
        let name = payload
            .get("params")
            .and_then(|params| params.get(field))
            .and_then(Value::as_str);
        let header_name = single_mcp_header(headers, "Mcp-Name")
            .and_then(|value| value.ok_or(()))
            .and_then(decode_mcp_header)
            .map_err(|_| mcp_header_mismatch(payload, "missing or invalid Mcp-Name header"))?;
        if name != Some(header_name.as_ref()) {
            return Err(mcp_header_mismatch(
                payload,
                "Mcp-Name header must match request name or URI",
            ));
        }
    }
    Ok(true)
}

fn decode_mcp_header(value: &str) -> Result<std::borrow::Cow<'_, str>, ()> {
    if let Some(encoded) = value
        .strip_prefix("=?base64?")
        .and_then(|text| text.strip_suffix("?="))
    {
        let decoded = STANDARD.decode(encoded).map_err(|_| ())?;
        return String::from_utf8(decoded)
            .map(std::borrow::Cow::Owned)
            .map_err(|_| ());
    }
    if value.trim() != value {
        return Err(());
    }
    Ok(std::borrow::Cow::Borrowed(value))
}

fn single_mcp_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values
        .next()
        .map(|value| value.to_str().map_err(|_| ()))
        .transpose()?;
    if values.next().is_some() {
        return Err(());
    }
    Ok(first)
}

fn mcp_header_mismatch(payload: &Value, message: &str) -> Response {
    mcp_request_error(payload, StatusCode::BAD_REQUEST, -32020, message)
}

fn mcp_request_error(payload: &Value, status: StatusCode, code: i32, message: &str) -> Response {
    mcp_protocol_error(payload, status, McpJsonRpcError::new(code, message))
}

fn mcp_protocol_error(payload: &Value, status: StatusCode, error: McpJsonRpcError) -> Response {
    let id = payload
        .get("id")
        .filter(|id| id.is_string() || id.as_i64().is_some())
        .cloned()
        .unwrap_or(Value::Null);
    (
        status,
        Json(json!({"jsonrpc":"2.0", "id":id, "error":error})),
    )
        .into_response()
}

fn validate_mcp_origin_header(headers: &HeaderMap) -> Result<(), Error> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let value = origin.to_str().map_err(|_| {
        Error::new(ErrorKind::Permission)
            .with_message("forbidden: invalid Origin header")
            .with_hint("Send a valid Origin URI or omit Origin.")
    })?;
    let parsed = Url::parse(value).map_err(|_| {
        Error::new(ErrorKind::Permission)
            .with_message("forbidden: invalid Origin header")
            .with_hint("Send a valid Origin URI or omit Origin.")
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(
            Error::new(ErrorKind::Permission).with_message("forbidden: invalid Origin header")
        );
    }
    Ok(())
}

fn is_jsonrpc_response_payload(payload: &Value) -> bool {
    let Some(object) = payload.as_object() else {
        return false;
    };
    object.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
        && object.contains_key("id")
        && !object.contains_key("method")
        && (object.contains_key("result") || object.contains_key("error"))
}

async fn ui_index() -> Response {
    html_response(UI_INDEX_HTML)
}

async fn ui_map() -> Response {
    html_response(UI_MAP_HTML)
}

async fn ui_inconsolata() -> Response {
    let mut response = Response::new(Body::from(UI_INCONSOLATA_WOFF2));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("font/woff2"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    response
}

/// The top bar every UI page shares: the served directory and the jump to a pool.
async fn ui_common_js() -> Response {
    let mut response = Response::new(Body::from(UI_COMMON_JS));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/javascript; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn ui_pool(AxumPath(_pool): AxumPath<String>) -> Response {
    html_response(UI_POOL_HTML)
}

async fn ui_access(State(state): State<Arc<AppState>>) -> Response {
    if !state.local_admin {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_FOUND;
        return response;
    }
    html_response(UI_ACCESS_HTML)
}

#[derive(Debug, Serialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    kind: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_seq: Option<u64>,
}

async fn create_pool(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<CreatePoolRequest>,
) -> Result<Response, HttpError> {
    let grant = authorize_write(&headers, &state)?;
    let pool_ref = pool_ref_from_request(&payload.pool)?;
    let size_bytes = payload
        .size_bytes
        .unwrap_or(plasmite::api::DEFAULT_POOL_SIZE);
    let options = PoolOptions::new(size_bytes).with_description(payload.description);
    let client = state.client.clone();
    let info = state
        .storage_executor
        .run_authorized(grant, move || {
            client.create_pool(&pool_ref, options)?.info()
        })
        .await?;
    Ok(json_response(
        json!({ "pool": pool_info_json(&payload.pool, &info) }),
    ))
}

async fn set_pool_description(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(description): Json<plasmite::api::PoolDescription>,
) -> Result<Response, HttpError> {
    let grant = authorize_write(&headers, &state)?;
    let pool_ref = pool_ref_from_request(&name)?;
    let client = state.client.clone();
    let info = state
        .storage_executor
        .run_authorized(grant, move || {
            let mut pool = client.open_pool(&pool_ref, false)?;
            pool.set_description(description)?;
            pool.info()
        })
        .await?;
    Ok(json_response(
        json!({ "pool": pool_info_json(&name, &info) }),
    ))
}

async fn upgrade_pool_protocol() -> Response {
    error_response_with_status(
        Error::new(ErrorKind::Usage)
            .with_message("This server requires Plasmite HTTP API v2")
            .with_hint("Use a Plasmite 2 client with unversioned HTTP routes."),
        StatusCode::UPGRADE_REQUIRED,
    )
}

async fn pool_info(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(pool): AxumPath<String>,
) -> Result<Response, HttpError> {
    let grant = authorize(&headers, &state)?;
    describe_pool(&state, pool, false, grant).await
}

async fn ensure_pool(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(pool): AxumPath<String>,
) -> Result<Response, HttpError> {
    let grant = authorize_write(&headers, &state)?;
    describe_pool(&state, pool, true, grant).await
}

async fn describe_pool(
    state: &AppState,
    pool: String,
    create: bool,
    grant: Option<AccessGrant>,
) -> Result<Response, HttpError> {
    let pool_ref = pool_ref_from_request(&pool)?;
    let client = state.client.clone();
    let info = state
        .storage_executor
        .run_authorized(grant, move || {
            let opened = client.open_pool(&pool_ref, create)?;
            let mut info = pool_info_json(&pool, &opened.info()?);
            info["incarnation"] = json!(opened.incarnation()?);
            Ok(info)
        })
        .await?;
    Ok(json_response(json!({ "pool": info })))
}

async fn list_pools(
    State(state): State<Arc<AppState>>,
    Extension(shutdown): Extension<watch::Receiver<bool>>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let mut response = if headers
        .get(header::ACCEPT)
        .is_some_and(|value| value == "text/event-stream")
    {
        ui_pool_stream(state, headers, shutdown).await
    } else {
        list_pools_json(state, headers).await?
    };
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    Ok(response)
}

async fn list_pools_json(state: Arc<AppState>, headers: HeaderMap) -> Result<Response, HttpError> {
    let grant = authorize(&headers, &state)?;

    let client = state.client.clone();
    let pools = state
        .storage_executor
        .run_authorized(grant, move || client.list_pools())
        .await?;
    Ok(json_response(
        json!({ "pools": pools.iter().map(|info| pool_info_json(&pool_file_name(&info.path), info)).collect::<Vec<_>>() }),
    ))
}

/// The pool name is the file name without its one `.plasmite` extension.
fn pool_file_name(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Most frames the map lists per pool. A ring on screen cannot draw more apart.
const UI_MAX_RING_FRAMES: u64 = 4096;

/// Where the ring's stored messages sit: tail and head offsets, and each frame
/// as `[offset, bytes]`, oldest first. `first` is the first frame's sequence
/// number, so the page can match messages to frames from this one read.
/// `frames` is null when the pool holds too many to draw apart, or a writer
/// kept changing the ring during the walk.
fn ring_json(pool: &Pool) -> Value {
    match pool.ring_layout(UI_MAX_RING_FRAMES) {
        Ok(layout) => {
            let first = layout
                .frames
                .as_ref()
                .and_then(|frames| frames.first())
                .map(|frame| frame.seq);
            json!({
                "tail": layout.tail,
                "head": layout.head,
                "first": first,
                "frames": layout.frames.map(|frames| {
                    frames.iter().map(|frame| [frame.offset, frame.len]).collect::<Vec<_>>()
                }),
            })
        }
        Err(_) => Value::Null,
    }
}

struct UiCachedPool {
    info: PoolInfo,
    incarnation: Option<String>,
    ring: Value,
    // Keep the native file ID alive until the pool leaves the watched catalog.
    _guard: Option<plasmite::api::PoolPathGuard>,
}

type UiPoolCache = BTreeMap<PathBuf, UiCachedPool>;

/// Pool info without message ages. Ages grow on every read, so comparing them
/// would count every pool that holds messages as changed on every scan.
fn settled(info: &PoolInfo) -> PoolInfo {
    let mut info = info.clone();
    if let Some(metrics) = info.metrics.as_mut() {
        metrics.age.oldest_age_ms = None;
        metrics.age.newest_age_ms = None;
    }
    info
}

/// A directory scan reads current headers. Ring layouts are measured when a
/// pool appears or its info changes, including a same-name replacement.
fn ui_pool_snapshot(client: &LocalClient, cache: &mut UiPoolCache) -> Result<(Value, bool), Error> {
    let mut infos = client.list_pools()?;
    infos.sort_by(|a, b| a.path.cmp(&b.path));
    let mut next = UiPoolCache::new();
    let mut pools = Vec::with_capacity(infos.len());
    let mut changed = infos.len() != cache.len();
    for listed in infos {
        if listed.warning.is_some() {
            changed |= cache
                .get(&listed.path)
                .is_none_or(|prior| prior.info != listed);
            pools.push(pool_info_json(&pool_file_name(&listed.path), &listed));
            next.insert(
                listed.path.clone(),
                UiCachedPool {
                    info: listed,
                    incarnation: None,
                    ring: Value::Null,
                    _guard: None,
                },
            );
            continue;
        }
        // Read metadata and layout from the same opened file, even if the name
        // changed after list_pools opened it during the directory scan.
        let opened = Pool::open(&listed.path)?;
        let info = opened.info()?;
        let incarnation = opened.incarnation()?;
        let ring = match cache.get(&info.path) {
            Some(prior)
                if prior.incarnation.as_deref() == Some(incarnation.as_str())
                    && settled(&prior.info) == settled(&info) =>
            {
                prior.ring.clone()
            }
            _ => {
                changed = true;
                ring_json(&opened)
            }
        };
        let mut pool = pool_info_json(&pool_file_name(&info.path), &info);
        pool["incarnation"] = json!(incarnation);
        pool["ring"] = ring.clone();
        next.insert(
            info.path.clone(),
            UiCachedPool {
                info,
                incarnation: Some(incarnation),
                ring,
                _guard: Some(opened.into_path_guard()),
            },
        );
        pools.push(pool);
    }
    *cache = next;
    Ok((json!({ "pools": pools, "available": true }), changed))
}

async fn ui_activity(State(state): State<Arc<AppState>>) -> Response {
    if !state.local_admin {
        return error_response_with_status(
            Error::new(ErrorKind::Permission)
                .with_message("pool activity requires local administration"),
            StatusCode::FORBIDDEN,
        );
    }
    let client = state.client.clone();
    let activity = state.activity.clone();
    match state
        .storage_executor
        .run(move || {
            let pools = client
                .list_pools()?
                .into_iter()
                .map(|info| (pool_file_name(&info.path), info.path))
                .collect::<Vec<_>>();
            Ok(activity.snapshot(&pools))
        })
        .await
    {
        Ok(snapshot) => json_response(snapshot),
        Err(err) => error_response(err),
    }
}

async fn ui_pool_stream(
    state: Arc<AppState>,
    headers: HeaderMap,
    shutdown: watch::Receiver<bool>,
) -> Response {
    let grant = match authorize(&headers, &state) {
        Ok(grant) => grant,
        Err(err) => return error_response(err),
    };
    let existing = {
        let guard = state.ui_pool_watch.lock().unwrap();
        guard
            .as_ref()
            .filter(|tx| tx.receiver_count() > 0)
            .map(watch::Sender::subscribe)
    };
    let rx = if let Some(rx) = existing {
        rx
    } else {
        let client = state.client.clone();
        let initial = state
            .storage_executor
            .run_authorized(grant.clone(), move || {
                let mut cache = UiPoolCache::new();
                let (snapshot, _) = ui_pool_snapshot(&client, &mut cache)?;
                Ok((snapshot, cache))
            })
            .await;
        let (snapshot, cache) = match initial {
            Ok(initial) => initial,
            Err(err) => return error_response(err),
        };
        let mut guard = state.ui_pool_watch.lock().unwrap();
        if let Some(tx) = guard.as_ref().filter(|tx| tx.receiver_count() > 0) {
            tx.subscribe()
        } else {
            let (tx, rx) = watch::channel(snapshot);
            *guard = Some(tx.clone());
            tokio::spawn(watch_ui_pools(state.clone(), tx, cache));
            rx
        }
    };

    let (tx, body_rx) = mpsc::channel::<Bytes>(8);
    tokio::spawn(send_ui_pool_events(rx, tx, grant, shutdown));
    let mut response = Response::new(Body::from_stream(
        ReceiverStream::new(body_rx).map(Ok::<_, std::io::Error>),
    ));
    apply_sse_headers(&mut response);
    response
}

async fn send_ui_pool_events(
    mut rx: watch::Receiver<Value>,
    tx: mpsc::Sender<Bytes>,
    grant: Option<AccessGrant>,
    shutdown: watch::Receiver<bool>,
) {
    let send_events = async move {
        let period = Duration::from_secs(15);
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        loop {
            let snapshot = rx.borrow_and_update().clone();
            let frame = match serde_json::to_vec(&snapshot) {
                Ok(mut payload) => {
                    let mut frame = b"event: pools\ndata: ".to_vec();
                    frame.append(&mut payload);
                    frame.extend_from_slice(b"\n\n");
                    Bytes::from(frame)
                }
                Err(_) => break,
            };
            if tx.send(frame).await.is_err() {
                break;
            }
            loop {
                tokio::select! {
                    changed = rx.changed() => {
                        if changed.is_err() { return; }
                        break;
                    }
                    _ = heartbeat.tick() => {
                        if tx.send(Bytes::from_static(b": keep-alive\n\n")).await.is_err() { return; }
                    }
                    _ = tx.closed() => return,
                }
            }
        }
    };
    tokio::select! {
        biased;
        _ = wait_for_revocation(grant.as_ref()) => {}
        _ = wait_for_shutdown(shutdown) => {}
        _ = send_events => {}
    }
}

async fn watch_ui_pools(state: Arc<AppState>, tx: watch::Sender<Value>, cache: UiPoolCache) {
    let cache = Arc::new(Mutex::new(cache));
    let mut interval = tokio::time::interval(Duration::from_millis(200));
    interval.tick().await;
    loop {
        tokio::select! {
            _ = tx.closed() => break,
            _ = interval.tick() => {}
        }
        let client = state.client.clone();
        let cache = cache.clone();
        let result = state
            .storage_executor
            .run(move || ui_pool_snapshot(&client, &mut cache.lock().unwrap()))
            .await;
        publish_ui_snapshot(&tx, result);
    }
}

fn publish_ui_snapshot(tx: &watch::Sender<Value>, result: Result<(Value, bool), Error>) {
    let was_unavailable = tx.borrow()["available"] == false;
    match result {
        Ok((snapshot, changed)) if changed || was_unavailable => {
            tx.send_replace(snapshot);
        }
        Ok(_) => {}
        Err(err) => {
            let mut stale = tx.borrow().clone();
            stale["available"] = json!(false);
            stale["error"] = json!(err.to_string());
            let changed = *tx.borrow() != stale;
            if changed {
                tx.send_replace(stale);
            }
        }
    }
}

async fn delete_pool(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(pool): AxumPath<String>,
) -> Result<Response, HttpError> {
    let grant = authorize_write(&headers, &state)?;
    let pool_ref = pool_ref_from_request(&pool)?;
    let client = state.client.clone();
    state
        .storage_executor
        .run_authorized(grant, move || client.delete_pool(&pool_ref))
        .await?;
    Ok(json_response(json!({ "ok": true })))
}

async fn append_message(
    state: Arc<AppState>,
    grant: Option<AccessGrant>,
    pool: String,
    payload: AppendRequest,
) -> Result<Response, HttpError> {
    let pool_ref = pool_ref_from_request(&pool)?;
    let durability = durability_from_str(payload.durability.as_deref());
    let sender = grant.as_ref().map(|grant| grant.sender().to_owned());
    let client = state.client.clone();
    let message = state
        .storage_executor
        .run_authorized(grant, move || {
            let view = payload.prepare(sender.clone())?;
            let mut pool = client.open_pool(&pool_ref, false)?;
            let message = pool.feed_received_view(
                &view,
                Feed::new().durability(durability),
                sender.as_deref(),
            )?;
            Ok(plasmite::api::FeedReceipt {
                seq: message.seq,
                time: message.time,
            })
        })
        .await?;
    Ok(Json(message).into_response())
}

fn tail_pool_ref_from_request(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    pool: &str,
) -> Result<(PoolRef, Option<AccessGrant>), Error> {
    let grant = authorize(headers, state)?;
    Ok((pool_ref_from_request(pool)?, grant))
}

fn acquire_tail_permit(state: &AppState) -> Result<OwnedSemaphorePermit, Error> {
    state.tail_semaphore.clone().try_acquire_owned().map_err(|_| {
        Error::new(ErrorKind::Busy)
            .with_message(format!(
                "the server is at its limit of {} live reads (follows, MCP follow calls and event streams)",
                state.max_concurrent_tails,
            ))
            .with_hint("Try again after a live read closes.")
    })
}

fn apply_sse_headers(response: &mut Response) {
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("text/event-stream"),
    );
    response.headers_mut().insert(
        "cache-control",
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response
        .headers_mut()
        .insert("connection", HeaderValue::from_static("keep-alive"));
}

fn pool_ref_from_request(pool: &str) -> Result<PoolRef, Error> {
    if pool.contains('/') {
        return Err(
            Error::new(ErrorKind::Usage).with_message("pool name must not contain path separators")
        );
    }
    Ok(PoolRef::name(pool))
}

fn json_response(payload: impl serde::Serialize) -> Response {
    Json(payload).into_response()
}

fn html_response(body: &str) -> Response {
    let mut response = Response::new(Body::from(body.to_owned()));
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'unsafe-inline'; font-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    ));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn durability_from_str(value: Option<&str>) -> Durability {
    match value {
        Some("flush") => Durability::Flush,
        _ => Durability::Fast,
    }
}

fn error_response(err: Error) -> Response {
    let status = StatusCode::from_u16(error_policy(interface_error_kind(err.kind())).http_status)
        .expect("error policy contains valid HTTP status");
    error_response_with_status(err, status)
}

fn error_response_with_status(err: Error, status: StatusCode) -> Response {
    let body = ErrorEnvelope {
        error: error_body(&err),
    };
    (status, Json(body)).into_response()
}

fn error_body(err: &Error) -> ErrorBody {
    ErrorBody {
        kind: error_policy(interface_error_kind(err.kind()))
            .mcp_error_kind
            .to_string(),
        message: err.message().unwrap_or("error").to_string(),
        path: err.path().map(|path| path.to_string_lossy().to_string()),
        seq: err.seq(),
        offset: err.offset(),
        missing: err.missing(),
        next_seq: err.next_seq(),
    }
}

#[cfg(test)]
mod pool_name_tests {
    use super::pool_file_name;
    use std::path::Path;

    #[test]
    fn pool_name_drops_only_one_extension() {
        assert_eq!(pool_file_name(Path::new("/pools/chat.plasmite")), "chat");
        assert_eq!(
            pool_file_name(Path::new("/pools/a.plasmite.plasmite")),
            "a.plasmite"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AccessStore, AppState, BrowserSessions, Error, ErrorKind, LocalClient, McpHandler,
        PoolWaiters, ServeConfig, ServeMcpHandler, StorageExecutor, error_response, healthz,
        list_pools, mcp_post, same_origin, ui_pool_snapshot, validate_config,
        validate_mcp_origin_header, validate_mcp_request_headers,
    };
    use axum::Json;
    use axum::extract::State;
    use axum::http::{HeaderMap, HeaderValue, Uri, header};
    use axum::response::IntoResponse;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::sync::{Semaphore, mpsc, watch};

    #[cfg(unix)]
    #[test]
    fn tls_connection_limit_reserves_descriptors_and_caps_connections() {
        for (descriptors, connections) in [
            (0, 1),
            (1, 1),
            (3, 1),
            (4, 2),
            (1023, 511),
            (4095, 2047),
            (4096, 2048),
            (4097, 2048),
            (libc::RLIM_INFINITY, 2048),
        ] {
            assert_eq!(
                super::tls_connection_limit_from_descriptors(descriptors),
                connections
            );
        }
    }

    #[cfg(not(unix))]
    #[test]
    fn tls_connection_limit_uses_the_full_cap_without_unix_descriptors() {
        assert_eq!(super::tls_connection_limit(), 2048);
    }

    #[tokio::test]
    async fn listener_failure_waits_for_peer_shutdown_before_returning() {
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let (completed_tx, completed_rx) = tokio::sync::oneshot::channel();
        let mut listeners = tokio::task::JoinSet::new();
        listeners.spawn(async move {
            super::wait_for_shutdown(shutdown_rx).await;
            // Yield during cleanup; dropping this future would lose the signal.
            tokio::task::yield_now().await;
            completed_tx.send(()).unwrap();
            Ok(())
        });
        listeners.spawn(async {
            Err(Error::new(ErrorKind::Io).with_message("injected listener failure"))
        });
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            super::await_listeners(listeners, shutdown_tx, std::future::pending(), None),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(error.to_string().contains("injected listener failure"));
        completed_rx.await.expect("peer finished cleanup");
    }

    #[test]
    fn activity_ignores_map_reads_and_identifies_mcp_pool_use() {
        assert!(super::observes_pool_route("/pools/:pool/follow"));
        for route in ["/ui/activity", "/pools", "/pools/:pool"] {
            assert!(!super::observes_pool_route(route));
        }
        assert_eq!(
            super::mcp_activity_pool(
                &json!({"method":"tools/call","params":{"name":"plasmite_follow","arguments":{"pool":"events"}}})
            ),
            Some(("events".to_owned(), "plasmite_follow".to_owned()))
        );
        assert_eq!(
            super::mcp_activity_pool(
                &json!({"method":"resources/read","params":{"uri":"plasmite:///pools/events"}})
            ),
            Some(("events".to_owned(), "resources/read".to_owned()))
        );
        assert!(super::mcp_activity_pool(&json!({"method":"tools/list"})).is_none());
        assert!(super::mcp_activity_pool(&json!({"method":"tools/call","params":{"name":"plasmite_pool_info","arguments":{"pool":"events"}}})).is_none());
    }

    #[tokio::test]
    async fn activity_route_observes_browser_stream_and_removes_dropped_response() {
        use axum::body::{Body, to_bytes};
        use axum::extract::ConnectInfo;
        use axum::http::Request;
        use plasmite::api::{PoolOptions, PoolRef};
        use tower_service::Service;

        let temp = tempfile::tempdir().unwrap();
        LocalClient::new()
            .with_pool_dir(temp.path())
            .create_pool(&PoolRef::name("events"), PoolOptions::new(64 * 1024))
            .unwrap();
        let mut cfg = config();
        cfg.pool_dir = temp.path().to_owned();
        cfg.max_tail_timeout_ms = 1_000;
        let activity = super::ActivityRegistry::default();
        let (_stop, shutdown) = tokio::sync::watch::channel(false);
        let mut app = super::prepare_server_with_access(
            &cfg,
            None,
            true,
            activity.clone(),
            shutdown,
            PoolWaiters::default(),
        )
        .await
        .unwrap()
        .app;
        let mut follow = Request::builder()
            .uri("/pools/events/follow")
            .header("host", "localhost")
            .header("sec-fetch-site", "same-origin")
            .header("user-agent", "Browser test")
            .body(Body::empty())
            .unwrap();
        follow.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:1234".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.call(follow).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let snapshot = app
            .call(
                Request::builder()
                    .uri("/ui/activity")
                    .header("host", "localhost")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let snapshot: serde_json::Value =
            serde_json::from_slice(&to_bytes(snapshot.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        let entries = snapshot["pools"]["events"]["entries"].as_array().unwrap();
        let browser = entries
            .iter()
            .find(|entry| entry["kind"] == "browser")
            .unwrap();
        assert_eq!(browser["peer_ip"], "127.0.0.1");
        assert_eq!(browser["user_agent"], "Browser test");
        assert!(browser["age_ms"].is_number());
        drop(response);
        let snapshot =
            activity.snapshot(&[("events".to_owned(), temp.path().join("events.plasmite"))]);
        assert!(
            !snapshot["pools"]["events"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["kind"] == "browser")
        );

        let mut remote = super::prepare_server_with_access(
            &cfg,
            None,
            false,
            activity,
            tokio::sync::watch::channel(false).1,
            PoolWaiters::default(),
        )
        .await
        .unwrap()
        .app;
        let forbidden = remote
            .call(
                Request::builder()
                    .uri("/ui/activity")
                    .header("host", "example.test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forbidden.status(), axum::http::StatusCode::FORBIDDEN);
    }

    #[test]
    fn pool_snapshot_notices_same_name_replacement() {
        use plasmite::api::{PoolOptions, PoolRef};

        let dir = tempfile::tempdir().expect("tempdir");
        let client = LocalClient::new().with_pool_dir(dir.path());
        let name = PoolRef::name("replaced");
        client
            .create_pool(&name, PoolOptions::new(64 * 1024))
            .expect("create first pool");
        let mut cache = Default::default();
        let (before, _) = ui_pool_snapshot(&client, &mut cache).expect("first snapshot");

        client.delete_pool(&name).expect("delete first pool");
        client
            .create_pool(&name, PoolOptions::new(128 * 1024))
            .expect("replace before next scan");
        let (after, changed) = ui_pool_snapshot(&client, &mut cache).expect("next snapshot");
        assert!(changed);
        assert_ne!(before, after);
        assert_eq!(after["pools"][0]["file_size"], 128 * 1024);
    }

    #[test]
    fn pool_snapshot_invalidates_equal_summary_layout_on_replacement() {
        use plasmite::api::{AppendOptions, Durability, Pool, PoolOptions, PoolRef};
        let dir = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(dir.path());
        let name = PoolRef::name("same");
        let path = dir.path().join("same.plasmite");
        let mut cache = Default::default();
        let write = |large_first: bool| {
            let mut pool = Pool::create(&path, PoolOptions::new(64 * 1024)).unwrap();
            for large in [large_first, !large_first] {
                let view = plasmite::view::MessageView::encode(
                    &json!({"body": if large { "x".repeat(2000) } else { "x".into() }}),
                    &[],
                )
                .unwrap();
                pool.append_view_with_options(
                    &view,
                    AppendOptions::new(1_000_000_000, Durability::Fast),
                )
                .unwrap();
            }
            super::settled(&pool.info().unwrap())
        };
        let first_info = write(true);
        let (before, _) = ui_pool_snapshot(&client, &mut cache).unwrap();
        client.delete_pool(&name).unwrap();
        let second_info = write(false);
        assert_eq!(first_info, second_info);
        let (after, changed) = ui_pool_snapshot(&client, &mut cache).unwrap();
        assert!(changed);
        assert_ne!(
            before["pools"][0]["incarnation"],
            after["pools"][0]["incarnation"]
        );
        assert_ne!(
            before["pools"][0]["ring"]["frames"],
            after["pools"][0]["ring"]["frames"]
        );
        let (_, unchanged) = ui_pool_snapshot(&client, &mut cache).unwrap();
        assert!(!unchanged);
        client.delete_pool(&name).unwrap();
        let (empty, changed) = ui_pool_snapshot(&client, &mut cache).unwrap();
        assert!(changed);
        assert!(empty["pools"].as_array().unwrap().is_empty());
        assert!(cache.is_empty());
    }

    #[test]
    fn catalog_failure_marks_last_snapshot_stale_and_recovers_without_pool_changes() {
        let good = json!({"available": true, "pools": [{"name": "events"}]});
        let (tx, _rx) = tokio::sync::watch::channel(good.clone());
        super::publish_ui_snapshot(
            &tx,
            Err(Error::new(ErrorKind::Io).with_message("directory unavailable")),
        );
        assert_eq!(tx.borrow()["available"], false);
        assert_eq!(tx.borrow()["pools"], good["pools"]);
        assert!(
            tx.borrow()["error"]
                .as_str()
                .unwrap()
                .contains("directory unavailable")
        );
        super::publish_ui_snapshot(&tx, Ok((good.clone(), false)));
        assert_eq!(*tx.borrow(), good);
    }

    fn config() -> ServeConfig {
        ServeConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            pool_dir: std::path::PathBuf::from("/tmp/plasmite-test"),
            tls_cert: None,
            tls_key: None,
            max_body_bytes: 1024 * 1024,
            max_tail_timeout_ms: 30_000,
            max_concurrent_tails: 1,
        }
    }

    #[test]
    fn browser_origin_accepts_http2_authority_and_rejects_conflicts() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://localhost:9743"),
        );
        let uri: Uri = "https://localhost:9743/browser/session".parse().unwrap();
        assert!(same_origin(&headers, &uri, "https"));

        headers.insert(header::HOST, HeaderValue::from_static("localhost:9743"));
        assert!(same_origin(&headers, &uri, "https"));
        assert!(same_origin(
            &headers,
            &"/browser/session".parse().unwrap(),
            "https"
        ));
        headers.insert(header::HOST, HeaderValue::from_static("evil.example"));
        assert!(!same_origin(&headers, &uri, "https"));
        headers.insert(header::HOST, HeaderValue::from_static("localhost:9743"));
        headers.append(header::HOST, HeaderValue::from_static("localhost:9743"));
        assert!(!same_origin(&headers, &uri, "https"));
        headers.remove(header::HOST);
        headers.append(
            header::ORIGIN,
            HeaderValue::from_static("https://localhost:9743"),
        );
        assert!(!same_origin(&headers, &uri, "https"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!same_origin(&headers, &uri, "https"));
        assert!(!same_origin(
            &headers,
            &"/browser/session".parse().unwrap(),
            "https"
        ));
    }

    #[test]
    fn config_requires_complete_tls_pair_and_positive_limits() {
        let mut cfg = config();
        cfg.tls_cert = Some("cert.pem".into());
        assert_eq!(validate_config(&cfg).unwrap_err().kind(), ErrorKind::Usage);
        cfg.tls_cert = None;
        cfg.max_body_bytes = 0;
        assert_eq!(validate_config(&cfg).unwrap_err().kind(), ErrorKind::Usage);
        cfg.max_body_bytes = 1;
        cfg.max_tail_timeout_ms = 0;
        assert_eq!(validate_config(&cfg).unwrap_err().kind(), ErrorKind::Usage);
        cfg.max_tail_timeout_ms = 1;
        cfg.max_concurrent_tails = 0;
        assert_eq!(validate_config(&cfg).unwrap_err().kind(), ErrorKind::Usage);
    }

    #[test]
    fn mcp_origin_must_be_a_plain_http_origin() {
        let mut headers = HeaderMap::new();
        for invalid in [
            "null",
            "https://example.com/path",
            "https://example.com?x=1",
        ] {
            headers.insert(header::ORIGIN, HeaderValue::from_str(invalid).unwrap());
            assert_eq!(
                validate_mcp_origin_header(&headers).unwrap_err().kind(),
                ErrorKind::Permission
            );
        }
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://example.com"),
        );
        validate_mcp_origin_header(&headers).unwrap();
    }

    #[test]
    fn mcp_http_requires_stateless_protocol_headers() {
        let payload = discovery_payload();
        let mut headers = discovery_headers();
        validate_mcp_request_headers(&headers, &payload).unwrap();
        headers.remove("MCP-Protocol-Version");
        assert_eq!(
            validate_mcp_request_headers(&headers, &payload)
                .unwrap_err()
                .status(),
            axum::http::StatusCode::BAD_REQUEST
        );
        let initialize = json!({"jsonrpc":"2.0","id":2,"method":"initialize"});
        headers.clear();
        assert!(!validate_mcp_request_headers(&headers, &initialize).unwrap());
    }

    fn discovery_payload() -> serde_json::Value {
        json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{
            "io.modelcontextprotocol/protocolVersion": super::MCP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}
        }}})
    }

    fn discovery_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "MCP-Protocol-Version",
            HeaderValue::from_static(super::MCP_PROTOCOL_VERSION),
        );
        headers.insert("Mcp-Method", HeaderValue::from_static("server/discover"));
        headers
    }

    #[tokio::test(start_paused = true)]
    async fn dashboard_pool_stream_stops_on_revocation() {
        let temp = tempfile::tempdir().unwrap();
        let access = AccessStore::open(temp.path(), None, None, None).unwrap();
        for blocked_send in [false, true] {
            let key = access.issue("reader", super::AccessMode::ReadOnly).unwrap();
            let keys = serde_json::to_value(access.list().unwrap()).unwrap();
            let id = keys.as_array().unwrap().last().unwrap()["id"]
                .as_str()
                .unwrap();
            let grant = access
                .authorize_secret(key.rsplit('.').next().unwrap())
                .unwrap();
            let (snapshots, rx) = watch::channel(json!({"pools": []}));
            let (tx, mut body) = mpsc::channel(1);
            let (_shutdown, signal) = watch::channel(false);
            let mut stream =
                std::pin::pin!(super::send_ui_pool_events(rx, tx, Some(grant), signal));

            tokio::select! {
                biased;
                _ = &mut stream => panic!("stream stopped before revocation"),
                _ = std::future::ready(()) => {}
            }
            if blocked_send {
                assert_eq!(body.len(), 1);
                snapshots.send_replace(json!({"pools": ["new"]}));
                tokio::select! {
                    biased;
                    _ = &mut stream => panic!("stream stopped before revocation"),
                    _ = std::future::ready(()) => {}
                }
            } else {
                assert!(body.try_recv().unwrap().starts_with(b"event: pools\n"));
            }

            access.revoke(id).unwrap();
            tokio::time::timeout(super::Duration::from_millis(100), stream)
                .await
                .expect("revocation must interrupt the stream without a timer tick");
            if blocked_send {
                assert!(body.try_recv().unwrap().starts_with(b"event: pools\n"));
            }
            assert!(body.recv().await.is_none());
            assert_eq!(snapshots.receiver_count(), 0);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn local_dashboard_pool_stream_sends_updates_and_heartbeats_without_a_grant() {
        let (snapshots, rx) = watch::channel(json!({"pools": []}));
        let (tx, mut body) = mpsc::channel(1);
        let (shutdown, signal) = watch::channel(false);
        let stream = tokio::spawn(super::send_ui_pool_events(rx, tx, None, signal));

        assert_eq!(
            body.recv().await.unwrap(),
            "event: pools\ndata: {\"pools\":[]}\n\n"
        );
        snapshots.send_replace(json!({"pools": ["new"]}));
        assert_eq!(
            body.recv().await.unwrap(),
            "event: pools\ndata: {\"pools\":[\"new\"]}\n\n"
        );
        tokio::time::advance(super::Duration::from_secs(15)).await;
        assert_eq!(body.recv().await.unwrap(), ": keep-alive\n\n");
        shutdown.send_replace(true);
        assert!(body.recv().await.is_none());
        stream.await.unwrap();
        assert_eq!(snapshots.receiver_count(), 0);
    }

    #[tokio::test]
    async fn storage_executor_waits_for_a_short_request_slot() {
        let executor = StorageExecutor::new(1);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let active = {
            let executor = executor.clone();
            tokio::spawn(async move {
                executor
                    .run(move || {
                        started_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        Ok(())
                    })
                    .await
            })
        };
        started_rx.await.unwrap();
        let waiting = executor.run(|| Ok::<_, Error>(42));
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            result = &mut waiting => panic!("request finished with every slot occupied: {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        release_tx.send(()).unwrap();
        active.await.unwrap().unwrap();
        assert_eq!(waiting.await.unwrap(), 42);
    }

    #[tokio::test]
    async fn admitted_storage_work_may_finish_after_revocation_but_new_work_fails() {
        let temp = tempfile::tempdir().unwrap();
        let access = AccessStore::open(temp.path(), None, None, None).unwrap();
        let key = access
            .issue("writer", crate::access_store::AccessMode::Full)
            .unwrap();
        let grant = access
            .authorize_secret(key.rsplit('.').next().unwrap())
            .unwrap();
        let id = serde_json::to_value(access.list().unwrap()).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let client = LocalClient::new().with_pool_dir(temp.path());
        let pool_ref = plasmite::api::PoolRef::name("events");
        client
            .create_pool(&pool_ref, plasmite::api::PoolOptions::new(1024 * 1024))
            .unwrap();
        let executor = StorageExecutor::new(1);
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let admitted = {
            let executor = executor.clone();
            let grant = grant.clone();
            let client = client.clone();
            let pool_ref = pool_ref.clone();
            tokio::spawn(async move {
                executor
                    .run_authorized(Some(grant), move || {
                        started_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        let mut pool = client.open_pool(&pool_ref, false)?;
                        pool.feed(&json!({"admitted": true}), super::Feed::default())
                            .map(|message| message.seq)
                    })
                    .await
            })
        };
        started_rx.await.unwrap();
        access.revoke(&id).unwrap();
        assert!(grant.is_revoked());
        let rejected = executor
            .run_authorized(Some(grant.clone()), || Ok(8))
            .await
            .unwrap_err();
        assert_eq!(
            error_response(rejected).status(),
            axum::http::StatusCode::LOCKED
        );
        release_tx.send(()).unwrap();
        let seq = admitted.await.unwrap().unwrap();
        assert_eq!(
            client
                .open_pool(&pool_ref, false)
                .unwrap()
                .fetch(plasmite::api::Read::since(plasmite::api::Since::Seq(seq)))
                .unwrap()
                .next_message()
                .unwrap()
                .unwrap()
                .data()
                .unwrap(),
            &json!({"admitted": true})
        );
        let rejected = executor
            .run_authorized(Some(grant), || Ok(8))
            .await
            .unwrap_err();
        assert_eq!(rejected.kind(), ErrorKind::Permission);
    }

    #[tokio::test(start_paused = true)]
    async fn saturated_storage_keeps_health_and_mcp_responsive() {
        use super::{FETCH_LIMIT, MCP_REQUEST_LIMIT, SHORT_STORAGE_LIMIT};
        use tower_service::Service;

        async fn assert_busy(response: axum::response::Response, expected: &str) {
            assert_eq!(response.status(), axum::http::StatusCode::LOCKED);
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(error["error"]["kind"], "Busy");
            let message = error["error"]["message"].as_str().unwrap();
            assert!(message.contains(expected), "{message}");
        }

        let temp = tempfile::tempdir().unwrap();
        let state = Arc::new(AppState {
            client: LocalClient::new().with_pool_dir(temp.path()),
            secure_access: None,
            oauth: None,
            browser_sessions: BrowserSessions::new(None).unwrap(),
            local_admin: true,
            max_tail_timeout_ms: 30_000,
            max_concurrent_tails: 1,
            tail_semaphore: Arc::new(Semaphore::new(1)),
            mcp_semaphore: Arc::new(Semaphore::new(MCP_REQUEST_LIMIT)),
            fetch_semaphore: Arc::new(Semaphore::new(FETCH_LIMIT)),
            storage_executor: StorageExecutor::new(SHORT_STORAGE_LIMIT),
            pool_waiters: PoolWaiters::default(),
            ui_pool_watch: Mutex::new(None),
            activity: Default::default(),
        });
        let message = json!({"test": "queued MCP fetch"});
        state
            .client
            .create_pool(
                &super::PoolRef::name("events"),
                super::PoolOptions::new(65536),
            )
            .unwrap()
            .feed(&message, super::Feed::default())
            .unwrap();
        let storage_permits = state
            .storage_executor
            .permits
            .clone()
            .try_acquire_many_owned(SHORT_STORAGE_LIMIT as u32)
            .unwrap();
        assert_busy(
            list_pools(
                State(state.clone()),
                axum::Extension(watch::channel(false).1),
                HeaderMap::new(),
            )
            .await
            .into_response(),
            "limit of 64 concurrent operations",
        )
        .await;
        let payload = discovery_payload();
        let headers = discovery_headers();
        tokio::time::timeout(std::time::Duration::from_millis(100), async {
            assert_eq!(healthz().await.status(), axum::http::StatusCode::OK);
            assert_eq!(
                mcp_post(
                    State(state.clone()),
                    axum::Extension(tokio::sync::watch::channel(false).1),
                    "/mcp".parse().unwrap(),
                    headers.clone(),
                    None,
                    Ok(Json(
                        serde_json::value::to_raw_value(&payload.clone()).unwrap()
                    )),
                )
                .await
                .status(),
                axum::http::StatusCode::OK
            );
        })
        .await
        .unwrap();
        let _reserved_mcp = state
            .mcp_semaphore
            .clone()
            .try_acquire_many_owned((MCP_REQUEST_LIMIT - 1) as u32)
            .unwrap();
        let mcp_permit = state.mcp_semaphore.clone().try_acquire_owned().unwrap();
        assert_busy(
            mcp_post(
                State(state.clone()),
                axum::Extension(tokio::sync::watch::channel(false).1),
                "/mcp".parse().unwrap(),
                headers,
                None,
                Ok(Json(serde_json::value::to_raw_value(&payload).unwrap())),
            )
            .await,
            "server limit of 64",
        )
        .await;
        let _fetch_permits = state
            .fetch_semaphore
            .clone()
            .try_acquire_many_owned(FETCH_LIMIT as u32)
            .unwrap();

        let payload = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"plasmite_fetch","arguments":{"pool":"events","since":1,"count":1},
            "_meta":{
                "io.modelcontextprotocol/protocolVersion": super::MCP_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }});
        let mut headers = HeaderMap::new();
        headers.insert(
            "MCP-Protocol-Version",
            HeaderValue::from_static(super::MCP_PROTOCOL_VERSION),
        );
        headers.insert("Mcp-Method", HeaderValue::from_static("tools/call"));
        headers.insert("Mcp-Name", HeaderValue::from_static("plasmite_fetch"));
        let waiting = mcp_post(
            State(state.clone()),
            axum::Extension(tokio::sync::watch::channel(false).1),
            "/mcp".parse().unwrap(),
            headers,
            None,
            Ok(Json(serde_json::value::to_raw_value(&payload).unwrap())),
        );
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            response = &mut waiting => panic!("MCP request finished before a slot opened: {}", response.status()),
            _ = tokio::task::yield_now() => {}
        }
        // This real MCP tool needs only the MCP slot. Keep the HTTP fetch
        // and short storage slots occupied while it reads its local pool.
        drop(mcp_permit);
        let response = tokio::time::timeout(std::time::Duration::from_millis(100), waiting)
            .await
            .expect("fetch should finish while the two HTTP gates stay busy");
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            reply["result"]["structuredContent"]["messages"][0]["data"],
            message
        );

        drop(storage_permits);
        let mut http =
            super::http_v2::routes(tokio::sync::watch::channel(false).1).with_state(state);
        let request = axum::http::Request::get("/pools/events/fetch")
            .body(axum::body::Body::empty())
            .unwrap();
        assert_busy(
            http.call(request).await.unwrap(),
            "limit of 64 finite fetches",
        )
        .await;
    }

    #[tokio::test]
    async fn ordinary_http_preserves_auth_and_extractor_precedence() {
        let temp = tempfile::tempdir().unwrap();
        let state = Arc::new(AppState {
            client: LocalClient::new().with_pool_dir(temp.path()),
            secure_access: None,
            oauth: None,
            browser_sessions: BrowserSessions::new(None).unwrap(),
            local_admin: false,
            max_tail_timeout_ms: 30_000,
            max_concurrent_tails: 1,
            tail_semaphore: Arc::new(Semaphore::new(1)),
            mcp_semaphore: Arc::new(Semaphore::new(1)),
            fetch_semaphore: Arc::new(Semaphore::new(1)),
            storage_executor: StorageExecutor::new(1),
            pool_waiters: PoolWaiters::default(),
            ui_pool_watch: Mutex::new(None),
            activity: Default::default(),
        });
        use tower_service::Service;
        let mut app = axum::Router::new()
            .route("/json", axum::routing::post(super::create_pool))
            .route("/raw/:pool", axum::routing::post(super::http_v2::feed))
            .with_state(state);
        for (uri, content_type, body, expected) in [
            ("/json", "application/json", "{", 400),
            ("/json", "application/json", r#"{"pool":"../bad"}"#, 401),
            ("/raw/chat", "text/plain", "x", 401),
            ("/raw/..", "application/x-plasmite-lite3", "x", 401),
        ] {
            let request = axum::http::Request::post(uri)
                .header("content-type", content_type)
                .body(axum::body::Body::from(body))
                .unwrap();
            assert_eq!(app.call(request).await.unwrap().status().as_u16(), expected);
        }
    }

    #[test]
    fn remote_state_without_access_store_fails_closed() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = AppState {
            client: LocalClient::new().with_pool_dir(temp.path()),
            secure_access: None,
            oauth: None,
            browser_sessions: BrowserSessions::new(None).unwrap(),
            local_admin: false,
            max_tail_timeout_ms: 30_000,
            max_concurrent_tails: 1,
            tail_semaphore: Arc::new(Semaphore::new(1)),
            mcp_semaphore: Arc::new(Semaphore::new(1)),
            fetch_semaphore: Arc::new(Semaphore::new(1)),
            storage_executor: StorageExecutor::new(1),
            pool_waiters: PoolWaiters::default(),
            ui_pool_watch: Mutex::new(None),
            activity: Default::default(),
        };
        assert_eq!(
            super::authorize(&HeaderMap::new(), &state)
                .unwrap_err()
                .kind(),
            ErrorKind::Permission
        );
        state.local_admin = true;
        super::authorize(&HeaderMap::new(), &state).unwrap();
    }

    #[test]
    fn https_and_stdio_mcp_register_the_same_tools() {
        let client = LocalClient::new();
        let mut stdio = super::PlasmiteMcpHandler::with_client(client.clone());
        let mut https = ServeMcpHandler::new(client);
        assert_eq!(stdio.list_tools().unwrap(), https.list_tools().unwrap());
    }

    #[tokio::test]
    async fn waiting_mcp_calls_leave_short_requests_available() {
        use super::*;
        use plasmite::api::{Feed, PoolOptions};

        let temp = tempfile::tempdir().unwrap();
        let client = LocalClient::new().with_pool_dir(temp.path());
        let mut pool = client
            .create_pool(&PoolRef::name("events"), PoolOptions::new(65536))
            .unwrap();
        let state = Arc::new(AppState {
            client,
            secure_access: None,
            oauth: None,
            browser_sessions: BrowserSessions::new(None).unwrap(),
            local_admin: true,
            max_tail_timeout_ms: 30_000,
            max_concurrent_tails: LIVE_READ_LIMIT,
            tail_semaphore: Arc::new(Semaphore::new(LIVE_READ_LIMIT)),
            mcp_semaphore: Arc::new(Semaphore::new(1)),
            fetch_semaphore: Arc::new(Semaphore::new(1)),
            storage_executor: StorageExecutor::new(1),
            pool_waiters: PoolWaiters::default(),
            ui_pool_watch: Mutex::new(None),
            activity: Default::default(),
        });
        let reserved = state
            .tail_semaphore
            .clone()
            .try_acquire_many_owned((LIVE_READ_LIMIT - 2) as u32)
            .unwrap();
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"plasmite_follow","arguments":{"pool":"events","since":1,"count":1,"timeout_ms":3000}
        }});
        let mut headers = HeaderMap::new();
        headers.insert(
            "MCP-Protocol-Version",
            HeaderValue::from_static(LEGACY_MCP_PROTOCOL_VERSION),
        );
        let (_stop, shutdown) = watch::channel(false);
        let mut tasks = JoinSet::new();
        for _ in 0..2 {
            tasks.spawn(mcp_post(
                State(state.clone()),
                Extension(shutdown.clone()),
                "/mcp".parse().unwrap(),
                headers.clone(),
                None,
                Ok(Json(
                    serde_json::value::to_raw_value(&call.clone()).unwrap(),
                )),
            ));
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while state.tail_semaphore.available_permits() != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let ordinary = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
        let response = mcp_post(
            State(state.clone()),
            Extension(shutdown.clone()),
            "/mcp".parse().unwrap(),
            headers.clone(),
            None,
            Ok(Json(serde_json::value::to_raw_value(&ordinary).unwrap())),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let denied = mcp_post(
            State(state.clone()),
            Extension(shutdown.clone()),
            "/mcp".parse().unwrap(),
            headers,
            None,
            Ok(Json(serde_json::value::to_raw_value(&call).unwrap())),
        )
        .await;
        let denied = axum::body::to_bytes(denied.into_body(), 65536)
            .await
            .unwrap();
        let denied: Value = serde_json::from_slice(&denied).unwrap();
        assert_eq!(denied["result"]["structuredContent"]["error_kind"], "Busy");
        let message = denied["result"]["content"][0]["text"].as_str().unwrap();
        assert!(message.contains("limit of 1536 live reads"), "{message}");
        pool.feed_json(br#"{"ready":true}"#, Feed::new()).unwrap();
        while let Some(response) = tasks.join_next().await {
            let body = axum::body::to_bytes(response.unwrap().into_body(), 65536)
                .await
                .unwrap();
            let response: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                response["result"]["structuredContent"]["messages"][0]["data"]["ready"],
                true
            );
        }
        assert_eq!(state.tail_semaphore.available_permits(), 2);
        drop(reserved);
        assert_eq!(state.tail_semaphore.available_permits(), LIVE_READ_LIMIT);
    }

    #[test]
    fn http_error_presenter_uses_policy_status() {
        assert_eq!(
            error_response(Error::new(ErrorKind::Permission))
                .status()
                .as_u16(),
            401
        );
        assert_eq!(
            error_response(Error::new(ErrorKind::Busy))
                .status()
                .as_u16(),
            423
        );
    }
}
