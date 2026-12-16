use crate::{AiError, RequestTask, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ThinkingConfig {
    #[default]
    Omit,
    Level {
        level: String,
    },
    Budget {
        tokens: i32,
    },
}

/// Immutable per-job wire settings. Model IDs are syntactically checked, never
/// selected from an application-owned model allowlist.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResponseMode {
    #[default]
    GenerateContent,
    StreamGenerateContent,
    Decisions,
}
pub const DECISION_MODEL: &str = "gemini-decision-2";
pub(crate) const TRANSCRIBE_OUTPUT_TOKENS: u32 = 32_768;
pub(crate) const GEMINI_4_STREAM_OUTPUT_TOKENS: u32 = 65_536;

/// Single foreground request recommendation. Unknown models retain the conservative default.
pub fn recommended_output_tokens(model_id: &str, response_mode: ResponseMode) -> u32 {
    if response_mode == ResponseMode::Decisions {
        return 0;
    }
    match model_id.trim() {
        "gemini-3.5-transcribe" | "gemini-3.5-transcribe-preview" => TRANSCRIBE_OUTPUT_TOKENS,
        "gemini-4-argon" | "gemini-4-carbon" if response_mode == ResponseMode::GenerateContent => {
            32_768
        }
        "gemini-4-hydrogen" | "gemini-4-neon" | "gemini-4-argon" | "gemini-4-carbon" => {
            GEMINI_4_STREAM_OUTPUT_TOKENS
        }
        _ => 16_384,
    }
}

impl ResponseMode {
    fn is_buffered(&self) -> bool {
        *self == Self::GenerateContent
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioRequestLimits {
    pub maximum_bytes: u64,
    pub maximum_duration_ms: u64,
}

impl AudioRequestLimits {
    pub const fn legacy() -> Self {
        Self {
            maximum_bytes: 12 * 1024 * 1024,
            maximum_duration_ms: 240_000,
        }
    }
}

/// Versioned preparation limits frozen into new Vertex audio approvals.
/// Absence deliberately retains the legacy 12 MiB / 240 second contract.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VertexAudioPolicy {
    TranscribeFileV1,
    AudioUnderstandingFileV1,
}

impl VertexAudioPolicy {
    /// Conservative application transport bound for the complete JSON request;
    /// this is not a universal upstream Vertex limit.
    pub const MAX_REQUEST_BYTES: u64 = 20_000_000;
    pub const REQUEST_ENVELOPE_RESERVE_BYTES: u64 = 64 * 1024;
    pub const MAX_INLINE_AUDIO_BYTES: u64 =
        (Self::MAX_REQUEST_BYTES - Self::REQUEST_ENVELOPE_RESERVE_BYTES) / 4 * 3;

    pub const fn limits(self) -> AudioRequestLimits {
        AudioRequestLimits {
            maximum_bytes: Self::MAX_INLINE_AUDIO_BYTES,
            maximum_duration_ms: match self {
                // Transcribe requests always enable word timestamps.
                Self::TranscribeFileV1 => 900_000,
                Self::AudioUnderstandingFileV1 => 30_240_000,
            },
        }
    }

    pub(crate) fn validate_request_size(self, serialized_bytes: u64) -> Result<()> {
        if serialized_bytes > Self::MAX_REQUEST_BYTES {
            return Err(AiError::Invalid(
                "Vertex audio request exceeds the application's 20,000,000-byte JSON transport limit"
                    .into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn validate_frozen_request(self, body: &Value, audio_bytes: u64) -> Result<()> {
        let encoded_bytes = audio_bytes.div_ceil(3).checked_mul(4);
        let serialized_bytes = (serde_json::to_vec(body)?.len() as u64)
            .checked_add(encoded_bytes.ok_or(AiError::PreparationChanged)?)
            .ok_or(AiError::PreparationChanged)?;
        self.validate_request_size(serialized_bytes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionConfig {
    pub model_id: String,
    pub location: String,
    pub max_output_tokens: u32,
    #[serde(default)]
    pub thinking: ThinkingConfig,
    // Omitting the legacy default preserves historical serialized plan digests.
    #[serde(default, skip_serializing_if = "ResponseMode::is_buffered")]
    pub response_mode: ResponseMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertex_audio_policy: Option<VertexAudioPolicy>,
}

impl ExecutionConfig {
    pub fn for_task(task: &RequestTask) -> Self {
        if matches!(task, RequestTask::Decision { .. }) {
            return Self::decisions("global".into());
        }
        Self {
            model_id: String::new(),
            location: "global".into(),
            max_output_tokens: task.max_output_tokens(),
            thinking: ThinkingConfig::Omit,
            response_mode: ResponseMode::GenerateContent,
            vertex_audio_policy: None,
        }
    }
    pub fn decisions(location: String) -> Self {
        Self {
            model_id: DECISION_MODEL.to_owned(),
            location,
            max_output_tokens: 0,
            thinking: ThinkingConfig::Omit,
            response_mode: ResponseMode::Decisions,
            vertex_audio_policy: None,
        }
    }

    pub fn audio_limits(&self) -> AudioRequestLimits {
        self.vertex_audio_policy
            .map(VertexAudioPolicy::limits)
            .unwrap_or_else(AudioRequestLimits::legacy)
    }
    pub fn validate(&self) -> Result<()> {
        if self.response_mode == ResponseMode::Decisions {
            return if self.model_id == DECISION_MODEL
                && matches!(self.location.as_str(), "global" | "us" | "eu")
                && self.max_output_tokens == 0
                && self.thinking == ThinkingConfig::Omit
                && self.vertex_audio_policy.is_none()
            {
                Ok(())
            } else {
                Err(AiError::Invalid("Decisions require Gemini Decision 2, the global, us, or eu endpoint, and no generation settings".into()))
            };
        }
        // Model IDs are endpoint path segments.
        if !valid_model_id(&self.model_id)
            || !(1..=63).contains(&self.location.len())
            || !self
                .location
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || !self.location.as_bytes()[0].is_ascii_lowercase()
            || self.location.ends_with('-')
            || self.max_output_tokens == 0
            || self.max_output_tokens > 1_048_576
        {
            return Err(AiError::Invalid(
                "Invalid model ID, location, or explicit output limit".into(),
            ));
        }
        if self.model_id.to_ascii_lowercase().starts_with("gemini-4-")
            && (matches!(self.thinking, ThinkingConfig::Budget { .. })
                || matches!(&self.thinking, ThinkingConfig::Level { level } if level == "MINIMAL"))
        {
            return Err(AiError::Invalid(
                "Gemini 4 models require thinking level LOW, MEDIUM, HIGH, XHIGH, or model default; MINIMAL and token budgets are not supported".into(),
            ));
        }
        match &self.thinking {
            ThinkingConfig::Omit => {}
            ThinkingConfig::Level { level }
                if !level.is_empty()
                    && level.len() <= 64
                    && level.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') => {}
            ThinkingConfig::Budget { tokens } if (-1..=1_048_576).contains(tokens) => {}
            _ => return Err(AiError::Invalid("Invalid explicit thinking setting".into())),
        }
        Ok(())
    }
    pub(crate) fn apply(&self, body: &mut Value) -> Result<()> {
        self.validate()?;
        if self.response_mode == ResponseMode::Decisions {
            if body.as_object().is_none_or(|fields| fields.len() != 3)
                || body.get("model").and_then(Value::as_str) != Some(DECISION_MODEL)
                || body.get("input").and_then(Value::as_str).is_none()
                || body.get("questions").and_then(Value::as_object).is_none()
            {
                return Err(AiError::PreparationChanged);
            }
            return Ok(());
        }
        let config = body["generationConfig"]
            .as_object_mut()
            .ok_or_else(|| AiError::Invalid("Missing generation settings".into()))?;
        config.insert("maxOutputTokens".into(), self.max_output_tokens.into());
        config.insert("candidateCount".into(), 1.into());
        config.remove("thinkingConfig");
        match &self.thinking {
            ThinkingConfig::Omit => {}
            ThinkingConfig::Level { level } => {
                config.insert("thinkingConfig".into(), json!({"thinkingLevel":level}));
            }
            ThinkingConfig::Budget { tokens } => {
                config.insert("thinkingConfig".into(), json!({"thinkingBudget":tokens}));
            }
        }
        Ok(())
    }
    pub(crate) fn endpoint(&self, project: &str) -> Result<String> {
        self.validate()?;
        if !crate::models::valid_project_id(project) {
            return Err(AiError::PreparationChanged);
        }
        if self.response_mode == ResponseMode::Decisions {
            let host = if self.location == "global" {
                "aiplatform.googleapis.com".to_owned()
            } else {
                format!("aiplatform.{}.rep.googleapis.com", self.location)
            };
            return Ok(format!(
                "https://{host}/v1beta1/projects/{project}/locations/{}/decisions",
                self.location
            ));
        }
        let host = if self.location == "global" {
            "aiplatform.googleapis.com".into()
        } else {
            format!("{}-aiplatform.googleapis.com", self.location)
        };
        let method = match self.response_mode {
            ResponseMode::GenerateContent => "generateContent",
            ResponseMode::StreamGenerateContent => "streamGenerateContent?alt=sse",
            ResponseMode::Decisions => unreachable!("Decisions endpoint handled above"),
        };
        Ok(format!(
            "https://{host}/v1/projects/{project}/locations/{}/publishers/google/models/{}:{method}",
            self.location, self.model_id
        ))
    }
}

#[cfg(test)]
pub(crate) fn fixture_execution(task: &RequestTask) -> ExecutionConfig {
    let mut execution = ExecutionConfig::for_task(task);
    execution.model_id = task.model().into();
    execution
}

#[cfg(test)]
mod tests;

pub(crate) fn valid_model_id(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._@".contains(&b))
}
