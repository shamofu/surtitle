//! Local-fallback parser and diagnostics for Vertex Transcribe word timings.
//! Valid word anchors remain timed `cue` rows; only invalid/unaligned spans
//! become readable untimed rows with their original submitted audio extent.
use super::{duration_ms, duration_ns, invalid, is_separator_char, only_separators, ParserVersion};
use crate::{AudioAttachment, GeneratedCue, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const RESYNC_WINDOW_BYTES: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptTimingDiagnostics {
    pub total_words: usize,
    pub valid_anchors: usize,
    pub timed_cues: usize,
    pub source_blocks: usize,
    pub missing_words: bool,
    pub reversed_time: usize,
    pub out_of_order: usize,
    pub outside_audio: usize,
    pub unaligned_words: usize,
    pub invalid_offset: usize,
    pub overlong_words: usize,
}

#[derive(Debug, Clone, Copy)]
struct WordAnchorRaw {
    start_ms: u64,
    end_ms: u64,
    start_ns: u128,
    text_start: usize,
    text_end: usize,
}

pub fn diagnose_transcribe_response(
    duration_ms: u64,
    response: &Value,
) -> Option<TranscriptTimingDiagnostics> {
    let parts = response
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)?;
    if response.get("candidates")?.as_array()?.len() != 1
        || response["candidates"][0]["finishReason"] != "STOP"
    {
        return None;
    }
    let audio = AudioAttachment {
        path: std::path::PathBuf::new(),
        sha256: String::new(),
        byte_len: 1,
        mime_type: "audio/flac".into(),
        source_start_ms: 0,
        duration_ms,
    };
    super::parse_transcribe_parts_detailed(&audio, parts, ParserVersion::Current)
        .ok()
        .map(|(_, diagnostics)| diagnostics)
}

impl TranscriptTimingDiagnostics {
    pub(super) fn add_words(&mut self, part: Self) {
        self.total_words += part.total_words;
        self.valid_anchors += part.valid_anchors;
        self.missing_words |= part.missing_words;
        self.reversed_time += part.reversed_time;
        self.out_of_order += part.out_of_order;
        self.outside_audio += part.outside_audio;
        self.unaligned_words += part.unaligned_words;
        self.invalid_offset += part.invalid_offset;
        self.overlong_words += part.overlong_words;
    }
}

/// Each structured part has its own word array, but every offset uses the same
/// submitted audio clock. A rewind between parts cannot change the text order.
pub(super) fn check_part_order(
    audio: &AudioAttachment,
    rows: &mut Vec<GeneratedCue>,
) -> Result<usize> {
    if rows
        .iter()
        .filter(|row| row.timing_precision == "cue")
        .map(|r| r.start_ms)
        .is_sorted()
    {
        return Ok(0);
    }
    let timed = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (r.timing_precision == "cue").then_some(i))
        .collect::<Vec<_>>();
    let retained = longest_non_decreasing(&timed, |index| rows[index].start_ms);
    let mut retained = retained.into_iter().peekable();
    let mut removed_words = 0;
    for (index, mut row) in std::mem::take(rows).into_iter().enumerate() {
        if retained.next_if_eq(&index).is_some() {
            rows.push(row);
        } else if row.timing_precision == "cue" {
            removed_words += row.word_anchors.len();
            for line in reading_lines(&row.text) {
                if rows.len() >= super::MAX_TRANSCRIBE_WORDS {
                    return Err(invalid("too many transcript rows"));
                }
                rows.push(whole_chunk_source_block(audio, line)?);
            }
        } else {
            // A listening hint may have depended on one of the rejected anchors.
            if let Some(reading) = &mut row.reading {
                reading.listen_range_ms = None;
            }
            rows.push(row);
        }
    }
    if rows.len() > super::MAX_TRANSCRIBE_WORDS {
        return Err(invalid("too many transcript rows"));
    }
    Ok(removed_words)
}

pub(super) fn whole_chunk_source_block(
    audio: &AudioAttachment,
    text: &str,
) -> Result<GeneratedCue> {
    Ok(GeneratedCue {
        start_ms: audio.source_start_ms,
        end_ms: audio
            .source_start_ms
            .checked_add(audio.duration_ms)
            .ok_or_else(|| invalid("timestamp overflow"))?,
        text: text.to_owned(),
        reading: None,
        timing_precision: "source_block".into(),
        word_anchors: vec![],
    })
}

pub(super) fn parse_transcribe_part_local(
    audio: &AudioAttachment,
    text: &str,
    tx: &Value,
    version: ParserVersion,
) -> Result<(Vec<GeneratedCue>, TranscriptTimingDiagnostics)> {
    let (rows, mut diagnostics) = parse_word_rows(audio, text, tx, version)?;
    if version == ParserVersion::V3 {
        return Ok((rows, diagnostics));
    }
    let mut result = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.timing_precision != "source_block" {
            result.push(row.clone());
            continue;
        }
        // These neighbors bound a place to listen. They never time the missing text.
        let listen = index
            .checked_sub(1)
            .and_then(|i| rows.get(i))
            .zip(rows.get(index + 1))
            .filter(|(a, b)| {
                a.timing_precision == "cue" && b.timing_precision == "cue" && a.end_ms < b.start_ms
            })
            .map(|(a, b)| [a.end_ms, b.start_ms]);
        for line in reading_lines(&row.text) {
            if result.len() >= super::MAX_TRANSCRIBE_WORDS {
                return Err(invalid("too many transcript rows"));
            }
            let mut block = whole_chunk_source_block(audio, line)?;
            block.reading = Some(surtitle_core::TranscriptReading {
                submission_start_ms: block.start_ms,
                submission_end_ms: block.end_ms,
                ordinal: 0,
                listen_range_ms: listen,
            });
            result.push(block);
        }
    }
    diagnostics.source_blocks = result
        .iter()
        .filter(|r| r.timing_precision == "source_block")
        .count();
    Ok((result, diagnostics))
}

/// Preserve punctuation and Unicode boundaries. Bound a line even when the model omitted punctuation.
fn reading_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text.trim();
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = rest.len();
        let mut space = None;
        for (count, (i, ch)) in rest.char_indices().enumerate() {
            if count >= 160 {
                end = space.filter(|&i| i > 0).unwrap_or(i);
                break;
            }
            if ch.is_whitespace() {
                space = Some(i);
            }
            if matches!(ch, '\n' | '。' | '！' | '？' | '!' | '?' | '।' | '｡' | '．')
                || ch == '.' && rest[i + 1..].chars().next().is_none_or(char::is_whitespace)
            {
                end = i + ch.len_utf8();
                // Attach closing quotes/punctuation to the sentence they terminate.
                end += rest[end..]
                    .chars()
                    .take(159 - count)
                    .take_while(|c| {
                        matches!(
                            c,
                            '」' | '』'
                                | '”'
                                | '’'
                                | '"'
                                | ')'
                                | '）'
                                | '!'
                                | '?'
                                | '！'
                                | '？'
                                | '.'
                        )
                    })
                    .map(char::len_utf8)
                    .sum::<usize>();
                break;
            }
        }
        let (line, tail) = rest.split_at(end);
        rest = tail.trim_start();
        Some(line.trim_end())
    })
}

fn parse_word_rows(
    audio: &AudioAttachment,
    text: &str,
    tx: &Value,
    version: ParserVersion,
) -> Result<(Vec<GeneratedCue>, TranscriptTimingDiagnostics)> {
    let mut diag = TranscriptTimingDiagnostics::default();
    let Some(words) = tx.get("words").and_then(Value::as_array) else {
        diag.missing_words = true;
        diag.source_blocks = 1;
        return Ok((vec![whole_chunk_source_block(audio, text)?], diag));
    };
    diag.total_words = words.len();
    if words.is_empty() {
        diag.missing_words = true;
        diag.source_blocks = 1;
        return Ok((vec![whole_chunk_source_block(audio, text)?], diag));
    }
    let mut candidates: Vec<WordAnchorRaw> = Vec::with_capacity(words.len());
    let mut cursor = 0usize;
    let mapped = (version == ParserVersion::Current).then(|| align_unambiguous(text, words));
    for (wi, word) in words.iter().enumerate() {
        let Some(token) = word
            .get("word")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            diag.unaligned_words += 1;
            continue;
        };
        let aligned = match &mapped {
            Some(positions) => positions[wi].map(|found| (found, found + token.len(), true)),
            None => align_word(text, cursor, token),
        };
        let Some((found, end_byte, strict)) = aligned else {
            diag.unaligned_words += 1;
            continue;
        };
        if !strict {
            diag.unaligned_words += 1;
        }
        cursor = end_byte;
        let (Ok(start_ms), Ok(end_ms), Ok(start_ns), Ok(end_ns)) = (
            duration_ms(word.get("startOffset"), false),
            duration_ms(word.get("endOffset"), true),
            duration_ns(word.get("startOffset")),
            duration_ns(word.get("endOffset")),
        ) else {
            diag.invalid_offset += 1;
            continue;
        };
        if start_ns > end_ns {
            diag.reversed_time += 1;
            continue;
        }
        if end_ms > audio.duration_ms {
            diag.outside_audio += 1;
            continue;
        }
        if version == ParserVersion::Current && end_ms.saturating_sub(start_ms) > 12_000 {
            diag.overlong_words += 1;
            continue;
        }
        candidates.push(WordAnchorRaw {
            start_ms,
            end_ms,
            start_ns,
            text_start: found,
            text_end: end_byte,
        });
    }
    let valid_anchors = longest_non_decreasing(&candidates, |anchor| anchor.start_ns);
    diag.out_of_order = candidates.len().saturating_sub(valid_anchors.len());
    diag.valid_anchors = valid_anchors.len();
    if valid_anchors.is_empty() {
        diag.source_blocks = 1;
        return Ok((vec![whole_chunk_source_block(audio, text)?], diag));
    }
    partition_and_build(audio, text, &valid_anchors, diag, version)
}

fn partition_and_build(
    audio: &AudioAttachment,
    text: &str,
    valid_anchors: &[WordAnchorRaw],
    mut diag: TranscriptTimingDiagnostics,
    version: ParserVersion,
) -> Result<(Vec<GeneratedCue>, TranscriptTimingDiagnostics)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut run_start = 0usize;
    for i in 0..valid_anchors.len() {
        let end_of_run = if i + 1 == valid_anchors.len() {
            true
        } else {
            let (left, right) = (valid_anchors[i], valid_anchors[i + 1]);
            !only_separators(&text[left.text_end..right.text_start])
                || version == ParserVersion::Current
                    && (left.start_ms == left.end_ms || right.start_ms == right.end_ms)
                    && right.start_ms.saturating_sub(left.end_ms) >= 800
        };
        if end_of_run {
            runs.push((run_start, i));
            run_start = i + 1;
        }
    }
    let mut cues = Vec::new();
    let mut text_cursor = 0usize;
    let mut prev_valid_end_ms: u64 = 0;

    for (run_idx, &(r_start, r_end)) in runs.iter().enumerate() {
        let first_anchor = valid_anchors[r_start];
        let leading_gap = &text[text_cursor..first_anchor.text_start];
        if !only_separators(leading_gap) {
            let trimmed = leading_gap.trim();
            if !trimmed.is_empty() {
                cues.push(bounded_source_block(
                    audio,
                    prev_valid_end_ms,
                    first_anchor.start_ms,
                    trimmed,
                )?);
            }
            text_cursor = first_anchor.text_start;
        }
        let run_text_start = text_cursor;
        let run_text_end = if run_idx + 1 < runs.len() {
            let next_first = valid_anchors[runs[run_idx + 1].0];
            trailing_separator_end(text, valid_anchors[r_end].text_end, next_first.text_start)
        } else if only_separators(&text[valid_anchors[r_end].text_end..]) {
            text.len()
        } else {
            trailing_separator_end(text, valid_anchors[r_end].text_end, text.len())
        };
        let run_slice = &valid_anchors[r_start..=r_end];
        let next_valid_start_ms = runs
            .get(run_idx + 1)
            .map(|(ns, _)| valid_anchors[*ns].start_ms)
            .unwrap_or(audio.duration_ms);
        match build_timed_cues_for_run(
            audio,
            text,
            run_slice,
            run_text_start,
            run_text_end,
            version,
        )? {
            Some(timed) => cues.extend(timed),
            None => {
                let trimmed = text[run_text_start..run_text_end].trim();
                if !trimmed.is_empty() {
                    cues.push(bounded_source_block(
                        audio,
                        prev_valid_end_ms,
                        next_valid_start_ms,
                        trimmed,
                    )?);
                }
            }
        }
        prev_valid_end_ms = run_slice
            .iter()
            .map(|a| a.end_ms)
            .max()
            .unwrap_or(prev_valid_end_ms);
        text_cursor = run_text_end;
    }

    if text_cursor < text.len() {
        let trailing = text[text_cursor..].trim();
        if !trailing.is_empty() {
            cues.push(bounded_source_block(
                audio,
                prev_valid_end_ms,
                audio.duration_ms,
                trailing,
            )?);
        }
    }

    if cues.is_empty() {
        cues.push(whole_chunk_source_block(audio, text)?);
    }
    diag.timed_cues = cues.iter().filter(|c| c.timing_precision == "cue").count();
    diag.source_blocks = cues
        .iter()
        .filter(|c| c.timing_precision == "source_block")
        .count();
    Ok((cues, diag))
}

fn align_word(text: &str, cursor: usize, token: &str) -> Option<(usize, usize, bool)> {
    let rest = &text[cursor..];
    let mut sep_end = cursor;
    for ch in rest.chars() {
        if is_separator_char(ch) {
            sep_end += ch.len_utf8();
        } else {
            break;
        }
    }
    if text[sep_end..].starts_with(token) {
        return Some((sep_end, sep_end + token.len(), true));
    }
    let mut window_end = (cursor + RESYNC_WINDOW_BYTES).min(text.len());
    while window_end < text.len() && !text.is_char_boundary(window_end) {
        window_end += 1;
    }
    let found = text[cursor..window_end].find(token).map(|p| cursor + p)?;
    let strict = only_separators(&text[cursor..found]);
    Some((found, found + token.len(), strict))
}

/// Match from both ends. A repeated word with different candidate positions
/// has no trustworthy text offset. Indexing first characters also allows a
/// long stretch of unaligned text without rescanning it for every token.
fn align_unambiguous(text: &str, words: &[Value]) -> Vec<Option<usize>> {
    let mut starts = std::collections::HashMap::<char, Vec<usize>>::new();
    for (i, ch) in text.char_indices() {
        starts.entry(ch).or_default().push(i);
    }
    let mut positions = vec![None; words.len()];
    for reverse in [false, true] {
        let mut boundary = if reverse { text.len() } else { 0 };
        for index in 0..words.len() {
            let i = if reverse {
                words.len() - 1 - index
            } else {
                index
            };
            let Some(token) = words[i]
                .get("word")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(places) = token.chars().next().and_then(|ch| starts.get(&ch)) else {
                continue;
            };
            let matches = |&at: &usize| {
                text[at..].starts_with(token)
                    && !(token.as_bytes()[0].is_ascii_alphanumeric()
                        && at > 0
                        && text.as_bytes()[at - 1].is_ascii_alphanumeric())
                    && !(token
                        .as_bytes()
                        .last()
                        .is_some_and(u8::is_ascii_alphanumeric)
                        && text
                            .as_bytes()
                            .get(at + token.len())
                            .is_some_and(u8::is_ascii_alphanumeric))
            };
            let pos = if reverse {
                let hi = places.partition_point(|&p| p.saturating_add(token.len()) <= boundary);
                places[..hi].iter().rev().take(512).copied().find(matches)
            } else {
                let lo = places.partition_point(|&p| p < boundary);
                places[lo..].iter().take(512).copied().find(matches)
            };
            if let Some(at) = pos {
                boundary = if reverse { at } else { at + token.len() };
            }
            if reverse {
                if positions[i] != pos {
                    positions[i] = None;
                }
            } else {
                positions[i] = pos;
            }
        }
    }
    positions
}

fn trailing_separator_end(text: &str, from: usize, limit: usize) -> usize {
    let mut end = from;
    for ch in text[from..limit].chars() {
        if is_separator_char(ch) {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn longest_non_decreasing<T: Copy, K: Ord>(items: &[T], key: impl Fn(T) -> K) -> Vec<T> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut tails: Vec<usize> = Vec::with_capacity(items.len());
    let mut prev: Vec<Option<usize>> = vec![None; items.len()];
    for (i, item) in items.iter().enumerate() {
        let pos = tails.partition_point(|&idx| key(items[idx]) <= key(*item));
        if pos > 0 {
            prev[i] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        out.push(items[i]);
        cur = prev[i];
    }
    out.reverse();
    out
}

fn bounded_source_block(
    audio: &AudioAttachment,
    rel_start_ms: u64,
    rel_end_ms: u64,
    text: &str,
) -> Result<GeneratedCue> {
    // Only use local anchor bounds when strictly positive-width and inside the clip.
    // Never invent, interpolate, or clamp timestamps; fall back to the full clip span.
    let (start_rel, end_rel) = if rel_start_ms < rel_end_ms && rel_end_ms <= audio.duration_ms {
        (rel_start_ms, rel_end_ms)
    } else {
        (0, audio.duration_ms)
    };
    Ok(GeneratedCue {
        start_ms: audio
            .source_start_ms
            .checked_add(start_rel)
            .ok_or_else(|| invalid("timestamp overflow"))?,
        end_ms: audio
            .source_start_ms
            .checked_add(end_rel)
            .ok_or_else(|| invalid("timestamp overflow"))?,
        text: text.to_owned(),
        reading: None,
        timing_precision: "source_block".into(),
        word_anchors: vec![],
    })
}

fn build_timed_cues_for_run(
    audio: &AudioAttachment,
    text: &str,
    anchors: &[WordAnchorRaw],
    run_text_start: usize,
    run_text_end: usize,
    version: ParserVersion,
) -> Result<Option<Vec<GeneratedCue>>> {
    let mut group_start = 0usize;
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for i in 0..anchors.len() {
        let next_byte = anchors
            .get(i + 1)
            .map(|a| a.text_start)
            .unwrap_or(run_text_end);
        let punctuation = &text[anchors[i].text_start..next_byte];
        let sentence_end = punctuation
            .chars()
            .any(|c| matches!(c, '.' | '?' | '!' | '。' | '．' | '？' | '！' | '।'));
        let pause = anchors
            .get(i + 1)
            .is_some_and(|next| next.start_ms.saturating_sub(anchors[i].end_ms) >= 800);
        let bounded = anchors[i]
            .end_ms
            .saturating_sub(anchors[group_start].start_ms)
            >= 12_000
            || version == ParserVersion::Current
                && anchors.get(i + 1).is_some_and(|next| {
                    next.end_ms.saturating_sub(anchors[group_start].start_ms) > 12_000
                });
        if sentence_end || pause || bounded || i + 1 == anchors.len() {
            let group_end = anchors[group_start..=i]
                .iter()
                .map(|anchor| anchor.end_ms)
                .max()
                .unwrap();
            if group_end == anchors[group_start].start_ms {
                continue;
            }
            groups.push((group_start, i));
            group_start = i + 1;
        }
    }
    if group_start < anchors.len() {
        let Some(last) = groups.last_mut() else {
            return Ok(None);
        };
        last.1 = anchors.len() - 1;
    }
    let mut cues = Vec::with_capacity(groups.len());
    for (g_start, g_end) in groups {
        let next_byte = anchors
            .get(g_end + 1)
            .map(|a| a.text_start)
            .unwrap_or(run_text_end);
        let group_end = anchors[g_start..=g_end]
            .iter()
            .map(|anchor| anchor.end_ms)
            .max()
            .unwrap();
        if group_end <= anchors[g_start].start_ms {
            return Ok(None);
        }
        let start_byte = if g_start == 0 {
            run_text_start
        } else {
            anchors[g_start].text_start
        };
        let cue_text = text[start_byte..next_byte].trim().to_owned();
        if cue_text.is_empty() {
            continue;
        }
        let raw = &text[start_byte..next_byte];
        let trimmed_start = start_byte + raw.len() - raw.trim_start().len();
        cues.push(GeneratedCue {
            start_ms: audio
                .source_start_ms
                .checked_add(anchors[g_start].start_ms)
                .ok_or_else(|| invalid("timestamp overflow"))?,
            end_ms: audio
                .source_start_ms
                .checked_add(group_end)
                .ok_or_else(|| invalid("timestamp overflow"))?,
            text: cue_text,
            reading: None,
            timing_precision: "cue".into(),
            word_anchors: anchors[g_start..=g_end]
                .iter()
                .map(|anchor| crate::WordAnchor {
                    start_ms: audio.source_start_ms + anchor.start_ms,
                    end_ms: audio.source_start_ms + anchor.end_ms,
                    text_start: anchor.text_start - trimmed_start,
                    text_end: anchor.text_end - trimmed_start,
                })
                .collect(),
        });
    }
    Ok(Some(cues))
}
