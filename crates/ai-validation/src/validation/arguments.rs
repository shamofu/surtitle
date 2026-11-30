//! Strict named argument parsing and explicit model and token settings.
use super::files::absolute;
use super::{MAX_AUDIO_SECONDS, Result, ai_error};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use surtitle_ai::{ExecutionConfig, ResponseMode, ThinkingConfig};

pub(super) struct Arguments {
    values: BTreeMap<String, OsString>,
}
impl Arguments {
    pub(super) fn parse(items: Vec<OsString>) -> Result<Self> {
        let mut values = BTreeMap::new();
        let mut iter = items.into_iter();
        while let Some(option) = iter.next() {
            let option = option.into_string().map_err(|_| "Invalid option name")?;
            if !option.starts_with("--") || option == "--" {
                return Err("Use named --options only".into());
            }
            let value = if ["--retry", "--approve-send", "--acknowledge-unqualified"]
                .contains(&option.as_str())
            {
                OsString::from("true")
            } else {
                iter.next().ok_or("Option value missing")?
            };
            if value.is_empty() || values.insert(option, value).is_some() {
                return Err("Empty or duplicate option".into());
            }
        }
        Ok(Self { values })
    }
    pub(super) fn take(&mut self, name: &str) -> Option<OsString> {
        self.values.remove(name)
    }
    pub(super) fn required(&mut self, name: &str) -> Result<OsString> {
        self.take(name)
            .ok_or_else(|| format!("Required option: {name}"))
    }
    pub(super) fn string(&mut self, name: &str) -> Result<String> {
        self.required(name)?
            .into_string()
            .map_err(|_| "Option must be UTF-8 text".into())
    }
    pub(super) fn path(&mut self, name: &str) -> Result<PathBuf> {
        let path = PathBuf::from(self.required(name)?);
        absolute(&path)?;
        Ok(path)
    }
    pub(super) fn finish(self) -> Result<()> {
        if self.values.is_empty() {
            Ok(())
        } else {
            Err("Unrecognized or incompatible option".into())
        }
    }
}

pub(super) fn parse_execution(args: &mut Arguments) -> Result<ExecutionConfig> {
    let model_id = args.string("--model-id")?;
    let location = args.string("--location")?;
    let max_output_tokens = args
        .string("--max-output-tokens")?
        .parse()
        .map_err(|_| "Invalid output token limit")?;
    let response_mode = match args.take("--response-mode") {
        None => ResponseMode::GenerateContent,
        Some(value) if value == "buffered" => ResponseMode::GenerateContent,
        Some(value) if value == "stream" => ResponseMode::StreamGenerateContent,
        Some(_) => return Err("Response mode must be buffered or stream".into()),
    };
    let level = args.take("--thinking-level");
    let budget = args.take("--thinking-budget");
    let thinking = match (level, budget) {
        (None, None) => ThinkingConfig::Omit,
        (Some(level), None) => ThinkingConfig::Level {
            level: level.into_string().map_err(|_| "Invalid thinking level")?,
        },
        (None, Some(budget)) => ThinkingConfig::Budget {
            tokens: budget
                .into_string()
                .map_err(|_| "Invalid thinking budget")?
                .parse()
                .map_err(|_| "Invalid thinking budget")?,
        },
        _ => return Err("Thinking level and budget are mutually exclusive".into()),
    };
    let config = ExecutionConfig {
        provider: surtitle_ai::AiProvider::Vertex,
        model_id,
        location,
        max_output_tokens,
        thinking,
        response_mode,
        openai_audio_chunking_strategy: None,
        openai_audio_language_hint_format: None,
        openai_audio_prompt: None,
        vertex_audio_policy: None,
    };
    config.validate().map_err(ai_error)?;
    Ok(config)
}

pub(super) fn parse_audio_seconds(value: &str) -> Result<u32> {
    let seconds = value
        .parse::<u32>()
        .map_err(|_| "Audio limit must be an integer from 1 to 240 seconds")?;
    if seconds == 0 || seconds > MAX_AUDIO_SECONDS {
        return Err("Audio limit must be from 1 to 240 seconds".into());
    }
    Ok(seconds)
}
