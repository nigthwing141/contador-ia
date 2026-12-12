use crate::models::SourceStream;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryPeriod {
    Day,
    Month,
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamSummary {
    pub source_stream: SourceStream,
    pub label: String,
    pub total_requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cached_tokens: i64,
    pub estimated_cost_usd: f64,
    pub estimated_events: i64,
    pub monthly_limit_usd: f64,
    pub monthly_token_limit: Option<i64>,
    pub alert_threshold_pct: i64,
    pub budget_used_pct: f64,
    pub alert_triggered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryResponse {
    pub period: SummaryPeriod,
    pub generated_at_utc: String,
    pub streams: Vec<StreamSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetUpdate {
    pub source_stream: SourceStream,
    pub monthly_limit_usd: f64,
    pub monthly_token_limit: Option<i64>,
    pub alert_threshold_pct: i64,
}
