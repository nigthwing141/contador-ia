use clap::{Parser, Subcommand, ValueEnum};
use comfy_table::{presets::UTF8_FULL, Table};
use std::path::PathBuf;
use tracker_collectors::{default_brain_dir, sync_antigravity_dir};
use tracker_core::aggregator::SummaryPeriod;
use tracker_core::{BudgetUpdate, SourceStream, TrackerDb};

#[derive(Parser)]
#[command(
    name = "cuota-local",
    version,
    about = "CLI nativa del Contador Unificado de Consumo IA (acceso directo a SQLite WAL)"
)]
struct Cli {
    #[arg(long)]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum PeriodArg {
    Day,
    Month,
    All,
}

#[derive(Clone, Copy, ValueEnum)]
enum StreamArg {
    AntigravityGeminiPro,
    BifrostOpencodeGemini,
    BifrostOpencodeClaude,
}

impl From<StreamArg> for SourceStream {
    fn from(arg: StreamArg) -> Self {
        match arg {
            StreamArg::AntigravityGeminiPro => Self::AntigravityGeminiPro,
            StreamArg::BifrostOpencodeGemini => Self::BifrostOpencodeGemini,
            StreamArg::BifrostOpencodeClaude => Self::BifrostOpencodeClaude,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Muestra el consumo segregado de Antigravity, Bifrost-Gemini y Bifrost-Claude.
    Status {
        #[arg(long, value_enum, default_value_t = PeriodArg::Month)]
        period: PeriodArg,
    },
    /// Sincroniza directamente las sesiones locales de Antigravity en SQLite.
    Sync,
    /// Configura el límite mensual (USD) y porcentaje de alerta para un flujo.
    Budget {
        #[arg(value_enum)]
        stream: StreamArg,
        #[arg(long)]
        limit_usd: f64,
        #[arg(long, default_value_t = 80)]
        alert_pct: i64,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let cli = Cli::parse();
    let db_path = cli
        .db
        .or_else(|| std::env::var("TRACKER_DB_PATH").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("data/usage.db"));

    let db = TrackerDb::connect(&db_path).await?;

    match cli.command {
        Commands::Status { period } => {
            let p = match period {
                PeriodArg::Day => SummaryPeriod::Day,
                PeriodArg::Month => SummaryPeriod::Month,
                PeriodArg::All => SummaryPeriod::All,
            };
            let summary = db.get_summary(p).await?;

            let mut table = Table::new();
            table.load_preset(UTF8_FULL);
            table.set_header([
                "Flujo",
                "Solicitudes",
                "Input",
                "Output",
                "Caché",
                "Costo (USD)",
                "Cuota",
            ]);

            for s in summary.streams {
                let alert = if s.alert_triggered { " !" } else { "" };
                table.add_row([
                    s.label,
                    s.total_requests.to_string(),
                    s.input_tokens.to_string(),
                    s.output_tokens.to_string(),
                    s.cached_tokens.to_string(),
                    format!("${:.4}", s.estimated_cost_usd),
                    format!("{:.1}% / ${:.2}{alert}", s.budget_used_pct, s.monthly_limit_usd),
                ]);
            }
            println!("{table}");
        }
        Commands::Sync => {
            let Some(dir) = default_brain_dir() else {
                println!("No se encontró directorio local de Antigravity.");
                return Ok(());
            };
            let report = sync_antigravity_dir(&db, &dir).await?;
            println!(
                "Sincronización Antigravity completada: {} archivos revisados, {} eventos nuevos.",
                report.files_scanned, report.events_inserted
            );
        }
        Commands::Budget {
            stream,
            limit_usd,
            alert_pct,
        } => {
            let update = BudgetUpdate {
                source_stream: stream.into(),
                monthly_limit_usd: limit_usd,
                monthly_token_limit: None,
                alert_threshold_pct: alert_pct,
            };
            db.update_budget(&update).await?;
            println!("Presupuesto actualizado directamente en SQLite.");
        }
    }

    Ok(())
}
