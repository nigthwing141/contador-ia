use clap::{Parser, Subcommand, ValueEnum};
use comfy_table::{presets::UTF8_FULL, Table};
use serde_json::Value;
use tracker_core::{BudgetUpdate, SourceStream, SummaryResponse};

#[derive(Parser)]
#[command(
    name = "cuota-local",
    version,
    about = "CLI del Contador Unificado de Consumo IA (Antigravity vs. OpenCode + Bifrost)"
)]
struct Cli {
    #[arg(long, default_value = "http://127.0.0.1:8090")]
    url: String,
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
    /// Fuerza una sincronización incremental de las sesiones locales de Antigravity.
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
    let cli = Cli::parse();
    let client = reqwest::Client::new();
    let base = cli.url.trim_end_matches('/');

    match cli.command {
        Commands::Status { period } => {
            let p = match period {
                PeriodArg::Day => "day",
                PeriodArg::Month => "month",
                PeriodArg::All => "all",
            };
            let summary: SummaryResponse = client
                .get(format!("{base}/summary?period={p}"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;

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
            let res: Value = client
                .post(format!("{base}/sync/antigravity"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            println!("Sincronización Antigravity completada: {res}");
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
            client
                .post(format!("{base}/budgets"))
                .json(&update)
                .send()
                .await?
                .error_for_status()?;
            println!("Presupuesto actualizado correctamente.");
        }
    }

    Ok(())
}
