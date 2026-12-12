use crate::aggregator::{
    BudgetUpdate, DailySeriesPoint, ModelBreakdownRow, ModelRateRow, StreamSummary, SummaryPeriod,
    SummaryResponse, UiSettings, UsageEventRow,
};
use crate::models::{NewUsageEvent, SourceStream};
use anyhow::Context;
use chrono::{DateTime, Datelike, Duration, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;

const MIGRATION_SQL: &str = include_str!("../../../migrations/0001_init.sql");

fn period_prefix(period: SummaryPeriod, now: DateTime<Utc>) -> String {
    match period {
        SummaryPeriod::Day => format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day()),
        SummaryPeriod::Month => format!("{:04}-{:02}", now.year(), now.month()),
        SummaryPeriod::All => String::new(),
    }
}

#[derive(Clone)]
pub struct TrackerDb {
    pool: SqlitePool,
}

impl TrackerDb {
    pub async fn connect(db_path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("No se pudo crear directorio de BD: {}", parent.display()))?;
        }

        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await
            .context("Error al conectar con SQLite en modo WAL")?;

        sqlx::raw_sql(MIGRATION_SQL)
            .execute(&pool)
            .await
            .context("Error al ejecutar migración inicial SQLite")?;

        Ok(Self { pool })
    }

    pub async fn insert_event(&self, event: &NewUsageEvent) -> anyhow::Result<bool> {
        let res = sqlx::query(
            r#"
            INSERT OR IGNORE INTO usage_events (
                event_hash, timestamp_utc, source_stream, client_app,
                gateway, provider, model_name, input_tokens, output_tokens,
                cached_tokens, estimated_cost_usd, is_estimated, session_id
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(&event.event_hash)
        .bind(&event.timestamp_utc)
        .bind(event.source_stream.as_str())
        .bind(&event.client_app)
        .bind(&event.gateway)
        .bind(&event.provider)
        .bind(&event.model_name)
        .bind(event.input_tokens)
        .bind(event.output_tokens)
        .bind(event.cached_tokens)
        .bind(event.estimated_cost_usd)
        .bind(i64::from(event.is_estimated))
        .bind(&event.session_id)
        .execute(&self.pool)
        .await?;

        Ok(res.rows_affected() > 0)
    }

    pub async fn update_budget(&self, update: &BudgetUpdate) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO budgets (source_stream, monthly_limit_usd, monthly_token_limit, alert_threshold_pct)
            VALUES (?, ?, ?, ?)
            ON CONFLICT(source_stream) DO UPDATE SET
                monthly_limit_usd = excluded.monthly_limit_usd,
                monthly_token_limit = excluded.monthly_token_limit,
                alert_threshold_pct = excluded.alert_threshold_pct
            "#,
        )
        .bind(update.source_stream.as_str())
        .bind(update.monthly_limit_usd)
        .bind(update.monthly_token_limit)
        .bind(update.alert_threshold_pct)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_summary(&self, period: SummaryPeriod) -> anyhow::Result<SummaryResponse> {
        let now = Utc::now();
        let since_prefix = period_prefix(period, now);

        let rows = sqlx::query(
            r#"
            SELECT
                b.source_stream,
                b.monthly_limit_usd,
                b.monthly_token_limit,
                b.alert_threshold_pct,
                COUNT(u.id) AS total_requests,
                COALESCE(SUM(u.input_tokens), 0) AS input_tokens,
                COALESCE(SUM(u.output_tokens), 0) AS output_tokens,
                COALESCE(SUM(u.cached_tokens), 0) AS cached_tokens,
                COALESCE(SUM(u.estimated_cost_usd), 0.0) AS estimated_cost_usd,
                COALESCE(SUM(u.is_estimated), 0) AS estimated_events
            FROM budgets b
            LEFT JOIN usage_events u
                ON b.source_stream = u.source_stream
               AND (? = '' OR u.timestamp_utc LIKE ? || '%')
            GROUP BY b.source_stream
            "#,
        )
        .bind(&since_prefix)
        .bind(&since_prefix)
        .fetch_all(&self.pool)
        .await?;

        let mut streams = Vec::with_capacity(3);
        for row in rows {
            let stream_raw: String = row.get("source_stream");
            let stream = SourceStream::from_str(&stream_raw)?;
            let monthly_limit_usd: f64 = row.get("monthly_limit_usd");
            let alert_threshold_pct: i64 = row.get("alert_threshold_pct");
            let cost: f64 = row.get("estimated_cost_usd");
            let budget_used_pct = if monthly_limit_usd > 0.0 {
                (cost / monthly_limit_usd) * 100.0
            } else {
                0.0
            };

            streams.push(StreamSummary {
                source_stream: stream,
                label: stream.display_name().to_string(),
                total_requests: row.get("total_requests"),
                input_tokens: row.get("input_tokens"),
                output_tokens: row.get("output_tokens"),
                cached_tokens: row.get("cached_tokens"),
                estimated_cost_usd: cost,
                estimated_events: row.get("estimated_events"),
                monthly_limit_usd,
                monthly_token_limit: row.get("monthly_token_limit"),
                alert_threshold_pct,
                budget_used_pct,
                alert_triggered: budget_used_pct >= alert_threshold_pct as f64,
            });
        }

        streams.sort_by_key(|s| match s.source_stream {
            SourceStream::AntigravityGeminiPro => 0,
            SourceStream::BifrostOpencodeGemini => 1,
            SourceStream::BifrostOpencodeClaude => 2,
        });

        Ok(SummaryResponse {
            period,
            generated_at_utc: now.to_rfc3339(),
            streams,
        })
    }

    pub async fn get_model_breakdown(
        &self,
        period: SummaryPeriod,
    ) -> anyhow::Result<Vec<ModelBreakdownRow>> {
        let now = Utc::now();
        let since_prefix = period_prefix(period, now);

        let rows = sqlx::query(
            r#"
            SELECT
                source_stream,
                provider,
                model_name,
                COUNT(id) AS total_requests,
                COALESCE(SUM(input_tokens), 0) AS input_tokens,
                COALESCE(SUM(output_tokens), 0) AS output_tokens,
                COALESCE(SUM(cached_tokens), 0) AS cached_tokens,
                COALESCE(SUM(estimated_cost_usd), 0.0) AS estimated_cost_usd
            FROM usage_events
            WHERE (? = '' OR timestamp_utc LIKE ? || '%')
            GROUP BY source_stream, provider, model_name
            ORDER BY estimated_cost_usd DESC, (input_tokens + output_tokens) DESC
            "#,
        )
        .bind(&since_prefix)
        .bind(&since_prefix)
        .fetch_all(&self.pool)
        .await?;

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            let stream_raw: String = row.get("source_stream");
            list.push(ModelBreakdownRow {
                source_stream: SourceStream::from_str(&stream_raw)?,
                provider: row.get("provider"),
                model_name: row.get("model_name"),
                total_requests: row.get("total_requests"),
                input_tokens: row.get("input_tokens"),
                output_tokens: row.get("output_tokens"),
                cached_tokens: row.get("cached_tokens"),
                estimated_cost_usd: row.get("estimated_cost_usd"),
            });
        }
        Ok(list)
    }

    pub async fn get_daily_series(&self, days: i64) -> anyhow::Result<Vec<DailySeriesPoint>> {
        let cutoff = (Utc::now() - Duration::days(days.max(1)))
            .format("%Y-%m-%d")
            .to_string();

        let rows = sqlx::query(
            r#"
            SELECT
                substr(timestamp_utc, 1, 10) AS day,
                source_stream,
                COALESCE(SUM(input_tokens + output_tokens), 0) AS total_tokens,
                COALESCE(SUM(estimated_cost_usd), 0.0) AS cost_usd
            FROM usage_events
            WHERE substr(timestamp_utc, 1, 10) >= ?
            GROUP BY day, source_stream
            ORDER BY day ASC
            "#,
        )
        .bind(&cutoff)
        .fetch_all(&self.pool)
        .await?;

        let mut points = Vec::with_capacity(rows.len());
        for row in rows {
            let stream_raw: String = row.get("source_stream");
            points.push(DailySeriesPoint {
                day: row.get("day"),
                source_stream: SourceStream::from_str(&stream_raw)?,
                total_tokens: row.get("total_tokens"),
                cost_usd: row.get("cost_usd"),
            });
        }
        Ok(points)
    }

    pub async fn get_recent_events(
        &self,
        stream_filter: Option<SourceStream>,
        limit: i64,
    ) -> anyhow::Result<Vec<UsageEventRow>> {
        let filter_str = stream_filter.map(|s| s.as_str().to_string()).unwrap_or_default();
        let rows = sqlx::query(
            r#"
            SELECT
                id, timestamp_utc, source_stream, model_name,
                input_tokens, output_tokens, cached_tokens,
                estimated_cost_usd, is_estimated
            FROM usage_events
            WHERE (? = '' OR source_stream = ?)
            ORDER BY timestamp_utc DESC, id DESC
            LIMIT ?
            "#,
        )
        .bind(&filter_str)
        .bind(&filter_str)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;

        let mut list = Vec::with_capacity(rows.len());
        for row in rows {
            let stream_raw: String = row.get("source_stream");
            let est: i64 = row.get("is_estimated");
            list.push(UsageEventRow {
                id: row.get("id"),
                timestamp_utc: row.get("timestamp_utc"),
                source_stream: SourceStream::from_str(&stream_raw)?,
                model_name: row.get("model_name"),
                input_tokens: row.get("input_tokens"),
                output_tokens: row.get("output_tokens"),
                cached_tokens: row.get("cached_tokens"),
                estimated_cost_usd: row.get("estimated_cost_usd"),
                is_estimated: est != 0,
            });
        }
        Ok(list)
    }

    pub async fn get_ui_settings(&self) -> anyhow::Result<UiSettings> {
        let row = sqlx::query(
            r#"
            SELECT theme, ui_scale, show_cached_tokens, chart_metric,
                   color_antigravity, color_bifrost_gemini, color_bifrost_claude
            FROM ui_settings WHERE id = 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        Ok(match row {
            Some(r) => {
                let scale: f64 = r.get("ui_scale");
                let cached: i64 = r.get("show_cached_tokens");
                UiSettings {
                    theme: r.get("theme"),
                    ui_scale: scale as f32,
                    show_cached_tokens: cached != 0,
                    chart_metric: r.get("chart_metric"),
                    color_antigravity: r.get("color_antigravity"),
                    color_bifrost_gemini: r.get("color_bifrost_gemini"),
                    color_bifrost_claude: r.get("color_bifrost_claude"),
                }
            }
            None => UiSettings::default(),
        })
    }

    pub async fn save_ui_settings(&self, settings: &UiSettings) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO ui_settings (
                id, theme, ui_scale, show_cached_tokens, chart_metric,
                color_antigravity, color_bifrost_gemini, color_bifrost_claude
            ) VALUES (1, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                theme = excluded.theme,
                ui_scale = excluded.ui_scale,
                show_cached_tokens = excluded.show_cached_tokens,
                chart_metric = excluded.chart_metric,
                color_antigravity = excluded.color_antigravity,
                color_bifrost_gemini = excluded.color_bifrost_gemini,
                color_bifrost_claude = excluded.color_bifrost_claude
            "#,
        )
        .bind(&settings.theme)
        .bind(f64::from(settings.ui_scale))
        .bind(i64::from(settings.show_cached_tokens))
        .bind(&settings.chart_metric)
        .bind(&settings.color_antigravity)
        .bind(&settings.color_bifrost_gemini)
        .bind(&settings.color_bifrost_claude)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_model_rates(&self) -> anyhow::Result<Vec<ModelRateRow>> {
        let rows = sqlx::query(
            "SELECT pattern, input_per_m, output_per_m, cached_per_m FROM model_rates ORDER BY pattern ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|r| ModelRateRow {
                pattern: r.get("pattern"),
                input_per_m: r.get("input_per_m"),
                output_per_m: r.get("output_per_m"),
                cached_per_m: r.get("cached_per_m"),
            })
            .collect())
    }

    pub async fn upsert_model_rate(&self, rate: &ModelRateRow) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            INSERT INTO model_rates (pattern, input_per_m, output_per_m, cached_per_m)
            VALUES (?, ?, ?, ?)
            ON CONFLICT(pattern) DO UPDATE SET
                input_per_m = excluded.input_per_m,
                output_per_m = excluded.output_per_m,
                cached_per_m = excluded.cached_per_m
            "#,
        )
        .bind(&rate.pattern)
        .bind(rate.input_per_m)
        .bind(rate.output_per_m)
        .bind(rate.cached_per_m)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::compute_event_hash;

    #[tokio::test]
    async fn streams_stay_strictly_segregated_and_idempotent() -> anyhow::Result<()> {
        let unique = format!(
            "tracker_test_{}.db",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        let db_path = std::env::temp_dir().join(unique);
        let db = TrackerDb::connect(&db_path).await?;

        let now = Utc::now().to_rfc3339();
        let ev_agy = NewUsageEvent {
            event_hash: compute_event_hash(&["agy", "1"]),
            timestamp_utc: now.clone(),
            source_stream: SourceStream::AntigravityGeminiPro,
            client_app: "antigravity".into(),
            gateway: "native".into(),
            provider: "google".into(),
            model_name: "gemini-2.5-pro".into(),
            input_tokens: 1000,
            output_tokens: 500,
            cached_tokens: 0,
            estimated_cost_usd: 0.006,
            is_estimated: false,
            session_id: Some("s1".into()),
        };

        let ev_bf_gem = NewUsageEvent {
            event_hash: compute_event_hash(&["bf-gem", "1"]),
            timestamp_utc: now.clone(),
            source_stream: SourceStream::BifrostOpencodeGemini,
            client_app: "opencode".into(),
            gateway: "bifrost".into(),
            provider: "google".into(),
            model_name: "gemini-2.5-pro".into(),
            input_tokens: 2000,
            output_tokens: 300,
            cached_tokens: 0,
            estimated_cost_usd: 0.005,
            is_estimated: false,
            session_id: Some("s2".into()),
        };

        let ev_bf_cld = NewUsageEvent {
            event_hash: compute_event_hash(&["bf-cld", "1"]),
            timestamp_utc: now,
            source_stream: SourceStream::BifrostOpencodeClaude,
            client_app: "opencode".into(),
            gateway: "bifrost".into(),
            provider: "anthropic".into(),
            model_name: "claude-sonnet-4-5".into(),
            input_tokens: 4000,
            output_tokens: 800,
            cached_tokens: 0,
            estimated_cost_usd: 0.024,
            is_estimated: false,
            session_id: Some("s3".into()),
        };

        assert!(db.insert_event(&ev_agy).await?);
        assert!(!db.insert_event(&ev_agy).await?);
        assert!(db.insert_event(&ev_bf_gem).await?);
        assert!(db.insert_event(&ev_bf_cld).await?);

        let summary = db.get_summary(SummaryPeriod::Month).await?;
        assert_eq!(summary.streams.len(), 3);
        assert_eq!(summary.streams[0].input_tokens, 1000);
        assert_eq!(summary.streams[1].input_tokens, 2000);
        assert_eq!(summary.streams[2].input_tokens, 4000);

        let series = db.get_daily_series(7).await?;
        assert_eq!(series.len(), 3);

        let breakdown = db.get_model_breakdown(SummaryPeriod::Month).await?;
        assert_eq!(breakdown.len(), 3);

        let mut custom_ui = db.get_ui_settings().await?;
        custom_ui.theme = "light".into();
        custom_ui.color_antigravity = "#FF0000".into();
        db.save_ui_settings(&custom_ui).await?;
        let loaded_ui = db.get_ui_settings().await?;
        assert_eq!(loaded_ui.theme, "light");
        assert_eq!(loaded_ui.color_antigravity, "#FF0000");

        let _ = tokio::fs::remove_file(&db_path).await;
        Ok(())
    }
}
