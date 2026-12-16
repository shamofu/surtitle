// SPDX-License-Identifier: GPL-3.0-or-later
//! Form projections preserve incomplete input separately from typed preferences.
use super::thinking::ThinkingAdjustment;
use crate::application::models::recommended_tokens;
use crate::controller::editing::EditFields;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use surtitle_core::AiModelPreference;

pub fn number(raw: &str) -> Option<f64> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

pub fn retention_patch(raw: &str) -> EditFields {
    EditFields::from([
        ("retentionInput".into(), raw.into()),
        (
            "retention".into(),
            number(raw)
                .map(|number| (number / 100.).to_string())
                .unwrap_or_else(|| raw.into()),
        ),
    ])
}
fn empty_model() -> AiModelPreference {
    AiModelPreference {
        model_id: String::new(),
        transcription_mode: "transcribe".into(),
        recommended_output_tokens: true,
        max_output_tokens: recommended_tokens("", "", "transcribe"),
        thinking_level: None,
        thinking_budget: None,
    }
}
fn models(fields: &EditFields) -> Result<BTreeMap<String, AiModelPreference>, String> {
    serde_json::from_str(fields.get("aiModels").map(String::as_str).unwrap_or("{}"))
        .map_err(|error| format!("Invalid model input: {error}"))
}
pub fn model(fields: &EditFields, purpose: &str) -> AiModelPreference {
    models(fields)
        .ok()
        .and_then(|mut values| values.remove(purpose))
        .unwrap_or_else(empty_model)
}
fn inputs(fields: &EditFields) -> Result<Map<String, Value>, String> {
    serde_json::from_str(
        fields
            .get("modelInputs")
            .map(String::as_str)
            .unwrap_or("{}"),
    )
    .map_err(|error| format!("Invalid model form input: {error}"))
}
fn input_draft(all: &Map<String, Value>, purpose: &str) -> Map<String, Value> {
    all.get(purpose)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}
pub fn model_values(fields: &EditFields, purpose: &str) -> EditFields {
    let value = model(fields, purpose);
    let raw = input_draft(&inputs(fields).unwrap_or_default(), purpose);
    let mut result = EditFields::from([
        ("modelId".into(), value.model_id),
        (
            "maxOutputTokens".into(),
            value.max_output_tokens.to_string(),
        ),
        (
            "thinkingBudget".into(),
            value.thinking_budget.unwrap_or(1024).to_string(),
        ),
    ]);
    for key in ["maxOutputTokens", "thinkingBudget"] {
        if let Some(text) = raw.get(key).and_then(Value::as_str) {
            result.insert(key.into(), text.into());
        }
    }
    result
}
pub fn valid_tokens(raw: &str, min: u32, max: u32) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}
pub fn model_patch(
    fields: &EditFields,
    purpose: &str,
    key: &str,
    raw: &str,
) -> Result<(EditFields, ThinkingAdjustment), String> {
    let mut values = models(fields)?;
    let configured = values.contains_key(purpose);
    let mut value = values.remove(purpose).unwrap_or_else(empty_model);
    let mut all = inputs(fields)?;
    let mut input = input_draft(&all, purpose);
    let mut adjustment = ThinkingAdjustment::default();
    match key {
        "modelId" => {
            value.model_id = raw.into();
            let lower = raw.trim().to_ascii_lowercase();
            if purpose == "transcription" {
                if lower.contains("transcribe") {
                    value.transcription_mode = "transcribe".into();
                } else if lower.starts_with("gemini-") {
                    value.transcription_mode = "subtitles".into();
                }
            }
            adjustment =
                ThinkingAdjustment::normalize(&mut value, input.contains_key("thinkingBudget"));
            if adjustment.clear_budget {
                input.remove("thinkingBudget");
            }
        }
        "maxOutputTokens" => {
            input.insert(key.into(), Value::from(raw));
            if let Some(tokens) = valid_tokens(raw, 1, 1_048_576) {
                value.max_output_tokens = tokens;
                value.recommended_output_tokens = false;
            }
        }
        "thinkingBudget" => {
            input.insert(key.into(), Value::from(raw));
            if let Some(tokens) = valid_tokens(raw, 0, 65_536) {
                value.thinking_level = None;
                value.thinking_budget = Some(tokens as i32);
            }
        }
        "thinkingMode" => {
            value.thinking_level = (raw == "level").then(|| "LOW".into());
            value.thinking_budget = (raw == "budget").then_some(1024);
            input.remove("thinkingBudget");
        }
        "thinkingLevel" => {
            value.thinking_budget = None;
            value.thinking_level = Some(raw.into());
        }
        "transcriptionMode" => value.transcription_mode = raw.into(),
        "customTokens" => value.recommended_output_tokens = false,
        "standardTokens" => {
            value.recommended_output_tokens = true;
            input.remove("maxOutputTokens");
        }
        _ => return Err(format!("Unknown model form field: {key}")),
    }
    if value.recommended_output_tokens {
        value.max_output_tokens =
            recommended_tokens(purpose, &value.model_id, &value.transcription_mode);
    }
    if configured || value != empty_model() {
        values.insert(purpose.into(), value);
    }
    all.insert(purpose.into(), Value::Object(input));
    let patch = EditFields::from([
        (
            "aiModels".into(),
            serde_json::to_string(&values).map_err(|error| error.to_string())?,
        ),
        (
            "modelInputs".into(),
            serde_json::to_string(&all).map_err(|error| error.to_string())?,
        ),
    ]);
    Ok((patch, adjustment))
}
pub fn field_error(name: &str, raw: &str) -> Option<(&'static str, &'static str)> {
    if name == "retentionInput" && number(raw).is_none_or(|value| !(70.0..=97.0).contains(&value)) {
        return Some((
            "70〜97%を入力してください。",
            "Enter a retention rate from 70% to 97%.",
        ));
    }
    if name == "replayContextMs"
        && number(raw).is_none_or(|value| !(0.0..=1000.0).contains(&value) || value.fract() != 0.)
    {
        return Some((
            "0〜1000 msの整数を入力してください。",
            "Enter a whole number from 0 to 1,000 ms.",
        ));
    }
    if ["learningLanguage", "explanationLanguage"].contains(&name) && raw.trim().is_empty() {
        return Some(("言語を指定してください。", "Enter a language."));
    }
    None
}

pub fn location_patch(fields: &EditFields, raw: &str) -> Result<EditFields, String> {
    if fields
        .get("vertexLocation")
        .is_some_and(|value| value == raw)
    {
        return Ok(EditFields::new());
    }
    Ok(EditFields::from([("vertexLocation".into(), raw.into())]))
}

pub fn recommended_vertex_models_patch(fields: &EditFields) -> Result<EditFields, String> {
    let mut values = models(fields)?;
    let mut all = inputs(fields)?;
    for (purpose, model_id, transcription_mode, thinking_level) in [
        ("transcription", "gemini-3.5-transcribe", "transcribe", None),
        ("translation", "gemini-4-hydrogen", "subtitles", Some("LOW")),
        ("vocabulary", "gemini-4-neon", "subtitles", Some("MEDIUM")),
        ("explanation", "gemini-4-argon", "subtitles", Some("HIGH")),
    ] {
        let preference = AiModelPreference {
            model_id: model_id.into(),
            transcription_mode: transcription_mode.into(),
            recommended_output_tokens: true,
            max_output_tokens: recommended_tokens(purpose, model_id, transcription_mode),
            thinking_level: thinking_level.map(Into::into),
            thinking_budget: None,
        };
        all.remove(purpose);
        values.insert(purpose.into(), preference);
    }
    Ok(EditFields::from([
        (
            "aiModels".into(),
            serde_json::to_string(&values).map_err(|error| error.to_string())?,
        ),
        (
            "modelInputs".into(),
            serde_json::to_string(&all).map_err(|error| error.to_string())?,
        ),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percentage_input_keeps_incomplete_text_without_reusing_old_valid_retention() {
        let valid = retention_patch("85.5");
        assert_eq!(valid.get("retention").map(String::as_str), Some("0.855"));
        assert_eq!(
            valid.get("retentionInput").map(String::as_str),
            Some("85.5")
        );
        let invalid = retention_patch("-");
        assert_eq!(invalid.get("retention").map(String::as_str), Some("-"));
        assert_eq!(invalid.get("retentionInput").map(String::as_str), Some("-"));
    }

    #[test]
    fn model_switches_refresh_only_recommended_limits() {
        let mut fields = EditFields::new();
        let mut change = |key: &str, raw: &str| {
            fields.extend(model_patch(&fields, "transcription", key, raw).unwrap().0);
            model(&fields, "transcription")
        };
        assert_eq!(
            change("modelId", "gemini-3.5-transcribe").max_output_tokens,
            32_768
        );
        assert_eq!(change("modelId", "gemini-4-neon").max_output_tokens, 65_536);
        assert_eq!(change("maxOutputTokens", "4096").max_output_tokens, 4096);
        assert_eq!(
            change("modelId", "gemini-3.5-transcribe").max_output_tokens,
            4096
        );
        assert_eq!(change("standardTokens", "").max_output_tokens, 32_768);
        assert_eq!(change("modelId", "custom-id").max_output_tokens, 16_384);
    }

    #[test]
    fn model_token_draft_survives_partial_edit_without_mutating_the_last_valid_limit() {
        let mut fields = EditFields::new();
        fields.extend(
            model_patch(&fields, "translation", "maxOutputTokens", "1234")
                .unwrap()
                .0,
        );
        fields.extend(
            model_patch(&fields, "translation", "maxOutputTokens", "-")
                .unwrap()
                .0,
        );
        assert_eq!(model(&fields, "translation").max_output_tokens, 1234);
        let input: serde_json::Value = serde_json::from_str(&fields["modelInputs"]).unwrap();
        assert_eq!(input["translation"]["maxOutputTokens"], "-");
    }

    #[test]
    fn invalid_input_for_an_unconfigured_model_does_not_create_a_configuration() {
        let (fields, _) =
            model_patch(&EditFields::new(), "translation", "maxOutputTokens", "-").unwrap();
        let models: serde_json::Value = serde_json::from_str(&fields["aiModels"]).unwrap();
        assert!(models.as_object().unwrap().is_empty());
        let inputs: serde_json::Value = serde_json::from_str(&fields["modelInputs"]).unwrap();
        assert_eq!(inputs["translation"]["maxOutputTokens"], "-");
    }

    #[test]
    fn gemini_4_model_selection_updates_transcription_mode_and_clears_unsupported_thinking() {
        let mut fields = EditFields::new();
        fields.extend(
            model_patch(&fields, "transcription", "modelId", "gemini-4-hydrogen")
                .unwrap()
                .0,
        );
        assert_eq!(
            model(&fields, "transcription").transcription_mode,
            "subtitles"
        );
        fields.extend(
            model_patch(&fields, "explanation", "thinkingMode", "budget")
                .unwrap()
                .0,
        );
        fields.extend(
            model_patch(&fields, "explanation", "thinkingBudget", "-")
                .unwrap()
                .0,
        );
        let (patch, adjustment) =
            model_patch(&fields, "explanation", "modelId", "gemini-4-argon").unwrap();
        fields.extend(patch);
        assert!(adjustment.notice().is_some());
        assert!(
            inputs(&fields).unwrap()["explanation"]
                .get("thinkingBudget")
                .is_none()
        );
        assert_eq!(model(&fields, "explanation").thinking_budget, None);
        let recommended = recommended_vertex_models_patch(&fields).unwrap();
        assert_eq!(
            model(&recommended, "transcription").model_id,
            "gemini-3.5-transcribe"
        );
        assert_eq!(
            model(&recommended, "translation").model_id,
            "gemini-4-hydrogen"
        );
        assert_eq!(model(&recommended, "vocabulary").model_id, "gemini-4-neon");
        assert_eq!(
            model(&recommended, "explanation").model_id,
            "gemini-4-argon"
        );
    }
}
