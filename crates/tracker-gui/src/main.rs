use clap::Parser;
use eframe::egui;
use egui::{Color32, RichText, Stroke, Visuals};
use egui_plot::{Bar, BarChart, Legend, Line, Plot, PlotPoints};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tracing::warn;
use tracing_subscriber::EnvFilter;
use tracker_collectors::{
    default_brain_dir, spawn_antigravity_watcher, spawn_bifrost_listener, sync_antigravity_dir,
};
use tracker_core::aggregator::SummaryPeriod;
use tracker_core::{
    BudgetUpdate, DailySeriesPoint, ModelBreakdownRow, ModelRateRow, SourceStream, StreamSummary,
    SummaryResponse, TrackerDb, UiSettings, UsageEventRow,
};

#[derive(Parser)]
#[command(
    name = "contador-ia",
    version,
    about = "Aplicación nativa de escritorio para conteo y gráficas de consumo IA (spark 343)"
)]
struct Args {
    /// Ejecuta solo el receptor Bifrost + sincronizador Antigravity sin abrir ventana gráfica.
    #[arg(long)]
    headless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Settings,
    Events,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventManagerFilter {
    All,
    Antigravity,
    OpenCodeBifrost,
}

#[derive(Debug, Clone)]
struct BudgetDraft {
    limit_usd: String,
    alert_pct: String,
}

#[derive(Debug, Clone)]
struct EnvDraft {
    bifrost_gemini_key: String,
    bifrost_claude_key: String,
    antigravity_brain_dir: String,
    bind_addr: String,
    db_path: String,
    show_secrets: bool,
}

struct ContadorApp {
    rt: Runtime,
    db: TrackerDb,
    brain_dir: Option<PathBuf>,
    env_path: PathBuf,
    active_tab: Tab,
    period: SummaryPeriod,
    settings: UiSettings,
    summary: Option<SummaryResponse>,
    breakdown: Vec<ModelBreakdownRow>,
    daily_series: Vec<DailySeriesPoint>,
    recent_events: Vec<UsageEventRow>,
    event_filter: EventManagerFilter,
    model_filter: String,
    budgets: BTreeMap<usize, BudgetDraft>,
    rates: Vec<ModelRateRow>,
    env_draft: EnvDraft,
    status_msg: String,
    last_refresh: Instant,
}

fn parse_hex_color(hex: &str, fallback: Color32) -> Color32 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    fallback
}

fn color_to_hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn format_num(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        out.push('-');
    }
    out.chars().rev().collect()
}

fn load_env_draft(env_path: &Path) -> EnvDraft {
    let mut draft = EnvDraft {
        bifrost_gemini_key: std::env::var("BIFROST_GEMINI_API_KEY").unwrap_or_default(),
        bifrost_claude_key: std::env::var("BIFROST_CLAUDE_API_KEY").unwrap_or_default(),
        antigravity_brain_dir: std::env::var("ANTIGRAVITY_BRAIN_DIR").unwrap_or_default(),
        bind_addr: std::env::var("TRACKER_BIND_ADDR")
            .unwrap_or_else(|_| "127.0.0.1:8090".to_string()),
        db_path: std::env::var("TRACKER_DB_PATH")
            .unwrap_or_else(|_| "data/usage.db".to_string()),
        show_secrets: false,
    };

    if let Ok(content) = std::fs::read_to_string(env_path) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                match k.trim() {
                    "BIFROST_GEMINI_API_KEY" => draft.bifrost_gemini_key = v.trim().to_string(),
                    "BIFROST_CLAUDE_API_KEY" => draft.bifrost_claude_key = v.trim().to_string(),
                    "ANTIGRAVITY_BRAIN_DIR" => draft.antigravity_brain_dir = v.trim().to_string(),
                    "TRACKER_BIND_ADDR" => draft.bind_addr = v.trim().to_string(),
                    "TRACKER_DB_PATH" => draft.db_path = v.trim().to_string(),
                    _ => {}
                }
            }
        }
    }
    draft
}

impl ContadorApp {
    fn new(rt: Runtime, db: TrackerDb, brain_dir: Option<PathBuf>, env_path: PathBuf) -> Self {
        let settings = rt.block_on(db.get_ui_settings()).unwrap_or_default();
        let rates = rt.block_on(db.get_model_rates()).unwrap_or_default();
        let env_draft = load_env_draft(&env_path);

        let mut app = Self {
            rt,
            db,
            brain_dir,
            env_path,
            active_tab: Tab::Dashboard,
            period: SummaryPeriod::Month,
            settings,
            summary: None,
            breakdown: Vec::new(),
            daily_series: Vec::new(),
            recent_events: Vec::new(),
            event_filter: EventManagerFilter::All,
            model_filter: String::new(),
            budgets: BTreeMap::new(),
            rates,
            env_draft,
            status_msg: "Listo — escucha Bifrost local en 127.0.0.1".to_string(),
            last_refresh: Instant::now() - Duration::from_secs(10),
        };
        app.reload_data();
        app
    }

    fn stream_color(&self, stream: SourceStream) -> Color32 {
        match stream {
            SourceStream::AntigravityGeminiPro => {
                parse_hex_color(&self.settings.color_antigravity, Color32::from_rgb(56, 189, 248))
            }
            SourceStream::BifrostOpencodeGemini => parse_hex_color(
                &self.settings.color_bifrost_gemini,
                Color32::from_rgb(52, 211, 153),
            ),
            SourceStream::BifrostOpencodeClaude => parse_hex_color(
                &self.settings.color_bifrost_claude,
                Color32::from_rgb(245, 158, 11),
            ),
        }
    }

    fn reload_data(&mut self) {
        if let Ok(summary) = self.rt.block_on(self.db.get_summary(self.period)) {
            for (idx, s) in summary.streams.iter().enumerate() {
                self.budgets.entry(idx).or_insert_with(|| BudgetDraft {
                    limit_usd: format!("{:.2}", s.monthly_limit_usd),
                    alert_pct: s.alert_threshold_pct.to_string(),
                });
            }
            self.summary = Some(summary);
        }
        if let Ok(breakdown) = self.rt.block_on(self.db.get_model_breakdown(self.period)) {
            self.breakdown = breakdown;
        }
        if let Ok(series) = self.rt.block_on(self.db.get_daily_series(14)) {
            self.daily_series = series;
        }
        let db_stream_filter = match self.event_filter {
            EventManagerFilter::Antigravity => Some(SourceStream::AntigravityGeminiPro),
            _ => None,
        };
        if let Ok(events) = self
            .rt
            .block_on(self.db.get_recent_events(db_stream_filter, 200))
        {
            self.recent_events = events;
        }
        self.last_refresh = Instant::now();
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_pixels_per_point(self.settings.ui_scale.clamp(0.85, 1.5));
        let visuals = match self.settings.theme.as_str() {
            "light" => Visuals::light(),
            "high_contrast" => {
                let mut v = Visuals::dark();
                v.panel_fill = Color32::BLACK;
                v.window_fill = Color32::BLACK;
                v.widgets.noninteractive.bg_stroke = Stroke::new(1.5, Color32::WHITE);
                v
            }
            _ => Visuals::dark(),
        };
        ctx.set_visuals(visuals);
    }

    fn render_manager_card(
        &self,
        ui: &mut egui::Ui,
        id_salt: &str,
        title: &str,
        subtitle: &str,
        accent: Color32,
        requests: i64,
        input_tokens: i64,
        output_tokens: i64,
        cached_tokens: i64,
        cost_usd: f64,
        limit_usd: f64,
        alert_triggered: bool,
        models: &[&ModelBreakdownRow],
    ) {
        let pct = if limit_usd > 0.0 {
            (cost_usd / limit_usd) * 100.0
        } else {
            0.0
        };

        ui.group(|ui| {
            ui.set_min_height(245.0);
            ui.horizontal(|ui| {
                ui.colored_label(accent, "●");
                ui.label(RichText::new(title).strong().size(16.0));
            });
            if alert_triggered {
                ui.colored_label(
                    Color32::from_rgb(245, 158, 11),
                    format!("⚠ ALERTA CUOTA ({pct:.1}%)"),
                );
            } else {
                ui.small(subtitle);
            }
            ui.separator();

            egui::Grid::new(format!("mgr_grid_{id_salt}"))
                .num_columns(2)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Solicitudes:");
                    ui.strong(format_num(requests));
                    ui.end_row();

                    ui.label("Entrada:");
                    ui.strong(format_num(input_tokens));
                    ui.end_row();

                    ui.label("Salida:");
                    ui.strong(format_num(output_tokens));
                    ui.end_row();

                    if self.settings.show_cached_tokens {
                        ui.label("Caché:");
                        ui.strong(format_num(cached_tokens));
                        ui.end_row();
                    }

                    ui.label("Costo total:");
                    ui.strong(format!("${cost_usd:.4} USD"));
                    ui.end_row();
                });

            ui.add_space(6.0);
            let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
            ui.add(
                egui::ProgressBar::new(frac)
                    .fill(accent)
                    .text(format!("{pct:.1}% de ${limit_usd:.2} USD")),
            );

            ui.add_space(8.0);
            ui.separator();
            ui.label(RichText::new("Modelos utilizados:").strong().size(13.0));
            if models.is_empty() {
                ui.small("Sin actividad registrada en este período.");
            } else {
                egui::Grid::new(format!("models_grid_{id_salt}"))
                    .num_columns(4)
                    .spacing([10.0, 3.0])
                    .show(ui, |ui| {
                        ui.small(RichText::new("Modelo IA").strong());
                        ui.small(RichText::new("Req").strong());
                        ui.small(RichText::new("Tokens").strong());
                        ui.small(RichText::new("Costo").strong());
                        ui.end_row();

                        for m in models {
                            let m_color = self.stream_color(m.source_stream);
                            ui.horizontal(|ui| {
                                ui.colored_label(m_color, "■");
                                ui.small(format!("{} / {}", m.provider, m.model_name));
                            });
                            ui.small(format_num(m.total_requests));
                            ui.small(format_num(m.input_tokens + m.output_tokens));
                            ui.small(format!("${:.4}", m.estimated_cost_usd));
                            ui.end_row();
                        }
                    });
            }
        });
    }

    fn render_dashboard(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Período:").strong());
            for (label, p) in [
                ("Hoy", SummaryPeriod::Day),
                ("Mes actual", SummaryPeriod::Month),
                ("Histórico", SummaryPeriod::All),
            ] {
                if ui.selectable_label(self.period == p, label).clicked() {
                    self.period = p;
                    self.reload_data();
                }
            }

            ui.separator();
            ui.label(RichText::new("Gráfica:").strong());
            if ui
                .selectable_label(self.settings.chart_metric == "tokens", "Tokens")
                .clicked()
            {
                self.settings.chart_metric = "tokens".to_string();
                let _ = self.rt.block_on(self.db.save_ui_settings(&self.settings));
            }
            if ui
                .selectable_label(self.settings.chart_metric == "cost", "Costo (USD)")
                .clicked()
            {
                self.settings.chart_metric = "cost".to_string();
                let _ = self.rt.block_on(self.db.save_ui_settings(&self.settings));
            }

            ui.separator();
            if ui.button("🔄 Sincronizar Antigravity").clicked() {
                if let Some(dir) = self.brain_dir.clone() {
                    match self.rt.block_on(sync_antigravity_dir(&self.db, &dir)) {
                        Ok(rep) => {
                            self.status_msg = format!(
                                "Antigravity sincronizado: {} archivos, {} eventos nuevos.",
                                rep.files_scanned, rep.events_inserted
                            );
                            self.reload_data();
                        }
                        Err(e) => self.status_msg = format!("Error al sincronizar: {e}"),
                    }
                } else {
                    self.status_msg = "No se encontró carpeta local de Antigravity.".to_string();
                }
            }
        });

        ui.add_space(10.0);

        if let Some(summary) = &self.summary {
            let agy = summary
                .streams
                .iter()
                .find(|s| s.source_stream == SourceStream::AntigravityGeminiPro);
            let oc_streams: Vec<&StreamSummary> = summary
                .streams
                .iter()
                .filter(|s| s.source_stream != SourceStream::AntigravityGeminiPro)
                .collect();

            let agy_models: Vec<&ModelBreakdownRow> = self
                .breakdown
                .iter()
                .filter(|m| m.source_stream == SourceStream::AntigravityGeminiPro)
                .collect();
            let oc_models: Vec<&ModelBreakdownRow> = self
                .breakdown
                .iter()
                .filter(|m| m.source_stream != SourceStream::AntigravityGeminiPro)
                .collect();

            ui.columns(2, |cols| {
                // Gestor 1: Antigravity
                if let Some(s) = agy {
                    self.render_manager_card(
                        &mut cols[0],
                        "antigravity",
                        "Antigravity",
                        "Sesiones locales (Gemini Pro)",
                        self.stream_color(SourceStream::AntigravityGeminiPro),
                        s.total_requests,
                        s.input_tokens,
                        s.output_tokens,
                        s.cached_tokens,
                        s.estimated_cost_usd,
                        s.monthly_limit_usd,
                        s.alert_triggered,
                        &agy_models,
                    );
                }

                // Gestor 2: OpenCode + Bifrost (unificado por gestor, diferenciado por modelo)
                let oc_req: i64 = oc_streams.iter().map(|s| s.total_requests).sum();
                let oc_in: i64 = oc_streams.iter().map(|s| s.input_tokens).sum();
                let oc_out: i64 = oc_streams.iter().map(|s| s.output_tokens).sum();
                let oc_cached: i64 = oc_streams.iter().map(|s| s.cached_tokens).sum();
                let oc_cost: f64 = oc_streams.iter().map(|s| s.estimated_cost_usd).sum();
                let oc_limit: f64 = oc_streams.iter().map(|s| s.monthly_limit_usd).sum();
                let oc_alert = oc_streams.iter().any(|s| s.alert_triggered);

                self.render_manager_card(
                    &mut cols[1],
                    "opencode_bifrost",
                    "OpenCode + Bifrost",
                    "Gestor unificado (diferenciado por modelo IA)",
                    self.stream_color(SourceStream::BifrostOpencodeGemini),
                    oc_req,
                    oc_in,
                    oc_out,
                    oc_cached,
                    oc_cost,
                    oc_limit,
                    oc_alert,
                    &oc_models,
                );
            });

            ui.add_space(12.0);
            let show_cost = self.settings.chart_metric == "cost";

            ui.columns(2, |cols| {
                // Gráfica 1: Comparativa por modelo y gestor
                cols[0].group(|ui| {
                    ui.label(
                        RichText::new(if show_cost {
                            "Consumo por Modelo de IA (Costo USD)"
                        } else {
                            "Consumo por Modelo de IA (Tokens Totales)"
                        })
                        .strong(),
                    );

                    let mut labels: Vec<String> = Vec::new();
                    let mut bars = Vec::new();

                    if self.breakdown.is_empty() {
                        labels.push("Antigravity".to_string());
                        labels.push("OpenCode + Bifrost".to_string());
                        bars.push(
                            Bar::new(1.0, 0.0)
                                .width(0.5)
                                .name("Antigravity")
                                .fill(self.stream_color(SourceStream::AntigravityGeminiPro)),
                        );
                        bars.push(
                            Bar::new(2.0, 0.0)
                                .width(0.5)
                                .name("OpenCode + Bifrost")
                                .fill(self.stream_color(SourceStream::BifrostOpencodeGemini)),
                        );
                    } else {
                        for (idx, m) in self.breakdown.iter().enumerate() {
                            let val = if show_cost {
                                m.estimated_cost_usd
                            } else {
                                (m.input_tokens + m.output_tokens) as f64
                            };
                            let prefix = if m.source_stream == SourceStream::AntigravityGeminiPro {
                                "AGY"
                            } else {
                                "OC"
                            };
                            let label = format!("{prefix}: {}", m.model_name);
                            labels.push(label.clone());
                            bars.push(
                                Bar::new((idx + 1) as f64, val)
                                    .width(0.55)
                                    .name(label)
                                    .fill(self.stream_color(m.source_stream)),
                            );
                        }
                    }

                    let chart = BarChart::new("Modelos", bars);
                    Plot::new("plot_bars")
                        .height(250.0)
                        .legend(Legend::default())
                        .x_axis_formatter(move |mark, _| {
                            let idx = mark.value.round() as isize - 1;
                            if idx >= 0 {
                                labels.get(idx as usize).cloned().unwrap_or_default()
                            } else {
                                String::new()
                            }
                        })
                        .show(ui, |plot_ui| {
                            plot_ui.bar_chart(chart);
                        });
                });

                // Gráfica 2: Evolución diaria últimos 14 días
                cols[1].group(|ui| {
                    ui.label(
                        RichText::new(if show_cost {
                            "Tendencia Diaria — Últimos 14 días (USD)"
                        } else {
                            "Tendencia Diaria — Últimos 14 días (Tokens)"
                        })
                        .strong(),
                    );

                    let mut days: Vec<String> =
                        self.daily_series.iter().map(|p| p.day.clone()).collect();
                    days.sort();
                    days.dedup();
                    let days_axis = days.clone();

                    Plot::new("plot_daily")
                        .height(250.0)
                        .legend(Legend::default())
                        .x_axis_formatter(move |mark, _| {
                            let idx = mark.value.round() as usize;
                            days_axis.get(idx).cloned().unwrap_or_default()
                        })
                        .show(ui, |plot_ui| {
                            for stream in SourceStream::ALL {
                                let pts: PlotPoints<'_> = days
                                    .iter()
                                    .enumerate()
                                    .map(|(i, day)| {
                                        let val = self
                                            .daily_series
                                            .iter()
                                            .find(|p| p.day == *day && p.source_stream == stream)
                                            .map(|p| {
                                                if show_cost {
                                                    p.cost_usd
                                                } else {
                                                    p.total_tokens as f64
                                                }
                                            })
                                            .unwrap_or(0.0);
                                        [i as f64, val]
                                    })
                                    .collect();
                                let line = Line::new(stream.display_name(), pts)
                                    .color(self.stream_color(stream))
                                    .width(2.2);
                                plot_ui.line(line);
                            }
                        });
                });
            });
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            // 1. Apariencia visual
            ui.group(|ui| {
                ui.heading("🎨 Personalización Visual");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Tema:");
                    egui::ComboBox::from_id_salt("theme_box")
                        .selected_text(match self.settings.theme.as_str() {
                            "light" => "Claro",
                            "high_contrast" => "Alto Contraste",
                            _ => "Oscuro",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.settings.theme, "dark".into(), "Oscuro");
                            ui.selectable_value(&mut self.settings.theme, "light".into(), "Claro");
                            ui.selectable_value(
                                &mut self.settings.theme,
                                "high_contrast".into(),
                                "Alto Contraste",
                            );
                        });

                    ui.separator();
                    ui.label("Escala UI:");
                    ui.add(egui::Slider::new(&mut self.settings.ui_scale, 0.9..=1.4).step_by(0.05));
                });

                ui.checkbox(
                    &mut self.settings.show_cached_tokens,
                    "Mostrar tokens en caché dentro de las tarjetas",
                );

                ui.add_space(6.0);
                ui.label(RichText::new("Colores por gestor y tipo de modelo:").strong());
                ui.horizontal(|ui| {
                    let mut c1 = parse_hex_color(
                        &self.settings.color_antigravity,
                        Color32::from_rgb(56, 189, 248),
                    );
                    ui.label("Antigravity:");
                    if ui.color_edit_button_srgba(&mut c1).changed() {
                        self.settings.color_antigravity = color_to_hex(c1);
                    }

                    let mut c2 = parse_hex_color(
                        &self.settings.color_bifrost_gemini,
                        Color32::from_rgb(52, 211, 153),
                    );
                    ui.label("OpenCode (Gemini):");
                    if ui.color_edit_button_srgba(&mut c2).changed() {
                        self.settings.color_bifrost_gemini = color_to_hex(c2);
                    }

                    let mut c3 = parse_hex_color(
                        &self.settings.color_bifrost_claude,
                        Color32::from_rgb(245, 158, 11),
                    );
                    ui.label("OpenCode (Claude):");
                    if ui.color_edit_button_srgba(&mut c3).changed() {
                        self.settings.color_bifrost_claude = color_to_hex(c3);
                    }
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("💾 Guardar Apariencia").clicked() {
                        match self.rt.block_on(self.db.save_ui_settings(&self.settings)) {
                            Ok(()) => self.status_msg = "Apariencia guardada en SQLite.".into(),
                            Err(e) => self.status_msg = format!("Error: {e}"),
                        }
                    }
                    if ui.button("Restaurar Defecto").clicked() {
                        self.settings = UiSettings::default();
                        let _ = self.rt.block_on(self.db.save_ui_settings(&self.settings));
                        self.status_msg = "Apariencia restaurada.".into();
                    }
                });
            });

            ui.add_space(10.0);

            // 2. Presupuestos
            ui.group(|ui| {
                ui.heading("💰 Presupuestos y Alertas");
                if let Some(summary) = &self.summary {
                    let labels: Vec<(usize, SourceStream, String)> = summary
                        .streams
                        .iter()
                        .enumerate()
                        .map(|(i, s)| (i, s.source_stream, s.label.clone()))
                        .collect();

                    egui::Grid::new("budgets_grid")
                        .num_columns(3)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.strong("Flujo / Modelo");
                            ui.strong("Límite mensual (USD)");
                            ui.strong("Umbral Alerta (%)");
                            ui.end_row();

                            for (idx, _stream, label) in &labels {
                                if let Some(draft) = self.budgets.get_mut(idx) {
                                    ui.label(label);
                                    ui.text_edit_singleline(&mut draft.limit_usd);
                                    ui.text_edit_singleline(&mut draft.alert_pct);
                                    ui.end_row();
                                }
                            }
                        });

                    if ui.button("💾 Guardar Presupuestos").clicked() {
                        for (idx, stream, _) in labels {
                            if let Some(draft) = self.budgets.get(&idx) {
                                if let (Ok(limit), Ok(pct)) = (
                                    draft.limit_usd.trim().parse::<f64>(),
                                    draft.alert_pct.trim().parse::<i64>(),
                                ) {
                                    let _ = self.rt.block_on(self.db.update_budget(
                                        &BudgetUpdate {
                                            source_stream: stream,
                                            monthly_limit_usd: limit.max(0.0),
                                            monthly_token_limit: None,
                                            alert_threshold_pct: pct.clamp(1, 100),
                                        },
                                    ));
                                }
                            }
                        }
                        self.reload_data();
                        self.status_msg = "Presupuestos actualizados.".into();
                    }
                }
            });

            ui.add_space(10.0);

            // 3. Credenciales .env
            ui.group(|ui| {
                ui.heading("🔑 Credenciales e Integración (.env)");
                ui.small("Antigravity NO usa API key aquí (lee sesiones locales). Las claves siguientes son exclusivas para OpenCode + Bifrost.");
                ui.checkbox(&mut self.env_draft.show_secrets, "Mostrar claves en claro");
                let masked = !self.env_draft.show_secrets;

                egui::Grid::new("env_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("BIFROST_GEMINI_API_KEY:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.env_draft.bifrost_gemini_key)
                                .password(masked)
                                .desired_width(360.0),
                        );
                        ui.end_row();

                        ui.label("BIFROST_CLAUDE_API_KEY:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.env_draft.bifrost_claude_key)
                                .password(masked)
                                .desired_width(360.0),
                        );
                        ui.end_row();

                        ui.label("ANTIGRAVITY_BRAIN_DIR (opcional):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.env_draft.antigravity_brain_dir)
                                .desired_width(360.0),
                        );
                        ui.end_row();

                        ui.label("TRACKER_BIND_ADDR (webhook Bifrost):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.env_draft.bind_addr)
                                .desired_width(220.0),
                        );
                        ui.end_row();
                    });

                if ui.button("💾 Guardar archivo .env").clicked() {
                    let body = format!(
                        "# Claves independientes para OpenCode + Bifrost (NO compartir con Antigravity)\n\
                        BIFROST_GEMINI_API_KEY={}\n\
                        BIFROST_CLAUDE_API_KEY={}\n\n\
                        TRACKER_BIND_ADDR={}\n\
                        TRACKER_DB_PATH={}\n\
                        ANTIGRAVITY_BRAIN_DIR={}\n",
                        self.env_draft.bifrost_gemini_key.trim(),
                        self.env_draft.bifrost_claude_key.trim(),
                        self.env_draft.bind_addr.trim(),
                        self.env_draft.db_path.trim(),
                        self.env_draft.antigravity_brain_dir.trim(),
                    );
                    match std::fs::write(&self.env_path, body) {
                        Ok(()) => {
                            self.status_msg = format!(
                                "Archivo {} guardado correctamente.",
                                self.env_path.display()
                            );
                        }
                        Err(e) => self.status_msg = format!("Error guardando .env: {e}"),
                    }
                }
            });

            ui.add_space(10.0);

            // 4. Tarifas por modelo
            ui.group(|ui| {
                ui.heading("📈 Tarifas por Modelo (USD / 1M tokens)");
                egui::Grid::new("rates_grid")
                    .num_columns(4)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.strong("Patrón modelo");
                        ui.strong("Entrada");
                        ui.strong("Salida");
                        ui.strong("Caché");
                        ui.end_row();

                        for rate in &mut self.rates {
                            ui.label(&rate.pattern);
                            ui.add(
                                egui::DragValue::new(&mut rate.input_per_m)
                                    .speed(0.05)
                                    .range(0.0..=500.0),
                            );
                            ui.add(
                                egui::DragValue::new(&mut rate.output_per_m)
                                    .speed(0.05)
                                    .range(0.0..=500.0),
                            );
                            ui.add(
                                egui::DragValue::new(&mut rate.cached_per_m)
                                    .speed(0.01)
                                    .range(0.0..=500.0),
                            );
                            ui.end_row();
                        }
                    });

                if ui.button("💾 Guardar Tarifas").clicked() {
                    for rate in &self.rates {
                        let _ = self.rt.block_on(self.db.upsert_model_rate(rate));
                    }
                    self.status_msg = "Tarifas de modelos guardadas en SQLite.".into();
                }
            });
        });
    }

    fn render_events(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Gestor:").strong());
            for (label, opt) in [
                ("Todos", EventManagerFilter::All),
                ("Antigravity", EventManagerFilter::Antigravity),
                ("OpenCode + Bifrost", EventManagerFilter::OpenCodeBifrost),
            ] {
                if ui.selectable_label(self.event_filter == opt, label).clicked() {
                    self.event_filter = opt;
                    self.reload_data();
                }
            }

            ui.separator();
            ui.label(RichText::new("Filtrar modelo:").strong());
            ui.add(
                egui::TextEdit::singleline(&mut self.model_filter)
                    .hint_text("ej. gemini, claude...")
                    .desired_width(180.0),
            );
        });
        ui.separator();

        let model_needle = self.model_filter.trim().to_ascii_lowercase();
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("events_table")
                .striped(true)
                .num_columns(7)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("Fecha UTC");
                    ui.strong("Gestor");
                    ui.strong("Modelo IA");
                    ui.strong("Input");
                    ui.strong("Output");
                    ui.strong("Costo USD");
                    ui.strong("Origen");
                    ui.end_row();

                    for ev in &self.recent_events {
                        if self.event_filter == EventManagerFilter::OpenCodeBifrost
                            && ev.source_stream == SourceStream::AntigravityGeminiPro
                        {
                            continue;
                        }
                        if !model_needle.is_empty()
                            && !ev.model_name.to_ascii_lowercase().contains(&model_needle)
                        {
                            continue;
                        }

                        let manager_name = if ev.source_stream == SourceStream::AntigravityGeminiPro
                        {
                            "Antigravity"
                        } else {
                            "OpenCode + Bifrost"
                        };

                        ui.label(&ev.timestamp_utc.chars().take(19).collect::<String>());
                        ui.label(manager_name);
                        ui.colored_label(self.stream_color(ev.source_stream), &ev.model_name);
                        ui.label(format_num(ev.input_tokens));
                        ui.label(format_num(ev.output_tokens));
                        ui.label(format!("${:.4}", ev.estimated_cost_usd));
                        ui.label(if ev.is_estimated { "Estimado" } else { "Exacto" });
                        ui.end_row();
                    }
                });
        });
    }
}

impl eframe::App for ContadorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);
        if self.last_refresh.elapsed() >= Duration::from_secs(5) {
            self.reload_data();
        }
        ctx.request_repaint_after(Duration::from_secs(5));

        egui::Panel::top("top_nav").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Contador Unificado de Consumo IA");
                ui.separator();
                ui.selectable_value(&mut self.active_tab, Tab::Dashboard, "📊 Panel y Gráficas");
                ui.selectable_value(&mut self.active_tab, Tab::Settings, "⚙ Personalización y Claves");
                ui.selectable_value(&mut self.active_tab, Tab::Events, "📜 Eventos");
            });
        });

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.small(&self.status_msg);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| match self.active_tab {
            Tab::Dashboard => self.render_dashboard(ui),
            Tab::Settings => self.render_settings(ui),
            Tab::Events => self.render_events(ui),
        });
    }
}

fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let args = Args::parse();
    let db_path = std::env::var("TRACKER_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data/usage.db"));
    let bind_raw =
        std::env::var("TRACKER_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8090".to_string());
    let bind_addr: SocketAddr = bind_raw.parse()?;

    let rt = Runtime::new()?;
    let db = rt.block_on(TrackerDb::connect(&db_path))?;
    let brain_dir = default_brain_dir();

    {
        let _guard = rt.enter();
        spawn_bifrost_listener(db.clone(), bind_addr);
        if let Some(dir) = &brain_dir {
            if let Err(err) = rt.block_on(sync_antigravity_dir(&db, dir)) {
                warn!("Error en escaneo inicial de Antigravity: {err}");
            }
            spawn_antigravity_watcher(db.clone(), dir.clone());
        }
    }

    if args.headless {
        println!("Modo headless activo. Receptor Bifrost en http://{bind_addr}/ingest/bifrost");
        rt.block_on(tokio::signal::ctrl_c())?;
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1160.0, 780.0])
            .with_min_inner_size([860.0, 580.0])
            .with_title("Contador Unificado de Consumo IA — spark 343"),
        ..Default::default()
    };

    let env_path = PathBuf::from(".env");
    eframe::run_native(
        "Contador Unificado de Consumo IA",
        options,
        Box::new(move |_cc| Ok(Box::new(ContadorApp::new(rt, db, brain_dir, env_path)))),
    )
    .map_err(|e| anyhow::anyhow!("Error en ventana gráfica nativa: {e}"))?;

    Ok(())
}
