use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, get_service, post},
};
use fgl_core::{
    AppState, Config, Event, Storage, create_episode_with_slots, create_invitation, join_queue,
    open_database, queue, redeem_invitation,
};
use serde::Deserialize;
use serde_json::json;
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::sync::broadcast;
use tower::ServiceExt;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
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
    let state = ServerState {
        _storage: Arc::new(Storage::new(&config.data_dir)),
        app,
    };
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
    let protected = Router::new()
        .route("/api/episodes", get(get_episodes).post(new_episode))
        .route(
            "/api/episodes/{id}/invitations",
            get(get_invitations).post(invite),
        )
        .route(
            "/api/invitations/{invitation_id}",
            axum::routing::put(update_invitation),
        )
        .route("/api/episodes/{id}/queue", get(get_queue))
        .route("/api/session", get(session))
        .route("/api/profile", get(profile).put(update_profile))
        .route("/api/settings", get(settings).put(update_settings))
        .route("/api/diagnostics", get(diagnostics))
        .layer(middleware::from_fn_with_state(state.clone(), require_admin));
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/episodes/{id}/queue", post(add_queue))
        .route("/api/invitations/{code}/redeem", post(redeem))
        .merge(protected)
        .nest_service(
            "/assets",
            get_service(ServeDir::new(frontend_dir().join("assets"))),
        )
        .nest_service(
            "/wasm",
            get_service(ServeDir::new(frontend_dir().join("wasm"))),
        )
        .with_state(state)
        .layer(CorsLayer::new())
        .layer(TraceLayer::new_for_http())
        .fallback(frontend_fallback)
}

fn frontend_dir() -> PathBuf {
    if let Ok(path) = std::env::var("FGL_FRONTEND_DIR") {
        return PathBuf::from(path);
    }
    let release = PathBuf::from("target/dx/fgl-ui/release/web/public");
    if release.join("index.html").exists() {
        release
    } else {
        PathBuf::from("target/dx/fgl-ui/debug/web/public")
    }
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
    let row = sqlx::query_as::<_, (String, String, String, String, String, String)>(
        "SELECT full_name,display_name,designation,company,biography,website FROM host_profiles WHERE id=1",
    )
    .fetch_optional(&s.app.db)
    .await;
    match row {
        Ok(Some((full_name, display_name, designation, company, biography, website))) => (
            StatusCode::OK,
            axum::Json(
                json!({"full_name":full_name,"display_name":display_name,"designation":designation,"company":company,"biography":biography,"website":website}),
            ),
        ),
        Ok(None) => (
            StatusCode::OK,
            axum::Json(
                json!({"full_name":"","display_name":"","designation":"","company":"","biography":"","website":""}),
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
                json!({"values":rows.into_iter().collect::<std::collections::BTreeMap<_,_>>(),"public_url":s.app.config.public_url,"port":s.app.config.port}),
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
    let rows = sqlx::query_as::<_, (String, String, String, String, String, i64, i64)>("SELECT id,kind,slot_label,designation,company,uses,revoked FROM invitations WHERE episode_id=? ORDER BY kind,slot_label")
        .bind(id).fetch_all(&s.app.db).await;
    match rows {
        Ok(rows) => (
            StatusCode::OK,
            axum::Json(
                json!({"items":rows.into_iter().map(|(id,kind,label,designation,company,uses,revoked)| json!({"id":id,"kind":kind,"slot_label":label,"designation":designation,"company":company,"uses":uses,"revoked":revoked != 0})).collect::<Vec<_>>()}),
            ),
        ),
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
    let result = sqlx::query("UPDATE invitations SET slot_label=COALESCE(?,slot_label),designation=COALESCE(?,designation),company=COALESCE(?,company) WHERE id=?")
        .bind(input.name).bind(input.designation).bind(input.company).bind(invitation_id).execute(&s.app.db).await;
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

async fn get_episodes(State(s): State<ServerState>) -> impl IntoResponse {
    let result = sqlx::query_as::<_, (String, i64, String, String, String, String, String)>(
        "SELECT id,number,title,description,state,created_at,updated_at FROM episodes ORDER BY number DESC",
    )
    .fetch_all(&s.app.db)
    .await;
    match result {
        Ok(rows) => {
            let episodes = rows
                .into_iter()
                .map(|(id, number, title, description, state, created_at, updated_at)| {
                    json!({"id":id,"number":number,"title":title,"description":description,"state":state,"created_at":created_at,"updated_at":updated_at})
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
async fn invite(
    Path(id): Path<String>,
    State(s): State<ServerState>,
    Json(i): Json<InviteInput>,
) -> impl IntoResponse {
    match create_invitation(&s.app.db, id.parse().unwrap_or_default(), &i.kind, 24).await {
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
            config: Arc::new(config),
            db,
            cache: moka::future::Cache::builder().max_capacity(32).build(),
            presence: Arc::new(dashmap::DashMap::new()),
            events,
        };
        let pool = app.db.clone();
        (
            build_router(ServerState {
                _storage: Arc::new(Storage::new(std::env::temp_dir())),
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
}
