//! The page to change settings on, before a world starts or while it runs, and numbers about it.

use crate::{Result, db, metrics::Metrics, web::is_near};
use axum::{
    Json, Router,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use lc_server::config::Config;
use serde_json::{Map, Value, json};
use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    path::PathBuf,
    sync::Arc,
};
use tokio::{net::TcpListener, sync::Notify};

const PAGE: &str = include_str!("setup.html");

pub struct Setup {
    pub engine: PathBuf,
    /// The numbers of the world, if it runs.
    pub metrics: Option<Arc<Metrics>>,
    /// Why the world did not start before.
    pub start_error: Option<String>,
    /// Somebody wants the world to start.
    pub start: Notify,
}

type Shared = State<Arc<Setup>>;

pub async fn listen(setup: Arc<Setup>, listener: TcpListener) -> Result {
    let settings = Router::new()
        .route("/setup", get(|| async { Html(PAGE) }))
        .route("/setup/status", get(async |State(setup): Shared| Json(json!({"running": setup.metrics.is_some()}))))
        .route("/setup/config", get(show).put(change))
        .route("/setup/test-database", post(test))
        .route("/setup/start", post(start))
        // There are passwords in the settings, so only somebody nearby gets to see them.
        .route_layer(middleware::from_fn(only_near));
    let router = Router::new().route("/prometheus", get(numbers)).merge(settings).with_state(setup);
    Ok(axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?)
}

async fn only_near(ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next) -> Response {
    if is_near(peer.ip()) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "Settings can only be changed from the network that this world is in.").into_response()
    }
}

async fn numbers(State(setup): Shared) -> Response {
    match &setup.metrics {
        Some(metrics) => ([(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")], metrics.text()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Where others in the network find this computer. Nothing is sent to find out.
fn addresses() -> Vec<String> {
    let address = || {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("192.0.2.1:9").ok()?;
        Some(socket.local_addr().ok()?.ip())
    };
    address().filter(|a: &IpAddr| !a.is_loopback() && !a.is_unspecified()).map(|a| a.to_string()).into_iter().collect()
}

async fn show(State(setup): Shared) -> Response {
    let (config, problem) = match Config::load(&setup.engine) {
        Ok(config) => (config, None),
        Err(e) => (Config::default(), Some(e.to_string())),
    };
    Json(json!({
        "config": config.to_json(),
        "defaults": Config::default().to_json(),
        "addresses": addresses(),
        "running": setup.metrics.is_some(),
        "startError": setup.start_error.clone().or(problem),
    }))
    .into_response()
}

async fn change(State(setup): Shared, Json(wanted): Json<Value>) -> Response {
    let problems = Config::problems(&wanted, &setup.engine);
    if !problems.is_empty() {
        let errors: Map<_, _> = problems.into_iter().map(|(key, why)| (key, why.into())).collect();
        return (StatusCode::BAD_REQUEST, Json(json!({"errors": errors}))).into_response();
    }
    let config = Config::from_json(&wanted);
    let failed = |e: crate::Error| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response();
    let services = config.login || config.friend || config.logger;
    let ours = config.db_backend == "sqlite" || config.db_host.trim().eq_ignore_ascii_case("localhost");
    if (config.easy || services && ours)
        && let Err(e) = db::prepare(&config, &setup.engine).await
    {
        return failed(format!("The database could not be prepared: {e}").into());
    }
    match config.save(&setup.engine) {
        Ok(()) => Json(json!({"config": config.to_json()})).into_response(),
        Err(e) => failed(e),
    }
}

async fn test(Json(settings): Json<Value>) -> Response {
    let (ok, message) = db::test(&Config::from_json(&json!({"db": settings}))).await;
    Json(json!({"ok": ok, "message": message})).into_response()
}

async fn start(State(setup): Shared) -> Response {
    if setup.metrics.is_some() {
        return (StatusCode::CONFLICT, Json(json!({"error": "The world is already running."}))).into_response();
    }
    setup.start.notify_one();
    Json(json!({"starting": true})).into_response()
}
