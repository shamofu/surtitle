//! Validated provider output tied to the original source cues.
use super::{
    task::{contains_term, normalized_term, trim_term_punctuation},
    RequestTask, SceneChoice, SceneNote, SourceCue,
};
use crate::{AiError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Fixed, user-visible diagnostics; never include provider-controlled text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum OutputFailureReason {
    #[error("the response reached its output limit")]
    OutputLimit,
    #[error("the provider blocked this response")]
    Blocked,
    #[error("the response was incomplete")]
    Incomplete,
    #[error("the response was not valid JSON")]
    InvalidJson,
    #[error("the response fields did not match the requested format")]
    InvalidFields,
    #[error("the response did not match the selected expression or its sources")]
    InvalidSource,
}

impl OutputFailureReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::OutputLimit => "output_limit",
            Self::Blocked => "output_blocked",
            Self::Incomplete => "output_incomplete",
            Self::InvalidJson => "output_json",
            Self::InvalidFields => "output_fields",
            Self::InvalidSource => "output_source",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "output_limit" => Some(Self::OutputLimit),
            "output_blocked" => Some(Self::Blocked),
            "output_incomplete" => Some(Self::Incomplete),
            "output_json" => Some(Self::InvalidJson),
            "output_fields" => Some(Self::InvalidFields),
            "output_source" => Some(Self::InvalidSource),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabularyItem {
    pub term: String,
    pub meaning: String,
    pub explanation: String,
    pub example: String,
    #[serde(rename = "sourceCueIds")]
    pub source_cue_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedCue {
    #[serde(rename = "startMs")]
    pub start_ms: u64,
    #[serde(rename = "endMs")]
    pub end_ms: u64,
    pub text: String,
    #[serde(
        rename = "timingPrecision",
        default = "cue_precision",
        skip_serializing_if = "is_cue_precision"
    )]
    pub timing_precision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<surtitle_core::TranscriptReading>,
    #[serde(rename = "wordAnchors", default, skip_serializing_if = "Vec::is_empty")]
    pub word_anchors: Vec<WordAnchor>,
}

/// Original provider anchors, in source time and UTF-8 byte offsets into cue text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordAnchor {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text_start: usize,
    pub text_end: usize,
}

pub fn cue_precision() -> String {
    "cue".into()
}
pub fn is_cue_precision(value: &str) -> bool {
    value == "cue"
}

impl Default for GeneratedCue {
    fn default() -> Self {
        Self {
            start_ms: 0,
            end_ms: 0,
            text: String::new(),
            timing_precision: cue_precision(),
            reading: None,
            word_anchors: vec![],
        }
    }
}

pub(crate) fn valid_timing_metadata(
    text: &str,
    start_ms: u64,
    end_ms: u64,
    precision: &str,
    words: &[WordAnchor],
) -> bool {
    if !["cue", "source_block"].contains(&precision)
        || precision == "source_block" && !words.is_empty()
    {
        return false;
    }
    let mut previous_byte = 0;
    let mut previous_start = start_ms;
    words.iter().all(|word| {
        let valid = word.text_start >= previous_byte
            && word.text_start < word.text_end
            && word.text_end <= text.len()
            && text.is_char_boundary(word.text_start)
            && text.is_char_boundary(word.text_end)
            && text
                .get(word.text_start..word.text_end)
                .is_some_and(|token| !token.is_empty() && token.trim() == token)
            && word.start_ms >= previous_start
            && word.start_ms <= word.end_ms
            && word.end_ms <= end_ms;
        previous_byte = word.text_end;
        previous_start = word.start_ms;
        valid
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CueTranslation {
    pub id: String,
    pub translation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParsedOutput {
    #[cfg(feature = "development-validation")]
    UntimedTranscript {
        text: String,
    },
    Vocabulary {
        items: Vec<VocabularyItem>,
    },
    Translation {
        translations: Vec<CueTranslation>,
    },
    Transcript {
        cues: Vec<GeneratedCue>,
    },
    SceneStudy {
        notes: Vec<SceneNote>,
    },
    Decision {
        choices: Vec<SceneChoice>,
    },
}

pub(crate) fn parse_output(task: &RequestTask, text: &str) -> Result<ParsedOutput> {
    if matches!(
        task,
        RequestTask::Explanation { .. }
            | RequestTask::Vocabulary { .. }
            | RequestTask::Translation { .. }
            | RequestTask::SceneStudy { .. }
    ) {
        return parse_text_output(task, text)
            .map_err(|reason| AiError::Invalid(reason.to_string()));
    }
    let v: Value = serde_json::from_str(text)?;
    match task {
        #[cfg(feature = "development-validation")]
        RequestTask::TranscribeDiagnostic { .. } => Err(AiError::Invalid(
            "Untimed diagnostics require the structured transcription response".into(),
        )),
        RequestTask::Explanation { .. }
        | RequestTask::Vocabulary { .. }
        | RequestTask::Translation { .. }
        | RequestTask::SceneStudy { .. } => unreachable!("text tasks were parsed above"),
        RequestTask::Decision { .. } => Err(AiError::Invalid(
            "Decisions require structured choice responses".into(),
        )),
        RequestTask::AudioTranscription { audio, .. }
        | RequestTask::TranscribePreview { audio, .. } => {
            let mut cues: Vec<GeneratedCue> = serde_json::from_value(
                v.get("cues")
                    .cloned()
                    .ok_or_else(|| AiError::Invalid("Missing subtitle cues".into()))?,
            )?;
            let mut previous_start = 0;
            for c in &mut cues {
                // General audio JSON cannot assert word-level provenance.
                c.timing_precision = cue_precision();
                c.reading = None;
                c.word_anchors.clear();
                if c.start_ms >= c.end_ms
                    || c.end_ms > audio.duration_ms
                    || c.start_ms < previous_start
                    || c.text.trim().is_empty()
                {
                    return Err(AiError::Invalid(
                        "Generated subtitle timing is invalid; source review is required".into(),
                    ));
                }
                previous_start = c.start_ms;
                c.start_ms = audio
                    .source_start_ms
                    .checked_add(c.start_ms)
                    .ok_or_else(|| {
                        AiError::Invalid("Generated subtitle timestamp overflow".into())
                    })?;
                c.end_ms = audio.source_start_ms.checked_add(c.end_ms).ok_or_else(|| {
                    AiError::Invalid("Generated subtitle timestamp overflow".into())
                })?;
            }
            Ok(ParsedOutput::Transcript { cues })
        }
    }
}

fn resolve_cue_id<'a>(raw: &str, cues: &'a [SourceCue]) -> Option<&'a str> {
    let trimmed = raw.trim();
    if let Some(cue) = cues.iter().find(|cue| cue.id == trimmed) {
        return Some(cue.id.as_str());
    }
    let number = trimmed
        .strip_prefix('S')
        .or_else(|| trimmed.strip_prefix('s'))
        .unwrap_or(trimmed);
    if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(one_based) = number.parse::<usize>() {
            if one_based >= 1 && one_based <= cues.len() {
                return Some(cues[one_based - 1].id.as_str());
            }
        }
    }
    None
}

fn valid_vocabulary_fields(item: &VocabularyItem) -> bool {
    !(item.term.trim().is_empty()
        || item.term.len() >= 4096
        || [&item.meaning, &item.explanation, &item.example]
            .iter()
            .any(|field| field.trim().is_empty() || field.len() >= 64 * 1024))
}

fn dedup_resolved_ids(
    raw_ids: &[String],
    cues: &[SourceCue],
    allow_unknown: bool,
) -> Option<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(raw_ids.len());
    for raw in raw_ids {
        match resolve_cue_id(raw, cues) {
            Some(resolved) => {
                if seen.insert(resolved) {
                    out.push(resolved.to_owned());
                }
            }
            None if allow_unknown => continue,
            None => return None,
        }
    }
    Some(out)
}

/// Validation diagnostics remain separate from the post-settlement error used
/// by execution: a parser failure alone never authorizes another paid request.
pub(crate) fn parse_text_output(
    task: &RequestTask,
    text: &str,
) -> std::result::Result<ParsedOutput, OutputFailureReason> {
    use OutputFailureReason::{InvalidFields, InvalidJson, InvalidSource};
    let value: Value = serde_json::from_str(text).map_err(|_| InvalidJson)?;
    match task {
        RequestTask::Explanation { term, cues, .. } => {
            let items: Vec<VocabularyItem> =
                serde_json::from_value(value.get("items").cloned().ok_or(InvalidFields)?)
                    .map_err(|_| InvalidFields)?;
            if items.is_empty() {
                return Err(InvalidFields);
            }
            let expected_norm = normalized_term(term);
            let expected_trimmed = trim_term_punctuation(&expected_norm);
            let term_matches = |candidate: &str| {
                let norm = normalized_term(candidate);
                norm == expected_norm
                    || (!expected_trimmed.is_empty()
                        && trim_term_punctuation(&norm) == expected_trimmed)
            };
            let mut chosen = items
                .iter()
                .find(|item| term_matches(&item.term))
                .unwrap_or(&items[0])
                .clone();
            if !valid_vocabulary_fields(&chosen) {
                return Err(InvalidFields);
            }
            let mut resolved =
                dedup_resolved_ids(&chosen.source_cue_ids, cues, false).ok_or(InvalidSource)?;
            if resolved.is_empty() && cues.len() == 1 && chosen.source_cue_ids.is_empty() {
                resolved.push(cues[0].id.clone());
            }
            if resolved.is_empty() || !term_matches(&chosen.term) {
                return Err(InvalidSource);
            }
            let cited: Vec<_> = cues
                .iter()
                .filter(|cue| resolved.contains(&cue.id))
                .cloned()
                .collect();
            if !contains_term(&cited, term) {
                return Err(InvalidSource);
            }
            chosen.source_cue_ids = resolved;
            chosen.term = term.clone();
            Ok(ParsedOutput::Vocabulary {
                items: vec![chosen],
            })
        }
        RequestTask::Vocabulary {
            cues, max_items, ..
        } => {
            let raw_items: Vec<VocabularyItem> =
                serde_json::from_value(value.get("items").cloned().ok_or(InvalidFields)?)
                    .map_err(|_| InvalidFields)?;
            if raw_items.is_empty() {
                return Ok(ParsedOutput::Vocabulary { items: Vec::new() });
            }
            let mut accepted = Vec::with_capacity(raw_items.len().min(usize::from(*max_items)));
            let mut saw_invalid_fields = false;
            let mut saw_invalid_source = false;
            for mut item in raw_items {
                if !valid_vocabulary_fields(&item) {
                    saw_invalid_fields = true;
                    continue;
                }
                let Some(resolved) = dedup_resolved_ids(&item.source_cue_ids, cues, true) else {
                    saw_invalid_source = true;
                    continue;
                };
                if resolved.is_empty() {
                    saw_invalid_source = true;
                    continue;
                }
                item.source_cue_ids = resolved;
                accepted.push(item);
                if accepted.len() >= usize::from(*max_items) {
                    break;
                }
            }
            if accepted.is_empty() {
                return Err(if saw_invalid_fields && !saw_invalid_source {
                    InvalidFields
                } else {
                    InvalidSource
                });
            }
            Ok(ParsedOutput::Vocabulary { items: accepted })
        }
        RequestTask::SceneStudy {
            learning_language,
            scenes,
            focus,
            ..
        } => super::scene::parse_study_notes(learning_language, scenes, focus.as_deref(), &value),
        RequestTask::Translation { cues, .. } => {
            let mut translations: Vec<CueTranslation> =
                serde_json::from_value(value.get("translations").cloned().ok_or(InvalidFields)?)
                    .map_err(|_| InvalidFields)?;
            let mut seen = std::collections::HashSet::with_capacity(translations.len());
            for item in &mut translations {
                let Some(resolved) = resolve_cue_id(&item.id, cues) else {
                    return Err(InvalidSource);
                };
                if !seen.insert(resolved) {
                    return Err(InvalidSource);
                }
                item.id = resolved.to_owned();
            }
            if translations.len() != cues.len() {
                return Err(InvalidSource);
            }
            if translations
                .iter()
                .any(|cue| cue.translation.trim().is_empty())
            {
                return Err(InvalidFields);
            }
            Ok(ParsedOutput::Translation { translations })
        }
        _ => Err(InvalidFields),
    }
}
