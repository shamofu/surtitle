//! Context-aware text block planning for translation, vocabulary, and explanation tasks.
use crate::SourceCue;
use std::collections::HashSet;

const SENTENCE_GAP_MS: u64 = 2_000;
const TOPIC_GAP_MS: u64 = 4_000;

/// Conservative token estimate for mixed ASCII / CJK subtitle text without external tokenizers.
pub fn estimate_text_tokens(text: &str) -> u64 {
    let mut ascii = 0u64;
    let mut non_ascii = 0u64;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    ascii.div_ceil(4) + (non_ascii * 3).div_ceil(2)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    pub cues: Vec<SourceCue>,
    pub context_cues: Vec<SourceCue>,
    pub char_count: usize,
    pub estimated_input_tokens: u64,
    pub recommended_max_items: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextBlockPolicy {
    pub max_cues: usize,
    pub max_chars: usize,
    pub max_input_tokens: u64,
    pub context_before_cues: usize,
    pub context_after_cues: usize,
    pub context_before_chars: usize,
    pub context_after_chars: usize,
    pub hard_max_bytes: usize,
}

impl TextBlockPolicy {
    pub const TRANSLATION: Self = Self {
        max_cues: 16,
        max_chars: 1_600,
        max_input_tokens: 1_200,
        context_before_cues: 4,
        context_after_cues: 4,
        context_before_chars: 600,
        context_after_chars: 600,
        hard_max_bytes: 80_000,
    };

    pub const VOCABULARY: Self = Self {
        max_cues: 20,
        max_chars: 1_800,
        max_input_tokens: 1_400,
        context_before_cues: 3,
        context_after_cues: 3,
        context_before_chars: 500,
        context_after_chars: 500,
        hard_max_bytes: 80_000,
    };

    pub const EXPLANATION: Self = Self {
        max_cues: 12,
        max_chars: 2_000,
        max_input_tokens: 1_600,
        context_before_cues: 5,
        context_after_cues: 5,
        context_before_chars: 800,
        context_after_chars: 800,
        hard_max_bytes: 80_000,
    };
}

#[derive(Debug, Clone)]
struct ContextUnit {
    cues: Vec<SourceCue>,
    chars: usize,
    tokens: u64,
    bytes: usize,
    strong_break_after: bool,
}

fn cue_wire_bytes(cue: &SourceCue) -> usize {
    cue.text.len() + 64
}

fn group_context_units(cues: &[SourceCue]) -> Vec<ContextUnit> {
    if cues.is_empty() {
        return Vec::new();
    }
    let mut units = Vec::new();
    let mut current: Vec<SourceCue> = Vec::new();
    let mut group_end = 0u64;
    let mut terminal_at_end = false;

    for (index, cue) in cues.iter().enumerate() {
        if current.is_empty() {
            group_end = cue.end_ms;
            terminal_at_end = terminal_punctuation(&cue.text);
        } else if cue.end_ms > group_end {
            terminal_at_end = terminal_punctuation(&cue.text);
        } else if cue.end_ms == group_end {
            terminal_at_end &= terminal_punctuation(&cue.text);
        }
        group_end = group_end.max(cue.end_ms);
        current.push(cue.clone());

        let next = cues.get(index + 1);
        let gap_ms = next.map_or(0, |n| n.start_ms.saturating_sub(group_end));
        let overlapping_next = next.is_some_and(|n| n.start_ms < group_end);
        let boundary = if next.is_none() {
            true
        } else if overlapping_next {
            false
        } else {
            terminal_at_end || gap_ms >= SENTENCE_GAP_MS
        };

        if boundary {
            let chars = current.iter().map(|c| c.text.chars().count()).sum();
            let tokens = current
                .iter()
                .map(|c| estimate_text_tokens(&c.text) + 12)
                .sum();
            let bytes = current.iter().map(cue_wire_bytes).sum();
            units.push(ContextUnit {
                cues: std::mem::take(&mut current),
                chars,
                tokens,
                bytes,
                strong_break_after: gap_ms >= TOPIC_GAP_MS,
            });
        }
    }
    units
}

fn split_oversized_unit(unit: ContextUnit, policy: TextBlockPolicy) -> Vec<Vec<SourceCue>> {
    if unit.cues.len() <= 1
        || (unit.cues.len() <= policy.max_cues
            && unit.chars <= policy.max_chars
            && unit.tokens <= policy.max_input_tokens
            && unit.bytes <= policy.hard_max_bytes)
    {
        return vec![unit.cues];
    }
    let mut parts = Vec::new();
    let mut current = Vec::new();
    let mut chars = 0usize;
    let mut tokens = 0u64;
    let mut bytes = 0usize;
    for cue in unit.cues {
        let c_chars = cue.text.chars().count();
        let c_tokens = estimate_text_tokens(&cue.text) + 12;
        let c_bytes = cue_wire_bytes(&cue);
        let would_exceed = !current.is_empty()
            && (current.len() + 1 > policy.max_cues
                || chars + c_chars > policy.max_chars
                || tokens + c_tokens > policy.max_input_tokens
                || bytes + c_bytes > policy.hard_max_bytes);
        if would_exceed {
            parts.push(std::mem::take(&mut current));
            chars = 0;
            tokens = 0;
            bytes = 0;
        }
        current.push(cue);
        chars += c_chars;
        tokens += c_tokens;
        bytes += c_bytes;
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Pack cues into context-preserving blocks bounded by cue count, text length,
/// estimated tokens, and wire byte limit, attaching bounded surrounding context.
pub fn plan_text_blocks(
    all_usable: &[SourceCue],
    selected: &[SourceCue],
    policy: TextBlockPolicy,
) -> Vec<TextBlock> {
    if selected.is_empty() {
        return Vec::new();
    }
    let units = group_context_units(selected);
    let mut raw_groups: Vec<Vec<SourceCue>> = Vec::new();
    let mut current: Vec<SourceCue> = Vec::new();
    let mut chars = 0usize;
    let mut tokens = 0u64;
    let mut bytes = 0usize;

    for unit in units {
        let oversized = unit.cues.len() > policy.max_cues
            || unit.chars > policy.max_chars
            || unit.tokens > policy.max_input_tokens
            || unit.bytes > policy.hard_max_bytes;
        if oversized {
            if !current.is_empty() {
                raw_groups.push(std::mem::take(&mut current));
                chars = 0;
                tokens = 0;
                bytes = 0;
            }
            raw_groups.extend(split_oversized_unit(unit, policy));
            continue;
        }
        let would_exceed = !current.is_empty()
            && (current.len() + unit.cues.len() > policy.max_cues
                || chars + unit.chars > policy.max_chars
                || tokens + unit.tokens > policy.max_input_tokens
                || bytes + unit.bytes > policy.hard_max_bytes);
        if would_exceed {
            raw_groups.push(std::mem::take(&mut current));
            chars = 0;
            tokens = 0;
            bytes = 0;
        }
        chars += unit.chars;
        tokens += unit.tokens;
        bytes += unit.bytes;
        let strong_break = unit.strong_break_after;
        current.extend(unit.cues);
        if strong_break && (current.len() >= policy.max_cues / 2 || chars >= policy.max_chars / 2) {
            raw_groups.push(std::mem::take(&mut current));
            chars = 0;
            tokens = 0;
            bytes = 0;
        }
    }
    if !current.is_empty() {
        raw_groups.push(current);
    }

    raw_groups
        .into_iter()
        .map(|cues| build_block(all_usable, cues, policy))
        .collect()
}

/// Focus an explanation request around the sentence units containing `term` when the
/// user selected a broad range, moving extra surrounding cues into `context_cues`.
pub fn plan_explanation_block(
    all_usable: &[SourceCue],
    selected: &[SourceCue],
    term: &str,
) -> TextBlock {
    let policy = TextBlockPolicy::EXPLANATION;
    let total_chars: usize = selected.iter().map(|c| c.text.chars().count()).sum();
    let total_bytes: usize = selected.iter().map(cue_wire_bytes).sum();
    if selected.len() <= policy.max_cues
        && total_chars <= policy.max_chars
        && total_bytes <= policy.hard_max_bytes
    {
        return build_block(all_usable, selected.to_vec(), policy);
    }

    let units = group_context_units(selected);
    let mut focused: Option<Vec<SourceCue>> = None;
    for unit in &units {
        if crate::models::contains_term_flexible(&unit.cues, term) {
            focused = Some(unit.cues.clone());
            break;
        }
    }
    if focused.is_none() {
        for window in units.windows(2) {
            let mut combined = window[0].cues.clone();
            combined.extend(window[1].cues.iter().cloned());
            if crate::models::contains_term_flexible(&combined, term) {
                focused = Some(combined);
                break;
            }
        }
    }
    let cues = match focused {
        Some(cues) if cues.iter().map(cue_wire_bytes).sum::<usize>() <= policy.hard_max_bytes => {
            cues
        }
        _ => selected.to_vec(),
    };
    build_block(all_usable, cues, policy)
}

fn build_block(
    all_usable: &[SourceCue],
    cues: Vec<SourceCue>,
    policy: TextBlockPolicy,
) -> TextBlock {
    let char_count: usize = cues.iter().map(|c| c.text.chars().count()).sum();
    let estimated_input_tokens: u64 = cues
        .iter()
        .map(|c| estimate_text_tokens(&c.text) + 12)
        .sum();
    let context_cues = bounded_surrounding_context(all_usable, &cues, policy);
    let recommended_max_items = recommended_vocabulary_items(char_count, cues.len());
    TextBlock {
        cues,
        context_cues,
        char_count,
        estimated_input_tokens,
        recommended_max_items,
    }
}

pub fn recommended_vocabulary_items(char_count: usize, cue_count: usize) -> u16 {
    if char_count <= 300 && cue_count <= 4 {
        4
    } else if char_count <= 900 && cue_count <= 10 {
        6
    } else {
        8
    }
}

pub fn bounded_surrounding_context(
    all_usable: &[SourceCue],
    target: &[SourceCue],
    policy: TextBlockPolicy,
) -> Vec<SourceCue> {
    let Some(first_id) = target.first().map(|c| c.id.as_str()) else {
        return Vec::new();
    };
    let Some(last_id) = target.last().map(|c| c.id.as_str()) else {
        return Vec::new();
    };
    let Some(first_idx) = all_usable.iter().position(|c| c.id == first_id) else {
        return Vec::new();
    };
    let Some(last_idx) = all_usable.iter().rposition(|c| c.id == last_id) else {
        return Vec::new();
    };
    let target_ids: HashSet<&str> = target.iter().map(|c| c.id.as_str()).collect();
    let target_bytes: usize = target.iter().map(cue_wire_bytes).sum();
    let remaining_bytes = policy.hard_max_bytes.saturating_sub(target_bytes);
    let mut used_bytes = 0usize;

    let mut before_rev = Vec::new();
    let mut before_chars = 0usize;
    for cue in all_usable[..first_idx].iter().rev() {
        if before_rev.len() >= policy.context_before_cues {
            break;
        }
        if target_ids.contains(cue.id.as_str()) {
            continue;
        }
        let c_chars = cue.text.chars().count();
        let c_bytes = cue_wire_bytes(cue);
        if (!before_rev.is_empty() && before_chars + c_chars > policy.context_before_chars)
            || used_bytes + c_bytes > remaining_bytes
        {
            break;
        }
        before_chars += c_chars;
        used_bytes += c_bytes;
        before_rev.push(cue.clone());
    }
    before_rev.reverse();

    let mut after = Vec::new();
    let mut after_chars = 0usize;
    let after_start = (last_idx + 1).min(all_usable.len());
    for cue in &all_usable[after_start..] {
        if after.len() >= policy.context_after_cues {
            break;
        }
        if target_ids.contains(cue.id.as_str()) {
            continue;
        }
        let c_chars = cue.text.chars().count();
        let c_bytes = cue_wire_bytes(cue);
        if (!after.is_empty() && after_chars + c_chars > policy.context_after_chars)
            || used_bytes + c_bytes > remaining_bytes
        {
            break;
        }
        after_chars += c_chars;
        used_bytes += c_bytes;
        after.push(cue.clone());
    }

    before_rev.extend(after);
    before_rev
}

fn terminal_punctuation(text: &str) -> bool {
    let mut end = text.trim();
    loop {
        let trimmed = end.trim_end_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\''
                        | '”'
                        | '’'
                        | ')'
                        | ']'
                        | '}'
                        | '」'
                        | '』'
                        | '）'
                        | '】'
                        | '》'
                        | '〉'
                )
        });
        if trimmed != end {
            end = trimmed;
            continue;
        }
        break;
    }
    if end.ends_with([
        '!', '?', '。', '！', '？', '…', '؟', '۔', '।', '॥', '｡', '．',
    ]) {
        return true;
    }
    if !end.ends_with('.') {
        return false;
    }
    let token = end.rsplit(char::is_whitespace).next().unwrap_or(end);
    let token = token.trim_start_matches(|c: char| !c.is_alphanumeric());
    if [
        "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
    ]
    .iter()
    .any(|abbr| token.eq_ignore_ascii_case(abbr))
    {
        return false;
    }
    let letters = token.trim_end_matches('.');
    !(!letters.is_empty()
        && letters
            .split('.')
            .all(|part| part.len() == 1 && part.as_bytes()[0].is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(id: &str, start_ms: u64, end_ms: u64, text: &str) -> SourceCue {
        SourceCue {
            id: id.into(),
            start_ms,
            end_ms,
            text: text.into(),
        }
    }

    #[test]
    fn sentence_fragments_stay_in_the_same_block_and_split_at_boundaries() {
        let mut all = Vec::new();
        for i in 0..10u64 {
            let base = i * 4000;
            all.push(cue(
                &format!("u-{i}-a"),
                base,
                base + 1500,
                "We are going to look",
            ));
            all.push(cue(
                &format!("u-{i}-b"),
                base + 1600,
                base + 3000,
                "forward to the next step.",
            ));
        }
        let blocks = plan_text_blocks(&all, &all, TextBlockPolicy::TRANSLATION);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].cues.len(), 16);
        assert_eq!(blocks[1].cues.len(), 4);
        assert!(blocks[0].cues.last().unwrap().text.ends_with('.'));
        assert!(!blocks[0].context_cues.is_empty());
        assert!(!blocks[1].context_cues.is_empty());
    }

    #[test]
    fn long_text_cues_split_by_character_budget_and_scale_vocabulary_items() {
        let all: Vec<_> = (0..10u64)
            .map(|i| {
                cue(
                    &format!("long-{i}"),
                    i * 5000,
                    i * 5000 + 4000,
                    &format!("{}。", "あ".repeat(400)),
                )
            })
            .collect();
        let blocks = plan_text_blocks(&all, &all, TextBlockPolicy::VOCABULARY);
        assert!(blocks.len() >= 3);
        for block in &blocks {
            assert!(block.char_count <= TextBlockPolicy::VOCABULARY.max_chars);
            assert!((4..=8).contains(&block.recommended_max_items));
        }
    }

    #[test]
    fn topic_pause_splits_reasonably_full_block_cleanly() {
        let mut all = Vec::new();
        for i in 0..12u64 {
            let start = if i < 9 { i * 2000 } else { 30_000 + i * 2000 };
            all.push(cue(&format!("c-{i}"), start, start + 1500, "Short line."));
        }
        let blocks = plan_text_blocks(&all, &all, TextBlockPolicy::TRANSLATION);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].cues.len(), 9);
        assert_eq!(blocks[1].cues.len(), 3);
    }

    #[test]
    fn explanation_focuses_on_matching_sentence_unit_when_selection_is_broad() {
        let mut all = Vec::new();
        for i in 0..25u64 {
            let text = if i == 12 {
                "We should look forward to this trip."
            } else {
                "Another unrelated sentence for context."
            };
            all.push(cue(&format!("e-{i}"), i * 2000, i * 2000 + 1500, text));
        }
        let block = plan_explanation_block(&all, &all, "look forward to");
        assert_eq!(block.cues.len(), 1);
        assert_eq!(block.cues[0].id, "e-12");
        assert!(!block.context_cues.is_empty());
        assert!(block.context_cues.iter().all(|c| c.id != "e-12"));
    }
}
