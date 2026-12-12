use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;

/// Flujo de origen estrictamente segregado.
/// Garantiza que Antigravity, Bifrost-Gemini y Bifrost-Claude nunca mezclen métricas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceStream {
    AntigravityGeminiPro,
    BifrostOpencodeGemini,
    BifrostOpencodeClaude,
}

impl SourceStream {
    pub const ALL: [Self; 3] = [
        Self::AntigravityGeminiPro,
        Self::BifrostOpencodeGemini,
        Self::BifrostOpencodeClaude,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AntigravityGeminiPro => "antigravity_gemini_pro",
            Self::BifrostOpencodeGemini => "bifrost_opencode_gemini",
            Self::BifrostOpencodeClaude => "bifrost_opencode_claude",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::AntigravityGeminiPro => "Antigravity (Gemini Pro)",
            Self::BifrostOpencodeGemini => "OpenCode + Bifrost (Gemini)",
            Self::BifrostOpencodeClaude => "OpenCode + Bifrost (Claude)",
        }
    }
}

impl fmt::Display for SourceStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceStream {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "antigravity_gemini_pro" => Ok(Self::AntigravityGeminiPro),
            "bifrost_opencode_gemini" => Ok(Self::BifrostOpencodeGemini),
            "bifrost_opencode_claude" => Ok(Self::BifrostOpencodeClaude),
            other => anyhow::bail!("source_stream desconocido: {other}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewUsageEvent {
    pub event_hash: String,
    pub timestamp_utc: String,
    pub source_stream: SourceStream,
    pub client_app: String,
    pub gateway: String,
    pub provider: String,
    pub model_name: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cached_tokens: i64,
    pub estimated_cost_usd: f64,
    pub is_estimated: bool,
    pub session_id: Option<String>,
}

/// Calcula un hash SHA-256 determinista para deduplicar eventos idempotentes.
pub fn compute_event_hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update(b"|");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}
