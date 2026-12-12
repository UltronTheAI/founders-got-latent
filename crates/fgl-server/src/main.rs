use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Multipart, Path, State},
    handler::Handler,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, get_service, post},
};
use chrono::Utc;
use fgl_core::{
    AppState, Config, Storage, create_episode_with_slots, create_invitation,
    decrypt_invitation_secret, delete_episode, hash_secret, load_invitation_key, now,
    open_database, queue, randomize_queue, reorder_queue, secure_code, transition_episode,
    transition_queue_entry, update_episode,
};
use image::{ImageFormat, imageops::FilterType};
use serde::Deserialize;
use serde_json::json;
use sha2::Digest;
use socketioxide::{
    SocketIo,
    extract::{Data, SocketRef, State as SocketState},
};
use std::{
    io::Cursor,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
use tower::ServiceExt;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing::info;

mod processing;
use processing::{JobRequest, ProcessingScheduler};

#[derive(Clone)]
struct ServerState {
    app: AppState,
    _storage: Arc<Storage>,
    invitation_key: Arc<[u8; 32]>,
    redemption_rate: Arc<dashmap::DashMap<String, Instant>>,
    socket_io: Arc<OnceLock<SocketIo>>,
    processing: Arc<ProcessingScheduler>,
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
struct EpisodeUpdateInput {
    number: i64,
    title: String,
    description: Option<String>,
    scheduled_at: Option<String>,
}
#[derive(Deserialize)]
struct EpisodeStateInput {
    state: String,
}
#[derive(Deserialize)]
struct InviteInput {
    kind: String,
}
#[derive(Deserialize)]
struct ProfileInput {
    full_name: String,
    display_name: String,
    designation: String,
    company: String,
    biography: String,
    website: String,
}
#[derive(Deserialize)]
struct InvitationEdit {
    name: Option<String>,
    designation: Option<String>,
    company: Option<String>,
    project_name: Option<String>,
    biography: Option<String>,
}
#[derive(Deserialize, Default)]
struct RedeemInput {
    name: String,
    startup: Option<String>,
    project: Option<String>,
    designation: Option<String>,
    company: Option<String>,
    biography: Option<String>,
    consent: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
struct SignalPrincipal {
    role: String,
    episode_id: Option<String>,
    participant_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct SignalJoin {
    episode_id: String,
}

#[derive(Clone, Debug, Deserialize)]
struct SignalEnvelope {
    target: String,
    data: serde_json::Value,
}
#[derive(Clone, Debug, Deserialize)]
struct QueueTransitionInput {
    state: String,
}
#[derive(Clone, Debug, Deserialize)]
struct QueueOrderInput {
    ids: Vec<String>,
}
#[derive(Clone, Debug, Deserialize)]
struct AnnouncementInput {
    message: String,
}
#[derive(Deserialize)]
struct RecordingTrackInput {
    kind: String,
    mime: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TimelineDocument {
    schema_version: u32,
    transition_ms: u32,
    default_layout: String,
    tracks: Vec<serde_json::Value>,
    events: Vec<serde_json::Value>,
    captions: Vec<serde_json::Value>,
    censorship: Vec<serde_json::Value>,
    silence_suggestions: Vec<serde_json::Value>,
}
impl Default for TimelineDocument {
    fn default() -> Self {
        Self {
            schema_version: 1,
            transition_ms: 300,
            default_layout: "discussion".into(),
            tracks: Vec::new(),
            events: Vec::new(),
            captions: Vec::new(),
            censorship: Vec::new(),
            silence_suggestions: Vec::new(),
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "fgl_server=info,tower_http=info".into()),
        )
        .json()
        .init();
    let config = Arc::new(Config::from_env());
    config.validate_admin_token()?;
    config.prepare_dirs().await?;
    let invitation_key = Arc::new(load_invitation_key(&config.data_dir).await?);
    ensure_frontend_assets().await?;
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
    let processing = ProcessingScheduler::new(
        app.db.clone(),
        config.clone(),
        Arc::new(Storage::new(&config.data_dir)),
    );
    let state = ServerState {
        _storage: Arc::new(Storage::new(&config.data_dir)),
        invitation_key,
        redemption_rate: Arc::new(dashmap::DashMap::new()),
        app,
        socket_io: Arc::new(OnceLock::new()),
        processing,
    };
    state.processing.clone().start();
    let router = build_router(state);
    let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    info!(%addr, "Founders Got Latent listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

fn build_router(state: ServerState) -> Router {
    let (socket_layer, io) = SocketIo::builder().with_state(state.clone()).build_layer();
    let _ = state.socket_io.set(io.clone());
    io.ns("/", signaling_connect);
    let protected = Router::new()
        .route("/api/episodes", get(get_episodes).post(new_episode))
        .route(
            "/api/episodes/{id}",
            get(get_episode).put(edit_episode).delete(remove_episode),
        )
        .route("/api/episodes/{id}/state", post(set_episode_state))
        .route("/api/episodes/{id}/archive", post(archive_episode))
        .route(
            "/api/episodes/{id}/invitations",
            get(get_invitations).post(invite),
        )
        .route(
            "/api/invitations/{invitation_id}",
            axum::routing::put(update_invitation),
        )
        .route(
            "/api/invitations/{invitation_id}/regenerate",
            post(regenerate_invitation),
        )
        .route(
            "/api/invitations/{invitation_id}/revoke",
            post(revoke_invitation),
        )
        .route(
            "/api/invitations/{invitation_id}/picture",
            get(get_invitation_picture)
                .post(upload_invitation_picture.layer(DefaultBodyLimit::max(5 * 1024 * 1024)))
                .delete(delete_invitation_picture),
        )
        .route("/api/episodes/{id}/queue", get(get_queue))
        .route(
            "/api/episodes/{id}/queue/{entry_id}/transition",
            post(transition_queue),
        )
        .route(
            "/api/episodes/{id}/queue/reorder",
            post(reorder_queue_handler),
        )
        .route(
            "/api/episodes/{id}/queue/randomize",
            post(randomize_queue_handler),
        )
        .route("/api/episodes/{id}/queue/announce", post(announce_queue))
        .route(
            "/api/episodes/{id}/participants/{participant_id}/remove",
            post(remove_participant),
        )
        .route("/api/episodes/{id}/recordings/start", post(start_recording))
        .route("/api/recordings/{id}/pause", post(pause_recording))
        .route("/api/recordings/{id}/resume", post(resume_recording))
        .route("/api/recordings/{id}/stop", post(stop_recording))
        .route("/api/recordings/{id}", get(recording_status))
        .route("/api/session", get(session))
        .route("/api/profile", get(profile).put(update_profile))
        .route(
            "/api/profile/picture",
            get(profile_picture)
                .post(upload_profile_picture.layer(DefaultBodyLimit::max(5 * 1024 * 1024)))
                .delete(delete_profile_picture),
        )
        .route("/api/settings", get(settings).put(update_settings))
        .route("/api/diagnostics", get(diagnostics))
        .route(
            "/api/episodes/{id}/processing/models",
            get(processing_models),
        )
        .route(
            "/api/episodes/{id}/recordings",
            get(list_recording_sessions),
        )
        .route(
            "/api/episodes/{id}/processing/jobs",
            get(list_processing_jobs).post(create_processing_job),
        )
        .route("/api/processing/jobs/{id}", get(processing_job_status))
        .route(
            "/api/processing/jobs/{id}/cancel",
            post(cancel_processing_job),
        )
        .route("/api/transcripts/{id}", get(get_transcript))
        .route(
            "/api/recordings/{id}/editing/project",
            get(get_or_create_editing_project).post(create_editing_project),
        )
        .route(
            "/api/editing/projects/{id}",
            get(get_editing_project).put(save_editing_project),
        )
        .route(
            "/api/editing/projects/{id}/undo",
            post(undo_editing_project),
        )
        .route(
            "/api/editing/projects/{id}/redo",
            post(redo_editing_project),
        )
        .route(
            "/api/recordings/{id}/editing/auto",
            post(generate_auto_edit),
        )
        .route(
            "/api/editing/projects/{id}/render-instructions",
            get(render_instructions),
        )
        .route("/api/editing/projects/{id}/render", post(start_render_job))
        .route("/api/editing/projects/{id}/export", get(download_export))
        .route("/api/dashboard", get(dashboard))
        .layer(middleware::from_fn_with_state(state.clone(), require_admin));
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/invitations/{code}/preview", get(invitation_preview))
        .route("/api/invitations/{code}/redeem", post(redeem))
        .route("/api/participant/session", get(participant_session))
        .route("/api/participant/ice", get(participant_ice_servers))
        .route("/api/participant/{id}/ready", post(participant_ready))
        .route("/api/participant/{id}/leave", post(participant_leave))
        .route(
            "/api/episodes/{id}/recordings/active",
            get(active_recording),
        )
        .route(
            "/api/recordings/{session_id}/tracks",
            post(create_recording_track),
        )
        .route(
            "/api/recordings/{session_id}/tracks/{track_id}/chunks/{sequence}",
            post(upload_recording_chunk).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .merge(protected)
        .nest_service(
            "/assets",
            get_service(ServeDir::new(frontend_dir().join("assets"))),
        )
        .nest_service(
            "/wasm",
            get_service(ServeDir::new(frontend_dir().join("wasm"))),
        )
        .with_state(state.clone())
        .layer(socket_layer)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            request_origin_guard,
        ))
        .layer(CorsLayer::new())
        .layer(TraceLayer::new_for_http())
        .fallback(frontend_fallback)
}

async fn signaling_connect(socket: SocketRef, SocketState(state): SocketState<ServerState>) {
    let principal = match authenticate_signaling(&state, &socket).await {
        Ok(principal) => principal,
        Err(message) => {
            let payload = json!({"error": message});
            let _ = socket.emit("signal.error", &payload);
            let _ = socket.disconnect();
            return;
        }
    };
    let socket_id = socket.id.to_string();
    state.app.presence.insert(
        socket_id.clone(),
        serde_json::to_string(&json!({
            "role": principal.role,
            "episode_id": principal.episode_id,
            "participant_id": principal.participant_id,
            "room": serde_json::Value::Null,
        }))
        .unwrap_or_else(|_| "{}".to_owned()),
    );

    let state_for_join = state.clone();
    let principal_for_join = principal.clone();
    socket.on(
        "signal.join",
        move |socket: SocketRef, Data(input): Data<SignalJoin>| {
            let state = state_for_join.clone();
            let principal = principal_for_join.clone();
            async move {
                if let Err(message) = signaling_join(socket.clone(), state, principal, input).await
                {
                    let _ = socket.emit("signal.error", &json!({"error":message}));
                }
            }
        },
    );

    for event in [
        "webrtc.offer",
        "webrtc.answer",
        "webrtc.ice",
        "media.control",
    ] {
        let state = state.clone();
        let principal = principal.clone();
        socket.on(
            event,
            move |socket: SocketRef, Data(input): Data<SignalEnvelope>| {
                let state = state.clone();
                let principal = principal.clone();
                async move {
                    if let Err(message) =
                        forward_signaling_event(socket.clone(), state, principal, event, input)
                            .await
                    {
                        let _ = socket.emit("signal.error", &json!({"error":message}));
                    }
                }
            },
        );
    }

    let state_for_disconnect = state.clone();
    socket.on_disconnect(move |socket: SocketRef| {
        let state = state_for_disconnect.clone();
        async move {
            if let Some((_, value)) = state.app.presence.remove(&socket.id.to_string())
                && let Ok(metadata) = serde_json::from_str::<serde_json::Value>(&value)
                && let Some(room) = metadata["room"].as_str().map(str::to_owned)
            {
                let _ = socket
                    .to(room)
                    .emit(
                        "presence.left",
                        &json!({"socket_id": socket.id.to_string()}),
                    )
                    .await;
            }
        }
    });
    let _ = socket.emit("signal.authenticated", &principal);
}

async fn authenticate_signaling(
    state: &ServerState,
    socket: &SocketRef,
) -> Result<SignalPrincipal, String> {
    let headers = &socket.req_parts().headers;
    let token = cookie_value(headers, "fgl_session")
        .map(|token| ("fgl_session", token))
        .or_else(|| {
            cookie_value(headers, "fgl_participant").map(|token| ("fgl_participant", token))
        })
        .ok_or_else(|| "authenticated session required".to_owned())?;
    let row = sqlx::query_as::<_, (String, Option<String>, Option<String>, String)>(
        "SELECT role,episode_id,participant_id,expires_at FROM sessions WHERE token_hash=?",
    )
    .bind(hash_secret(&token.1))
    .fetch_optional(&state.app.db)
    .await
    .map_err(|_| "unable to validate signaling session".to_owned())?
    .filter(|(_, _, _, expires_at)| {
        fgl_core::parse_time(expires_at).is_some_and(|expiry| expiry > Utc::now())
    })
    .ok_or_else(|| "signaling session expired".to_owned())?;
    if token.0 == "fgl_session" && row.0 != "admin" {
        return Err("administrative signaling session required".into());
    }
    if token.0 == "fgl_participant" && row.0 == "admin" {
        return Err("participant signaling session required".into());
    }
    Ok(SignalPrincipal {
        role: row.0,
        episode_id: row.1,
        participant_id: row.2,
    })
}

async fn signaling_join(
    socket: SocketRef,
    state: ServerState,
    principal: SignalPrincipal,
    input: SignalJoin,
) -> Result<(), String> {
    let episode_id = uuid::Uuid::parse_str(&input.episode_id)
        .map_err(|_| "invalid episode".to_owned())?
        .to_string();
    if principal.role != "admin" && principal.episode_id.as_deref() != Some(&episode_id) {
        return Err("episode authorization failed".into());
    }
    let room = if principal.role == "founder" {
        let participant_id = principal
            .participant_id
            .as_deref()
            .ok_or_else(|| "participant identity missing".to_owned())?;
        let state_value: Option<String> =
            sqlx::query_scalar("SELECT state FROM queue_entries WHERE id=? AND episode_id=?")
                .bind(participant_id)
                .bind(&episode_id)
                .fetch_optional(&state.app.db)
                .await
                .map_err(|_| "unable to validate founder admission".to_owned())?;
        match state_value.as_deref() {
            Some("ON_STAGE") | Some("PRESENTING") | Some("COMPLETED") => {
                format!("episode:{episode_id}:stage")
            }
            _ => format!("episode:{episode_id}:waiting"),
        }
    } else {
        format!("episode:{episode_id}:stage")
    };
    socket.join(room.clone());
    if let Some(mut entry) = state.app.presence.get_mut(&socket.id.to_string()) {
        let mut metadata: serde_json::Value =
            serde_json::from_str(&entry).map_err(|_| "invalid signaling state".to_owned())?;
        metadata["episode_id"] = json!(episode_id);
        metadata["room"] = json!(room);
        *entry = serde_json::to_string(&metadata)
            .map_err(|_| "unable to save signaling state".to_owned())?;
    }
    let snapshot: Vec<serde_json::Value> = state
        .app
        .presence
        .iter()
        .filter_map(|entry| {
            let metadata = serde_json::from_str::<serde_json::Value>(entry.value()).ok()?;
            (metadata["room"].as_str() == Some(room.as_str())).then(|| {
                json!({
                    "socket_id": entry.key(),
                    "role": metadata["role"],
                    "participant_id": metadata["participant_id"],
                })
            })
        })
        .collect();
    socket
        .emit("presence.snapshot", &snapshot)
        .map_err(|_| "unable to send presence snapshot".to_owned())?;
    let joined = json!({"room":room,"role":principal.role,"mesh_limit":4});
    socket
        .emit("signal.joined", &joined)
        .map_err(|_| "unable to confirm signaling room".to_owned())?;
    let presence = json!({"socket_id":socket.id.to_string(),"role":principal.role,"participant_id":principal.participant_id});
    let _ = socket.to(room).emit("presence.joined", &presence).await;
    Ok(())
}

async fn forward_signaling_event(
    socket: SocketRef,
    state: ServerState,
    principal: SignalPrincipal,
    event: &'static str,
    input: SignalEnvelope,
) -> Result<(), String> {
    if input.target.len() > 128
        || serde_json::to_vec(&input.data)
            .map(|bytes| bytes.len() > 256 * 1024)
            .unwrap_or(true)
    {
        return Err("signaling message exceeds the bounded size limit".into());
    }
    let sender = socket.id.to_string();
    let sender_metadata = state
        .app
        .presence
        .get(&sender)
        .ok_or_else(|| "signaling session is not joined to a room".to_owned())?;
    let sender_json: serde_json::Value = serde_json::from_str(&sender_metadata)
        .map_err(|_| "invalid signaling presence".to_owned())?;
    let room = sender_json["room"]
        .as_str()
        .filter(|room| !room.ends_with(":waiting"))
        .ok_or_else(|| "waiting-room participants cannot access private studio media".to_owned())?
        .to_owned();
    let target_metadata = state
        .app
        .presence
        .get(&input.target)
        .ok_or_else(|| "target participant is not connected".to_owned())?;
    let target_json: serde_json::Value =
        serde_json::from_str(&target_metadata).map_err(|_| "invalid target presence".to_owned())?;
    if target_json["room"].as_str() != Some(room.as_str()) {
        return Err("target participant is outside the authorized signaling room".into());
    }
    let envelope = json!({"from":sender,"role":principal.role,"data":input.data});
    socket
        .to(input.target)
        .emit(event, &envelope)
        .await
        .map_err(|_| "target participant disconnected".to_owned())?;
    Ok(())
}

fn frontend_dir() -> PathBuf {
    if let Ok(path) = std::env::var("FGL_FRONTEND_DIR") {
        return PathBuf::from(path);
    }
    PathBuf::from("target/dx/fgl-ui/debug/web/public")
}

async fn frontend_fallback(uri: Uri) -> Response {
    if uri.path().starts_with("/api/") || uri.path().starts_with("/health/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"route not found"})),
        )
            .into_response();
    }
    let index = frontend_dir().join("index.html");
    match ServeFile::new(index)
        .oneshot(axum::http::Request::new(Body::empty()))
        .await
    {
        Ok(response) => response.into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":format!("frontend unavailable: {error}")})),
        )
            .into_response(),
    }
}

async fn ensure_frontend_assets() -> anyhow::Result<()> {
    let index = frontend_dir().join("index.html");
    let source_newer = [
        "crates/fgl-ui/src/main.rs",
        "crates/fgl-ui/src/lib.rs",
        "crates/fgl-ui/assets/app.css",
    ]
    .iter()
    .filter_map(|path| std::fs::metadata(path).ok()?.modified().ok())
    .any(|modified| {
        std::fs::metadata(&index)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .is_none_or(|built| modified > built)
    });
    if index.exists() && !source_newer {
        validate_frontend_bundle(&frontend_dir())?;
        return Ok(());
    }
    info!("frontend bundle missing; building Dioxus Web assets");
    let status = tokio::process::Command::new("dx")
        .args(["build", "--web", "-p", "fgl-ui"])
        .status()
        .await
        .map_err(|error| {
            anyhow::anyhow!("Dioxus CLI is required to build the frontend: {error}")
        })?;
    if !status.success() || !frontend_dir().join("index.html").exists() {
        anyhow::bail!(
            "Dioxus frontend build failed; run `dx build --web -p fgl-ui` and inspect the output"
        )
    }
    validate_frontend_bundle(&frontend_dir())?;
    Ok(())
}

fn validate_frontend_bundle(root: &std::path::Path) -> anyhow::Result<()> {
    let index = root.join("index.html");
    let index_text = std::fs::read_to_string(&index).map_err(|error| {
        anyhow::anyhow!("unable to read frontend index {}: {error}", index.display())
    })?;
    if (!index_text.contains("wasm/") && !index_text.contains("assets/"))
        || !index_text.contains("<div id=\"main\">")
    {
        anyhow::bail!(
            "frontend index is not a Dioxus Web bundle: {}",
            index.display()
        );
    }
    let assets = root.join("assets");
    if !assets.is_dir() {
        anyhow::bail!("frontend assets directory is missing: {}", assets.display());
    }
    let hashed = std::fs::read_dir(&assets)?
        .filter_map(Result::ok)
        .any(|entry| entry.path().is_file() && entry.file_name().to_string_lossy().contains("-dx"));
    if !hashed {
        anyhow::bail!(
            "frontend assets are not content-hashed under {}",
            assets.display()
        );
    }
    let bound_wasm = root.join("wasm").join("fgl-ui_bg.wasm").is_file();
    let hashed_wasm = std::fs::read_dir(&assets)?
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "wasm")
        });
    if !bound_wasm && !hashed_wasm {
        anyhow::bail!(
            "frontend bundle is missing a generated WASM binary under {}",
            root.display()
        );
    }
    Ok(())
}
async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
    info!("shutdown requested");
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

async fn session() -> impl IntoResponse {
    (
        StatusCode::OK,
        axum::Json(json!({"authenticated": true, "role": "admin"})),
    )
}

async fn profile(State(s): State<ServerState>) -> impl IntoResponse {
    let row = sqlx::query_as::<_, (String, String, String, String, String, String, Option<String>)>(
        "SELECT full_name,display_name,designation,company,biography,website,profile_object_key FROM host_profiles WHERE id=1",
    )
    .fetch_optional(&s.app.db)
    .await;
    match row {
        Ok(Some((
            full_name,
            display_name,
            designation,
            company,
            biography,
            website,
            profile_object_key,
        ))) => (
            StatusCode::OK,
            axum::Json(
                json!({"full_name":full_name,"display_name":display_name,"designation":designation,"company":company,"biography":biography,"website":website,"profile_object_key":profile_object_key}),
            ),
        ),
        Ok(None) => (
            StatusCode::OK,
            axum::Json(
                json!({"full_name":"","display_name":"","designation":"","company":"","biography":"","website":"","profile_object_key":null}),
            ),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to load host profile"})),
        ),
    }
}

async fn update_profile(
    State(s): State<ServerState>,
    Json(input): Json<ProfileInput>,
) -> impl IntoResponse {
    if input.full_name.trim().is_empty() || input.display_name.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"full_name and display_name are required"})),
        );
    }
    let result = sqlx::query("INSERT INTO host_profiles (id,full_name,display_name,designation,company,biography,website,updated_at) VALUES (1,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET full_name=excluded.full_name,display_name=excluded.display_name,designation=excluded.designation,company=excluded.company,biography=excluded.biography,website=excluded.website,updated_at=excluded.updated_at")
        .bind(input.full_name.trim()).bind(input.display_name.trim()).bind(input.designation.trim()).bind(input.company.trim()).bind(input.biography.trim()).bind(input.website.trim()).bind(fgl_core::now()).execute(&s.app.db).await;
    match result {
        Ok(_) => (StatusCode::OK, axum::Json(json!({"saved":true}))),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to save host profile"})),
        ),
    }
}

async fn upload_profile_picture(
    State(s): State<ServerState>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let Some(field) = multipart.next_field().await.ok().flatten() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"profile image is required"})),
        )
            .into_response();
    };
    let mime = field
        .content_type()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extension = match mime.as_str() {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        _ => {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                axum::Json(json!({"error":"only JPEG, PNG and WebP images are accepted"})),
            )
                .into_response();
        }
    };
    let bytes = match field.bytes().await {
        Ok(bytes) if bytes.len() <= 5 * 1024 * 1024 => bytes,
        Ok(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                axum::Json(json!({"error":"profile images are limited to 5 MB"})),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"error":"unable to read profile image"})),
            )
                .into_response();
        }
    };
    let valid_signature = match extension {
        "jpg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "webp" => bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP",
        _ => false,
    };
    if !valid_signature {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            axum::Json(json!({"error":"image bytes do not match the declared format"})),
        )
            .into_response();
    }
    let decoded = match image::load_from_memory(&bytes) {
        Ok(image) => image,
        Err(_) => {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                axum::Json(json!({"error":"image content could not be decoded"})),
            )
                .into_response();
        }
    };
    if decoded.width() > 4096 || decoded.height() > 4096 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            axum::Json(json!({"error":"decoded image dimensions exceed 4096x4096"})),
        )
            .into_response();
    }
    let normalized = decoded.thumbnail(512, 512);
    let mut normalized_bytes = Cursor::new(Vec::new());
    if normalized
        .write_to(&mut normalized_bytes, ImageFormat::Png)
        .is_err()
    {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            axum::Json(json!({"error":"image normalization failed"})),
        )
            .into_response();
    }
    let key = format!("profiles/host-{}.png", secure_code());
    if s._storage
        .put("thumbnails", &key, normalized_bytes.get_ref())
        .await
        .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to store profile image"})),
        )
            .into_response();
    }
    let old = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM host_profiles WHERE id=1",
    )
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    let result = sqlx::query("INSERT INTO host_profiles (id,full_name,display_name,designation,company,biography,website,profile_object_key,updated_at) VALUES (1,'','','','','','',?,?) ON CONFLICT(id) DO UPDATE SET profile_object_key=excluded.profile_object_key,updated_at=excluded.updated_at")
        .bind(&key).bind(fgl_core::now()).execute(&s.app.db).await;
    if result.is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to persist profile image"})),
        )
            .into_response();
    }
    if let Some(old) = old
        && old != key
    {
        let _ = tokio::fs::remove_file(
            s._storage
                .object_path("thumbnails", &old)
                .unwrap_or_default(),
        )
        .await;
    }
    (
        StatusCode::OK,
        axum::Json(json!({"saved":true,"profile_object_key":key})),
    )
        .into_response()
}

async fn profile_picture(State(s): State<ServerState>) -> impl IntoResponse {
    let key = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM host_profiles WHERE id=1",
    )
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    let Some(key) = key else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"profile image not found"})),
        )
            .into_response();
    };
    let Ok(path) = s._storage.object_path("thumbnails", &key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let mime = if key.ends_with(".png") {
                "image/png"
            } else if key.ends_with(".webp") {
                "image/webp"
            } else {
                "image/jpeg"
            };
            ([(header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn delete_profile_picture(State(s): State<ServerState>) -> impl IntoResponse {
    let key = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM host_profiles WHERE id=1",
    )
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    if let Some(key) = key
        && let Ok(path) = s._storage.object_path("thumbnails", &key)
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    match sqlx::query("UPDATE host_profiles SET profile_object_key=NULL,updated_at=? WHERE id=1")
        .bind(fgl_core::now())
        .execute(&s.app.db)
        .await
    {
        Ok(_) => (StatusCode::OK, axum::Json(json!({"deleted":true}))).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to remove profile image"})),
        )
            .into_response(),
    }
}

async fn settings(State(s): State<ServerState>) -> impl IntoResponse {
    match sqlx::query_as::<_, (String, String)>(
        "SELECT key,value FROM application_settings ORDER BY key",
    )
    .fetch_all(&s.app.db)
    .await
    {
        Ok(rows) => (
            StatusCode::OK,
            axum::Json(
                json!({"values":rows.into_iter().collect::<std::collections::BTreeMap<_,_>>(),"public_url":s.app.config.public_url,"lan_url":s.app.config.lan_url,"port":s.app.config.port}),
            ),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to load settings"})),
        ),
    }
}

async fn update_settings(
    State(s): State<ServerState>,
    Json(values): Json<std::collections::BTreeMap<String, String>>,
) -> impl IntoResponse {
    let allowed = [
        "invitation_url_mode",
        "lan_url",
        "stun_urls",
        "turn_url",
        "session_ttl",
    ];
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({"error":"unable to begin settings update"})),
            );
        }
    };
    for (key, value) in values {
        if allowed.contains(&key.as_str()) && sqlx::query("INSERT INTO application_settings (key,value,updated_at) VALUES (?,?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at").bind(key).bind(value).bind(fgl_core::now()).execute(&mut *tx).await.is_err() {
            return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to save settings"})));
        }
    }
    if tx.commit().await.is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to commit settings"})),
        );
    }
    (StatusCode::OK, axum::Json(json!({"saved":true})))
}

async fn diagnostics() -> impl IntoResponse {
    let ffmpeg = command_available("ffmpeg", &["-version"]).await;
    let ffprobe = command_available("ffprobe", &["-version"]).await;
    let nvidia =
        command_available("nvidia-smi", &["--query-gpu=name", "--format=csv,noheader"]).await;
    (
        StatusCode::OK,
        axum::Json(
            json!({"ffmpeg":ffmpeg,"ffprobe":ffprobe,"nvidia":nvidia,"cpu":"Unavailable: Windows metrics provider not configured","memory":"Unavailable: Windows metrics provider not configured","disk":"Available through storage health checks"}),
        ),
    )
}

async fn processing_models(
    State(s): State<ServerState>,
    Path(_episode_id): Path<String>,
) -> Response {
    (
        StatusCode::OK,
        Json(
            serde_json::to_value(s.processing.models().await)
                .unwrap_or_else(|_| json!({"error":"unable to inspect models"})),
        ),
    )
        .into_response()
}

async fn create_processing_job(
    State(s): State<ServerState>,
    Path(episode_id): Path<String>,
    Json(input): Json<JobRequest>,
) -> Response {
    match s.processing.enqueue(&episode_id, input).await {
        Ok(id) => (
            StatusCode::ACCEPTED,
            Json(json!({"id":id,"state":"PENDING"})),
        )
            .into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn list_processing_jobs(
    State(s): State<ServerState>,
    Path(episode_id): Path<String>,
) -> Response {
    let rows = sqlx::query_as::<_, (String, String, String, f64, i64, Option<String>, Option<String>, String, String)>(
        "SELECT id,kind,state,progress,attempts,error,output_ref,resource,updated_at FROM processing_jobs WHERE episode_id=? ORDER BY created_at DESC",
    )
    .bind(&episode_id)
    .fetch_all(&s.app.db)
    .await;
    match rows {
        Ok(rows) => (StatusCode::OK, Json(rows.into_iter().map(|row| json!({"id":row.0,"kind":row.1,"state":row.2,"progress":row.3,"attempts":row.4,"error":row.5,"output_ref":row.6,"resource":row.7,"updated_at":row.8})).collect::<Vec<_>>())).into_response(),
        Err(_) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to load processing jobs"),
    }
}

async fn processing_job_status(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    let row = sqlx::query_as::<_, (String, String, String, f64, i64, Option<String>, Option<String>, String, i64, String)>(
        "SELECT id,kind,state,progress,attempts,error,output_ref,resource,cancel_requested,updated_at FROM processing_jobs WHERE id=?",
    ).bind(&id).fetch_optional(&s.app.db).await;
    match row {
        Ok(Some(row)) => (StatusCode::OK, Json(json!({"id":row.0,"kind":row.1,"state":row.2,"progress":row.3,"attempts":row.4,"error":row.5,"output_ref":row.6,"resource":row.7,"cancel_requested":row.8 != 0,"updated_at":row.9}))).into_response(),
        Ok(None) => auth_error(StatusCode::NOT_FOUND, "processing job not found"),
        Err(_) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to load processing job"),
    }
}

async fn cancel_processing_job(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    match sqlx::query("UPDATE processing_jobs SET cancel_requested=1,updated_at=? WHERE id=? AND state IN ('PENDING','RUNNING')").bind(now()).bind(&id).execute(&s.app.db).await {
        Ok(result) if result.rows_affected() == 1 => (StatusCode::ACCEPTED, Json(json!({"id":id,"cancel_requested":true}))).into_response(),
        Ok(_) => auth_error(StatusCode::CONFLICT, "processing job is not cancellable"),
        Err(_) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to cancel processing job"),
    }
}

async fn get_transcript(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    let row = sqlx::query_as::<_, (String, String, String, String, Option<String>, Option<String>, Option<String>, String)>(
        "SELECT id,episode_id,track_id,language,hinglish_object_key,srt_object_key,vtt_object_key,state FROM transcripts WHERE id=?",
    ).bind(&id).fetch_optional(&s.app.db).await;
    match row {
        Ok(Some(row)) => (StatusCode::OK, Json(json!({"id":row.0,"episode_id":row.1,"track_id":row.2,"language":row.3,"hinglish_object_key":row.4,"srt_object_key":row.5,"vtt_object_key":row.6,"state":row.7}))).into_response(),
        Ok(None) => auth_error(StatusCode::NOT_FOUND, "transcript not found"),
        Err(_) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to load transcript"),
    }
}

async fn recording_episode(s: &ServerState, recording_id: &str) -> Result<String, Response> {
    sqlx::query_scalar("SELECT episode_id FROM recording_sessions WHERE id=?")
        .bind(recording_id)
        .fetch_optional(&s.app.db)
        .await
        .map_err(|_| {
            auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to load recording",
            )
        })?
        .ok_or_else(|| auth_error(StatusCode::NOT_FOUND, "recording not found"))
}

async fn get_or_create_editing_project(
    State(s): State<ServerState>,
    Path(recording_id): Path<String>,
) -> Response {
    let row = sqlx::query_as::<_, (String, String, String, i64, String, String, String)>(
        "SELECT id,episode_id,name,current_version,timeline_json,created_at,updated_at FROM editing_projects WHERE recording_session_id=? ORDER BY updated_at DESC LIMIT 1",
    )
    .bind(&recording_id)
    .fetch_optional(&s.app.db)
    .await;
    match row {
        Ok(Some(row)) => editing_project_json(row).into_response(),
        Ok(None) => auth_error(
            StatusCode::NOT_FOUND,
            "editing project not found; create one first",
        ),
        Err(_) => auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to load editing project",
        ),
    }
}

async fn create_editing_project(
    State(s): State<ServerState>,
    Path(recording_id): Path<String>,
    body: Option<Json<serde_json::Value>>,
) -> Response {
    let Ok(episode_id) = recording_episode(&s, &recording_id).await else {
        return auth_error(StatusCode::NOT_FOUND, "recording not found");
    };
    let project_id = uuid::Uuid::new_v4().to_string();
    let now = now();
    let timeline =
        serde_json::to_string(&TimelineDocument::default()).unwrap_or_else(|_| "{}".into());
    let name = body
        .and_then(|Json(value)| value["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "Untitled edit".into());
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to begin editing project",
            );
        }
    };
    if sqlx::query("INSERT INTO editing_projects (id,episode_id,recording_session_id,name,current_version,timeline_json,created_at,updated_at) VALUES (?,?,?, ?,1,?,?,?)")
        .bind(&project_id).bind(&episode_id).bind(&recording_id).bind(&name).bind(&timeline).bind(&now).bind(&now).execute(&mut *tx).await.is_err()
        || sqlx::query("INSERT INTO editing_project_versions (id,project_id,version,timeline_json,created_at) VALUES (?,?,?,?,?)").bind(uuid::Uuid::new_v4().to_string()).bind(&project_id).bind(1_i64).bind(&timeline).bind(&now).execute(&mut *tx).await.is_err()
        || tx.commit().await.is_err()
    { return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to persist editing project"); }
    (StatusCode::CREATED, Json(json!({"id":project_id,"episode_id":episode_id,"recording_session_id":recording_id,"name":name,"version":1,"timeline":serde_json::from_str::<serde_json::Value>(&timeline).unwrap_or_else(|_| json!({}))}))).into_response()
}

fn editing_project_json(
    row: (String, String, String, i64, String, String, String),
) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::OK,
        Json(
            json!({"id":row.0,"episode_id":row.1,"name":row.2,"version":row.3,"timeline":serde_json::from_str::<serde_json::Value>(&row.4).unwrap_or_else(|_| json!({})),"created_at":row.5,"updated_at":row.6}),
        ),
    )
}

async fn list_recording_sessions(
    State(s): State<ServerState>,
    Path(episode_id): Path<String>,
) -> Response {
    let rows = sqlx::query_as::<_, (String, String, String, i64, i64, String, String)>(
        "SELECT id,state,started_at,duration_ms,uploaded_bytes,recovery_status,updated_at FROM recording_sessions WHERE episode_id=? ORDER BY created_at DESC",
    )
    .bind(&episode_id)
    .fetch_all(&s.app.db)
    .await;
    match rows {
        Ok(rows) => (StatusCode::OK, Json(rows.into_iter().map(|row| json!({"id":row.0,"state":row.1,"started_at":row.2,"duration_ms":row.3,"uploaded_bytes":row.4,"recovery_status":row.5,"updated_at":row.6})).collect::<Vec<_>>())).into_response(),
        Err(_) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to load recording sessions"),
    }
}

async fn get_editing_project(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    let row = sqlx::query_as::<_, (String, String, String, i64, String, String, String)>("SELECT id,episode_id,name,current_version,timeline_json,created_at,updated_at FROM editing_projects WHERE id=?").bind(&id).fetch_optional(&s.app.db).await;
    match row {
        Ok(Some(row)) => editing_project_json(row).into_response(),
        Ok(None) => auth_error(StatusCode::NOT_FOUND, "editing project not found"),
        Err(_) => auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to load editing project",
        ),
    }
}

async fn save_editing_project(
    State(s): State<ServerState>,
    Path(id): Path<String>,
    Json(input): Json<serde_json::Value>,
) -> Response {
    let timeline: TimelineDocument =
        match serde_json::from_value::<TimelineDocument>(input["timeline"].clone()) {
            Ok(value) if value.transition_ms <= 2000 => value,
            _ => return auth_error(StatusCode::BAD_REQUEST, "invalid timeline document"),
        };
    let text = match serde_json::to_string(&timeline) {
        Ok(text) => text,
        Err(_) => return auth_error(StatusCode::BAD_REQUEST, "timeline is not serializable"),
    };
    let now = now();
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to begin editing save",
            );
        }
    };
    let current: Option<(i64,)> =
        sqlx::query_as("SELECT current_version FROM editing_projects WHERE id=?")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .ok()
            .flatten();
    let Some((version,)) = current else {
        return auth_error(StatusCode::NOT_FOUND, "editing project not found");
    };
    let next = version + 1;
    if sqlx::query("UPDATE editing_projects SET current_version=?,timeline_json=?,updated_at=? WHERE id=?").bind(next).bind(&text).bind(&now).bind(&id).execute(&mut *tx).await.is_err()
        || sqlx::query("INSERT INTO editing_project_versions (id,project_id,version,timeline_json,created_at) VALUES (?,?,?,?,?)").bind(uuid::Uuid::new_v4().to_string()).bind(&id).bind(next).bind(&text).bind(&now).execute(&mut *tx).await.is_err()
        || tx.commit().await.is_err()
    { return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to save editing project"); }
    (
        StatusCode::OK,
        Json(json!({"id":id,"version":next,"timeline":timeline})),
    )
        .into_response()
}

async fn move_editing_version(
    State(s): State<ServerState>,
    Path(id): Path<String>,
    direction: i64,
) -> Response {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT current_version,timeline_json FROM editing_projects WHERE id=?")
            .bind(&id)
            .fetch_optional(&s.app.db)
            .await
            .ok()
            .flatten();
    let Some((current, _)) = row else {
        return auth_error(StatusCode::NOT_FOUND, "editing project not found");
    };
    let target = current + direction;
    if target < 1 {
        return auth_error(StatusCode::CONFLICT, "no earlier timeline version exists");
    }
    let timeline: Option<(String,)> = sqlx::query_as(
        "SELECT timeline_json FROM editing_project_versions WHERE project_id=? AND version=?",
    )
    .bind(&id)
    .bind(target)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten();
    let Some((timeline,)) = timeline else {
        return auth_error(StatusCode::CONFLICT, "no timeline version exists");
    };
    sqlx::query(
        "UPDATE editing_projects SET current_version=?,timeline_json=?,updated_at=? WHERE id=?",
    )
    .bind(target)
    .bind(&timeline)
    .bind(now())
    .bind(&id)
    .execute(&s.app.db)
    .await
    .ok();
    (StatusCode::OK, Json(json!({"id":id,"version":target,"timeline":serde_json::from_str::<serde_json::Value>(&timeline).unwrap_or_else(|_| json!({}))}))).into_response()
}
async fn undo_editing_project(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    move_editing_version(State(s), Path(id), -1).await
}
async fn redo_editing_project(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    move_editing_version(State(s), Path(id), 1).await
}

async fn generate_auto_edit(
    State(s): State<ServerState>,
    Path(recording_id): Path<String>,
) -> Response {
    let episode_id = match recording_episode(&s, &recording_id).await {
        Ok(id) => id,
        Err(error) => return error,
    };
    let rows = sqlx::query_as::<_, (String, String, String)>("SELECT track_id,source_object_key,language FROM transcripts WHERE recording_session_id=? AND state='COMPLETED' ORDER BY created_at").bind(&recording_id).fetch_all(&s.app.db).await.unwrap_or_default();
    if rows.is_empty() {
        return auth_error(
            StatusCode::CONFLICT,
            "automatic editing requires a completed transcript",
        );
    }
    let mut timeline = TimelineDocument::default();
    let mut segments = Vec::<(i64, i64, String, String)>::new();
    for (track_id, path, _language) in rows {
        let path = std::path::PathBuf::from(path);
        if !path.starts_with(&s.app.config.data_dir) {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(path).await else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        for segment in value["transcription"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let Some(from) =
                parse_timestamp(segment["timestamps"]["from"].as_str().unwrap_or_default())
            else {
                continue;
            };
            let Some(to) =
                parse_timestamp(segment["timestamps"]["to"].as_str().unwrap_or_default())
            else {
                continue;
            };
            let speech = segment["text"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned();
            if speech.is_empty() {
                continue;
            }
            segments.push((from, to, track_id.clone(), speech.clone()));
            timeline
                .captions
                .push(json!({"start_ms":from,"end_ms":to,"text":speech,"track_id":track_id}));
            timeline.events.push(json!({"type":"speaker_focus","start_ms":from,"end_ms":to,"track_id":track_id,"layout":"focused-speaker","transition_ms":timeline.transition_ms}));
            for word in speech.split_whitespace() {
                if ["fuck", "shit", "damn", "bitch"].contains(&word.to_ascii_lowercase().as_str()) {
                    timeline.censorship.push(json!({"start_ms":from,"end_ms":to,"text":word,"review":"pending","effect":"beep"}));
                }
            }
        }
    }
    segments.sort_by_key(|segment| segment.0);
    for pair in segments.windows(2) {
        if pair[1].0 < pair[0].1 {
            timeline.events.push(json!({"type":"overlap","start_ms":pair[1].0,"end_ms":pair[0].1,"tracks":[pair[0].2,pair[1].2]}));
        }
        if pair[1].0 - pair[0].1 > 1500 {
            timeline.silence_suggestions.push(json!({"start_ms":pair[0].1,"end_ms":pair[1].0,"review":"pending","reason":"long silence"}));
        }
    }
    timeline
        .events
        .sort_by_key(|event| event["start_ms"].as_i64().unwrap_or_default());
    let request = json!({"name":"Automatic edit","timeline":timeline});
    let existing = sqlx::query_scalar::<_, String>("SELECT id FROM editing_projects WHERE recording_session_id=? ORDER BY updated_at DESC LIMIT 1").bind(&recording_id).fetch_optional(&s.app.db).await.ok().flatten();
    let project_id = if let Some(id) = existing {
        id
    } else {
        let created = create_editing_project(
            State(s.clone()),
            Path(recording_id.clone()),
            Some(Json(json!({"name":"Automatic edit"}))),
        )
        .await;
        if created.status() != StatusCode::CREATED {
            return created;
        }
        let body = axum::body::to_bytes(created.into_body(), 128 * 1024)
            .await
            .unwrap_or_default();
        serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["id"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let saved = save_editing_project(State(s), Path(project_id), Json(request)).await;
    let _ = episode_id;
    saved
}

fn parse_timestamp(value: &str) -> Option<i64> {
    let parts: Vec<_> = value.split([':', ',']).collect();
    if parts.len() != 4 {
        return None;
    }
    Some(
        parts[0].parse::<i64>().ok()? * 3_600_000
            + parts[1].parse::<i64>().ok()? * 60_000
            + parts[2].parse::<i64>().ok()? * 1_000
            + parts[3].parse::<i64>().ok()?,
    )
}

async fn render_instructions(State(s): State<ServerState>, Path(id): Path<String>) -> Response {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT timeline_json FROM editing_projects WHERE id=?")
            .bind(&id)
            .fetch_optional(&s.app.db)
            .await
            .ok()
            .flatten();
    let Some((timeline,)) = row else {
        return auth_error(StatusCode::NOT_FOUND, "editing project not found");
    };
    let Ok(document) = serde_json::from_str::<TimelineDocument>(&timeline) else {
        return auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "timeline document is invalid",
        );
    };
    (StatusCode::OK, Json(json!({"project_id":id,"source_policy":"read-only raw tracks","transition_ms":document.transition_ms,"default_layout":document.default_layout,"events":document.events,"captions":document.captions,"censorship":document.censorship,"silence_suggestions":document.silence_suggestions,"rendering":"deterministic instructions only; final rendering remains a separate validated job"}))).into_response()
}

async fn start_render_job(
    State(s): State<ServerState>,
    Path(project_id): Path<String>,
) -> Response {
    let project: Option<(String, String)> =
        sqlx::query_as("SELECT episode_id,recording_session_id FROM editing_projects WHERE id=?")
            .bind(&project_id)
            .fetch_optional(&s.app.db)
            .await
            .ok()
            .flatten();
    let Some((episode_id, recording_session_id)) = project else {
        return auth_error(StatusCode::NOT_FOUND, "editing project not found");
    };
    let request = JobRequest {
        kind: "render".into(),
        recording_session_id: Some(recording_session_id),
        track_id: None,
        language: None,
        project_id: Some(project_id),
    };
    match s.processing.enqueue(&episode_id, request).await {
        Ok(id) => (StatusCode::ACCEPTED, Json(json!({"id":id,"state":"PENDING","message":"Render queued; raw recordings remain unchanged"}))).into_response(),
        Err(error) => (StatusCode::BAD_REQUEST, Json(json!({"error":error.to_string()}))).into_response(),
    }
}

async fn download_export(
    State(s): State<ServerState>,
    Path(project_id): Path<String>,
    request: axum::http::Request<Body>,
) -> Response {
    let output: Option<(String,)> = sqlx::query_as("SELECT output_ref FROM processing_jobs WHERE kind='render' AND state='COMPLETED' AND input_ref LIKE ? ORDER BY updated_at DESC LIMIT 1")
        .bind(format!("%{project_id}%"))
        .fetch_optional(&s.app.db)
        .await
        .ok()
        .flatten();
    let Some((output,)) = output else {
        return auth_error(StatusCode::NOT_FOUND, "validated export is not available");
    };
    let path = PathBuf::from(output);
    let export_root = s.app.config.data_dir.join("exports");
    if !path.starts_with(&export_root) || !path.is_file() {
        return auth_error(StatusCode::NOT_FOUND, "validated export is not available");
    }
    match ServeFile::new(path).oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(_) => auth_error(StatusCode::NOT_FOUND, "unable to open export"),
    }
}

async fn command_available(program: &str, args: &[&str]) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tokio::process::Command::new(program).args(args).output(),
    )
    .await
    .is_ok_and(|result| result.is_ok_and(|output| output.status.success()))
}

async fn require_admin(
    State(s): State<ServerState>,
    request: axum::http::Request<axum::body::Body>,
    next: middleware::Next,
) -> Response {
    let token = request
        .headers()
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (name, value) = cookie.trim().split_once('=')?;
                (name == "fgl_session").then(|| value.to_owned())
            })
        });
    match token {
        Some(token)
            if fgl_core::validate_admin_session(&s.app.db, &token)
                .await
                .unwrap_or(false) =>
        {
            next.run(request).await
        }
        _ => auth_error(StatusCode::UNAUTHORIZED, "authentication required"),
    }
}

async fn request_origin_guard(
    State(s): State<ServerState>,
    request: axum::http::Request<axum::body::Body>,
    next: middleware::Next,
) -> Response {
    if matches!(
        request.method(),
        &Method::POST | &Method::PUT | &Method::PATCH | &Method::DELETE
    ) && let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        let normalize = |value: &str| value.trim_end_matches('/').to_owned();
        let mut allowed = vec![
            normalize(&s.app.config.public_url),
            normalize(&s.app.config.lan_url),
            format!("http://localhost:{}", s.app.config.port),
            format!("http://127.0.0.1:{}", s.app.config.port),
        ];
        if let Some(host) = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
        {
            allowed.push(format!("http://{host}"));
            allowed.push(format!("https://{host}"));
        }
        if !allowed.iter().any(|candidate| candidate == origin) {
            return auth_error(StatusCode::FORBIDDEN, "request origin is not allowed");
        }
    }
    next.run(request).await
}

fn auth_error(status: StatusCode, message: &'static str) -> Response {
    (status, axum::Json(json!({"error": message}))).into_response()
}

async fn login(
    State(s): State<ServerState>,
    request_headers: HeaderMap,
    Json(input): Json<Login>,
) -> Response {
    if !fgl_core::secrets_equal(&input.token, &s.app.config.admin_token) {
        return auth_error(StatusCode::UNAUTHORIZED, "invalid admin token");
    }
    let session = match fgl_core::create_session(&s.app.db, s.app.config.session_ttl_hours).await {
        Ok(session) => session,
        Err(_) => {
            return auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to create session",
            );
        }
    };
    let mut response_headers = HeaderMap::new();
    let secure = if request_headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"))
    {
        "; Secure"
    } else {
        ""
    };
    response_headers.insert(
        header::SET_COOKIE,
        format!(
            "fgl_session={session}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{}",
            s.app.config.session_ttl_hours * 3600,
            secure
        )
        .parse()
        .unwrap(),
    );
    (
        StatusCode::OK,
        response_headers,
        axum::Json(json!({"role":"admin"})),
    )
        .into_response()
}

async fn logout(State(s): State<ServerState>, headers: HeaderMap) -> Response {
    if let Some(token) = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (name, value) = cookie.trim().split_once('=')?;
                (name == "fgl_session").then(|| value.to_owned())
            })
        })
    {
        let _ = sqlx::query("DELETE FROM sessions WHERE token_hash=?")
            .bind(fgl_core::hash_secret(&token))
            .execute(&s.app.db)
            .await;
    }
    let mut response = (StatusCode::OK, axum::Json(json!({"logged_out":true}))).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        "fgl_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"
            .parse()
            .unwrap(),
    );
    response
}
async fn new_episode(
    State(s): State<ServerState>,
    Json(i): Json<EpisodeInput>,
) -> impl IntoResponse {
    match create_episode_with_slots(
        &s.app.db,
        i.number,
        &i.title,
        i.description.as_deref().unwrap_or(""),
        &s.invitation_key,
    )
    .await
    {
        Ok((e, slots)) => {
            let invitations = slots.into_iter().map(|(id, kind, code)| json!({"id":id,"kind":kind,"code":code,"url":format!("{}/join/{}",s.app.config.public_url,code)})).collect::<Vec<_>>();
            (
                StatusCode::CREATED,
                axum::Json(json!({"episode":e,"invitations":invitations})),
            )
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":e.to_string()})),
        ),
    }
}

async fn get_invitations(
    Path(id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let rows = sqlx::query_as::<_, (String, String, String, String, String, String, String, Option<Vec<u8>>, i64, i64, String, Option<String>)>("SELECT id,kind,slot_label,designation,company,project_name,biography,secret_ciphertext,uses,revoked,expires_at,profile_object_key FROM invitations WHERE episode_id=? ORDER BY kind,slot_label")
        .bind(id).fetch_all(&s.app.db).await;
    match rows {
        Ok(rows) => {
            let items = rows.into_iter().map(|(id, kind, label, designation, company, project, biography, ciphertext, uses, revoked, expires_at, profile_object_key)| {
                let code = ciphertext.as_deref().and_then(|value| decrypt_invitation_secret(value, &s.invitation_key).ok()).unwrap_or_default();
                json!({"id":id,"kind":kind,"slot_label":label,"designation":designation,"company":company,"project_name":project,"biography":biography,"uses":uses,"revoked":revoked != 0,"expires_at":expires_at,"profile_object_key":profile_object_key,"code":code})
            }).collect::<Vec<_>>();
            (StatusCode::OK, axum::Json(json!({"items":items})))
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to load invitations"})),
        ),
    }
}

async fn update_invitation(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
    Json(input): Json<InvitationEdit>,
) -> impl IntoResponse {
    let result = sqlx::query("UPDATE invitations SET slot_label=COALESCE(?,slot_label),designation=COALESCE(?,designation),company=COALESCE(?,company),project_name=COALESCE(?,project_name),biography=COALESCE(?,biography) WHERE id=?")
        .bind(input.name).bind(input.designation).bind(input.company).bind(input.project_name).bind(input.biography).bind(invitation_id).execute(&s.app.db).await;
    match result {
        Ok(result) if result.rows_affected() == 1 => {
            (StatusCode::OK, axum::Json(json!({"saved":true})))
        }
        Ok(_) => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"invitation not found"})),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to update invitation"})),
        ),
    }
}

async fn regenerate_invitation(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let code = secure_code();
    let Ok(ciphertext) = fgl_core::encrypt_invitation_secret(&code, &s.invitation_key) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to protect invitation secret"})),
        );
    };
    let result = sqlx::query(
        "UPDATE invitations SET code_hash=?,secret_ciphertext=?,uses=0,revoked=0 WHERE id=?",
    )
    .bind(hash_secret(&code))
    .bind(ciphertext)
    .bind(invitation_id)
    .execute(&s.app.db)
    .await;
    match result {
        Ok(result) if result.rows_affected() == 1 => (
            StatusCode::OK,
            axum::Json(
                json!({"code":code,"url":format!("{}/join/{code}",s.app.config.public_url)}),
            ),
        ),
        Ok(_) => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"invitation not found"})),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to regenerate invitation"})),
        ),
    }
}

async fn revoke_invitation(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    match sqlx::query("UPDATE invitations SET revoked=1 WHERE id=?")
        .bind(invitation_id)
        .execute(&s.app.db)
        .await
    {
        Ok(result) if result.rows_affected() == 1 => {
            (StatusCode::OK, axum::Json(json!({"revoked":true})))
        }
        Ok(_) => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"invitation not found"})),
        ),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to revoke invitation"})),
        ),
    }
}

async fn upload_invitation_picture(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let Some(field) = multipart.next_field().await.ok().flatten() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"profile image is required"})),
        )
            .into_response();
    };
    let bytes = match field.bytes().await {
        Ok(bytes) if bytes.len() <= 5 * 1024 * 1024 => bytes,
        Ok(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                axum::Json(json!({"error":"profile images are limited to 5 MB"})),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"error":"unable to read profile image"})),
            )
                .into_response();
        }
    };
    match image::guess_format(&bytes) {
        Ok(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP) => {}
        _ => {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                axum::Json(json!({"error":"only valid JPEG, PNG and WebP images are accepted"})),
            )
                .into_response();
        }
    };
    let decoded = match image::load_from_memory(&bytes) {
        Ok(image) => image,
        Err(_) => {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                axum::Json(json!({"error":"image could not be decoded"})),
            )
                .into_response();
        }
    };
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || u64::from(width) * u64::from(height) > 16_000_000
    {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            axum::Json(json!({"error":"image dimensions are too large"})),
        )
            .into_response();
    }
    let normalized = decoded.resize_to_fill(512, 512, FilterType::Lanczos3);
    let mut output = Cursor::new(Vec::new());
    if normalized.write_to(&mut output, ImageFormat::Png).is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to normalize profile image"})),
        )
            .into_response();
    }
    let key = format!("profiles/participant-{}.png", secure_code());
    if s._storage
        .put("thumbnails", &key, output.get_ref())
        .await
        .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to store profile image"})),
        )
            .into_response();
    }
    let old = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM invitations WHERE id=?",
    )
    .bind(&invitation_id)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    let result = sqlx::query("UPDATE invitations SET profile_object_key=? WHERE id=?")
        .bind(&key)
        .bind(&invitation_id)
        .execute(&s.app.db)
        .await;
    if result.is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to persist profile image"})),
        )
            .into_response();
    }
    if let Some(old) = old.filter(|old| old != &key)
        && let Ok(path) = s._storage.object_path("thumbnails", &old)
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    (
        StatusCode::OK,
        axum::Json(json!({"saved":true,"profile_object_key":key})),
    )
        .into_response()
}

async fn get_invitation_picture(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let key = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM invitations WHERE id=?",
    )
    .bind(invitation_id)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    let Some(key) = key else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(path) = s._storage.object_path("thumbnails", &key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "image/png")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn delete_invitation_picture(
    Path(invitation_id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let key = sqlx::query_scalar::<_, Option<String>>(
        "SELECT profile_object_key FROM invitations WHERE id=?",
    )
    .bind(&invitation_id)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten()
    .flatten();
    let result = sqlx::query("UPDATE invitations SET profile_object_key=NULL WHERE id=?")
        .bind(invitation_id)
        .execute(&s.app.db)
        .await;
    if result.is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to remove profile image"})),
        );
    }
    if let Some(key) = key
        && let Ok(path) = s._storage.object_path("thumbnails", &key)
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    (StatusCode::OK, axum::Json(json!({"deleted":true})))
}

async fn get_episodes(State(s): State<ServerState>) -> impl IntoResponse {
    let result = sqlx::query_as::<_, (String, i64, String, String, String, String, String, Option<String>)>(
        "SELECT id,number,title,description,state,created_at,updated_at,scheduled_at FROM episodes ORDER BY number DESC,created_at DESC",
    )
    .fetch_all(&s.app.db)
    .await;
    match result {
        Ok(rows) => {
            let episodes = rows
                .into_iter()
                .map(|(id, number, title, description, state, created_at, updated_at, scheduled_at)| {
                    json!({"id":id,"number":number,"title":title,"description":description,"state":state,"created_at":created_at,"updated_at":updated_at,"scheduled_at":scheduled_at})
                })
                .collect::<Vec<_>>();
            (StatusCode::OK, axum::Json(json!(episodes)))
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to load episodes"})),
        ),
    }
}

async fn get_episode(Path(id): Path<String>, State(s): State<ServerState>) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode ID"})),
        )
            .into_response();
    };
    match sqlx::query_as::<_, (String, i64, String, String, String, String, String, Option<String>)>("SELECT id,number,title,description,state,created_at,updated_at,scheduled_at FROM episodes WHERE id=?")
        .bind(episode_id.to_string()).fetch_optional(&s.app.db).await {
        Ok(Some((id,number,title,description,state,created_at,updated_at,scheduled_at))) => (StatusCode::OK, axum::Json(json!({"id":id,"number":number,"title":title,"description":description,"state":state,"created_at":created_at,"updated_at":updated_at,"scheduled_at":scheduled_at}))).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, axum::Json(json!({"error":"episode not found"}))).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to load episode"}))).into_response(),
    }
}

async fn edit_episode(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(input): Json<EpisodeUpdateInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode ID"})),
        )
            .into_response();
    };
    if input.title.trim().is_empty() || input.number < 1 {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"positive episode number and title are required"})),
        )
            .into_response();
    }
    match update_episode(
        &s.app.db,
        episode_id,
        input.number,
        &input.title,
        input.description.as_deref().unwrap_or(""),
        input.scheduled_at.as_deref(),
    )
    .await
    {
        Ok(episode) => (StatusCode::OK, axum::Json(episode)).into_response(),
        Err(error) if error.to_string() == "episode not found" => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"episode not found"})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to update episode"})),
        )
            .into_response(),
    }
}

async fn set_episode_state(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(input): Json<EpisodeStateInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode ID"})),
        )
            .into_response();
    };
    match transition_episode(&s.app.db, episode_id, &input.state.to_uppercase()).await {
        Ok(episode) => (StatusCode::OK, axum::Json(episode)).into_response(),
        Err(error) if error.to_string() == "invalid episode state" => (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode state"})),
        )
            .into_response(),
        Err(error) if error.to_string() == "episode not found" => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"episode not found"})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to update episode state"})),
        )
            .into_response(),
    }
}

async fn archive_episode(
    Path(id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    set_episode_state(
        Path(id),
        State(s),
        Json(EpisodeStateInput {
            state: "ARCHIVED".into(),
        }),
    )
    .await
}

async fn remove_episode(Path(id): Path<String>, State(s): State<ServerState>) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode ID"})),
        )
            .into_response();
    };
    match delete_episode(&s.app.db, episode_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) if error.to_string() == "episode not found" => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"episode not found"})),
        )
            .into_response(),
        Err(error) => (
            StatusCode::CONFLICT,
            axum::Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn dashboard(State(s): State<ServerState>) -> impl IntoResponse {
    let episodes: (i64,) = match sqlx::query_as("SELECT COUNT(*) FROM episodes")
        .fetch_one(&s.app.db)
        .await
    {
        Ok(value) => value,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({"error":"unable to load dashboard statistics"})),
            )
                .into_response();
        }
    };
    let waiting: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM queue_entries WHERE state IN ('WAITING','INVITED','READY')",
    )
    .fetch_one(&s.app.db)
    .await
    .unwrap_or((0,));
    let active: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM queue_entries WHERE state IN ('ON_STAGE','PRESENTING')",
    )
    .fetch_one(&s.app.db)
    .await
    .unwrap_or((0,));
    let recording: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM episodes WHERE state='RECORDING'")
        .fetch_one(&s.app.db)
        .await
        .unwrap_or((0,));
    (StatusCode::OK, axum::Json(json!({"total_episodes":episodes.0,"waiting_founders":waiting.0,"max_waiting_founders":s.app.config.max_waiting_founders,"active_founders":active.0,"recording_episodes":recording.0,"connected_participants":s.app.presence.len(),"selected_episode":null,"storage":"Available through storage health checks"}))).into_response()
}
async fn invite(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(i): Json<InviteInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid episode ID"})),
        );
    };
    let kind = i.kind.to_ascii_lowercase();
    if !matches!(kind.as_str(), "guest" | "founder") {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invitation kind must be guest or founder"})),
        );
    }
    if kind == "guest" {
        let count: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM invitations WHERE episode_id=? AND kind='guest'")
                .bind(episode_id.to_string())
                .fetch_one(&s.app.db)
                .await
                .unwrap_or((2,));
        if count.0 >= 2 {
            return (
                StatusCode::CONFLICT,
                axum::Json(json!({"error":"the episode already has two guest slots"})),
            );
        }
    }
    match create_invitation(&s.app.db, episode_id, &kind, 24, &s.invitation_key).await {
        Ok(code) => (
            StatusCode::CREATED,
            axum::Json(
                json!({"url":format!("{}/join/{}",s.app.config.public_url,code),"code":code,"kind":i.kind}),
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

async fn emit_queue_snapshot(
    s: &ServerState,
    episode_id: uuid::Uuid,
    kind: &str,
    payload: serde_json::Value,
) {
    if let Some(io) = s.socket_io.get() {
        let waiting = format!("episode:{episode_id}:waiting");
        let stage = format!("episode:{episode_id}:stage");
        let message = json!({"kind":kind,"episode_id":episode_id,"payload":payload});
        let _ = io.to(waiting).emit("queue.updated", &message).await;
        let _ = io.to(stage).emit("queue.updated", &message).await;
    }
}

async fn transition_queue(
    Path((id, entry_id)): Path<(String, String)>,
    State(s): State<ServerState>,
    Json(input): Json<QueueTransitionInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid episode id"})),
        )
            .into_response();
    };
    let Ok(entry_id) = entry_id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid queue entry id"})),
        )
            .into_response();
    };
    match transition_queue_entry(&s.app.db, episode_id, entry_id, &input.state).await {
        Ok(entry) => {
            let items = queue(&s.app.db, episode_id).await.unwrap_or_default();
            emit_queue_snapshot(
                &s,
                episode_id,
                "queue.updated",
                json!({"items":items,"changed":entry}),
            )
            .await;
            (StatusCode::OK, Json(json!(entry))).into_response()
        }
        Err(error) => (
            StatusCode::CONFLICT,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn reorder_queue_handler(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(input): Json<QueueOrderInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid episode id"})),
        )
            .into_response();
    };
    let ids = input
        .ids
        .iter()
        .filter_map(|id| id.parse().ok())
        .collect::<Vec<uuid::Uuid>>();
    match reorder_queue(&s.app.db, episode_id, &ids).await {
        Ok(items) => {
            emit_queue_snapshot(&s, episode_id, "queue.reordered", json!({"items":items})).await;
            (StatusCode::OK, Json(json!({"items":items}))).into_response()
        }
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn randomize_queue_handler(
    Path(id): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid episode id"})),
        )
            .into_response();
    };
    match randomize_queue(&s.app.db, episode_id).await {
        Ok(items) => {
            emit_queue_snapshot(&s, episode_id, "queue.randomized", json!({"items":items})).await;
            (StatusCode::OK, Json(json!({"items":items}))).into_response()
        }
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn announce_queue(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(input): Json<AnnouncementInput>,
) -> impl IntoResponse {
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid episode id"})),
        )
            .into_response();
    };
    let message = input.message.trim();
    if message.is_empty() || message.len() > 1000 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"announcement must be 1-1000 characters"})),
        )
            .into_response();
    }
    if let Some(io) = s.socket_io.get() {
        let room = format!("episode:{episode_id}:waiting");
        let _ = io
            .to(room)
            .emit("host.announcement", &json!({"message":message}))
            .await;
    }
    (StatusCode::OK, Json(json!({"sent":true}))).into_response()
}

async fn remove_participant(
    Path((episode_id, participant_id)): Path<(String, String)>,
    State(s): State<ServerState>,
) -> Response {
    let Ok(episode_id) = episode_id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid episode id");
    };
    let Ok(participant_id) = participant_id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid participant id");
    };
    let expires_at = now();
    let result = sqlx::query(
        "UPDATE sessions SET expires_at=? WHERE episode_id=? AND participant_id=? AND role != 'admin'",
    )
    .bind(&expires_at)
    .bind(episode_id.to_string())
    .bind(participant_id.to_string())
    .execute(&s.app.db)
    .await;
    match result {
        Ok(result) if result.rows_affected() > 0 => {
            if let Some(io) = s.socket_io.get() {
                for presence in s.app.presence.iter() {
                    let Ok(metadata) = serde_json::from_str::<serde_json::Value>(presence.value())
                    else {
                        continue;
                    };
                    if metadata["episode_id"].as_str() == Some(episode_id.to_string().as_str())
                        && metadata["participant_id"].as_str()
                            == Some(participant_id.to_string().as_str())
                    {
                        let _ = io
                            .to(presence.key().clone())
                            .emit("participant.removed", &json!({"episode_id":episode_id}))
                            .await;
                    }
                }
            }
            (
                StatusCode::OK,
                Json(json!({"removed":true,"participant_id":participant_id})),
            )
                .into_response()
        }
        Ok(_) => auth_error(StatusCode::NOT_FOUND, "participant session not found"),
        Err(_) => auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to remove participant",
        ),
    }
}

struct RecordingPrincipal {
    role: String,
    episode_id: Option<String>,
    participant_id: Option<String>,
}

async fn recording_principal(
    s: &ServerState,
    headers: &HeaderMap,
) -> Result<RecordingPrincipal, Response> {
    let Some((cookie_name, token)) = cookie_value(headers, "fgl_session")
        .map(|token| ("fgl_session", token))
        .or_else(|| {
            cookie_value(headers, "fgl_participant").map(|token| ("fgl_participant", token))
        })
    else {
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "recording session required",
        ));
    };
    let row = sqlx::query_as::<_, (String, Option<String>, Option<String>, String)>(
        "SELECT role,episode_id,participant_id,expires_at FROM sessions WHERE token_hash=?",
    )
    .bind(hash_secret(&token))
    .fetch_optional(&s.app.db)
    .await
    .map_err(|_| {
        auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to validate recording session",
        )
    })?;
    let Some((role, episode_id, participant_id, expires_at)) = row else {
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "recording session expired",
        ));
    };
    if fgl_core::parse_time(&expires_at).is_none_or(|expiry| expiry <= Utc::now())
        || (cookie_name == "fgl_participant" && role == "admin")
    {
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "recording session expired",
        ));
    }
    Ok(RecordingPrincipal {
        role,
        episode_id,
        participant_id,
    })
}

async fn recording_status_value(
    s: &ServerState,
    session_id: &str,
) -> Result<serde_json::Value, sqlx::Error> {
    let session = sqlx::query_as::<_, (String, String, String, String, Option<String>, Option<String>, i64, i64, String)>(
        "SELECT id,episode_id,state,started_at,paused_at,stopped_at,duration_ms,uploaded_bytes,recovery_status FROM recording_sessions WHERE id=?",
    )
    .bind(session_id)
    .fetch_optional(&s.app.db)
    .await?;
    let Some((
        id,
        episode_id,
        state,
        started_at,
        paused_at,
        stopped_at,
        duration_ms,
        uploaded_bytes,
        recovery_status,
    )) = session
    else {
        return Ok(json!({"error":"recording session not found"}));
    };
    let tracks = sqlx::query_as::<_, (String, Option<String>, String, String, i64, i64, i64, String)>(
        "SELECT id,participant_id,kind,mime,chunk_count,uploaded_bytes,last_timestamp_ms,object_key FROM recording_tracks WHERE session_id=? ORDER BY created_at",
    )
    .bind(session_id)
    .fetch_all(&s.app.db)
    .await?;
    let mut missing = 0_i64;
    let mut track_values = Vec::with_capacity(tracks.len());
    for (
        track_id,
        participant_id,
        kind,
        mime,
        chunk_count,
        track_bytes,
        last_timestamp_ms,
        object_key,
    ) in tracks
    {
        let max_sequence: Option<i64> =
            sqlx::query_scalar("SELECT MAX(sequence) FROM recording_chunks WHERE track_id=?")
                .bind(&track_id)
                .fetch_one(&s.app.db)
                .await?;
        let track_missing = max_sequence.map_or(0, |max| (max + 1 - chunk_count).max(0));
        missing += track_missing;
        track_values.push(json!({
            "id":track_id,
            "participant_id":participant_id,
            "kind":kind,
            "mime":mime,
            "chunk_count":chunk_count,
            "uploaded_bytes":track_bytes,
            "last_timestamp_ms":last_timestamp_ms,
            "missing_chunks":track_missing,
            "object_key":object_key,
            "output_key":format!("{episode_id}/{session_id}/final/{track_id}.webm")
        }));
    }
    Ok(json!({
        "id":id,
        "episode_id":episode_id,
        "state":state,
        "started_at":started_at,
        "paused_at":paused_at,
        "stopped_at":stopped_at,
        "duration_ms":duration_ms,
        "uploaded_bytes":uploaded_bytes,
        "missing_chunks":missing,
        "recovery_status":recovery_status,
        "tracks":track_values
    }))
}

async fn start_recording(Path(episode_id): Path<String>, State(s): State<ServerState>) -> Response {
    let Ok(episode_id) = episode_id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid episode id");
    };
    let session_id = uuid::Uuid::new_v4().to_string();
    let timestamp = now();
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to start recording",
            );
        }
    };
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM episodes WHERE id=?")
        .bind(episode_id.to_string())
        .fetch_optional(&mut *tx)
        .await
        .ok()
        .flatten();
    if exists.is_none() {
        return auth_error(StatusCode::NOT_FOUND, "episode not found");
    }
    let inserted = sqlx::query("INSERT INTO recording_sessions (id,episode_id,state,started_at,created_at,updated_at) VALUES (?,?, 'RECORDING',?,?,?)")
        .bind(&session_id).bind(episode_id.to_string()).bind(&timestamp).bind(&timestamp).bind(&timestamp)
        .execute(&mut *tx).await;
    if inserted.is_err() {
        return auth_error(
            StatusCode::CONFLICT,
            "episode already has an active recording",
        );
    }
    if sqlx::query("UPDATE episodes SET state='RECORDING',updated_at=? WHERE id=?")
        .bind(&timestamp)
        .bind(episode_id.to_string())
        .execute(&mut *tx)
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to commit recording start",
        );
    }
    if let Some(io) = s.socket_io.get() {
        let room = format!("episode:{episode_id}:stage");
        let _ = io
            .to(room)
            .emit(
                "recording.started",
                &json!({"session_id":session_id,"started_at":timestamp}),
            )
            .await;
    }
    match recording_status_value(&s, &session_id).await {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(_) => auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to load recording status",
        ),
    }
}

async fn update_recording_state(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    target: &'static str,
) -> Response {
    let timestamp = now();
    let result = match target {
        "PAUSED" => sqlx::query(
            "UPDATE recording_sessions SET state='PAUSED',paused_at=?,updated_at=? WHERE id=? AND state='RECORDING'",
        )
        .bind(&timestamp)
        .bind(&timestamp)
        .bind(&id)
        .execute(&s.app.db)
        .await,
        "RECORDING" => sqlx::query(
            "UPDATE recording_sessions SET state='RECORDING',paused_at=NULL,updated_at=? WHERE id=? AND state='PAUSED'",
        )
        .bind(&timestamp)
        .bind(&id)
        .execute(&s.app.db)
        .await,
        "FINALIZING" => {
            let started_at: Option<(String,)> = sqlx::query_as(
                "SELECT started_at FROM recording_sessions WHERE id=? AND state IN ('RECORDING','PAUSED')",
            )
            .bind(&id)
            .fetch_optional(&s.app.db)
            .await
            .ok()
            .flatten();
            let duration_ms = started_at
                .and_then(|(started_at,)| {
                    chrono::DateTime::parse_from_rfc3339(&started_at)
                        .ok()
                        .map(|start| (chrono::Utc::now() - start.with_timezone(&chrono::Utc)).num_milliseconds().max(0))
                })
                .unwrap_or(0);
            sqlx::query(
                "UPDATE recording_sessions SET state='FINALIZING',stopped_at=?,duration_ms=?,updated_at=? WHERE id=? AND state IN ('RECORDING','PAUSED')",
            )
            .bind(&timestamp)
            .bind(duration_ms)
            .bind(&timestamp)
            .bind(&id)
            .execute(&s.app.db)
            .await
        }
        _ => return auth_error(StatusCode::BAD_REQUEST, "invalid recording state transition"),
    };
    match result {
        Ok(result) if result.rows_affected() == 1 => {
            if target == "FINALIZING" {
                let db = s.app.db.clone();
                let storage = s._storage.clone();
                let data_dir = s.app.config.data_dir.clone();
                let session_id = id.clone();
                tokio::spawn(async move {
                    finalize_recording(db, storage, data_dir, session_id).await;
                });
            }
            match recording_status_value(&s, &id).await {
                Ok(value) => (StatusCode::OK, Json(value)).into_response(),
                Err(_) => auth_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "unable to load recording status",
                ),
            }
        }
        Ok(_) => auth_error(
            StatusCode::CONFLICT,
            "recording is not in a compatible state",
        ),
        Err(_) => auth_error(StatusCode::NOT_FOUND, "recording session not found"),
    }
}

async fn pause_recording(Path(id): Path<String>, State(s): State<ServerState>) -> Response {
    update_recording_state(Path(id), State(s), "PAUSED").await
}
async fn resume_recording(Path(id): Path<String>, State(s): State<ServerState>) -> Response {
    update_recording_state(Path(id), State(s), "RECORDING").await
}
async fn stop_recording(Path(id): Path<String>, State(s): State<ServerState>) -> Response {
    update_recording_state(Path(id), State(s), "FINALIZING").await
}

async fn recording_status(Path(id): Path<String>, State(s): State<ServerState>) -> Response {
    match recording_status_value(&s, &id).await {
        Ok(value) if value.get("error").is_none() => (StatusCode::OK, Json(value)).into_response(),
        Ok(value) => (StatusCode::NOT_FOUND, Json(value)).into_response(),
        Err(_) => auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to load recording status",
        ),
    }
}

async fn active_recording(
    Path(episode_id): Path<String>,
    State(s): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let principal = match recording_principal(&s, &headers).await {
        Ok(principal) => principal,
        Err(error) => return error,
    };
    if principal.role != "admin" && principal.episode_id.as_deref() != Some(episode_id.as_str()) {
        return auth_error(StatusCode::FORBIDDEN, "episode authorization failed");
    }
    let row: Option<(String,)> = sqlx::query_as("SELECT id FROM recording_sessions WHERE episode_id=? AND state IN ('RECORDING','PAUSED','FINALIZING') ORDER BY created_at DESC LIMIT 1")
        .bind(&episode_id).fetch_optional(&s.app.db).await.ok().flatten();
    match row {
        Some((id,)) => match recording_status_value(&s, &id).await {
            Ok(value) => (StatusCode::OK, Json(value)).into_response(),
            Err(_) => auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to load active recording",
            ),
        },
        None => (StatusCode::NO_CONTENT, Body::empty()).into_response(),
    }
}

async fn create_recording_track(
    Path(session_id): Path<String>,
    State(s): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<RecordingTrackInput>,
) -> Response {
    let principal = match recording_principal(&s, &headers).await {
        Ok(principal) => principal,
        Err(error) => return error,
    };
    if principal.role != "admin" && input.kind.trim() != "participant" {
        return auth_error(
            StatusCode::FORBIDDEN,
            "participants may only create their own recording track",
        );
    }
    if input.kind.trim().is_empty()
        || input.kind.len() > 64
        || input.mime.len() > 128
        || !input.mime.starts_with("video/")
    {
        return auth_error(StatusCode::BAD_REQUEST, "invalid recording track metadata");
    }
    let session = sqlx::query_as::<_, (String, String)>(
        "SELECT episode_id,state FROM recording_sessions WHERE id=?",
    )
    .bind(&session_id)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten();
    let Some((episode_id, state)) = session else {
        return auth_error(StatusCode::NOT_FOUND, "recording session not found");
    };
    if !matches!(state.as_str(), "RECORDING" | "PAUSED") {
        return auth_error(StatusCode::CONFLICT, "recording is not accepting tracks");
    }
    if principal.role != "admin" && principal.episode_id.as_deref() != Some(episode_id.as_str()) {
        return auth_error(StatusCode::FORBIDDEN, "episode authorization failed");
    }
    let participant_id = if principal.role == "admin" {
        Some("host".to_owned())
    } else {
        principal.participant_id
    };
    let track_id = uuid::Uuid::new_v4().to_string();
    let object_key = format!("{episode_id}/{session_id}/{track_id}");
    match sqlx::query("INSERT INTO recording_tracks (id,session_id,participant_id,kind,mime,object_key,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?)")
        .bind(&track_id).bind(&session_id).bind(&participant_id).bind(input.kind.trim()).bind(input.mime.trim()).bind(&object_key).bind(now()).bind(now()).execute(&s.app.db).await {
        Ok(_) => (StatusCode::CREATED, Json(json!({"id":track_id,"session_id":session_id,"participant_id":participant_id,"kind":input.kind,"mime":input.mime,"object_key":object_key}))).into_response(),
        Err(_) => auth_error(StatusCode::CONFLICT, "recording track already exists or is invalid")
    }
}

async fn upload_recording_chunk(
    Path((session_id, track_id, sequence)): Path<(String, String, u64)>,
    State(s): State<ServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let principal = match recording_principal(&s, &headers).await {
        Ok(principal) => principal,
        Err(error) => return error,
    };
    if body.is_empty() || body.len() > 8 * 1024 * 1024 {
        return auth_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "recording chunk exceeds the 8 MiB limit",
        );
    }
    let track = sqlx::query_as::<_, (String, Option<String>, String)>(
        "SELECT session_id,participant_id,object_key FROM recording_tracks WHERE id=?",
    )
    .bind(&track_id)
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten();
    let Some((track_session, participant_id, object_key)) = track else {
        return auth_error(StatusCode::NOT_FOUND, "recording track not found");
    };
    if track_session != session_id {
        return auth_error(
            StatusCode::FORBIDDEN,
            "recording track does not belong to this session",
        );
    }
    if principal.role != "admin" && principal.participant_id != participant_id {
        return auth_error(
            StatusCode::FORBIDDEN,
            "recording track authorization failed",
        );
    }
    let checksum = sha2::Sha256::digest(&body)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let provided = headers
        .get("x-fgl-checksum")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !provided.is_empty() && provided != checksum {
        return auth_error(StatusCode::BAD_REQUEST, "recording chunk checksum mismatch");
    }
    if let Ok(Some((existing_checksum, existing_size))) = sqlx::query_as::<_, (String, i64)>(
        "SELECT checksum,size_bytes FROM recording_chunks WHERE track_id=? AND sequence=?",
    )
    .bind(&track_id)
    .bind(sequence as i64)
    .fetch_optional(&s.app.db)
    .await
    {
        if existing_checksum == checksum && existing_size == body.len() as i64 {
            return (
                StatusCode::OK,
                Json(json!({"accepted":true,"duplicate":true,"sequence":sequence})),
            )
                .into_response();
        }
        return auth_error(
            StatusCode::CONFLICT,
            "recording chunk sequence already contains different data",
        );
    }
    let timestamp_ms = headers
        .get("x-fgl-timestamp-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    let duration_ms = headers
        .get("x-fgl-duration-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);
    let chunk_key = format!("{object_key}/{sequence:010}.webm");
    if s._storage
        .put("recordings", &chunk_key, &body)
        .await
        .is_err()
    {
        return auth_error(
            StatusCode::INSUFFICIENT_STORAGE,
            "unable to persist recording chunk",
        );
    }
    let created = now();
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to persist recording metadata",
            );
        }
    };
    let inserted = sqlx::query("INSERT INTO recording_chunks (id,session_id,track_id,sequence,timestamp_ms,duration_ms,size_bytes,checksum,object_key,created_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
        .bind(uuid::Uuid::new_v4().to_string()).bind(&session_id).bind(&track_id).bind(sequence as i64).bind(timestamp_ms).bind(duration_ms).bind(body.len() as i64).bind(&checksum).bind(&chunk_key).bind(&created).execute(&mut *tx).await;
    if inserted.is_err() {
        return auth_error(
            StatusCode::CONFLICT,
            "recording chunk was concurrently uploaded",
        );
    }
    if sqlx::query("UPDATE recording_tracks SET chunk_count=chunk_count+1,uploaded_bytes=uploaded_bytes+?,last_timestamp_ms=MAX(last_timestamp_ms,?),updated_at=? WHERE id=?")
        .bind(body.len() as i64).bind(timestamp_ms).bind(&created).bind(&track_id).execute(&mut *tx).await.is_err()
        || sqlx::query("UPDATE recording_sessions SET uploaded_bytes=uploaded_bytes+?,updated_at=? WHERE id=?")
            .bind(body.len() as i64).bind(&created).bind(&session_id).execute(&mut *tx).await.is_err()
        || tx.commit().await.is_err()
    { return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "unable to commit recording chunk"); }
    (StatusCode::CREATED, Json(json!({"accepted":true,"duplicate":false,"sequence":sequence,"size_bytes":body.len(),"checksum":checksum}))).into_response()
}

async fn finalize_recording(
    db: sqlx::SqlitePool,
    storage: Arc<Storage>,
    data_dir: std::path::PathBuf,
    session_id: String,
) {
    let session = sqlx::query_as::<_, (String, String)>(
        "SELECT episode_id,state FROM recording_sessions WHERE id=?",
    )
    .bind(&session_id)
    .fetch_optional(&db)
    .await
    .ok()
    .flatten();
    let Some((episode_id, _)) = session else {
        return;
    };
    let tracks =
        sqlx::query_as::<_, (String,)>("SELECT id FROM recording_tracks WHERE session_id=?")
            .bind(&session_id)
            .fetch_all(&db)
            .await
            .unwrap_or_default();
    let mut failed = None;
    for (track_id,) in tracks {
        let chunks: Vec<(String,)> = sqlx::query_as(
            "SELECT object_key FROM recording_chunks WHERE track_id=? ORDER BY sequence",
        )
        .bind(&track_id)
        .fetch_all(&db)
        .await
        .unwrap_or_default();
        if chunks.is_empty() {
            failed = Some(format!("track {track_id} has no uploaded chunks"));
            break;
        }
        let manifest = data_dir
            .join("temporary")
            .join(format!("recording-{session_id}-{track_id}.concat"));
        let output_key = format!("{episode_id}/{session_id}/final/{track_id}.webm");
        let Ok(output) = storage.object_path("recordings", &output_key) else {
            failed = Some("invalid final recording path".into());
            break;
        };
        if let Some(parent) = output.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let contents = chunks
            .iter()
            .map(|(key,)| {
                let path = storage
                    .object_path("recordings", key)
                    .map(|path| path.display().to_string())
                    .unwrap_or_default()
                    .replace('\'', "'\\''");
                format!("file '{path}'\n")
            })
            .collect::<String>();
        if tokio::fs::write(&manifest, contents).await.is_err() {
            failed = Some("unable to write ffmpeg concat manifest".into());
            break;
        }
        let ffmpeg = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&manifest)
            .args(["-c", "copy"])
            .arg(&output)
            .output()
            .await;
        if !ffmpeg.as_ref().is_ok_and(|output| output.status.success()) {
            failed = Some(format!("ffmpeg could not assemble track {track_id}"));
            break;
        }
        let probe = tokio::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ])
            .arg(&output)
            .output()
            .await;
        if !probe
            .as_ref()
            .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
        {
            failed = Some(format!("ffprobe could not validate track {track_id}"));
            break;
        }
        let _ = tokio::fs::remove_file(manifest).await;
    }
    let (state, recovery) = failed.map_or(("FINALIZED", "validated".to_owned()), |error| {
        ("FAILED", error)
    });
    let _ = sqlx::query(
        "UPDATE recording_sessions SET state=?,recovery_status=?,updated_at=? WHERE id=?",
    )
    .bind(state)
    .bind(recovery)
    .bind(now())
    .bind(&session_id)
    .execute(&db)
    .await;
    if state == "FINALIZED" {
        let _ = sqlx::query(
            "UPDATE episodes SET state='COMPLETED',updated_at=? WHERE id=? AND state='RECORDING'",
        )
        .bind(now())
        .bind(episode_id)
        .execute(&db)
        .await;
    }
}

async fn participant_identity(
    s: &ServerState,
    headers: &HeaderMap,
) -> Result<(String, String, String), Response> {
    let Some(token) = cookie_value(headers, "fgl_participant") else {
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "participant session required",
        ));
    };
    let row = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT role,episode_id,participant_id,expires_at FROM sessions WHERE token_hash=?",
    )
    .bind(hash_secret(&token))
    .fetch_optional(&s.app.db)
    .await
    .ok()
    .flatten();
    match row {
        Some((role, episode_id, participant_id, expires_at))
            if fgl_core::parse_time(&expires_at).is_some_and(|expiry| expiry > Utc::now())
                && role == "founder" =>
        {
            Ok((episode_id, participant_id, role))
        }
        _ => Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "founder session expired or unauthorized",
        )),
    }
}

async fn participant_ready(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let (episode_id, participant_id, _) = match participant_identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(error) => return error,
    };
    if episode_id != id {
        return auth_error(StatusCode::FORBIDDEN, "episode authorization failed");
    }
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid episode id");
    };
    let Ok(entry_id) = participant_id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid participant id");
    };
    match transition_queue_entry(&s.app.db, episode_id, entry_id, "READY").await {
        Ok(entry) => {
            emit_queue_snapshot(&s, episode_id, "founder.ready", json!({"changed":entry})).await;
            (StatusCode::OK, Json(json!(entry))).into_response()
        }
        Err(error) => (
            StatusCode::CONFLICT,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn participant_leave(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let identity = match participant_identity(&s, &headers).await {
        Ok(identity) => identity,
        Err(error) => return error,
    };
    if identity.0 != id {
        return auth_error(StatusCode::FORBIDDEN, "episode authorization failed");
    }
    let Ok(episode_id) = id.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid episode id");
    };
    let Ok(entry_id) = identity.1.parse::<uuid::Uuid>() else {
        return auth_error(StatusCode::BAD_REQUEST, "invalid participant id");
    };
    match transition_queue_entry(&s.app.db, episode_id, entry_id, "DECLINED").await {
        Ok(entry) => {
            emit_queue_snapshot(&s, episode_id, "founder.left", json!({"changed":entry})).await;
            (StatusCode::OK, Json(json!(entry))).into_response()
        }
        Err(error) => (
            StatusCode::CONFLICT,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

async fn invitation_preview(
    Path(code): Path<String>,
    State(s): State<ServerState>,
) -> impl IntoResponse {
    let hash = hash_secret(&code);
    match sqlx::query_as::<_, (String, String, String, String, String, String, String, i64, i64)>("SELECT i.episode_id,i.kind,i.slot_label,i.designation,i.company,i.project_name,i.biography,i.uses,i.revoked FROM invitations i WHERE i.code_hash=?")
        .bind(hash).fetch_optional(&s.app.db).await
    {
        Ok(Some((episode_id, kind, slot_label, designation, company, project_name, biography, uses, revoked))) => {
            let episode = sqlx::query_as::<_, (i64, String, String)>("SELECT number,title,state FROM episodes WHERE id=?").bind(&episode_id).fetch_optional(&s.app.db).await.ok().flatten();
            if revoked != 0 || uses > 0 { return (StatusCode::GONE, axum::Json(json!({"error":"invitation is revoked or already redeemed"}))); }
            let Some((number,title,state)) = episode else { return (StatusCode::NOT_FOUND, axum::Json(json!({"error":"episode not found"}))); };
            (StatusCode::OK, axum::Json(json!({"episode_id":episode_id,"episode_number":number,"episode_title":title,"episode_state":state,"kind":kind,"slot_label":slot_label,"designation":designation,"company":company,"project_name":project_name,"biography":biography})))
        }
        Ok(None) => (StatusCode::NOT_FOUND, axum::Json(json!({"error":"invalid invitation code"}))),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to validate invitation"}))),
    }
}

async fn redeem(
    Path(code): Path<String>,
    State(s): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<RedeemInput>,
) -> impl IntoResponse {
    if !input.consent || input.name.trim().is_empty() || input.name.trim().len() > 160 {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"display name and recording consent are required"})),
        )
            .into_response();
    }
    let client = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("local")
        .split(',')
        .next()
        .unwrap_or("local")
        .trim()
        .to_owned();
    let rate_key = format!("{client}:{}", hash_secret(&code));
    if let Some(last) = s.redemption_rate.get(&rate_key)
        && last.elapsed() < Duration::from_secs(1)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({"error":"please wait before trying this invitation again"})),
        )
            .into_response();
    }
    s.redemption_rate.insert(rate_key, Instant::now());
    let hash = hash_secret(&code);
    let mut tx = match s.app.db.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({"error":"unable to start invitation redemption"})),
            )
                .into_response();
        }
    };
    let row = sqlx::query_as::<_, (String, String, String, i64, i64, i64, String)>("SELECT id,episode_id,kind,uses,max_uses,revoked,expires_at FROM invitations WHERE code_hash=?")
        .bind(&hash).fetch_optional(&mut *tx).await;
    let Some((invitation_id, episode_id, kind, uses, max_uses, revoked, expires_at)) = (match row {
        Ok(row) => row,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(json!({"error":"unable to validate invitation"})),
            )
                .into_response();
        }
    }) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error":"invalid invitation code"})),
        )
            .into_response();
    };
    if revoked != 0
        || uses >= max_uses
        || fgl_core::parse_time(&expires_at).is_none_or(|value| value <= Utc::now())
    {
        return (
            StatusCode::GONE,
            axum::Json(json!({"error":"invitation is expired, revoked or already redeemed"})),
        )
            .into_response();
    }
    if episode_id.parse::<uuid::Uuid>().is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"invitation episode is invalid"})),
        )
            .into_response();
    }
    if kind == "founder" {
        let count: (i64,) = match sqlx::query_as("SELECT COUNT(*) FROM queue_entries WHERE episode_id=? AND state IN ('WAITING','INVITED','READY')").bind(&episode_id).fetch_one(&mut *tx).await { Ok(count) => count, Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to check waiting-room capacity"}))).into_response() };
        if count.0 >= s.app.config.max_waiting_founders {
            return (
                StatusCode::CONFLICT,
                axum::Json(json!({"error":"waiting room is full"})),
            )
                .into_response();
        }
    }
    let participant_id = uuid::Uuid::new_v4();
    let timestamp = now();
    if sqlx::query("INSERT INTO participant_profiles (id,episode_id,invitation_id,full_name,display_name,designation,company,project_name,biography,role,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)")
        .bind(participant_id.to_string()).bind(&episode_id).bind(&invitation_id).bind(input.name.trim()).bind(input.name.trim()).bind(input.designation.unwrap_or_default()).bind(input.company.unwrap_or_default()).bind(input.project.clone().unwrap_or_default()).bind(input.biography.unwrap_or_default()).bind(&kind).bind(&timestamp).execute(&mut *tx).await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to create participant profile"}))).into_response();
    }
    if kind == "founder" {
        let position: (i64,) = match sqlx::query_as(
            "SELECT COALESCE(MAX(position),-1)+1 FROM queue_entries WHERE episode_id=?",
        )
        .bind(&episode_id)
        .fetch_one(&mut *tx)
        .await
        {
            Ok(position) => position,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    axum::Json(json!({"error":"unable to allocate queue position"})),
                )
                    .into_response();
            }
        };
        if sqlx::query("INSERT INTO queue_entries (id,episode_id,name,startup,project,state,position,created_at,updated_at) VALUES (?,?,?,?,?,'WAITING',?,?,?)")
            .bind(participant_id.to_string()).bind(&episode_id).bind(input.name.trim()).bind(input.startup.unwrap_or_default()).bind(input.project.unwrap_or_default()).bind(position.0).bind(&timestamp).bind(&timestamp).execute(&mut *tx).await.is_err() {
            return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to join waiting room"}))).into_response();
        }
    }
    let session = fgl_core::new_session();
    if sqlx::query("INSERT INTO sessions (id,token_hash,role,episode_id,participant_id,expires_at,created_at) VALUES (?,?,?,?,?,?,?)")
        .bind(uuid::Uuid::new_v4().to_string()).bind(fgl_core::hash_secret(&session)).bind(&kind).bind(&episode_id).bind(participant_id.to_string()).bind(fgl_core::expiry(s.app.config.session_ttl_hours)).bind(&timestamp).execute(&mut *tx).await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error":"unable to create participant session"}))).into_response();
    }
    let updated = sqlx::query(
        "UPDATE invitations SET uses=uses+1 WHERE code_hash=? AND revoked=0 AND uses<max_uses",
    )
    .bind(&hash)
    .execute(&mut *tx)
    .await;
    if updated.is_err()
        || updated
            .as_ref()
            .is_ok_and(|result| result.rows_affected() != 1)
    {
        return (
            StatusCode::GONE,
            axum::Json(json!({"error":"invitation was redeemed by another participant"})),
        )
            .into_response();
    }
    if tx.commit().await.is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(json!({"error":"unable to commit invitation redemption"})),
        )
            .into_response();
    }
    let secure = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"));
    let cookie = format!(
        "fgl_participant={session}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
        s.app.config.session_ttl_hours * 3600,
        if secure { "; Secure" } else { "" }
    );
    let mut response = (
        StatusCode::OK,
        axum::Json(json!({"episode_id":episode_id,"kind":kind,"participant_id":participant_id})),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    response
}

async fn participant_session(
    State(s): State<ServerState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(token) = cookie_value(&headers, "fgl_participant") else {
        return auth_error(StatusCode::UNAUTHORIZED, "participant session required");
    };
    match sqlx::query_as::<_, (String, String, String, String)>("SELECT role,episode_id,participant_id,expires_at FROM sessions WHERE token_hash=?")
        .bind(fgl_core::hash_secret(&token)).fetch_optional(&s.app.db).await
    {
        Ok(Some((role, episode_id, participant_id, expires_at))) if fgl_core::parse_time(&expires_at).is_some_and(|value| value > Utc::now()) => (StatusCode::OK, axum::Json(json!({"authenticated":true,"role":role,"episode_id":episode_id,"participant_id":participant_id}))).into_response(),
        _ => auth_error(StatusCode::UNAUTHORIZED, "participant session expired"),
    }
}

async fn participant_ice_servers(State(s): State<ServerState>, headers: HeaderMap) -> Response {
    let token =
        cookie_value(&headers, "fgl_participant").or_else(|| cookie_value(&headers, "fgl_session"));
    let Some(token) = token else {
        return auth_error(
            StatusCode::UNAUTHORIZED,
            "authenticated participant session required",
        );
    };
    let valid =
        sqlx::query_scalar::<_, String>("SELECT expires_at FROM sessions WHERE token_hash=?")
            .bind(hash_secret(&token))
            .fetch_optional(&s.app.db)
            .await
            .ok()
            .flatten()
            .is_some_and(|expires_at| {
                fgl_core::parse_time(&expires_at).is_some_and(|expiry| expiry > Utc::now())
            });
    if !valid {
        return auth_error(StatusCode::UNAUTHORIZED, "signaling session expired");
    }
    let mut servers = Vec::new();
    for url in &s.app.config.stun_servers {
        servers.push(json!({"urls": [url]}));
    }
    if let Some(url) = &s.app.config.turn_url {
        let mut server = json!({"urls":[url]});
        if let Some(username) = &s.app.config.turn_username {
            server["username"] = json!(username);
        }
        if let Some(credential) = &s.app.config.turn_credential {
            server["credential"] = json!(credential);
        }
        servers.push(server);
    }
    (
        StatusCode::OK,
        Json(json!({"servers":servers,"relay_required_for_restrictive_nat":true})),
    )
        .into_response()
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (key, value) = cookie.trim().split_once('=')?;
                (key == name).then(|| value.to_owned())
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, header},
    };
    use tower::ServiceExt;

    async fn test_router() -> (Router, sqlx::SqlitePool) {
        let mut config = Config::from_env();
        config.admin_token = "correct-horse-battery-staple-0123456789".into();
        config.data_dir = std::env::temp_dir().join(format!("fgl-auth-{}", uuid::Uuid::new_v4()));
        config.database_url = "sqlite::memory:".into();
        let db = open_database(&config.database_url).await.unwrap();
        let (events, _) = broadcast::channel(16);
        let app = AppState {
            config: Arc::new(config.clone()),
            db,
            cache: moka::future::Cache::builder().max_capacity(32).build(),
            presence: Arc::new(dashmap::DashMap::new()),
            events,
        };
        let pool = app.db.clone();
        (
            build_router(ServerState {
                _storage: Arc::new(Storage::new(std::env::temp_dir())),
                invitation_key: Arc::new([9_u8; 32]),
                redemption_rate: Arc::new(dashmap::DashMap::new()),
                socket_io: Arc::new(std::sync::OnceLock::new()),
                processing: ProcessingScheduler::new(
                    pool.clone(),
                    Arc::new(config.clone()),
                    Arc::new(Storage::new(std::env::temp_dir())),
                ),
                app,
            }),
            pool,
        )
    }

    #[tokio::test]
    async fn admin_api_rejects_unauthorized_and_accepts_correct_session() {
        let (router, _db) = test_router().await;
        let unauthorized = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"number":1,"title":"Nope"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let wrong = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"token":"wrong-token"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, cookie)
                    .body(Body::from(r#"{"number":1,"title":"Authorized"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::CREATED);
    }

    #[tokio::test]
    async fn expired_admin_session_is_rejected() {
        let (router, db) = test_router().await;
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        sqlx::query("UPDATE sessions SET expires_at=?")
            .bind("2000-01-01T00:00:00Z")
            .execute(&db)
            .await
            .unwrap();
        let expired = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, cookie)
                    .body(Body::from(r#"{"number":1,"title":"Expired"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(expired.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn authenticated_episode_lifecycle_persists_and_is_protected() {
        let (router, db) = test_router().await;
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie)
                    .body(Body::from(
                        r#"{"number":42,"title":"Lifecycle","description":"Initial"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::CREATED);
        let created_body = axum::body::to_bytes(created.into_body(), 64 * 1024)
            .await
            .unwrap();
        let created_json: serde_json::Value = serde_json::from_slice(&created_body).unwrap();
        let id = created_json["episode"]["id"].as_str().unwrap().to_owned();
        assert_eq!(created_json["invitations"].as_array().unwrap().len(), 9);

        let edited = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/episodes/{id}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie)
                    .body(Body::from(
                        r#"{"number":43,"title":"Edited","description":"Updated","scheduled_at":null}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(edited.status(), StatusCode::OK);
        let state = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/episodes/{id}/state"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie)
                    .body(Body::from(r#"{"state":"READY"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(state.status(), StatusCode::OK);

        let list = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/episodes")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let list_body = axum::body::to_bytes(list.into_body(), 64 * 1024)
            .await
            .unwrap();
        let list_json: serde_json::Value = serde_json::from_slice(&list_body).unwrap();
        assert_eq!(list_json[0]["title"], "Edited");
        assert_eq!(list_json[0]["state"], "READY");

        let deleted = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/episodes/{id}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM episodes WHERE id=?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count.0, 0);
    }

    #[tokio::test]
    async fn invitation_preview_redemption_and_duplicate_rejection_work() {
        let (router, _db) = test_router().await;
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let admin_cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &admin_cookie)
                    .body(Body::from(r#"{"number":7,"title":"Invitations"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(created.into_body(), 128 * 1024)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let invitation = json["invitations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "founder")
            .unwrap();
        let code = invitation["code"].as_str().unwrap();
        let preview = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/invitations/{code}/preview"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let redeemed = router.clone().oneshot(Request::builder().method("POST").uri(format!("/api/invitations/{code}/redeem")).header(header::CONTENT_TYPE, "application/json").header("x-forwarded-for", "10.0.0.1").body(Body::from(r#"{"name":"Founder One","startup":"Acme","project":"Demo","consent":true}"#)).unwrap()).await.unwrap();
        assert_eq!(redeemed.status(), StatusCode::OK);
        assert!(redeemed.headers().get(header::SET_COOKIE).is_some());
        let duplicate = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/invitations/{code}/redeem"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", "10.0.0.2")
                    .body(Body::from(r#"{"name":"Founder Two","consent":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(duplicate.status(), StatusCode::GONE);
    }

    #[tokio::test]
    async fn recording_session_tracks_chunks_idempotently_and_persists_duration() {
        let (router, db) = test_router().await;
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, &cookie)
                    .body(Body::from(r#"{"number":88,"title":"Recording"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(created.into_body(), 128 * 1024)
            .await
            .unwrap();
        let episode_id =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["episode"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let started = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/episodes/{episode_id}/recordings/start"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(started.status(), StatusCode::CREATED);
        let started_body = axum::body::to_bytes(started.into_body(), 128 * 1024)
            .await
            .unwrap();
        let session_id = serde_json::from_slice::<serde_json::Value>(&started_body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let track = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/recordings/{session_id}/tracks"))
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"kind":"host","mime":"video/webm"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(track.status(), StatusCode::CREATED);
        let track_body = axum::body::to_bytes(track.into_body(), 128 * 1024)
            .await
            .unwrap();
        let track_id = serde_json::from_slice::<serde_json::Value>(&track_body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let payload = b"synthetic-webm-chunk";
        let checksum = sha2::Sha256::digest(payload)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let upload = |router: Router| {
            let session_id = session_id.clone();
            let track_id = track_id.clone();
            let cookie = cookie.clone();
            let checksum = checksum.clone();
            async move {
                router
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri(format!(
                                "/api/recordings/{session_id}/tracks/{track_id}/chunks/0"
                            ))
                            .header(header::COOKIE, &cookie)
                            .header("x-fgl-checksum", checksum)
                            .header("x-fgl-timestamp-ms", "1200")
                            .header("x-fgl-duration-ms", "1000")
                            .body(Body::from(payload.to_vec()))
                            .unwrap(),
                    )
                    .await
                    .unwrap()
            }
        };
        assert_eq!(upload(router.clone()).await.status(), StatusCode::CREATED);
        assert_eq!(upload(router.clone()).await.status(), StatusCode::OK);
        let pause = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/recordings/{session_id}/pause"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pause.status(), StatusCode::OK);
        let resume = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/recordings/{session_id}/resume"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resume.status(), StatusCode::OK);
        let status = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/recordings/{session_id}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status_body = axum::body::to_bytes(status.into_body(), 128 * 1024)
            .await
            .unwrap();
        let status_json: serde_json::Value = serde_json::from_slice(&status_body).unwrap();
        assert_eq!(status_json["uploaded_bytes"], payload.len());
        assert_eq!(status_json["missing_chunks"], 0);
        assert_eq!(status_json["tracks"][0]["chunk_count"], 1);
        let duration: (i64,) =
            sqlx::query_as("SELECT duration_ms FROM recording_sessions WHERE id=?")
                .bind(session_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(duration.0, 0);
    }

    #[tokio::test]
    async fn processing_jobs_are_authenticated_persistent_and_cancellable() {
        let (router, _db) = test_router().await;
        let unauthorized = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes/missing/processing/jobs")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"kind":"segmentation"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"number":99,"title":"AI jobs"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(created.into_body(), 128 * 1024)
            .await
            .unwrap();
        let episode_id =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["episode"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let queued = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/episodes/{episode_id}/processing/jobs"))
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"kind":"segmentation"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(queued.status(), StatusCode::ACCEPTED);
        let queued_body = axum::body::to_bytes(queued.into_body(), 64 * 1024)
            .await
            .unwrap();
        let job_id = serde_json::from_slice::<serde_json::Value>(&queued_body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let cancel = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/processing/jobs/{job_id}/cancel"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cancel.status(), StatusCode::ACCEPTED);
        let status = router
            .oneshot(
                Request::builder()
                    .uri(format!("/api/processing/jobs/{job_id}"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status_body = axum::body::to_bytes(status.into_body(), 64 * 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&status_body).unwrap()["cancel_requested"],
            true
        );
    }

    #[tokio::test]
    async fn editing_timeline_is_versioned_non_destructive_and_renderable() {
        let (router, _db) = test_router().await;
        let login = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"token":"correct-horse-battery-staple-0123456789"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = login
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let created = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/episodes")
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"number":100,"title":"Editing"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(created.into_body(), 128 * 1024)
            .await
            .unwrap();
        let episode_id =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["episode"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
        let started = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/episodes/{episode_id}/recordings/start"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(started.into_body(), 128 * 1024)
            .await
            .unwrap();
        let recording_id = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let project = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/recordings/{recording_id}/editing/project"))
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"name":"Episode edit"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(project.status(), StatusCode::CREATED);
        let body = axum::body::to_bytes(project.into_body(), 128 * 1024)
            .await
            .unwrap();
        let project_id = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let timeline = json!({"schema_version":1,"transition_ms":320,"default_layout":"discussion","tracks":[{"track_id":"host","visible":true,"volume":1.0}],"events":[{"type":"speaker_focus","start_ms":0,"end_ms":1000,"track_id":"host","layout":"focused-speaker","transition_ms":320}],"captions":[],"censorship":[],"silence_suggestions":[]});
        let saved = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/editing/projects/{project_id}"))
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({"timeline":timeline}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        let rendered = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/editing/projects/{project_id}/render-instructions"
                    ))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(rendered.into_body(), 128 * 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transition_ms"],
            320
        );
        let render = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/editing/projects/{project_id}/render"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(render.status(), StatusCode::ACCEPTED);
        let undone = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/editing/projects/{project_id}/undo"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(undone.status(), StatusCode::OK);
        let redone = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/editing/projects/{project_id}/redo"))
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(redone.status(), StatusCode::OK);
        let unauthorized = router
            .oneshot(
                Request::builder()
                    .uri(format!("/api/editing/projects/{project_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    }
}
