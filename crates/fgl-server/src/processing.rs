use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use fgl_core::{Config, Storage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::Semaphore,
};
use tracing::warn;
use uuid::Uuid;

#[derive(Clone)]
pub struct ProcessingScheduler {
    db: SqlitePool,
    config: Arc<Config>,
    storage: Arc<Storage>,
    cpu: Arc<Semaphore>,
    gpu: Arc<Semaphore>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transliteration_preserves_ascii_terms() {
        assert_eq!(transliterate("Rust API"), "Rust API");
        assert!(!transliterate("à¤¨à¤®à¤¸à¥à¤¤à¥‡").is_empty());
    }

    #[test]
    fn devanagari_mapping_is_not_an_english_rewrite() {
        let hindi = transliterate("\u{0928}\u{092e}\u{0938}\u{094d}\u{0924}\u{0947}");
        assert!(hindi.contains('n'));
    }

    #[tokio::test]
    async fn caption_derivatives_are_written_from_whisper_json() {
        let dir = std::env::temp_dir().join(format!("fgl-caption-{}", Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let json = r#"{"transcription":[{"timestamps":{"from":"00:00:00,000","to":"00:00:01,000"},"text":"Hello Rust"}]}"#;
        let paths = write_caption_derivatives(&dir, "job", json).await.unwrap();
        assert!(
            paths
                .1
                .as_ref()
                .is_some_and(|path| std::path::Path::new(path).is_file())
        );
        assert!(
            paths
                .2
                .as_ref()
                .is_some_and(|path| std::path::Path::new(path).is_file())
        );
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobRequest {
    pub kind: String,
    pub recording_session_id: Option<String>,
    pub track_id: Option<String>,
    pub language: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelAvailability {
    pub whisper_model: bool,
    pub whisper_executable: Option<String>,
    pub audio_model: bool,
    pub audio_executable: Option<String>,
    pub vad_model: bool,
    pub segmentation_model: bool,
    pub gpu_requested: bool,
    pub note: String,
}

impl ProcessingScheduler {
    pub fn new(db: SqlitePool, config: Arc<Config>, storage: Arc<Storage>) -> Arc<Self> {
        Arc::new(Self {
            db,
            cpu: Arc::new(Semaphore::new(config.max_cpu_jobs)),
            gpu: Arc::new(Semaphore::new(config.max_gpu_jobs)),
            config,
            storage,
        })
    }

    pub fn start(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                if let Err(error) = self.dispatch().await {
                    warn!(%error, "processing scheduler tick failed");
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
    }

    pub async fn models(&self) -> ModelAvailability {
        let whisper = first_command(&["whisper-cli", "whisper-cpp", "main"]).await;
        let audio = if let Some(tool) = self.config.audio_tool.as_deref() {
            command_exists(tool).await.then(|| tool.to_owned())
        } else {
            first_command(&["deep-filter", "deepfilternet", "rnnoise_demo"]).await
        };
        ModelAvailability {
            whisper_model: self.model_path(&self.config.whisper_model).exists(),
            whisper_executable: whisper,
            audio_model: self.model_path(&self.config.audio_model).exists(),
            audio_executable: audio,
            vad_model: self.model_path(&self.config.vad_model).exists(),
            segmentation_model: self.model_path(&self.config.segmentation_model).exists(),
            gpu_requested: self.config.gpu_enabled,
            note: "Availability is detected from local files and executables; no model is bundled or assumed.".into(),
        }
    }

    pub async fn enqueue(&self, episode_id: &str, request: JobRequest) -> Result<String> {
        let allowed = [
            "transcription",
            "audio_enhancement",
            "vad",
            "segmentation",
            "render",
        ];
        if !allowed.contains(&request.kind.as_str()) {
            return Err(anyhow!("unsupported processing job kind"));
        }
        if !matches!(request.kind.as_str(), "segmentation" | "render") && request.track_id.is_none()
        {
            return Err(anyhow!("a recording track is required for this job"));
        }
        if request.kind == "render" && request.project_id.is_none() {
            return Err(anyhow!("an editing project is required for rendering"));
        }
        if let Some(session_id) = request.recording_session_id.as_deref() {
            let valid: Option<(String,)> =
                sqlx::query_as("SELECT episode_id FROM recording_sessions WHERE id=?")
                    .bind(session_id)
                    .fetch_optional(&self.db)
                    .await?;
            if valid.as_ref().map(|row| row.0.as_str()) != Some(episode_id) {
                return Err(anyhow!("recording session is outside this episode"));
            }
        }
        if let Some(track_id) = request.track_id.as_deref() {
            let valid: Option<(String,)> =
                sqlx::query_as("SELECT session_id FROM recording_tracks WHERE id=?")
                    .bind(track_id)
                    .fetch_optional(&self.db)
                    .await?;
            if valid.is_none() {
                return Err(anyhow!("recording track not found"));
            }
        }
        let resource = if matches!(request.kind.as_str(), "transcription" | "render")
            && self.config.gpu_enabled
        {
            "GPU"
        } else {
            "CPU"
        };
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO processing_jobs (id,episode_id,kind,state,progress,attempts,error,input_ref,resource,created_at,updated_at) VALUES (?,?,?,'PENDING',0,0,NULL,?,?,?,?)")
            .bind(&id).bind(episode_id).bind(&request.kind).bind(serde_json::to_string(&request)?).bind(resource).bind(&now).bind(&now)
            .execute(&self.db).await?;
        Ok(id)
    }

    async fn dispatch(&self) -> Result<()> {
        let pending: Option<(String, String, String)> = sqlx::query_as(
            "SELECT id,kind,resource FROM processing_jobs WHERE state='PENDING' ORDER BY created_at LIMIT 1",
        ).fetch_optional(&self.db).await?;
        let Some((id, kind, resource)) = pending else {
            return Ok(());
        };
        let permit = if resource == "GPU" {
            self.gpu.clone().try_acquire_owned().ok()
        } else {
            self.cpu.clone().try_acquire_owned().ok()
        };
        let Some(permit) = permit else {
            return Ok(());
        };
        let changed = sqlx::query("UPDATE processing_jobs SET state='RUNNING',attempts=attempts+1,updated_at=? WHERE id=? AND state='PENDING'")
            .bind(Utc::now().to_rfc3339()).bind(&id).execute(&self.db).await?.rows_affected();
        if changed != 1 {
            drop(permit);
            return Ok(());
        }
        let scheduler = self.clone();
        tokio::spawn(async move {
            let result = scheduler.run_job(&id, &kind).await;
            if let Err(error) = result {
                scheduler.fail_or_retry(&id, &error.to_string()).await;
            }
            drop(permit);
        });
        Ok(())
    }

    async fn run_job(&self, id: &str, kind: &str) -> Result<()> {
        let row: (String, String, String) = sqlx::query_as(
            "SELECT input_ref,COALESCE(episode_id,''),resource FROM processing_jobs WHERE id=?",
        )
        .bind(id)
        .fetch_one(&self.db)
        .await?;
        let request: JobRequest = serde_json::from_str(&row.0)?;
        if self.cancelled(id).await? {
            return self.mark_cancelled(id).await;
        }
        self.set_progress(id, 0.05, None, None).await?;
        match kind {
            "transcription" => self.transcribe(id, &row.1, &request).await?,
            "audio_enhancement" => self.enhance_audio(id, &row.1, &request).await?,
            "vad" => self.run_vad(id, &row.1, &request).await?,
            "render" => self.render(id, &row.1, &request).await?,
            "segmentation" => return self.fail(id, "central segmentation is unavailable; use the browser-local implementation when configured").await,
            _ => return self.fail(id, "unsupported processing job kind").await,
        }
        let state: String = sqlx::query_scalar("SELECT state FROM processing_jobs WHERE id=?")
            .bind(id)
            .fetch_one(&self.db)
            .await?;
        if state != "RUNNING" {
            return Ok(());
        }
        self.set_progress(id, 1.0, Some("COMPLETED"), None).await
    }

    async fn transcribe(&self, id: &str, episode_id: &str, request: &JobRequest) -> Result<()> {
        let executable = first_command(&["whisper-cli", "whisper-cpp", "main"])
            .await
            .ok_or_else(|| {
                anyhow!(
                    "whisper.cpp executable not found (expected whisper-cli, whisper-cpp or main)"
                )
            })?;
        let model = self.model_path(&self.config.whisper_model);
        if !model.is_file() {
            return self
                .fail(
                    id,
                    &format!("Whisper model unavailable: {}", model.display()),
                )
                .await;
        }
        let input = self
            .materialize_track(
                id,
                request
                    .track_id
                    .as_deref()
                    .context("track_id is required")?,
                "wav",
            )
            .await?;
        let output_dir = self.config.data_dir.join("transcripts").join(episode_id);
        tokio::fs::create_dir_all(&output_dir).await?;
        let output_base = output_dir.join(id);
        let mut command = Command::new(&executable);
        command.args([
            "-m",
            model.to_string_lossy().as_ref(),
            "-f",
            input.to_string_lossy().as_ref(),
            "-oj",
            "-of",
            output_base.to_string_lossy().as_ref(),
            "-l",
            request.language.as_deref().unwrap_or("auto"),
        ]);
        command.args(["-ngl", if self.config.gpu_enabled { "99" } else { "0" }]);
        let output = self.run_command(id, command).await?;
        if !output.status.success() {
            return self
                .fail(
                    id,
                    &format!(
                        "whisper.cpp failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ),
                )
                .await;
        }
        let json_path = output_base.with_extension("json");
        if !json_path.is_file() {
            return self
                .fail(id, "whisper.cpp completed without a JSON transcript")
                .await;
        }
        let transcript = tokio::fs::read_to_string(&json_path).await?;
        let derived = write_caption_derivatives(&output_dir, id, &transcript).await?;
        sqlx::query("INSERT INTO transcripts (id,episode_id,recording_session_id,track_id,language,source_object_key,hinglish_object_key,srt_object_key,vtt_object_key,state,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,'COMPLETED',?,?)")
            .bind(id).bind(episode_id).bind(request.recording_session_id.clone().unwrap_or_default()).bind(request.track_id.clone().unwrap_or_default()).bind(request.language.clone().unwrap_or_else(|| "auto".into())).bind(json_path.to_string_lossy().to_string()).bind(derived.0).bind(derived.1).bind(derived.2).bind(Utc::now().to_rfc3339()).bind(Utc::now().to_rfc3339()).execute(&self.db).await?;
        sqlx::query("UPDATE processing_jobs SET output_ref=?,updated_at=? WHERE id=?")
            .bind(json_path.to_string_lossy().to_string())
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(&self.db)
            .await?;
        self.set_progress(id, 0.95, None, None).await
    }

    async fn enhance_audio(&self, id: &str, episode_id: &str, request: &JobRequest) -> Result<()> {
        let executable = self
            .config
            .audio_tool
            .clone()
            .or(first_command(&["deep-filter", "deepfilternet", "rnnoise_demo"]).await)
            .ok_or_else(|| {
                anyhow!("no verified RNNoise or DeepFilterNet executable is installed")
            })?;
        if !self.model_path(&self.config.audio_model).exists() {
            return self.fail(id, "audio enhancement model unavailable").await;
        }
        let input = self
            .materialize_track(
                id,
                request
                    .track_id
                    .as_deref()
                    .context("track_id is required")?,
                "wav",
            )
            .await?;
        let output_dir = self
            .config
            .data_dir
            .join("episodes")
            .join(episode_id)
            .join("processed-audio");
        tokio::fs::create_dir_all(&output_dir).await?;
        let output = output_dir.join(format!("{id}.wav"));
        let mut command = Command::new(&executable);
        command.arg(&input).arg(&output);
        let result = self.run_command(id, command).await?;
        if !result.status.success() || !output.is_file() {
            return self
                .fail(
                    id,
                    &format!(
                        "audio enhancement tool `{executable}` failed; original audio was preserved"
                    ),
                )
                .await;
        }
        sqlx::query("UPDATE processing_jobs SET output_ref=?,updated_at=? WHERE id=?")
            .bind(output.to_string_lossy().to_string())
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn run_vad(&self, id: &str, _episode_id: &str, _request: &JobRequest) -> Result<()> {
        if !self.model_path(&self.config.vad_model).is_file() {
            return self.fail(id, "Silero VAD model unavailable").await;
        }
        self.fail(
            id,
            "Silero VAD runtime is not installed; no VAD result was fabricated",
        )
        .await
    }

    async fn materialize_track(
        &self,
        id: &str,
        track_id: &str,
        extension: &str,
    ) -> Result<PathBuf> {
        let keys: Vec<(String,)> = sqlx::query_as(
            "SELECT object_key FROM recording_chunks WHERE track_id=? ORDER BY sequence",
        )
        .bind(track_id)
        .fetch_all(&self.db)
        .await?;
        if keys.is_empty() {
            return Err(anyhow!("recording track has no chunks"));
        }
        let dir = self
            .config
            .data_dir
            .join("temporary")
            .join(format!("processing-{id}"));
        tokio::fs::create_dir_all(&dir).await?;
        let manifest = dir.join("chunks.concat");
        let mut text = String::new();
        for (key,) in keys {
            text.push_str(&format!(
                "file '{}'\n",
                self.storage.object_path("recordings", &key)?.display()
            ));
        }
        tokio::fs::write(&manifest, text).await?;
        let output = dir.join(format!("input.{extension}"));
        let mut command = Command::new("ffmpeg");
        command
            .args(["-y", "-f", "concat", "-safe", "0", "-i"])
            .arg(&manifest)
            .args(if extension == "wav" {
                vec!["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]
            } else {
                vec!["-c", "copy"]
            })
            .arg(&output);
        let result = command
            .output()
            .await
            .context("ffmpeg is required to prepare recording media")?;
        if !result.status.success() {
            return Err(anyhow!(
                "ffmpeg could not prepare the recording: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(output)
    }

    async fn render(&self, id: &str, episode_id: &str, request: &JobRequest) -> Result<()> {
        let project_id = request
            .project_id
            .as_deref()
            .context("editing project is required")?;
        let (session_id, timeline_json): (String, String) = sqlx::query_as("SELECT recording_session_id,timeline_json FROM editing_projects WHERE id=? AND episode_id=?")
            .bind(project_id).bind(episode_id).fetch_optional(&self.db).await?.ok_or_else(|| anyhow!("editing project not found for this episode"))?;
        let tracks: Vec<(String, String)> = sqlx::query_as(
            "SELECT id,kind FROM recording_tracks WHERE session_id=? ORDER BY created_at",
        )
        .bind(&session_id)
        .fetch_all(&self.db)
        .await?;
        let (video_track, _) = tracks
            .iter()
            .find(|(_, kind)| kind == "program")
            .or_else(|| tracks.iter().find(|(_, kind)| kind != "audio"))
            .cloned()
            .ok_or_else(|| anyhow!("recording has no video track"))?;
        let input = self.materialize_track(id, &video_track, "webm").await?;
        let _timeline: Value = serde_json::from_str(&timeline_json).unwrap_or_else(|_| json!({}));
        let output_dir = self.config.data_dir.join("exports").join(episode_id);
        tokio::fs::create_dir_all(&output_dir).await?;
        let final_path = output_dir.join(format!("{project_id}.mp4"));
        let temp_path = output_dir.join(format!(".{project_id}.{id}.rendering.mp4"));
        let encoder = if self.nvenc_available().await {
            "h264_nvenc"
        } else {
            "libx264"
        };
        let filter = format!(
            "scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2,fps={}",
            self.config.recording_width,
            self.config.recording_height,
            self.config.recording_width,
            self.config.recording_height,
            self.config.recording_fps
        );
        let mut command = Command::new("ffmpeg");
        command.args(["-y", "-i"]).arg(&input).args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-vf",
            &filter,
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
        ]);
        if encoder == "h264_nvenc" {
            command.args(["-preset", "p5"]);
        } else {
            command.args(["-preset", "medium", "-crf", "18"]);
        }
        command.arg(&temp_path);
        let duration_ms: i64 =
            sqlx::query_scalar("SELECT duration_ms FROM recording_sessions WHERE id=?")
                .bind(&session_id)
                .fetch_one(&self.db)
                .await
                .unwrap_or(0)
                .max(1);
        let mut child = command
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("ffmpeg progress stream unavailable"))?;
        let mut lines = BufReader::new(stdout).lines();
        loop {
            tokio::select! {
                line = lines.next_line() => match line? {
                    Some(line) if line.starts_with("out_time_ms=") => { if let Ok(value) = line[12..].parse::<i64>() { self.set_progress(id, (value / 1000) as f64 / duration_ms as f64, None, None).await?; } }
                    Some(_) => {}
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_millis(500)) => if self.cancelled(id).await? { child.kill().await.ok(); return self.fail(id, "render cancelled").await; },
            }
        }
        let status = child.wait().await?;
        if !status.success() {
            return self
                .fail(id, "FFmpeg render failed; raw recordings were preserved")
                .await;
        }
        self.validate_export(&temp_path).await?;
        tokio::fs::rename(&temp_path, &final_path).await?;
        let thumbnail = self
            .config
            .data_dir
            .join("thumbnails")
            .join(episode_id)
            .join(format!("{project_id}.jpg"));
        if let Some(parent) = thumbnail.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let _ = Command::new("ffmpeg")
            .args(["-y", "-ss", "00:00:01", "-i"])
            .arg(&final_path)
            .args(["-frames:v", "1"])
            .arg(&thumbnail)
            .output()
            .await;
        sqlx::query("UPDATE processing_jobs SET output_ref=?,updated_at=? WHERE id=?")
            .bind(final_path.to_string_lossy().to_string())
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn nvenc_available(&self) -> bool {
        if !self.config.gpu_enabled {
            return false;
        }
        Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output()
            .await
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("h264_nvenc")
            })
    }

    async fn validate_export(&self, path: &Path) -> Result<()> {
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,width,height,r_frame_rate",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .await
            .context("ffprobe is required to validate exports")?;
        if !probe.status.success() {
            return Err(anyhow!("ffprobe rejected the rendered export"));
        }
        let value: Value =
            serde_json::from_slice(&probe.stdout).context("ffprobe returned invalid JSON")?;
        let streams = value["streams"].as_array().cloned().unwrap_or_default();
        let video = streams
            .iter()
            .find(|stream| stream["codec_type"] == "video")
            .ok_or_else(|| anyhow!("export has no video stream"))?;
        if video["width"].as_u64() != Some(self.config.recording_width as u64)
            || video["height"].as_u64() != Some(self.config.recording_height as u64)
        {
            return Err(anyhow!(
                "export resolution does not match configured output"
            ));
        }
        if !streams.iter().any(|stream| stream["codec_type"] == "audio") {
            return Err(anyhow!("export has no audio stream"));
        }
        Ok(())
    }

    async fn run_command(&self, id: &str, mut command: Command) -> Result<std::process::Output> {
        command.kill_on_drop(true);
        let child = command
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let mut output = Box::pin(child.wait_with_output());
        loop {
            tokio::select! {
                result = &mut output => return Ok(result?),
                _ = tokio::time::sleep(Duration::from_millis(500)) => {
                    if self.cancelled(id).await? { return Err(anyhow!("processing job cancelled")); }
                }
            }
        }
    }

    async fn cancelled(&self, id: &str) -> Result<bool> {
        Ok(
            sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM processing_jobs WHERE id=?")
                .bind(id)
                .fetch_one(&self.db)
                .await?
                != 0,
        )
    }
    async fn mark_cancelled(&self, id: &str) -> Result<()> {
        self.set_progress(
            id,
            0.0,
            Some("CANCELLED"),
            Some("cancelled by administrator"),
        )
        .await
    }
    async fn fail(&self, id: &str, error: &str) -> Result<()> {
        self.set_progress(id, 0.0, Some("FAILED"), Some(error))
            .await
    }
    async fn fail_or_retry(&self, id: &str, error: &str) {
        let _ = sqlx::query("UPDATE processing_jobs SET state=CASE WHEN attempts < 3 AND cancel_requested=0 THEN 'PENDING' ELSE 'FAILED' END,error=?,updated_at=? WHERE id=?")
            .bind(error).bind(Utc::now().to_rfc3339()).bind(id).execute(&self.db).await;
    }
    async fn set_progress(
        &self,
        id: &str,
        progress: f64,
        state: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        sqlx::query("UPDATE processing_jobs SET progress=?,state=COALESCE(?,state),error=COALESCE(?,error),output_ref=COALESCE(?,output_ref),updated_at=? WHERE id=?")
            .bind(progress).bind(state).bind(error).bind(Option::<String>::None).bind(Utc::now().to_rfc3339()).bind(id).execute(&self.db).await?;
        Ok(())
    }
    fn model_path(&self, path: &Path) -> PathBuf {
        path.to_path_buf()
    }
}

async fn command_exists(program: &str) -> bool {
    #[cfg(windows)]
    let locator = "where.exe";
    #[cfg(not(windows))]
    let locator = "which";
    Command::new(locator)
        .arg(program)
        .output()
        .await
        .is_ok_and(|output| output.status.success())
}
async fn first_command(programs: &[&str]) -> Option<String> {
    for program in programs {
        if command_exists(program).await {
            return Some((*program).into());
        }
    }
    None
}

async fn write_caption_derivatives(
    dir: &Path,
    id: &str,
    source: &str,
) -> Result<(Option<String>, Option<String>, Option<String>)> {
    let value: Value = serde_json::from_str(source).context("invalid whisper JSON output")?;
    let segments = value
        .get("transcription")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut srt = String::new();
    let mut vtt = String::from("WEBVTT\n\n");
    let mut hinglish = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let text = segment
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let Some(from) = segment
            .get("timestamps")
            .and_then(|x| x.get("from"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(to) = segment
            .get("timestamps")
            .and_then(|x| x.get("to"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        srt.push_str(&format!("{}\n{} --> {}\n{}\n\n", index + 1, from, to, text));
        vtt.push_str(&format!(
            "{} --> {}\n{}\n\n",
            from.replace(',', "."),
            to.replace(',', "."),
            text
        ));
        hinglish.push(json!({"from":from,"to":to,"original":text,"hinglish":transliterate(text)}));
    }
    let srt_path = dir.join(format!("{id}.srt"));
    let vtt_path = dir.join(format!("{id}.vtt"));
    let hinglish_path = dir.join(format!("{id}.hinglish.json"));
    tokio::fs::write(&srt_path, srt).await?;
    tokio::fs::write(&vtt_path, vtt).await?;
    tokio::fs::write(&hinglish_path, serde_json::to_vec_pretty(&hinglish)?).await?;
    Ok((
        Some(hinglish_path.to_string_lossy().to_string()),
        Some(srt_path.to_string_lossy().to_string()),
        Some(vtt_path.to_string_lossy().to_string()),
    ))
}

fn transliterate(text: &str) -> String {
    let map = [
        ('अ', "a"),
        ('आ', "aa"),
        ('इ', "i"),
        ('ई', "ee"),
        ('उ', "u"),
        ('ऊ', "oo"),
        ('ए', "e"),
        ('ऐ', "ai"),
        ('ओ', "o"),
        ('औ', "au"),
        ('क', "k"),
        ('ख', "kh"),
        ('ग', "g"),
        ('घ', "gh"),
        ('च', "ch"),
        ('छ', "chh"),
        ('ज', "j"),
        ('झ', "jh"),
        ('ट', "t"),
        ('ठ', "th"),
        ('ड', "d"),
        ('ढ', "dh"),
        ('त', "t"),
        ('थ', "th"),
        ('द', "d"),
        ('ध', "dh"),
        ('न', "n"),
        ('प', "p"),
        ('फ', "ph"),
        ('ब', "b"),
        ('भ', "bh"),
        ('म', "m"),
        ('य', "y"),
        ('र', "r"),
        ('ल', "l"),
        ('व', "v"),
        ('श', "sh"),
        ('ष', "sh"),
        ('स', "s"),
        ('ह', "h"),
        ('ं', "n"),
        ('ा', "aa"),
        ('ि', "i"),
        ('ी', "ee"),
        ('ु', "u"),
        ('ू', "oo"),
        ('े', "e"),
        ('ै', "ai"),
        ('ो', "o"),
        ('ौ', "au"),
        ('्', ""),
    ];
    text.chars()
        .map(|ch| {
            map.iter()
                .find(|(source, _)| *source == ch)
                .map_or_else(|| ch.to_string(), |(_, value)| (*value).into())
        })
        .collect()
}
