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
    BudgetUpdate, DailySeriesPoint, ModelRateRow, SourceStream, SummaryResponse, TrackerDb,
    UiSettings, UsageEventRow,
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
    daily_series: Vec<DailySeriesPoint>,
    recent_events: Vec<UsageEventRow>,
    event_filter: Option<SourceStream>,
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
            daily_series: Vec::new(),
            recent_events: Vec::new(),
            event_filter: None,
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
        if let Ok(series) = self.rt.block_on(self.db.get_daily_series(14)) {
            self.daily_series = series;
        }
        if let Ok(events) = self
            .rt
            .block_on(self.db.get_recent_events(self.event_filter, 100))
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
            ui.columns(3, |cols| {
                for (i, s) in summary.streams.iter().enumerate() {
                    let accent = self.stream_color(s.source_stream);
                    cols[i].group(|ui| {
                        ui.set_min_height(185.0);
                        ui.horizontal(|ui| {
                            ui.colored_label(accent, "●");
                            ui.label(RichText::new(&s.label).strong().size(15.5));
                        });
                        if s.alert_triggered {
                            ui.colored_label(
                                Color32::from_rgb(245, 158, 11),
                                format!("⚠ ALERTA CUOTA ({:.1}%)", s.budget_used_pct),
                            );
                        } else {
                            ui.small(s.source_stream.as_str());
                        }
                        ui.separator();

                        egui::Grid::new(format!("card_grid_{i}"))
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .show(ui, |ui| {
                                ui.label("Solicitudes:");
                                ui.strong(format_num(s.total_requests));
                                ui.end_row();

                                ui.label("Entrada:");
                                ui.strong(format_num(s.input_tokens));
                                ui.end_row();

                                ui.label("Salida:");
                                ui.strong(format_num(s.output_tokens));
                                ui.end_row();

                                if self.settings.show_cached_tokens {
                                    ui.label("Caché:");
                                    ui.strong(format_num(s.cached_tokens));
                                    ui.end_row();
                                }

                                ui.label("Costo estimado:");
                                ui.strong(format!("${:.4} USD", s.estimated_cost_usd));
                                ui.end_row();
                            });

                        ui.add_space(6.0);
                        let frac = (s.budget_used_pct / 100.0).clamp(0.0, 1.0) as f32;
                        let bar = egui::ProgressBar::new(frac)
                            .fill(accent)
                            .text(format!(
                                "{:.1}% de ${:.2} USD",
                                s.budget_used_pct, s.monthly_limit_usd
                            ));
                        ui.add(bar);
                    });
                }
            });

            ui.add_space(12.0);
            let show_cost = self.settings.chart_metric == "cost";

            ui.columns(2, |cols| {
                // Gráfica 1: Comparativa por flujo (Barras)
                cols[0].group(|ui| {
                    ui.label(
                        RichText::new(if show_cost {
                            "Comparativa por Flujo (Costo USD)"
                        } else {
                            "Comparativa por Flujo (Tokens Totales)"
                        })
                        .strong(),
                    );
                    let mut bars = Vec::with_capacity(summary.streams.len());
                    for (idx, s) in summary.streams.iter().enumerate() {
                        let val = if show_cost {
                            s.estimated_cost_usd
                        } else {
                            (s.input_tokens + s.output_tokens) as f64
                        };
                        bars.push(
                            Bar::new((idx + 1) as f64, val)
                                .width(0.55)
                                .name(&s.label)
                                .fill(self.stream_color(s.source_stream)),
                        );
                    }
                    let chart = BarChart::new("Comparativa", bars).color(Color32::LIGHT_BLUE);
                    Plot::new("plot_bars")
                        .height(250.0)
                        .legend(Legend::default())
                        .x_axis_formatter(|mark, _| match mark.value.round() as i64 {
                            1 => "Antigravity".to_string(),
                            2 => "Bifrost Gemini".to_string(),
                            3 => "Bifrost Claude".to_string(),
                            _ => String::new(),
                        })
                        .show(ui, |plot_ui| {
                            plot_ui.bar_chart(chart);
                        });
                });

                // Gráfica 2: Evolución diaria últimos 14 días (Líneas)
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

                    Plot::new("plot_daily")
                        .height(250.0)
                        .legend(Legend::default())
                        .x_axis_formatter(move |mark, _| {
                            let idx = mark.value.round() as usize;
                            days.get(idx).cloned().unwrap_or_default()
                        })
                        .show(ui, |plot_ui| {
                            let mut day_list: Vec<String> =
                                self.daily_series.iter().map(|p| p.day.clone()).collect();
                            day_list.sort();
                            day_list.dedup();

                            for stream in SourceStream::ALL {
                                let pts: PlotPoints<'_> = day_list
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
                ui.label(RichText::new("Colores por flujo:").strong());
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
                    ui.label("Bifrost Gemini:");
                    if ui.color_edit_button_srgba(&mut c2).changed() {
                        self.settings.color_bifrost_gemini = color_to_hex(c2);
                    }

                    let mut c3 = parse_hex_color(
                        &self.settings.color_bifrost_claude,
                        Color32::from_rgb(245, 158, 11),
                    );
                    ui.label("Bifrost Claude:");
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
                ui.heading("💰 Presupuestos y Alertas por Flujo");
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
                            ui.strong("Flujo");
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

            // 3. Credenciales .env (separación estricta)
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

            // 4. Tarifas por modelo (USD / 1M tokens)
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
                            ui.add(egui::DragValue::new(&mut rate.input_per_m).speed(0.05).range(0.0..=500.0));
                            ui.add(egui::DragValue::new(&mut rate.output_per_m).speed(0.05).range(0.0..=500.0));
                            ui.add(egui::DragValue::new(&mut rate.cached_per_m).speed(0.01).range(0.0..=500.0));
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
        ui.horizontal(|ui| {
            ui.label(RichText::new("Filtrar flujo:").strong());
            for (label, opt) in [
                ("Todos", None),
                ("Antigravity", Some(SourceStream::AntigravityGeminiPro)),
                ("Bifrost Gemini", Some(SourceStream::BifrostOpencodeGemini)),
                ("Bifrost Claude", Some(SourceStream::BifrostOpencodeClaude)),
            ] {
                if ui.selectable_label(self.event_filter == opt, label).clicked() {
                    self.event_filter = opt;
                    self.reload_data();
                }
            }
        });
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("events_table")
                .striped(true)
                .num_columns(7)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("Fecha UTC");
                    ui.strong("Flujo");
                    ui.strong("Modelo");
                    ui.strong("Input");
                    ui.strong("Output");
                    ui.strong("Costo USD");
                    ui.strong("Origen");
                    ui.end_row();

                    for ev in &self.recent_events {
                        ui.label(&ev.timestamp_utc.chars().take(19).collect::<String>());
                        ui.colored_label(
                            self.stream_color(ev.source_stream),
                            ev.source_stream.display_name(),
                        );
                        ui.label(&ev.model_name);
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
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([840.0, 560.0])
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
