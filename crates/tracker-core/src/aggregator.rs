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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailySeriesPoint {
    pub day: String,
    pub source_stream: SourceStream,
    pub total_tokens: i64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageEventRow {
    pub id: i64,
    pub timestamp_utc: String,
    pub source_stream: SourceStream,
    pub model_name: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cached_tokens: i64,
    pub estimated_cost_usd: f64,
    pub is_estimated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiSettings {
    pub theme: String,
    pub ui_scale: f32,
    pub show_cached_tokens: bool,
    pub chart_metric: String,
    pub color_antigravity: String,
    pub color_bifrost_gemini: String,
    pub color_bifrost_claude: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            ui_scale: 1.05,
            show_cached_tokens: true,
            chart_metric: "tokens".to_string(),
            color_antigravity: "#38BDF8".to_string(),
            color_bifrost_gemini: "#34D399".to_string(),
            color_bifrost_claude: "#F59E0B".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRateRow {
    pub pattern: String,
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub cached_per_m: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelBreakdownRow {
    pub source_stream: SourceStream,
    pub provider: String,
    pub model_name: String,
    pub total_requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cached_tokens: i64,
    pub estimated_cost_usd: f64,
}
