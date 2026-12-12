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

CREATE INDEX IF NOT EXISTS idx_usage_stream_time
ON usage_events (source_stream, timestamp_utc);

INSERT OR IGNORE INTO budgets (source_stream, monthly_limit_usd, monthly_token_limit, alert_threshold_pct)
VALUES
    ('antigravity_gemini_pro', 20.0, NULL, 80),
    ('bifrost_opencode_gemini', 20.0, NULL, 80),
    ('bifrost_opencode_claude', 20.0, NULL, 80);
