use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::str::FromStr;
use tracing::{info, warn};
use tracker_core::models::compute_event_hash;
use tracker_core::{estimate_cost_usd, NewUsageEvent, SourceStream, TrackerDb};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BifrostWebhookPayload {
    pub request_id: Option<String>,
    pub timestamp: Option<String>,
    pub provider: Option<String>,
    pub model: String,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cached_tokens: i64,
    pub cost_usd: Option<f64>,
    pub session_id: Option<String>,
    pub source_stream: Option<String>,
}

fn resolve_bifrost_stream(
    header_stream: Option<&str>,
    payload: &BifrostWebhookPayload,
) -> anyhow::Result<(SourceStream, &'static str)> {
    if let Some(raw) = header_stream.or(payload.source_stream.as_deref()) {
        let parsed = SourceStream::from_str(raw)?;
        let provider = match parsed {
            SourceStream::BifrostOpencodeClaude => "anthropic",
            SourceStream::BifrostOpencodeGemini => "google",
            SourceStream::AntigravityGeminiPro => {
                anyhow::bail!("Bifrost no puede escribir en el flujo nativo de Antigravity")
            }
        };
        return Ok((parsed, provider));
    }

    let provider_hint = payload.provider.as_deref().unwrap_or("").to_ascii_lowercase();
    let model_hint = payload.model.to_ascii_lowercase();

    if provider_hint.contains("anthropic") || model_hint.contains("claude") {
        Ok((SourceStream::BifrostOpencodeClaude, "anthropic"))
    } else if provider_hint.contains("google") || model_hint.contains("gemini") {
        Ok((SourceStream::BifrostOpencodeGemini, "google"))
    } else {
        anyhow::bail!(
            "No se pudo clasificar el proveedor/modelo de Bifrost ({}) en Gemini o Claude",
            payload.model
        )
    }
}

pub async fn ingest_bifrost_payload(
    db: &TrackerDb,
    header_stream: Option<&str>,
    payload: BifrostWebhookPayload,
) -> anyhow::Result<bool> {
    let (stream, provider) = resolve_bifrost_stream(header_stream, &payload)?;
    let timestamp = payload
        .timestamp
        .unwrap_or_else(|| Utc::now().to_rfc3339());

    let req_key = payload
        .request_id
        .as_deref()
        .unwrap_or(&timestamp);
    let in_str = payload.input_tokens.to_string();
    let out_str = payload.output_tokens.to_string();
    let event_hash = compute_event_hash(&[
        stream.as_str(),
        req_key,
        &payload.model,
        &in_str,
        &out_str,
    ]);

    let cost = payload.cost_usd.unwrap_or_else(|| {
        estimate_cost_usd(
            &payload.model,
            payload.input_tokens,
            payload.output_tokens,
            payload.cached_tokens,
        )
    });

    let event = NewUsageEvent {
        event_hash,
        timestamp_utc: timestamp,
        source_stream: stream,
        client_app: "opencode".to_string(),
        gateway: "bifrost".to_string(),
        provider: provider.to_string(),
        model_name: payload.model,
        input_tokens: payload.input_tokens,
        output_tokens: payload.output_tokens,
        cached_tokens: payload.cached_tokens,
        estimated_cost_usd: cost,
        is_estimated: payload.cost_usd.is_none(),
        session_id: payload.session_id,
    };

    db.insert_event(&event).await
}

async fn handle_bifrost_webhook(
    State(db): State<TrackerDb>,
    headers: HeaderMap,
    Json(payload): Json<BifrostWebhookPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let header_stream = headers
        .get("x-tracker-stream")
        .and_then(|v| v.to_str().ok());
    let inserted = ingest_bifrost_payload(&db, header_stream, payload)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(serde_json::json!({ "inserted": inserted })))
}

/// Receptor local ligero en 127.0.0.1 para recibir webhooks JSON de Bifrost (sin interfaz web).
pub fn spawn_bifrost_listener(db: TrackerDb, bind_addr: SocketAddr) {
    tokio::spawn(async move {
        if !bind_addr.ip().is_loopback() {
            warn!("Receptor Bifrost rechazado: {bind_addr} no es localhost");
            return;
        }
        let app = Router::new()
            .route("/ingest/bifrost", post(handle_bifrost_webhook))
            .with_state(db);
        match tokio::net::TcpListener::bind(bind_addr).await {
            Ok(listener) => {
                info!("Receptor webhook Bifrost activo en http://{bind_addr}/ingest/bifrost");
                if let Err(err) = axum::serve(listener, app).await {
                    warn!("Receptor Bifrost detenido: {err}");
                }
            }
            Err(err) => warn!("No se pudo abrir puerto webhook {bind_addr}: {err}"),
        }
    });
}
