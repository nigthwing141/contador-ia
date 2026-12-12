use crate::AppState;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tracker_collectors::{ingest_bifrost_payload, sync_antigravity_dir, BifrostWebhookPayload};
use tracker_core::aggregator::SummaryPeriod;
use tracker_core::BudgetUpdate;

const DASHBOARD_HTML: &str = include_str!("../../../dashboard/index.html");

#[derive(Debug, Deserialize)]
pub struct SummaryQuery {
    pub period: Option<String>,
}

struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": self.0.to_string() })),
        )
            .into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(err: E) -> Self {
        Self(err.into())
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(serve_dashboard))
        .route("/health", get(health))
        .route("/ingest/bifrost", post(ingest_bifrost))
        .route("/sync/antigravity", post(sync_antigravity))
        .route("/summary", get(get_summary))
        .route("/budgets", post(update_budget))
        .with_state(state)
}

async fn serve_dashboard() -> Html<&'static str> {
    Html(DASHBOARD_HTML)
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "service": "ai-quota-tracker" }))
}

async fn ingest_bifrost(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<BifrostWebhookPayload>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let header_stream = headers
        .get("x-tracker-stream")
        .and_then(|v| v.to_str().ok());

    let inserted = ingest_bifrost_payload(&state.db, header_stream, payload).await?;
    Ok(Json(json!({ "inserted": inserted })))
}

async fn sync_antigravity(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Some(dir) = &state.brain_dir else {
        return Ok(Json(json!({ "files_scanned": 0, "events_inserted": 0 })));
    };
    let report = sync_antigravity_dir(&state.db, dir).await?;
    Ok(Json(json!({
        "files_scanned": report.files_scanned,
        "events_inserted": report.events_inserted,
    })))
}

async fn get_summary(
    State(state): State<AppState>,
    Query(query): Query<SummaryQuery>,
) -> Result<Json<tracker_core::SummaryResponse>, ApiError> {
    let period = match query.period.as_deref() {
        Some("day") => SummaryPeriod::Day,
        Some("all") => SummaryPeriod::All,
        _ => SummaryPeriod::Month,
    };
    let summary = state.db.get_summary(period).await?;
    Ok(Json(summary))
}

async fn update_budget(
    State(state): State<AppState>,
    Json(update): Json<BudgetUpdate>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state.db.update_budget(&update).await?;
    Ok(Json(json!({ "updated": true })))
}
