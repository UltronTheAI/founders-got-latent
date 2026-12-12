use aes_gcm::{
    AeadCore, Aes256Gcm, KeyInit,
    aead::{Aead, OsRng},
};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use dashmap::DashMap;
use moka::future::Cache;
use rand::{Rng, distr::Alphanumeric, seq::SliceRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub public_url: String,
    pub lan_url: String,
    pub admin_token: String,
    pub data_dir: PathBuf,
    pub database_url: String,
    pub gpu_enabled: bool,
    pub max_waiting_founders: i64,
    pub recording_width: u32,
    pub recording_height: u32,
    pub recording_fps: u32,
    pub session_ttl_hours: i64,
    pub stun_servers: Vec<String>,
    pub turn_url: Option<String>,
    pub turn_username: Option<String>,
    pub turn_credential: Option<String>,
    pub max_gpu_jobs: usize,
    pub max_cpu_jobs: usize,
    pub whisper_model: PathBuf,
    pub audio_model: PathBuf,
    pub segmentation_model: PathBuf,
    pub vad_model: PathBuf,
    pub audio_tool: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        let data_dir = std::env::var("FGL_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data"));
        let database_url = std::env::var("FGL_DATABASE_URL").unwrap_or_else(|_| {
            format!(
                "sqlite://{}",
                data_dir.join("database/fgl.sqlite").display()
            )
        });
        Self {
            host: std::env::var("FGL_HOST").unwrap_or_else(|_| "0.0.0.0".into()),
            port: env_parse("FGL_PORT", 7777),
            public_url: std::env::var("FGL_PUBLIC_URL")
                .unwrap_or_else(|_| "https://record.bluelizard.sbs".into()),
            lan_url: std::env::var("FGL_LAN_URL")
                .unwrap_or_else(|_| "http://localhost:7777".into()),
            admin_token: std::env::var("FGL_ADMIN_TOKEN").unwrap_or_default(),
            data_dir,
            database_url,
            gpu_enabled: env_parse("FGL_GPU_ENABLED", true),
            max_waiting_founders: env_parse("FGL_MAX_WAITING_FOUNDERS", 7),
            recording_width: env_parse("FGL_RECORDING_WIDTH", 1920),
            recording_height: env_parse("FGL_RECORDING_HEIGHT", 1080),
            recording_fps: env_parse("FGL_RECORDING_FPS", 30),
            session_ttl_hours: env_parse("FGL_SESSION_TTL", 12),
            stun_servers: std::env::var("FGL_STUN_SERVERS")
                .unwrap_or_default()
                .split([',', ' ', '\n'])
                .filter(|value| !value.trim().is_empty())
                .map(|value| value.trim().to_owned())
                .collect(),
            turn_url: std::env::var("FGL_TURN_URL")
                .ok()
                .filter(|value| !value.trim().is_empty()),
            turn_username: std::env::var("FGL_TURN_USERNAME")
                .ok()
                .filter(|value| !value.trim().is_empty()),
            turn_credential: std::env::var("FGL_TURN_CREDENTIAL")
                .ok()
                .filter(|value| !value.trim().is_empty()),
            max_gpu_jobs: env_parse("FGL_MAX_GPU_JOBS", 1_usize).max(1),
            max_cpu_jobs: env_parse("FGL_MAX_CPU_JOBS", 4_usize).max(1),
            whisper_model: PathBuf::from(
                std::env::var("FGL_WHISPER_MODEL")
                    .unwrap_or_else(|_| "models/ggml-large-v3-turbo.bin".into()),
            ),
            audio_model: PathBuf::from(
                std::env::var("FGL_AUDIO_MODEL").unwrap_or_else(|_| "models/audio".into()),
            ),
            segmentation_model: PathBuf::from(
                std::env::var("FGL_SEGMENTATION_MODEL")
                    .unwrap_or_else(|_| "models/segmentation.onnx".into()),
            ),
            vad_model: PathBuf::from(
                std::env::var("FGL_VAD_MODEL").unwrap_or_else(|_| "models/silero_vad.onnx".into()),
            ),
            audio_tool: std::env::var("FGL_AUDIO_TOOL")
                .ok()
                .filter(|value| !value.trim().is_empty()),
        }
    }
    pub fn validate_admin_token(&self) -> Result<()> {
        let token = self.admin_token.trim();
        let insecure = [
            "replace-with-a-long-random-token",
            "changeme",
            "change-me",
            "default",
            "secret",
            "password",
        ];
        if token.len() < 32
            || token != self.admin_token
            || insecure
                .iter()
                .any(|candidate| token.eq_ignore_ascii_case(candidate))
        {
            anyhow::bail!(
                "FGL_ADMIN_TOKEN must be a non-empty random secret of at least 32 characters"
            )
        }
        Ok(())
    }
    pub async fn prepare_dirs(&self) -> Result<()> {
        for name in [
            "database",
            "episodes",
            "recordings",
            "presentations",
            "backgrounds",
            "thumbnails",
            "transcripts",
            "exports",
            "clips",
            "models",
            "temporary",
            "logs",
        ] {
            tokio::fs::create_dir_all(self.data_dir.join(name)).await?;
        }
        // SQLite does not create a database when a Windows-relative URI points
        // through a not-yet-existing file. Create the default durable file
        // before SQLx connects, including when FGL_DATABASE_URL is supplied by
        // the checked-in .env.example.
        tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.data_dir.join("database/fgl.sqlite"))
            .await?;
        Ok(())
    }
}
fn env_parse<T: std::str::FromStr>(key: &str, fallback: T) -> T {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(fallback)
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: SqlitePool,
    pub cache: Cache<String, serde_json::Value>,
    pub presence: Arc<DashMap<String, String>>,
    pub events: broadcast::Sender<Event>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub version: i64,
    pub kind: String,
    pub episode_id: Option<Uuid>,
    pub payload: serde_json::Value,
}

pub async fn open_database(url: &str) -> Result<SqlitePool> {
    let max_connections = if url.starts_with("sqlite::memory:") {
        1
    } else {
        8
    };
    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(url)
        .await
        .context("open SQLite")?;
    sqlx::query("PRAGMA journal_mode=WAL")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA foreign_keys=ON").execute(&pool).await?;
    sqlx::query("PRAGMA busy_timeout=5000")
        .execute(&pool)
        .await?;
    migrate(&pool).await?;
    recover_interrupted_recordings(&pool).await?;
    Ok(pool)
}
async fn migrate(db: &SqlitePool) -> Result<()> {
    for sql in [
        "CREATE TABLE IF NOT EXISTS episodes (id TEXT PRIMARY KEY, number INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS invitations (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), kind TEXT NOT NULL, code_hash TEXT NOT NULL UNIQUE, secret_ciphertext BLOB, expires_at TEXT NOT NULL, max_uses INTEGER NOT NULL DEFAULT 1, uses INTEGER NOT NULL DEFAULT 0, revoked INTEGER NOT NULL DEFAULT 0, project_name TEXT NOT NULL DEFAULT '', biography TEXT NOT NULL DEFAULT '', profile_object_key TEXT)",
        "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, token_hash TEXT NOT NULL UNIQUE, role TEXT NOT NULL, episode_id TEXT, participant_id TEXT, expires_at TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS queue_entries (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), name TEXT NOT NULL, startup TEXT NOT NULL, project TEXT NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '', website TEXT NOT NULL DEFAULT '', github TEXT NOT NULL DEFAULT '', state TEXT NOT NULL, position INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, UNIQUE(episode_id, position))",
        "CREATE TABLE IF NOT EXISTS episode_events (id INTEGER PRIMARY KEY AUTOINCREMENT, episode_id TEXT NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS storage_objects (id TEXT PRIMARY KEY, bucket TEXT NOT NULL, object_key TEXT NOT NULL UNIQUE, path TEXT NOT NULL, size INTEGER NOT NULL, checksum TEXT NOT NULL, mime TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS processing_jobs (id TEXT PRIMARY KEY, episode_id TEXT, kind TEXT NOT NULL, state TEXT NOT NULL, progress REAL NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0, error TEXT, input_ref TEXT NOT NULL DEFAULT '{}', output_ref TEXT, resource TEXT NOT NULL DEFAULT 'CPU', cancel_requested INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS transcripts (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), recording_session_id TEXT NOT NULL, track_id TEXT NOT NULL, language TEXT NOT NULL DEFAULT 'auto', source_object_key TEXT NOT NULL, hinglish_object_key TEXT, srt_object_key TEXT, vtt_object_key TEXT, state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS editing_projects (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), recording_session_id TEXT NOT NULL, name TEXT NOT NULL, current_version INTEGER NOT NULL DEFAULT 1, timeline_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS editing_project_versions (id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES editing_projects(id), version INTEGER NOT NULL, timeline_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(project_id, version))",
        "CREATE INDEX IF NOT EXISTS idx_editing_projects_recording ON editing_projects(recording_session_id)",
        "CREATE INDEX IF NOT EXISTS idx_processing_jobs_state_created ON processing_jobs(state, created_at)",
        "CREATE TABLE IF NOT EXISTS host_profiles (id INTEGER PRIMARY KEY CHECK(id=1), full_name TEXT NOT NULL DEFAULT '', display_name TEXT NOT NULL DEFAULT '', designation TEXT NOT NULL DEFAULT '', company TEXT NOT NULL DEFAULT '', biography TEXT NOT NULL DEFAULT '', website TEXT NOT NULL DEFAULT '', profile_object_key TEXT, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS application_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS participant_profiles (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), invitation_id TEXT REFERENCES invitations(id), full_name TEXT NOT NULL DEFAULT '', display_name TEXT NOT NULL DEFAULT '', designation TEXT NOT NULL DEFAULT '', company TEXT NOT NULL DEFAULT '', project_name TEXT NOT NULL DEFAULT '', biography TEXT NOT NULL DEFAULT '', website TEXT NOT NULL DEFAULT '', role TEXT NOT NULL DEFAULT '', profile_object_key TEXT, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS recording_sessions (id TEXT PRIMARY KEY, episode_id TEXT NOT NULL REFERENCES episodes(id), state TEXT NOT NULL, started_at TEXT NOT NULL, paused_at TEXT, stopped_at TEXT, duration_ms INTEGER NOT NULL DEFAULT 0, uploaded_bytes INTEGER NOT NULL DEFAULT 0, missing_chunks INTEGER NOT NULL DEFAULT 0, recovery_status TEXT NOT NULL DEFAULT 'healthy', created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS recording_tracks (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES recording_sessions(id), participant_id TEXT, kind TEXT NOT NULL, mime TEXT NOT NULL, object_key TEXT NOT NULL, chunk_count INTEGER NOT NULL DEFAULT 0, uploaded_bytes INTEGER NOT NULL DEFAULT 0, last_timestamp_ms INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, UNIQUE(session_id, kind, participant_id))",
        "CREATE TABLE IF NOT EXISTS recording_chunks (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES recording_sessions(id), track_id TEXT NOT NULL REFERENCES recording_tracks(id), sequence INTEGER NOT NULL, timestamp_ms INTEGER NOT NULL, duration_ms INTEGER NOT NULL DEFAULT 0, size_bytes INTEGER NOT NULL, checksum TEXT NOT NULL, object_key TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(track_id, sequence))",
        "CREATE INDEX IF NOT EXISTS idx_recording_chunks_track_sequence ON recording_chunks(track_id, sequence)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_recording_one_active ON recording_sessions(episode_id) WHERE state IN ('RECORDING','PAUSED','FINALIZING')",
        "CREATE INDEX IF NOT EXISTS idx_queue_episode_state_position ON queue_entries(episode_id, state, position)",
        "CREATE INDEX IF NOT EXISTS idx_sessions_token ON sessions(token_hash)",
    ] {
        sqlx::query(sql).execute(db).await?;
    }
    let _ = sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS idx_queue_one_active ON queue_entries(episode_id) WHERE state IN ('ON_STAGE','PRESENTING')").execute(db).await;
    // Additive migrations for databases created by the earlier workspace.
    for sql in [
        "ALTER TABLE episodes ADD COLUMN scheduled_at TEXT",
        "ALTER TABLE episodes ADD COLUMN recording_config TEXT NOT NULL DEFAULT '{}'",
        "ALTER TABLE invitations ADD COLUMN slot_label TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN designation TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN company TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN secret_ciphertext BLOB",
        "ALTER TABLE sessions ADD COLUMN participant_id TEXT",
        "ALTER TABLE participant_profiles ADD COLUMN project_name TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE participant_profiles ADD COLUMN role TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN project_name TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN biography TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE invitations ADD COLUMN profile_object_key TEXT",
        "ALTER TABLE processing_jobs ADD COLUMN input_ref TEXT NOT NULL DEFAULT '{}'",
        "ALTER TABLE processing_jobs ADD COLUMN output_ref TEXT",
        "ALTER TABLE processing_jobs ADD COLUMN resource TEXT NOT NULL DEFAULT 'CPU'",
        "ALTER TABLE processing_jobs ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0",
    ] {
        let _ = sqlx::query(sql).execute(db).await;
    }
    Ok(())
}

async fn recover_interrupted_recordings(db: &SqlitePool) -> Result<()> {
    sqlx::query(
        "UPDATE recording_sessions SET state='INTERRUPTED', recovery_status='server_restart', updated_at=? WHERE state IN ('RECORDING','PAUSED')",
    )
    .bind(now())
    .execute(db)
    .await?;
    sqlx::query("UPDATE episodes SET state='PROCESSING', updated_at=? WHERE state='RECORDING'")
        .bind(now())
        .execute(db)
        .await?;
    Ok(())
}
pub fn hash_secret(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn secrets_equal(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}
pub fn secure_code() -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(20)
        .map(char::from)
        .collect()
}

pub async fn load_invitation_key(data_dir: &Path) -> Result<[u8; 32]> {
    let path = data_dir.join(".invitation-key");
    if let Ok(bytes) = tokio::fs::read(&path).await {
        if bytes.len() == 32 {
            let mut key = [0_u8; 32];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
        anyhow::bail!("invitation encryption key has invalid length")
    }
    let mut key = [0_u8; 32];
    rand::rng().fill(&mut key);
    let temporary = path.with_extension("new");
    tokio::fs::write(&temporary, key).await?;
    tokio::fs::rename(temporary, path).await?;
    Ok(key)
}

pub fn encrypt_invitation_secret(secret: &str, key: &[u8; 32]) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).context("initialize invitation encryption")?;
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let mut encrypted = nonce.to_vec();
    encrypted.extend(
        cipher
            .encrypt(&nonce, secret.as_bytes())
            .map_err(|_| anyhow::anyhow!("encrypt invitation secret"))?,
    );
    Ok(encrypted)
}

pub fn decrypt_invitation_secret(encrypted: &[u8], key: &[u8; 32]) -> Result<String> {
    if encrypted.len() < 12 {
        anyhow::bail!("invalid encrypted invitation secret")
    }
    let cipher = Aes256Gcm::new_from_slice(key).context("initialize invitation encryption")?;
    let plaintext = cipher
        .decrypt((&encrypted[..12]).into(), &encrypted[12..])
        .map_err(|_| anyhow::anyhow!("decrypt invitation secret"))?;
    String::from_utf8(plaintext).context("invitation secret is not valid UTF-8")
}
pub fn new_session() -> String {
    Uuid::new_v4().to_string() + &secure_code()
}
pub fn now() -> String {
    Utc::now().to_rfc3339()
}
pub fn expiry(hours: i64) -> String {
    (Utc::now() + Duration::hours(hours)).to_rfc3339()
}
pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|x| x.with_timezone(&Utc))
}

pub async fn create_session(db: &SqlitePool, ttl_hours: i64) -> Result<String> {
    let raw = new_session();
    sqlx::query(
        "INSERT INTO sessions (id,token_hash,role,expires_at,created_at) VALUES (?,?,?,?,?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(hash_secret(&raw))
    .bind("admin")
    .bind(expiry(ttl_hours))
    .bind(now())
    .execute(db)
    .await
    .context("create admin session")?;
    Ok(raw)
}

pub async fn create_participant_session(
    db: &SqlitePool,
    role: &str,
    episode_id: Uuid,
    participant_id: Uuid,
    ttl_hours: i64,
) -> Result<String> {
    let raw = new_session();
    sqlx::query(
        "INSERT INTO sessions (id,token_hash,role,episode_id,participant_id,expires_at,created_at) VALUES (?,?,?,?,?,?,?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(hash_secret(&raw))
    .bind(role)
    .bind(episode_id.to_string())
    .bind(participant_id.to_string())
    .bind(expiry(ttl_hours))
    .bind(now())
    .execute(db)
    .await
    .context("create participant session")?;
    Ok(raw)
}

pub async fn validate_admin_session(db: &SqlitePool, raw: &str) -> Result<bool> {
    let row = sqlx::query_as::<_, (String, String)>(
        "SELECT role,expires_at FROM sessions WHERE token_hash=?",
    )
    .bind(hash_secret(raw))
    .fetch_optional(db)
    .await?;
    Ok(row.is_some_and(|(role, expires)| {
        role == "admin" && parse_time(&expires).is_some_and(|time| time > Utc::now())
    }))
}

#[derive(Debug, Serialize)]
pub struct Episode {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
    pub description: String,
    pub state: String,
    pub created_at: String,
    pub updated_at: String,
}

pub const EPISODE_STATES: [&str; 8] = [
    "DRAFT",
    "SCHEDULED",
    "READY",
    "LIVE",
    "RECORDING",
    "PROCESSING",
    "COMPLETED",
    "ARCHIVED",
];

fn valid_episode_state(state: &str) -> bool {
    EPISODE_STATES.contains(&state)
}
#[derive(Debug, Serialize)]
pub struct QueueEntry {
    pub id: Uuid,
    pub episode_id: Uuid,
    pub name: String,
    pub startup: String,
    pub project: String,
    pub description: String,
    pub state: String,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
}
pub async fn create_episode(
    db: &SqlitePool,
    number: i64,
    title: &str,
    description: &str,
) -> Result<Episode> {
    let id = Uuid::new_v4();
    let t = now();
    sqlx::query("INSERT INTO episodes (id,number,title,description,state,created_at,updated_at) VALUES (?,?,?,?,?,?,?)").bind(id.to_string()).bind(number).bind(title).bind(description).bind("DRAFT").bind(&t).bind(&t).execute(db).await?;
    Ok(Episode {
        id,
        number,
        title: title.into(),
        description: description.into(),
        state: "DRAFT".into(),
        created_at: t.clone(),
        updated_at: t,
    })
}

pub async fn create_episode_with_slots(
    db: &SqlitePool,
    number: i64,
    title: &str,
    description: &str,
    key: &[u8; 32],
) -> Result<(Episode, Vec<(Uuid, String, String)>)> {
    let mut tx = db.begin().await?;
    let id = Uuid::new_v4();
    let t = now();
    sqlx::query("INSERT INTO episodes (id,number,title,description,state,created_at,updated_at) VALUES (?,?,?,?,?,?,?)")
        .bind(id.to_string()).bind(number).bind(title).bind(description).bind("DRAFT").bind(&t).bind(&t).execute(&mut *tx).await?;
    let mut slots = Vec::with_capacity(9);
    for (kind, count) in [("guest", 2), ("founder", 7)] {
        for index in 1..=count {
            let invitation_id = Uuid::new_v4();
            let code = secure_code();
            let label = format!(
                "{} {}",
                if kind == "guest" { "Guest" } else { "Founder" },
                index
            );
            sqlx::query("INSERT INTO invitations (id,episode_id,kind,code_hash,secret_ciphertext,expires_at,slot_label) VALUES (?,?,?,?,?,?,?)")
                .bind(invitation_id.to_string()).bind(id.to_string()).bind(kind).bind(hash_secret(&code)).bind(encrypt_invitation_secret(&code, key)?).bind(expiry(168)).bind(&label).execute(&mut *tx).await?;
            slots.push((invitation_id, kind.to_string(), code));
        }
    }
    tx.commit().await?;
    Ok((
        Episode {
            id,
            number,
            title: title.into(),
            description: description.into(),
            state: "DRAFT".into(),
            created_at: t.clone(),
            updated_at: t,
        },
        slots,
    ))
}

pub async fn update_episode(
    db: &SqlitePool,
    episode_id: Uuid,
    number: i64,
    title: &str,
    description: &str,
    scheduled_at: Option<&str>,
) -> Result<Episode> {
    let mut tx = db.begin().await?;
    let updated_at = now();
    let result = sqlx::query(
        "UPDATE episodes SET number=?,title=?,description=?,scheduled_at=?,updated_at=? WHERE id=?",
    )
    .bind(number)
    .bind(title.trim())
    .bind(description.trim())
    .bind(scheduled_at)
    .bind(&updated_at)
    .bind(episode_id.to_string())
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() != 1 {
        anyhow::bail!("episode not found")
    }
    sqlx::query("INSERT INTO episode_events (episode_id,kind,payload,created_at) VALUES (?,?,?,?)")
        .bind(episode_id.to_string())
        .bind("episode.updated")
        .bind(
            serde_json::json!({"number":number,"title":title,"scheduled_at":scheduled_at})
                .to_string(),
        )
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query_as::<_, (i64, String, String, String, String, String)>(
        "SELECT number,title,description,state,created_at,updated_at FROM episodes WHERE id=?",
    )
    .bind(episode_id.to_string())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Episode {
        id: episode_id,
        number: row.0,
        title: row.1,
        description: row.2,
        state: row.3,
        created_at: row.4,
        updated_at: row.5,
    })
}

pub async fn transition_episode(db: &SqlitePool, episode_id: Uuid, state: &str) -> Result<Episode> {
    if !valid_episode_state(state) {
        anyhow::bail!("invalid episode state")
    }
    let mut tx = db.begin().await?;
    let updated_at = now();
    let result = sqlx::query("UPDATE episodes SET state=?,updated_at=? WHERE id=?")
        .bind(state)
        .bind(&updated_at)
        .bind(episode_id.to_string())
        .execute(&mut *tx)
        .await?;
    if result.rows_affected() != 1 {
        anyhow::bail!("episode not found")
    }
    sqlx::query("INSERT INTO episode_events (episode_id,kind,payload,created_at) VALUES (?,?,?,?)")
        .bind(episode_id.to_string())
        .bind("episode.state_changed")
        .bind(serde_json::json!({"state":state}).to_string())
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query_as::<_, (i64, String, String, String, String, String)>(
        "SELECT number,title,description,state,created_at,updated_at FROM episodes WHERE id=?",
    )
    .bind(episode_id.to_string())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Episode {
        id: episode_id,
        number: row.0,
        title: row.1,
        description: row.2,
        state: row.3,
        created_at: row.4,
        updated_at: row.5,
    })
}

pub async fn delete_episode(db: &SqlitePool, episode_id: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let state: Option<(String,)> = sqlx::query_as("SELECT state FROM episodes WHERE id=?")
        .bind(episode_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
    let Some((state,)) = state else {
        anyhow::bail!("episode not found")
    };
    if state == "RECORDING" || state == "PROCESSING" {
        anyhow::bail!("active episode cannot be deleted")
    }
    let jobs: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM processing_jobs WHERE episode_id=? AND state IN ('PENDING','RUNNING')").bind(episode_id.to_string()).fetch_one(&mut *tx).await?;
    if jobs.0 > 0 {
        anyhow::bail!("episode has active processing jobs")
    }
    for table in [
        "invitations",
        "queue_entries",
        "participant_profiles",
        "episode_events",
        "processing_jobs",
    ] {
        let sql = match table {
            "invitations" => "DELETE FROM invitations WHERE episode_id=?",
            "queue_entries" => "DELETE FROM queue_entries WHERE episode_id=?",
            "participant_profiles" => "DELETE FROM participant_profiles WHERE episode_id=?",
            "sessions" => "DELETE FROM sessions WHERE episode_id=?",
            "episode_events" => "DELETE FROM episode_events WHERE episode_id=?",
            _ => "DELETE FROM processing_jobs WHERE episode_id=?",
        };
        sqlx::query(sql)
            .bind(episode_id.to_string())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM episodes WHERE id=?")
        .bind(episode_id.to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
pub async fn create_invitation(
    db: &SqlitePool,
    episode_id: Uuid,
    kind: &str,
    ttl_hours: i64,
    key: &[u8; 32],
) -> Result<String> {
    if !matches!(kind, "guest" | "founder") {
        anyhow::bail!("invalid invitation role")
    }
    let mut tx = db.begin().await?;
    let code = secure_code();
    let count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM invitations WHERE episode_id=? AND kind=?")
            .bind(episode_id.to_string())
            .bind(kind)
            .fetch_one(&mut *tx)
            .await?;
    let label = format!(
        "{} {}",
        if kind == "guest" { "Guest" } else { "Founder" },
        count.0 + 1
    );
    sqlx::query(
        "INSERT INTO invitations (id,episode_id,kind,code_hash,secret_ciphertext,expires_at,slot_label) VALUES (?,?,?,?,?,?,?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(episode_id.to_string())
    .bind(kind)
    .bind(hash_secret(&code))
    .bind(encrypt_invitation_secret(&code, key)?)
    .bind(expiry(ttl_hours))
    .bind(label)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(code)
}
pub async fn redeem_invitation(db: &SqlitePool, code: &str) -> Result<(Uuid, String)> {
    let hash = hash_secret(code);
    let mut tx = db.begin().await?;
    let row=sqlx::query_as::<_,(String,String,String,i64,i64)>("SELECT episode_id,kind,expires_at,uses,max_uses FROM invitations WHERE code_hash=? AND revoked=0").bind(&hash).fetch_optional(&mut *tx).await?.context("invalid or expired invitation")?;
    let (episode, kind, expires, uses, max) = row;
    if uses >= max || parse_time(&expires).is_some_and(|t| t <= Utc::now()) {
        anyhow::bail!("invalid or expired invitation")
    }
    let updated = sqlx::query(
        "UPDATE invitations SET uses=uses+1 WHERE code_hash=? AND revoked=0 AND uses<max_uses",
    )
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() != 1 {
        anyhow::bail!("invalid or already redeemed invitation")
    }
    tx.commit().await?;
    Ok((Uuid::parse_str(&episode)?, kind))
}
pub async fn join_queue(
    db: &SqlitePool,
    episode_id: Uuid,
    name: &str,
    startup: &str,
    project: &str,
    max: i64,
) -> Result<QueueEntry> {
    let mut tx = db.begin().await?;
    let count:(i64,)=sqlx::query_as("SELECT COUNT(*) FROM queue_entries WHERE episode_id=? AND state IN ('WAITING','INVITED','READY')").bind(episode_id.to_string()).fetch_one(&mut *tx).await?;
    if count.0 >= max {
        anyhow::bail!("waiting founder capacity reached")
    }
    let pos: (i64,) =
        sqlx::query_as("SELECT COALESCE(MAX(position),-1)+1 FROM queue_entries WHERE episode_id=?")
            .bind(episode_id.to_string())
            .fetch_one(&mut *tx)
            .await?;
    let id = Uuid::new_v4();
    let t = now();
    sqlx::query("INSERT INTO queue_entries (id,episode_id,name,startup,project,state,position,created_at,updated_at) VALUES (?,?,?,?,?,'WAITING',?,?,?)").bind(id.to_string()).bind(episode_id.to_string()).bind(name).bind(startup).bind(project).bind(pos.0).bind(&t).bind(&t).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(QueueEntry {
        id,
        episode_id,
        name: name.into(),
        startup: startup.into(),
        project: project.into(),
        description: String::new(),
        state: "WAITING".into(),
        position: pos.0,
        created_at: t.clone(),
        updated_at: t,
    })
}
pub async fn queue(db: &SqlitePool, episode_id: Uuid) -> Result<Vec<QueueEntry>> {
    Ok(sqlx::query_as::<_,(String,String,String,String,String,String,i64,String,String)>("SELECT id,episode_id,name,startup,project,state,position,created_at,updated_at FROM queue_entries WHERE episode_id=? ORDER BY position").bind(episode_id.to_string()).fetch_all(db).await?.into_iter().map(|r|QueueEntry{id:Uuid::parse_str(&r.0).unwrap(),episode_id:Uuid::parse_str(&r.1).unwrap(),name:r.2,startup:r.3,project:r.4,description:String::new(),state:r.5,position:r.6,created_at:r.7,updated_at:r.8}).collect())
}

const QUEUE_STATES: [&str; 10] = [
    "WAITING",
    "INVITED",
    "READY",
    "ON_STAGE",
    "PRESENTING",
    "COMPLETED",
    "SKIPPED",
    "DISCONNECTED",
    "DECLINED",
    "RECALL_REQUESTED",
];

fn valid_queue_transition(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        (
            "WAITING",
            "INVITED" | "SKIPPED" | "DISCONNECTED" | "DECLINED"
        ) | ("INVITED", "READY" | "WAITING" | "DECLINED" | "DISCONNECTED")
            | (
                "READY",
                "ON_STAGE" | "WAITING" | "DECLINED" | "DISCONNECTED"
            )
            | ("ON_STAGE", "PRESENTING" | "WAITING" | "DISCONNECTED")
            | ("PRESENTING", "COMPLETED" | "WAITING" | "DISCONNECTED")
            | ("COMPLETED", "RECALL_REQUESTED")
            | (
                "RECALL_REQUESTED",
                "INVITED" | "WAITING" | "DECLINED" | "DISCONNECTED"
            )
            | ("DISCONNECTED", "WAITING" | "INVITED")
            | ("SKIPPED", "WAITING")
            | ("DECLINED", "WAITING")
    )
}

pub async fn transition_queue_entry(
    db: &SqlitePool,
    episode_id: Uuid,
    entry_id: Uuid,
    target: &str,
) -> Result<QueueEntry> {
    if !QUEUE_STATES.contains(&target) {
        anyhow::bail!("invalid queue state")
    }
    let mut tx = db.begin().await?;
    let current: String =
        sqlx::query_scalar("SELECT state FROM queue_entries WHERE id=? AND episode_id=?")
            .bind(entry_id.to_string())
            .bind(episode_id.to_string())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow::anyhow!("queue entry not found"))?;
    if !valid_queue_transition(&current, target) {
        anyhow::bail!("invalid queue transition {current} -> {target}")
    }
    if target == "ON_STAGE" {
        let active: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM queue_entries WHERE episode_id=? AND state IN ('ON_STAGE','PRESENTING')")
            .bind(episode_id.to_string()).fetch_one(&mut *tx).await?;
        if active.0 != 0 {
            anyhow::bail!("another founder is already active")
        }
    }
    let timestamp = now();
    let changed = sqlx::query(
        "UPDATE queue_entries SET state=?,updated_at=? WHERE id=? AND episode_id=? AND state=?",
    )
    .bind(target)
    .bind(&timestamp)
    .bind(entry_id.to_string())
    .bind(episode_id.to_string())
    .bind(&current)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() != 1 {
        anyhow::bail!("queue entry changed concurrently")
    }
    let row = sqlx::query_as::<_,(String,String,String,String,String,String,i64,String,String)>("SELECT id,episode_id,name,startup,project,state,position,created_at,updated_at FROM queue_entries WHERE id=?")
        .bind(entry_id.to_string()).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(QueueEntry {
        id: Uuid::parse_str(&row.0)?,
        episode_id: Uuid::parse_str(&row.1)?,
        name: row.2,
        startup: row.3,
        project: row.4,
        description: String::new(),
        state: row.5,
        position: row.6,
        created_at: row.7,
        updated_at: row.8,
    })
}

pub async fn reorder_queue(
    db: &SqlitePool,
    episode_id: Uuid,
    ordered_ids: &[Uuid],
) -> Result<Vec<QueueEntry>> {
    let mut tx = db.begin().await?;
    let existing: Vec<String> = sqlx::query_scalar("SELECT id FROM queue_entries WHERE episode_id=? AND state IN ('WAITING','INVITED','READY','RECALL_REQUESTED') ORDER BY position")
        .bind(episode_id.to_string()).fetch_all(&mut *tx).await?;
    let mut ordered: Vec<String> = ordered_ids
        .iter()
        .map(ToString::to_string)
        .filter(|id| existing.contains(id))
        .collect();
    for id in &existing {
        if !ordered.contains(id) {
            ordered.push(id.clone());
        }
    }
    let timestamp = now();
    sqlx::query("UPDATE queue_entries SET position=position+1000000 WHERE episode_id=? AND state IN ('WAITING','INVITED','READY','RECALL_REQUESTED')")
        .bind(episode_id.to_string()).execute(&mut *tx).await?;
    for (position, id) in ordered.iter().enumerate() {
        sqlx::query("UPDATE queue_entries SET position=?,updated_at=? WHERE episode_id=? AND id=?")
            .bind(position as i64)
            .bind(&timestamp)
            .bind(episode_id.to_string())
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    queue(db, episode_id).await
}

pub async fn randomize_queue(db: &SqlitePool, episode_id: Uuid) -> Result<Vec<QueueEntry>> {
    let mut ids: Vec<Uuid> = queue(db, episode_id)
        .await?
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.state.as_str(),
                "WAITING" | "INVITED" | "READY" | "RECALL_REQUESTED"
            )
        })
        .map(|entry| entry.id)
        .collect();
    ids.shuffle(&mut rand::rng());
    reorder_queue(db, episode_id, &ids).await
}

pub struct Storage {
    root: PathBuf,
}
impl Storage {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }
    pub fn object_path(&self, bucket: &str, key: &str) -> Result<PathBuf> {
        if bucket.is_empty()
            || key.is_empty()
            || key.contains("..")
            || Path::new(key).is_absolute()
            || key.contains('\\')
        {
            anyhow::bail!("invalid object key")
        }
        Ok(self.root.join(bucket).join(key))
    }
    pub async fn put(&self, bucket: &str, key: &str, data: &[u8]) -> Result<PathBuf> {
        let path = self.object_path(bucket, key)?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let tmp = path.with_extension("uploading");
        tokio::fs::write(&tmp, data).await?;
        tokio::fs::rename(&tmp, &path).await?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_db() -> SqlitePool {
        open_database("sqlite::memory:").await.unwrap()
    }

    #[tokio::test]
    async fn invitation_is_single_use() {
        let db = test_db().await;
        let episode = create_episode(&db, 1, "Test", "").await.unwrap();
        let key = [7_u8; 32];
        let code = create_invitation(&db, episode.id, "founder", 1, &key)
            .await
            .unwrap();
        assert_eq!(redeem_invitation(&db, &code).await.unwrap().1, "founder");
        assert!(redeem_invitation(&db, &code).await.is_err());
        db.close().await;
    }

    #[tokio::test]
    async fn invitation_secret_is_encrypted_at_rest() {
        let db = test_db().await;
        let key = [11_u8; 32];
        let episode = create_episode(&db, 1, "Encrypted", "").await.unwrap();
        let code = create_invitation(&db, episode.id, "founder", 1, &key)
            .await
            .unwrap();
        let stored: Vec<u8> =
            sqlx::query_scalar("SELECT secret_ciphertext FROM invitations WHERE episode_id=?")
                .bind(episode.id.to_string())
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            !stored
                .windows(code.len())
                .any(|window| window == code.as_bytes())
        );
        assert_eq!(decrypt_invitation_secret(&stored, &key).unwrap(), code);
    }

    #[tokio::test]
    async fn queue_capacity_is_enforced() {
        let db = test_db().await;
        let episode = create_episode(&db, 1, "Test", "").await.unwrap();
        for i in 0..7 {
            join_queue(
                &db,
                episode.id,
                &format!("Founder {i}"),
                "Startup",
                "Project",
                7,
            )
            .await
            .unwrap();
        }
        assert!(
            join_queue(&db, episode.id, "Eighth", "Startup", "Project", 7)
                .await
                .is_err()
        );
        assert_eq!(queue(&db, episode.id).await.unwrap().len(), 7);
        db.close().await;
    }

    #[tokio::test]
    async fn queue_state_machine_rejects_invalid_transitions() {
        let db = test_db().await;
        let episode = create_episode(&db, 10, "Queue", "").await.unwrap();
        let entry = join_queue(&db, episode.id, "Founder", "Startup", "Project", 7)
            .await
            .unwrap();
        assert!(
            transition_queue_entry(&db, episode.id, entry.id, "PRESENTING")
                .await
                .is_err()
        );
        transition_queue_entry(&db, episode.id, entry.id, "INVITED")
            .await
            .unwrap();
        transition_queue_entry(&db, episode.id, entry.id, "READY")
            .await
            .unwrap();
        transition_queue_entry(&db, episode.id, entry.id, "ON_STAGE")
            .await
            .unwrap();
        assert!(
            transition_queue_entry(&db, episode.id, entry.id, "WAITING")
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn concurrent_admission_keeps_one_active_founder() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect("sqlite::memory:?cache=shared")
            .await
            .unwrap();
        sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&db)
            .await
            .unwrap();
        migrate(&db).await.unwrap();
        let episode = create_episode(&db, 11, "Concurrent", "").await.unwrap();
        let first = join_queue(&db, episode.id, "One", "A", "P", 7)
            .await
            .unwrap();
        let second = join_queue(&db, episode.id, "Two", "B", "P", 7)
            .await
            .unwrap();
        for id in [first.id, second.id] {
            transition_queue_entry(&db, episode.id, id, "INVITED")
                .await
                .unwrap();
            transition_queue_entry(&db, episode.id, id, "READY")
                .await
                .unwrap();
        }
        let (left, right) = tokio::join!(
            transition_queue_entry(&db, episode.id, first.id, "ON_STAGE"),
            transition_queue_entry(&db, episode.id, second.id, "ON_STAGE")
        );
        assert_eq!(left.is_ok() as u8 + right.is_ok() as u8, 1);
        let active: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM queue_entries WHERE episode_id=? AND state IN ('ON_STAGE','PRESENTING')",
        )
        .bind(episode.id.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(active.0, 1);
    }

    #[tokio::test]
    async fn episode_creation_creates_two_guest_and_seven_founder_slots() {
        let db = test_db().await;
        let key = [8_u8; 32];
        let episode = create_episode_with_slots(&db, 2, "Slots", "", &key)
            .await
            .unwrap();
        assert_eq!(episode.1.len(), 9);
        let guests: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM invitations WHERE episode_id=? AND kind='guest'")
                .bind(episode.0.id.to_string())
                .fetch_one(&db)
                .await
                .unwrap();
        let founders: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM invitations WHERE episode_id=? AND kind='founder'",
        )
        .bind(episode.0.id.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(guests.0, 2);
        assert_eq!(founders.0, 7);
        db.close().await;
    }

    #[tokio::test]
    async fn episode_update_state_and_delete_are_transactional() {
        let db = test_db().await;
        let episode = create_episode(&db, 3, "Before", "old").await.unwrap();
        let updated = update_episode(&db, episode.id, 4, "After", "new", None)
            .await
            .unwrap();
        assert_eq!(updated.title, "After");
        let transitioned = transition_episode(&db, episode.id, "SCHEDULED")
            .await
            .unwrap();
        assert_eq!(transitioned.state, "SCHEDULED");
        delete_episode(&db, episode.id).await.unwrap();
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM episodes WHERE id=?")
            .bind(episode.id.to_string())
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count.0, 0);
        db.close().await;
    }

    #[test]
    fn storage_rejects_traversal() {
        let storage = Storage::new(std::env::temp_dir());
        assert!(storage.object_path("recordings", "../secret").is_err());
        assert!(storage.object_path("recordings", "nested\\secret").is_err());
    }

    #[test]
    fn admin_token_rejects_placeholder_and_short_values() {
        let mut config = Config::from_env();
        config.admin_token = "replace-with-a-long-random-token".into();
        assert!(config.validate_admin_token().is_err());
        config.admin_token = "too-short".into();
        assert!(config.validate_admin_token().is_err());
        config.admin_token = "correct-horse-battery-staple-0123456789".into();
        assert!(config.validate_admin_token().is_ok());
    }
}
