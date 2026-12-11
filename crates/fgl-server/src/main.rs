use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use fgl_core::{
    AppState, Config, Event, Storage, create_episode, create_invitation, join_queue, open_database,
    queue, redeem_invitation,
};
use serde::Deserialize;
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tokio::sync::broadcast;
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use tracing::info;

#[derive(Clone)]
struct ServerState {
    app: AppState,
    _storage: Arc<Storage>,
}
#[derive(Deserialize)]
struct Login {
    token: String,
}
#[derive(Deserialize)]
struct EpisodeInput {
    number: i64,
    title: String,
    description: Option<String>,
}
#[derive(Deserialize)]
struct JoinInput {
    name: String,
    startup: String,
    project: Option<String>,
}
#[derive(Deserialize)]
struct InviteInput {
    kind: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "fgl_server=info,tower_http=info".into()),
        )
        .json()
        .init();
    let config = Arc::new(Config::from_env());
    config.prepare_dirs().await?;
    let db = open_database(&config.database_url).await?;
    let (events, _) = broadcast::channel(256);
    let app = AppState {
        config: config.clone(),
        db,
        cache: moka::future::Cache::builder()
            .max_capacity(10_000)
            .time_to_live(std::time::Duration::from_secs(300))
            .build(),
        presence: Arc::new(dashmap::DashMap::new()),
        events,
    };
    let state = ServerState {
        _storage: Arc::new(Storage::new(&config.data_dir)),
        app,
    };
    let router = Router::new()
        .route("/", get(index))
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/api/login", post(login))
        .route("/api/episodes", post(new_episode))
        .route("/api/episodes/{id}/invitations", post(invite))
        .route("/api/episodes/{id}/queue", get(get_queue).post(add_queue))
        .route("/api/invitations/{code}/redeem", post(redeem))
        .with_state(state)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());
    let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    info!(%addr, "Founders Got Latent listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}
async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
    info!("shutdown requested");
}
async fn index() -> Html<&'static str> {
    Html(include_str!("../../../web/index.html"))
}
async fn live() -> axum::Json<serde_json::Value> {
    axum::Json(json!({"status":"ok","service":"fgl-server","version":env!("CARGO_PKG_VERSION")}))
}
async fn ready(State(s): State<ServerState>) -> impl IntoResponse {
    match sqlx::query("SELECT 1").execute(&s.app.db).await {
        Ok(_) => (
            StatusCode::OK,
            axum::Json(
                json!({"status":"ready","port":s.app.config.port,"gpu_enabled":s.app.config.gpu_enabled}),
            ),
        ),
        Err(e) => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(json!({"status":"not_ready","error":e.to_string()})),
        ),
    }
}
async fn login(State(s): State<ServerState>, Json(input): Json<Login>) -> Response {
    if s.app.config.admin_token.is_empty() || input.token != s.app.config.admin_token {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"error":"unauthorized"})),
        )
            .into_response();
    }
    let session = fgl_core::new_session();
    let hash = fgl_core::hash_secret(&session);
    let _ = sqlx::query(
        "INSERT INTO sessions (id,token_hash,role,expires_at,created_at) VALUES (?,?,?,?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(hash)
    .bind("admin")
    .bind(fgl_core::expiry(s.app.config.session_ttl_hours))
    .bind(fgl_core::now())
    .execute(&s.app.db)
    .await;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        format!(
            "fgl_session={session}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
            s.app.config.session_ttl_hours * 3600
        )
        .parse()
        .unwrap(),
    );
    (StatusCode::OK, headers, axum::Json(json!({"role":"admin"}))).into_response()
}
async fn new_episode(
    State(s): State<ServerState>,
    Json(i): Json<EpisodeInput>,
) -> impl IntoResponse {
    match create_episode(
        &s.app.db,
        i.number,
        &i.title,
        i.description.as_deref().unwrap_or(""),
    )
    .await
    {
        Ok(e) => (StatusCode::CREATED, axum::Json(json!(e))),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}
async fn invite(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(i): Json<InviteInput>,
) -> impl IntoResponse {
    match create_invitation(&s.app.db, id.parse().unwrap_or_default(), &i.kind, 24).await {
        Ok(code) => (
            StatusCode::CREATED,
            axum::Json(
                json!({"url":format!("{}/join/{}",s.app.config.public_url,code),"kind":i.kind}),
            ),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}
async fn get_queue(Path(id): Path<String>, State(s): State<ServerState>) -> impl IntoResponse {
    match queue(&s.app.db, id.parse().unwrap_or_default()).await {
        Ok(q) => (StatusCode::OK, axum::Json(json!({"items":q}))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}
async fn add_queue(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(i): Json<JoinInput>,
) -> impl IntoResponse {
    match join_queue(
        &s.app.db,
        id.parse().unwrap_or_default(),
        &i.name,
        &i.startup,
        i.project.as_deref().unwrap_or(""),
        s.app.config.max_waiting_founders,
    )
    .await
    {
        Ok(q) => {
            let _ = s.app.events.send(Event {
                version: 1,
                kind: "queue.updated".into(),
                episode_id: Some(q.episode_id),
                payload: json!(q),
            });
            (StatusCode::CREATED, axum::Json(json!(q)))
        }
        Err(e) => (
            StatusCode::CONFLICT,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}
async fn redeem(Path(code): Path<String>, State(s): State<ServerState>) -> impl IntoResponse {
    match redeem_invitation(&s.app.db, &code).await {
        Ok((episode, kind)) => (
            StatusCode::OK,
            axum::Json(json!({"episode_id":episode,"kind":kind})),
        ),
        Err(e) => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}
