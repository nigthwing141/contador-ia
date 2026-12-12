use chrono::Utc;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use tracker_core::models::compute_event_hash;
use tracker_core::{estimate_cost_usd, NewUsageEvent, SourceStream, TrackerDb};

#[derive(Debug, Default, Clone, Copy)]
pub struct SyncReport {
    pub files_scanned: usize,
    pub events_inserted: usize,
}

/// Resuelve `~/.gemini/antigravity-cli/brain` de forma multiplataforma (Windows/Linux/macOS).
pub fn default_brain_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("ANTIGRAVITY_BRAIN_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".gemini").join("antigravity-cli").join("brain"))
}

fn estimate_tokens_from_chars(chars: usize) -> i64 {
    ((chars as f64) / 4.0).ceil() as i64
}

fn parse_transcript_line(
    conversation_id: &str,
    line_idx: usize,
    raw_line: &str,
) -> Option<NewUsageEvent> {
    let val: Value = serde_json::from_str(raw_line).ok()?;
    let role = val
        .get("role")
        .or_else(|| val.get("author"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    // Registramos cada turno de respuesta del asistente en Antigravity.
    if role != "model" && role != "assistant" {
        return None;
    }

    let usage = val.get("usageMetadata").or_else(|| val.get("usage"));
    let (input_tokens, output_tokens, cached_tokens, is_estimated) = if let Some(u) = usage {
        let inp = u
            .get("promptTokenCount")
            .or_else(|| u.get("input_tokens"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let out = u
            .get("candidatesTokenCount")
            .or_else(|| u.get("output_tokens"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let cached = u
            .get("cachedContentTokenCount")
            .or_else(|| u.get("cached_tokens"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        (inp, out, cached, false)
    } else {
        let text_len = raw_line.len();
        (0, estimate_tokens_from_chars(text_len), 0, true)
    };

    if input_tokens == 0 && output_tokens == 0 {
        return None;
    }

    let model_name = val
        .get("model")
        .and_then(|v| v.as_str())
        .unwrap_or("gemini-pro-antigravity")
        .to_string();
    let timestamp_utc = val
        .get("timestamp")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Utc::now().to_rfc3339());

    let idx_str = line_idx.to_string();
    let event_hash = compute_event_hash(&[
        SourceStream::AntigravityGeminiPro.as_str(),
        conversation_id,
        &idx_str,
        &timestamp_utc,
    ]);

    let estimated_cost_usd =
        estimate_cost_usd(&model_name, input_tokens, output_tokens, cached_tokens);

    Some(NewUsageEvent {
        event_hash,
        timestamp_utc,
        source_stream: SourceStream::AntigravityGeminiPro,
        client_app: "antigravity".to_string(),
        gateway: "native".to_string(),
        provider: "google".to_string(),
        model_name,
        input_tokens,
        output_tokens,
        cached_tokens,
        estimated_cost_usd,
        is_estimated,
        session_id: Some(conversation_id.to_string()),
    })
}

/// Escanea en modo solo lectura las sesiones de Antigravity e inserta turnos nuevos idempotentemente.
pub async fn sync_antigravity_dir(db: &TrackerDb, brain_dir: &Path) -> anyhow::Result<SyncReport> {
    let mut report = SyncReport::default();
    if !brain_dir.exists() {
        debug!("Directorio de Antigravity no encontrado: {}", brain_dir.display());
        return Ok(report);
    }

    let mut entries = tokio::fs::read_dir(brain_dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let conv_id = entry.file_name().to_string_lossy().to_string();
        let transcript = path.join(".system_generated").join("logs").join("transcript.jsonl");
        if !transcript.exists() {
            continue;
        }

        report.files_scanned += 1;
        let file = match File::open(&transcript) {
            Ok(f) => f,
            Err(err) => {
                warn!("No se pudo abrir {} en solo lectura: {err}", transcript.display());
                continue;
            }
        };

        let reader = BufReader::new(file);
        for (idx, line_res) in reader.lines().enumerate() {
            let Ok(line) = line_res else { continue };
            if line.trim().is_empty() {
                continue;
            }
            if let Some(event) = parse_transcript_line(&conv_id, idx, &line) {
                if db.insert_event(&event).await? {
                    report.events_inserted += 1;
                }
            }
        }
    }

    Ok(report)
}

/// Observa cambios nativos del sistema de archivos (IOCP en Windows, epoll/inotify en Linux, kqueue en macOS).
pub fn spawn_antigravity_watcher(db: TrackerDb, brain_dir: PathBuf) {
    tokio::spawn(async move {
        if !brain_dir.exists() {
            debug!("Watcher omitido; no existe {}", brain_dir.display());
            return;
        }

        let (tx, mut rx) = mpsc::channel::<()>(16);
        let watcher_res = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if res.is_ok() {
                    let _ = tx.try_send(());
                }
            },
            notify::Config::default(),
        );

        let Ok(mut watcher) = watcher_res else {
            warn!("No se pudo iniciar watcher de Antigravity");
            return;
        };

        if let Err(err) = watcher.watch(&brain_dir, RecursiveMode::Recursive) {
            warn!("Error observando {}: {err}", brain_dir.display());
            return;
        }

        while rx.recv().await.is_some() {
            // Pequeño debounce para agrupar escrituras seguidas de disco.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            while rx.try_recv().is_ok() {}
            if let Err(err) = sync_antigravity_dir(&db, &brain_dir).await {
                warn!("Error sincronizando Antigravity: {err}");
            }
        }
    });
}
