//! LLM 图谱分层抽取配置（持久化在 app_config）。
use serde::{Deserialize, Serialize};

use crate::database::Database;
use crate::error::AppError;

pub const KEY_MODE: &str = "llm_graph.extract_mode";
pub const KEY_MIN_CONF: &str = "llm_graph.local_min_confidence";
pub const KEY_MAX_ESC: &str = "llm_graph.max_escalations_per_note";
pub const KEY_CHUNK_CONC: &str = "llm_graph.chunk_concurrency";
pub const KEY_NOTE_CONC: &str = "llm_graph.note_concurrency";
pub const KEY_LLM_MAX_TOKENS: &str = "llm_graph.llm_max_tokens";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractMode {
    Llm,
    Hybrid,
    Local,
}

impl ExtractMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ExtractMode::Llm => "llm",
            ExtractMode::Hybrid => "hybrid",
            ExtractMode::Local => "local",
        }
    }
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "llm" => ExtractMode::Llm,
            "local" => ExtractMode::Local,
            _ => ExtractMode::Hybrid,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractConfig {
    pub mode: String,
    pub local_min_confidence: f64,
    pub max_escalations_per_note: usize,
    pub chunk_concurrency: usize,
    pub note_concurrency: usize,
    pub llm_max_tokens: u32,
}

impl Default for ExtractConfig {
    fn default() -> Self {
        Self {
            mode: "hybrid".into(),
            local_min_confidence: 0.55,
            max_escalations_per_note: 8,
            chunk_concurrency: 3,
            note_concurrency: 2,
            llm_max_tokens: 2048,
        }
    }
}

impl ExtractConfig {
    pub fn mode_enum(&self) -> ExtractMode {
        ExtractMode::from_str_lossy(&self.mode)
    }

    /// 夹紧到安全范围，避免脏配置导致 0 并发/过大输出。
    pub fn sanitized(mut self) -> Self {
        self.mode = self.mode_enum().as_str().to_string();
        self.local_min_confidence = self.local_min_confidence.clamp(0.0, 1.0);
        self.max_escalations_per_note = self.max_escalations_per_note.clamp(0, 64);
        self.chunk_concurrency = self.chunk_concurrency.clamp(1, 8);
        self.note_concurrency = self.note_concurrency.clamp(1, 8);
        self.llm_max_tokens = self.llm_max_tokens.clamp(256, 8192);
        self
    }

    pub fn load(db: &Database) -> Self {
        let mut cfg = Self::default();
        let get = |k: &str| db.get_config(k).ok().flatten();
        if let Some(v) = get(KEY_MODE) {
            cfg.mode = v;
        }
        if let Some(v) = get(KEY_MIN_CONF).and_then(|v| v.parse().ok()) {
            cfg.local_min_confidence = v;
        }
        if let Some(v) = get(KEY_MAX_ESC).and_then(|v| v.parse().ok()) {
            cfg.max_escalations_per_note = v;
        }
        if let Some(v) = get(KEY_CHUNK_CONC).and_then(|v| v.parse().ok()) {
            cfg.chunk_concurrency = v;
        }
        if let Some(v) = get(KEY_NOTE_CONC).and_then(|v| v.parse().ok()) {
            cfg.note_concurrency = v;
        }
        if let Some(v) = get(KEY_LLM_MAX_TOKENS).and_then(|v| v.parse().ok()) {
            cfg.llm_max_tokens = v;
        }
        cfg.sanitized()
    }

    pub fn save(&self, db: &Database) -> Result<ExtractConfig, AppError> {
        let cfg = self.clone().sanitized();
        db.set_config(KEY_MODE, &cfg.mode)?;
        db.set_config(KEY_MIN_CONF, &cfg.local_min_confidence.to_string())?;
        db.set_config(KEY_MAX_ESC, &cfg.max_escalations_per_note.to_string())?;
        db.set_config(KEY_CHUNK_CONC, &cfg.chunk_concurrency.to_string())?;
        db.set_config(KEY_NOTE_CONC, &cfg.note_concurrency.to_string())?;
        db.set_config(KEY_LLM_MAX_TOKENS, &cfg.llm_max_tokens.to_string())?;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_clamps_extremes() {
        let c = ExtractConfig {
            mode: "bogus".into(),
            local_min_confidence: 9.0,
            max_escalations_per_note: 999,
            chunk_concurrency: 0,
            note_concurrency: 0,
            llm_max_tokens: 99999,
        }
        .sanitized();
        assert_eq!(c.mode, "hybrid");
        assert_eq!(c.local_min_confidence, 1.0);
        assert_eq!(c.max_escalations_per_note, 64);
        assert_eq!(c.chunk_concurrency, 1);
        assert_eq!(c.note_concurrency, 1);
        assert_eq!(c.llm_max_tokens, 8192);
    }

    #[test]
    fn mode_parse() {
        assert_eq!(ExtractMode::from_str_lossy("LLM"), ExtractMode::Llm);
        assert_eq!(ExtractMode::from_str_lossy("local"), ExtractMode::Local);
        assert_eq!(ExtractMode::from_str_lossy("x"), ExtractMode::Hybrid);
    }
}
