PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS usage_events (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    event_hash         TEXT UNIQUE NOT NULL,
    timestamp_utc      TEXT NOT NULL,
    source_stream      TEXT NOT NULL CHECK (source_stream IN (
                           'antigravity_gemini_pro',
                           'bifrost_opencode_gemini',
                           'bifrost_opencode_claude'
                       )),
    client_app         TEXT NOT NULL,
    gateway            TEXT NOT NULL,
    provider           TEXT NOT NULL,
    model_name         TEXT NOT NULL,
    input_tokens       INTEGER NOT NULL DEFAULT 0,
    output_tokens      INTEGER NOT NULL DEFAULT 0,
    cached_tokens      INTEGER NOT NULL DEFAULT 0,
    estimated_cost_usd REAL NOT NULL DEFAULT 0.0,
    is_estimated       INTEGER NOT NULL DEFAULT 0,
    session_id         TEXT
);

CREATE TABLE IF NOT EXISTS budgets (
    source_stream       TEXT PRIMARY KEY CHECK (source_stream IN (
                            'antigravity_gemini_pro',
                            'bifrost_opencode_gemini',
                            'bifrost_opencode_claude'
                        )),
    monthly_limit_usd   REAL NOT NULL,
    monthly_token_limit INTEGER,
    alert_threshold_pct INTEGER NOT NULL DEFAULT 80
);

CREATE TABLE IF NOT EXISTS ui_settings (
    id                    INTEGER PRIMARY KEY CHECK (id = 1),
    theme                 TEXT NOT NULL DEFAULT 'dark',
    ui_scale              REAL NOT NULL DEFAULT 1.05,
    show_cached_tokens    INTEGER NOT NULL DEFAULT 1,
    chart_metric          TEXT NOT NULL DEFAULT 'tokens',
    color_antigravity     TEXT NOT NULL DEFAULT '#38BDF8',
    color_bifrost_gemini  TEXT NOT NULL DEFAULT '#34D399',
    color_bifrost_claude  TEXT NOT NULL DEFAULT '#F59E0B'
);

CREATE TABLE IF NOT EXISTS model_rates (
    pattern      TEXT PRIMARY KEY,
    input_per_m  REAL NOT NULL,
    output_per_m REAL NOT NULL,
    cached_per_m REAL NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_usage_stream_time
ON usage_events (source_stream, timestamp_utc);

INSERT OR IGNORE INTO budgets (source_stream, monthly_limit_usd, monthly_token_limit, alert_threshold_pct)
VALUES
    ('antigravity_gemini_pro', 20.0, NULL, 80),
    ('bifrost_opencode_gemini', 20.0, NULL, 80),
    ('bifrost_opencode_claude', 20.0, NULL, 80);

INSERT OR IGNORE INTO ui_settings (id) VALUES (1);

INSERT OR IGNORE INTO model_rates (pattern, input_per_m, output_per_m, cached_per_m)
VALUES
    ('gemini-2.5-pro', 1.25, 10.00, 0.31),
    ('gemini-2.5-flash', 0.30, 2.50, 0.075),
    ('gemini', 1.25, 10.00, 0.31),
    ('claude-haiku', 0.80, 4.00, 0.08),
    ('claude-sonnet', 3.00, 15.00, 0.30),
    ('claude-opus', 15.00, 75.00, 1.50);
