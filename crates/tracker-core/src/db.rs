use crate::aggregator::{BudgetUpdate, StreamSummary, SummaryPeriod, SummaryResponse};
use crate::models::{NewUsageEvent, SourceStream};
use anyhow::Context;
use chrono::{Datelike, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;

const MIGRATION_SQL: &str = include_str!("../../../migrations/0001_init.sql");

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
        let since_prefix = match period {
            SummaryPeriod::Day => format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day()),
            SummaryPeriod::Month => format!("{:04}-{:02}", now.year(), now.month()),
            SummaryPeriod::All => String::new(),
        };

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

        // Orden determinista: Antigravity primero, luego Bifrost Gemini y Bifrost Claude.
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
        assert!(!db.insert_event(&ev_agy).await?); // Duplicado rechazado idempotentemente
        assert!(db.insert_event(&ev_bf_gem).await?);
        assert!(db.insert_event(&ev_bf_cld).await?);

        let summary = db.get_summary(SummaryPeriod::Month).await?;
        assert_eq!(summary.streams.len(), 3);
        assert_eq!(summary.streams[0].input_tokens, 1000);
        assert_eq!(summary.streams[1].input_tokens, 2000);
        assert_eq!(summary.streams[2].input_tokens, 4000);

        let _ = tokio::fs::remove_file(&db_path).await;
        Ok(())
    }
}
