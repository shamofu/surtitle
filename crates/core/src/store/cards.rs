use super::*;
use rusqlite::{Transaction, TransactionBehavior};

/// Immutable input for local audio extraction, not authority to save a card.
/// Saving rechecks the current source in the same transaction as the card write.
pub struct CardSourceSnapshot {
    pub(super) media: Media,
    pub(super) cues: Vec<SubtitleSegment>,
    pub(super) range: AudioClipRange,
    pub(super) generation: String,
}

/// Portable identity of the original subtitle selection, independent of later card edits.
pub fn subtitle_capture_key(
    media_id: &str,
    track: Option<u32>,
    anchors: &[&str],
    phrase: &str,
) -> Result<String> {
    use sha2::{Digest, Sha256};
    let term = format!("{:x}", Sha256::digest(phrase.trim().as_bytes()));
    capture_key_for_term(media_id, track, anchors, &term)
}

pub(super) fn capture_key_for_term(
    media_id: &str,
    track: Option<u32>,
    anchors: &[&str],
    term_digest: &str,
) -> Result<String> {
    use sha2::{Digest, Sha256};
    let scene = Sha256::digest(serde_json::to_vec(&(media_id, track, anchors))?);
    Ok(format!("capture:{scene:x}:{term_digest}"))
}

impl CardSourceSnapshot {
    pub fn media(&self) -> &Media {
        &self.media
    }

    pub fn cues(&self) -> &[SubtitleSegment] {
        &self.cues
    }

    pub fn range(&self) -> AudioClipRange {
        self.range
    }
}

fn selected_source_range(request: &SaveCard, cues: &[SubtitleSegment]) -> Result<AudioClipRange> {
    let start_ms = cues
        .iter()
        .map(|cue| cue.start_ms)
        .min()
        .context("missing card source")?;
    let end_ms = cues
        .iter()
        .map(|cue| cue.end_ms)
        .max()
        .context("missing card source")?;
    let range = request
        .source_range
        .unwrap_or(AudioClipRange { start_ms, end_ms });
    ensure!(
        range.start_ms < range.end_ms && range.end_ms - range.start_ms <= 180_000,
        "Source range must be at most 180 seconds"
    );
    if request.source_range.is_some() {
        ensure!(
            cues.len() == 1
                && cues[0].timing_precision == "source_block"
                && range.start_ms >= start_ms
                && range.end_ms <= end_ms,
            "Only an audio source block can use a selected card range"
        );
    }
    Ok(range)
}

pub(super) fn validate_card_fields(request: &SaveCard) -> Result<()> {
    ensure!(
        !request.term.trim().is_empty() && request.term.len() < 4096,
        "enter a term"
    );
    ensure!(
        request.meaning.len() < 64 * 1024
            && request.example.len() < 64 * 1024
            && request
                .translation
                .as_ref()
                .is_none_or(|s| s.len() < 64 * 1024)
            && request
                .explanation
                .as_ref()
                .is_none_or(|s| s.len() < 64 * 1024),
        "card is too large"
    );
    Ok(())
}

impl Store {
    /// Resolve the complete source from the DB. IPC timestamps and cue ordering
    /// never decide the clip boundaries; all requested cues must be adjacent.
    pub fn card_source_cues(&self, request: &SaveCard) -> Result<Vec<SubtitleSegment>> {
        let ids = if request.source_cue_ids.is_empty() {
            vec![request.segment_id.clone()]
        } else {
            request.source_cue_ids.clone()
        };
        ensure!(
            ids.len() <= 64 && ids.first() == Some(&request.segment_id),
            "invalid card source cues"
        );
        // Read consecutive rows, not just the requested IDs: a newly inserted
        // subtitle between two selected cues must invalidate their adjacency.
        let mut query = self.conn.prepare(&format!(
            "SELECT data FROM segments WHERE media_id=?1 AND ({SUBTITLE_READING_ORDER}) >=
             (SELECT {SUBTITLE_READING_ORDER} FROM segments WHERE media_id=?1 AND id=?2)
             ORDER BY {SUBTITLE_READING_ORDER} LIMIT ?3"
        ))?;
        let rows = query
            .query_map(
                params![request.media_id, request.segment_id, ids.len() as i64],
                |row| row.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let cues = rows
            .iter()
            .map(|json| Ok(serde_json::from_str(json)?))
            .collect::<Result<Vec<SubtitleSegment>>>()?;
        Ok(confirmed_cue_range(&cues, &request.media_id, &ids)?
            .cues
            .to_vec())
    }
    /// Exact card source selected by the user inside a provider audio block.
    /// The immutable cue snapshot keeps the provider's original block bounds.
    pub fn card_source_range(&self, request: &SaveCard) -> Result<AudioClipRange> {
        let cues = self.card_source_cues(request)?;
        selected_source_range(request, &cues)
    }
    /// Capture a consistent source, then release the database before extracting audio.
    pub fn card_source_snapshot(&self, request: &SaveCard) -> Result<CardSourceSnapshot> {
        let tx = self.conn.unchecked_transaction()?;
        let source = self.resolve_card_source(request)?;
        tx.commit()?;
        Ok(source)
    }

    fn resolve_card_source(&self, request: &SaveCard) -> Result<CardSourceSnapshot> {
        let media = self.media(&request.media_id)?;
        let cues = self.card_source_cues(request)?;
        let range = selected_source_range(request, &cues)?;
        Ok(CardSourceSnapshot {
            media,
            cues,
            range,
            generation: self.learning_generation()?,
        })
    }
    pub fn save_card(&self, request: &SaveCard, audio_path: Option<String>) -> Result<StudyCard> {
        self.save_card_with_audio_range(request, audio_path, None)
    }
    pub fn save_card_with_audio_range(
        &self,
        request: &SaveCard,
        audio_path: Option<String>,
        audio_clip_range: Option<AudioClipRange>,
    ) -> Result<StudyCard> {
        validate_card_fields(request)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let source = self.resolve_card_source(request)?;
        let saved = self.insert_card_from_source(
            request,
            source,
            audio_path,
            audio_clip_range,
            None,
            &CardDestination::New,
        )?;
        tx.commit()?;
        Ok(saved.card)
    }

    /// Revalidate extracted audio against the current source and save atomically.
    /// A snapshot can never bypass the current subtitle or editor-draft checks.
    pub fn save_card_with_source_snapshot(
        &self,
        request: &SaveCard,
        expected: &CardSourceSnapshot,
        audio_path: Option<String>,
        audio_clip_range: Option<AudioClipRange>,
        draft: Option<&EditorDraftVersion>,
    ) -> Result<StudyCard> {
        Ok(self
            .promote_card_with_source_snapshot(
                request,
                expected,
                audio_path,
                audio_clip_range,
                draft,
                &CardDestination::New,
            )?
            .card)
    }

    pub fn promote_card_with_source_snapshot(
        &self,
        request: &SaveCard,
        expected: &CardSourceSnapshot,
        audio_path: Option<String>,
        audio_clip_range: Option<AudioClipRange>,
        draft: Option<&EditorDraftVersion>,
        destination: &CardDestination,
    ) -> Result<CardPromotion> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let generation = self.learning_generation()?;
        ensure!(
            generation == expected.generation,
            "Learning data was restored while preparing card audio"
        );
        let current = self.card_source_cues(request);
        // Keep media lookup errors ahead of the general changed-source error.
        let media = self.media(&expected.media.id)?;
        ensure!(
            request.media_id == expected.media.id
                && current.as_ref().is_ok_and(|cues| {
                    serde_json::to_value(cues).ok() == serde_json::to_value(&expected.cues).ok()
                })
                && media.path == expected.media.path
                && media.audio_stream_index == expected.media.audio_stream_index,
            "The subtitle or media changed while preparing card audio. Save it again."
        );
        let cues = current?;
        let capture_key = if let Some(reference) = draft {
            let draft = self.check_phrase_editor_draft(reference, request)?;
            // FFprobe may have resolved the track since the original selection.
            // Bind the saved example to the actual extracted track.
            match draft
                .source_key
                .strip_prefix("capture:")
                .and_then(|key| key.split_once(':'))
            {
                Some((_, term)) => Some(capture_key_for_term(
                    &media.id,
                    media.audio_stream_index,
                    &cues.iter().map(|cue| cue.id.as_str()).collect::<Vec<_>>(),
                    term,
                )?),
                None => None,
            }
        } else {
            None
        };
        if matches!(destination, CardDestination::New) {
            validate_card_fields(request)?;
        }
        let range = selected_source_range(request, &cues)?;
        ensure!(
            range == expected.range,
            "The subtitle or media changed while preparing card audio. Save it again."
        );
        let card = self.insert_card_from_source(
            request,
            CardSourceSnapshot {
                media,
                cues,
                range,
                generation,
            },
            audio_path,
            audio_clip_range,
            capture_key,
            destination,
        )?;
        if let Some(reference) = draft {
            self.delete_editor_draft(reference)?;
        }
        tx.commit()?;
        Ok(card)
    }

    pub(super) fn insert_card_from_source(
        &self,
        request: &SaveCard,
        source: CardSourceSnapshot,
        audio_path: Option<String>,
        audio_clip_range: Option<AudioClipRange>,
        capture: Option<String>,
        destination: &CardDestination,
    ) -> Result<CardPromotion> {
        let CardSourceSnapshot {
            media,
            cues: source_cues,
            range: source_range,
            ..
        } = source;
        let segment = &source_cues[0];
        let end_ms = source_range.end_ms;
        if let Some(range) = audio_clip_range {
            ensure!(audio_path.is_some(), "Clip range requires saved audio");
            range.validate_source(source_range.start_ms, end_ms)?;
            ensure!(
                range.end_ms <= media.duration_ms,
                "Clip exceeds media duration"
            );
        }
        // A missing multi-cue translation must remain missing. Reusing only the
        // first subtitle's translation would describe different audio/context.
        ensure!(
            request
                .translation
                .as_ref()
                .is_none_or(|text| text.len() < 64 * 1024),
            "card is too large"
        );
        let translation = request
            .translation
            .as_ref()
            .filter(|text| !text.trim().is_empty())
            .cloned()
            .or_else(|| {
                source_cues
                    .iter()
                    .map(|cue| {
                        cue.translation
                            .as_deref()
                            .filter(|text| !text.trim().is_empty())
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(|parts| parts.join("\n"))
            });
        let key = match capture {
            Some(key) => key,
            None => subtitle_capture_key(
                &media.id,
                media.audio_stream_index,
                &source_cues
                    .iter()
                    .map(|cue| cue.id.as_str())
                    .collect::<Vec<_>>(),
                &request.term,
            )?,
        };
        let target = match destination {
            CardDestination::Existing(id) => {
                Some(self.card_in_language(id, &media.learning_language)?)
            }
            CardDestination::New => None,
        };
        if let Some((card_id, example_id)) = self.saved_capture(&key)? {
            return Ok(CardPromotion {
                card: self.card(&card_id)?,
                example_id,
                added: false,
            });
        }
        let at = now();
        let example = CardExample {
            id: id(),
            capture_key: key,
            saved_at: at.clone(),
            media_id: media.id,
            segment_id: segment.id.clone(),
            audio_path,
            audio_clip_range,
            audio_stream_index: media.audio_stream_index,
            source_title: media.title,
            start_ms: source_range.start_ms,
            end_ms,
            source_cues,
            translation: translation.clone(),
        };
        let mut card = target.unwrap_or_else(|| StudyCard {
            translation_example_id: Some(example.id.clone()),
            id: id(),
            examples: vec![],
            last_reviewed_example_id: None,
            term: request.term.trim().into(),
            meaning: request.meaning.clone(),
            example: request.example.clone(),
            language: media.learning_language,
            due_at: at.clone(),
            created_at: at,
            review_count: 0,
            suspended: false,
            translation,
            explanation: request.explanation.clone(),
            memory: None,
            last_review: None,
        });
        let example_id = example.id.clone();
        card.examples.push(example);
        self.put_card(&card)?;
        Ok(CardPromotion {
            card,
            example_id,
            added: true,
        })
    }

    fn card_in_language(&self, id: &str, language: &str) -> Result<StudyCard> {
        let card = self.card(id)?;
        ensure!(
            card.language.trim().eq_ignore_ascii_case(language.trim()),
            "Choose a card in the same learning language"
        );
        Ok(card)
    }

    pub(super) fn saved_capture(&self, key: &str) -> Result<Option<(String, String)>> {
        Ok(self.conn.query_row(
            "SELECT cards.id, json_extract(item.value,'$.id') FROM cards, json_each(cards.data,'$.examples') AS item
             WHERE json_extract(item.value,'$.captureKey')=? LIMIT 1",
            [key], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?)
    }

    pub fn move_card_example(
        &self,
        source_card_id: &str,
        example_id: &str,
        destination: &CardDestination,
        expected_generation: &str,
    ) -> Result<StudyCard> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        ensure!(
            self.learning_generation()? == expected_generation,
            "Learning data was restored"
        );
        let mut source = self.card(source_card_id)?;
        let index = source
            .examples
            .iter()
            .position(|example| example.id == example_id)
            .context("Example is no longer on this card")?;
        source.translation_example_id = source.translated_example_id().map(str::to_owned);
        let mut example = source.examples.remove(index);
        example.translation = source.example_translation(&example).map(str::to_owned);
        let mut target = match destination {
            CardDestination::Existing(id) => {
                ensure!(id != source_card_id, "Choose a different card");
                self.card_in_language(id, &source.language)?
            }
            CardDestination::New => {
                let at = now();
                StudyCard {
                    translation_example_id: Some(example.id.clone()),
                    translation: example.translation.clone(),
                    example: example
                        .original_text()
                        .unwrap_or_else(|| source.example.clone()),
                    id: id(),
                    examples: vec![],
                    last_reviewed_example_id: None,
                    review_count: 0,
                    memory: None,
                    last_review: None,
                    due_at: at.clone(),
                    created_at: at,
                    suspended: false,
                    ..source.clone()
                }
            }
        };
        if source.last_reviewed_example_id.as_deref() == Some(example_id) {
            source.last_reviewed_example_id = index
                .checked_sub(1)
                .map(|prior| source.examples[prior].id.clone());
        }
        let saved_at = crate::datetime::parse_rfc3339(&example.saved_at)?;
        let mut position = target.examples.len();
        for (index, existing) in target.examples.iter().enumerate() {
            if crate::datetime::parse_rfc3339(&existing.saved_at)? > saved_at {
                position = index;
                break;
            }
        }
        target.translation_example_id = target.translated_example_id().map(str::to_owned);
        target.examples.insert(position, example);
        self.put_card(&source)?;
        self.put_card(&target)?;
        tx.commit()?;
        Ok(target)
    }
    pub fn put_card(&self, card: &StudyCard) -> Result<()> {
        self.conn.execute("INSERT INTO cards(id,data) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",params![card.id,serde_json::to_string(card)?])?;
        Ok(())
    }
    pub fn rate_card(
        &mut self,
        card_id: &str,
        rating: &str,
        retention: f32,
        at: time::OffsetDateTime,
    ) -> Result<StudyCard> {
        Ok(self
            .rate_card_with_receipt(card_id, rating, retention, at)?
            .card)
    }
    pub fn rate_card_with_receipt(
        &mut self,
        card_id: &str,
        rating: &str,
        retention: f32,
        at: time::OffsetDateTime,
    ) -> Result<ReviewReceipt> {
        let card = self.card(card_id)?;
        let next = card
            .last_reviewed_example_id
            .as_ref()
            .and_then(|id| card.examples.iter().position(|example| &example.id == id))
            .map_or(0, |index| index + 1);
        let example = card
            .examples
            .get(next)
            .or(card.examples.first())
            .context("Card has no examples")?;
        self.rate_card_example_with_receipt(
            &card,
            &example.id,
            &self.learning_generation()?,
            rating,
            retention,
            at,
        )
    }

    pub fn rate_card_example_with_receipt(
        &mut self,
        expected: &StudyCard,
        example_id: &str,
        expected_generation: &str,
        rating: &str,
        retention: f32,
        at: time::OffsetDateTime,
    ) -> Result<ReviewReceipt> {
        let card_id = &expected.id;
        ensure!((0.7..=0.97).contains(&retention), "retention out of range");
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let data: String = tx
            .query_row("SELECT data FROM cards WHERE id=?", [card_id], |row| {
                row.get(0)
            })
            .optional()?
            .context("item not found")?;
        let mut card: StudyCard = serde_json::from_str(&data)?;
        ensure!(!card.suspended, "card is suspended");
        ensure!(
            card.examples.iter().any(|example| example.id == example_id),
            "Example no longer belongs to this card"
        );
        ensure!(
            card.review_count == expected.review_count
                && card.due_at == expected.due_at
                && card.last_review == expected.last_review
                && card.last_reviewed_example_id == expected.last_reviewed_example_id,
            "Card review is no longer current"
        );
        let generation: String = tx.query_row(
            "SELECT value FROM learning_metadata WHERE key='generation'",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            generation == expected_generation,
            "Learning data was restored"
        );
        let previous_last_reviewed_example_id =
            card.last_reviewed_example_id.replace(example_id.to_owned());
        let previous_memory = card.memory;
        let previous_review_count = card.review_count;
        let previous_last_review = card.last_review.clone();
        let previous_due_at = card.due_at.clone();
        let states = compute_fsrs_states(&card, retention, at)?;
        let state = match rating {
            "again" => states.again,
            "hard" => states.hard,
            "good" => states.good,
            "easy" => states.easy,
            _ => anyhow::bail!("invalid review rating"),
        };
        let days = interval_days(state.interval);
        card.memory = Some(state.memory.into());
        card.review_count = card
            .review_count
            .checked_add(1)
            .context("review count overflow")?;
        let reviewed_at = crate::datetime::format_utc(at);
        card.last_review = Some(reviewed_at.clone());
        let interval = if rating == "again" {
            time::Duration::MINUTE
        } else {
            time::Duration::days(days.into())
        };
        card.due_at =
            crate::datetime::format_utc(at.checked_add(interval).context("due date overflow")?);
        let review = Review {
            id: id(),
            card_id: card.id.clone(),
            rating: rating.into(),
            reviewed_at,
            scheduled_days: if rating == "again" { 0 } else { days },
        };
        tx.execute(
            "UPDATE cards SET data=? WHERE id=?",
            params![serde_json::to_string(&card)?, card.id],
        )?;
        tx.execute(
            "INSERT INTO reviews(id,card_id,data) VALUES(?,?,?)",
            params![review.id, review.card_id, serde_json::to_string(&review)?],
        )?;
        tx.commit()?;
        Ok(ReviewReceipt {
            card,
            review_id: review.id,
            learning_generation: generation,
            previous_memory,
            previous_review_count,
            previous_last_review,
            previous_due_at,
            previous_last_reviewed_example_id,
        })
    }
    /// Undo a single completed review if no newer review or restore superseded it.
    /// Concurrent text edits to the card remain intact.
    pub fn undo_review(&mut self, receipt: &ReviewReceipt) -> Result<StudyCard> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let generation: String = tx.query_row(
            "SELECT value FROM learning_metadata WHERE key='generation'",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            generation == receipt.learning_generation,
            "Learning data was restored; cannot undo previous review"
        );
        let review_card_id: Option<String> = tx
            .query_row(
                "SELECT card_id FROM reviews WHERE id=?",
                [&receipt.review_id],
                |row| row.get(0),
            )
            .optional()?;
        ensure!(
            review_card_id.as_deref() == Some(receipt.card.id.as_str()),
            "Review record is no longer current"
        );
        let data: String = tx
            .query_row(
                "SELECT data FROM cards WHERE id=?",
                [&receipt.card.id],
                |row| row.get(0),
            )
            .optional()?
            .context("Card no longer exists")?;
        let mut current: StudyCard = serde_json::from_str(&data)?;
        ensure!(
            current.review_count == receipt.card.review_count
                && current.due_at == receipt.card.due_at
                && current.last_review == receipt.card.last_review,
            "Card was reviewed again; cannot undo"
        );
        current.memory = receipt.previous_memory;
        current.review_count = receipt.previous_review_count;
        current.last_review = receipt.previous_last_review.clone();
        current.due_at = receipt.previous_due_at.clone();
        current.last_reviewed_example_id = receipt
            .previous_last_reviewed_example_id
            .as_ref()
            .filter(|prior| current.examples.iter().any(|example| &example.id == *prior))
            .cloned();
        tx.execute(
            "UPDATE cards SET data=? WHERE id=?",
            params![serde_json::to_string(&current)?, current.id],
        )?;
        tx.execute("DELETE FROM reviews WHERE id=?", [&receipt.review_id])?;
        tx.commit()?;
        Ok(current)
    }
}

fn interval_days(interval: f32) -> u32 {
    interval.round().clamp(1., 36500.) as u32
}

fn compute_fsrs_states(
    card: &StudyCard,
    retention: f32,
    at: time::OffsetDateTime,
) -> Result<fsrs::NextStates> {
    ensure!((0.7..=0.97).contains(&retention), "retention out of range");
    let elapsed = card
        .last_review
        .as_deref()
        .map(crate::datetime::parse_rfc3339)
        .transpose()?
        .map(|last| (-last.duration_since(at)).whole_days().max(0) as u32)
        .unwrap_or(0);
    Ok(fsrs::FSRS::default().next_states(card.memory.map(Into::into), retention, elapsed)?)
}

pub fn preview_review_intervals(
    card: &StudyCard,
    retention: f32,
    at: time::OffsetDateTime,
) -> Result<ReviewIntervals> {
    let states = compute_fsrs_states(card, retention, at)?;
    Ok(ReviewIntervals {
        again_minutes: 1,
        hard_days: interval_days(states.hard.interval),
        good_days: interval_days(states.good.interval),
        easy_days: interval_days(states.easy.interval),
    })
}

#[cfg(test)]
#[path = "card_source_tests.rs"]
mod source_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datetime::{format_utc, parse_rfc3339};
    use time::{Duration, macros::datetime};

    #[test]
    fn review_sequences_preserve_audio_history_and_schedule_after_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learning.sqlite");
        let mut store = Store::open(&path).unwrap();
        let mut total_reviews = 0;
        for (case, intervals, ratings) in [
            ("steady", vec![0, 1, 3, 7, 14, 30, 60, 120], vec!["good"; 8]),
            (
                "lapse",
                vec![0, 1, 2, 0, 1, 4, 30, 90],
                vec![
                    "good", "hard", "again", "good", "good", "easy", "again", "good",
                ],
            ),
            (
                "overdue",
                vec![0, 14, 90, 365, 700],
                vec!["easy", "good", "hard", "again", "good"],
            ),
        ] {
            for retention in [0.7_f32, 0.9, 0.97] {
                let card: StudyCard = serde_json::from_value(serde_json::json!({
                    "id": format!("{case}-{retention}"), "examples": [{"id":format!("example-{case}-{retention}"), "captureKey":format!("capture-{case}-{retention}"), "savedAt":"2026-01-01T00:00:00Z", "mediaId":"fixture","segmentId":"fixture-cue","startMs":0, "endMs":1000, "sourceCues":[], "audioPath":"fixture-audio.wav"}],
                    "term": "phrase", "meaning": "meaning",
                    "example": "Example.", "language": "en",
                    "dueAt": "2026-01-01T00:00:00Z", "createdAt": "2026-01-01T00:00:00Z",
                    "reviewCount": 0, "audioPath": "fixture-audio.wav", "suspended": false,
                }))
                .unwrap();
                store.put_card(&card).unwrap();
                let mut at = datetime!(2026-01-01 00:00 UTC);
                for (ordinal, (&days, &rating)) in intervals.iter().zip(&ratings).enumerate() {
                    at += if days == 0 && ordinal > 0 {
                        Duration::minutes(1)
                    } else {
                        Duration::days(days)
                    };
                    let rated = store.rate_card(&card.id, rating, retention, at).unwrap();
                    total_reviews += 1;
                    assert_eq!(rated.review_count, ordinal as u32 + 1);
                    assert_eq!(rated.last_review, Some(format_utc(at)));
                    assert_eq!(rated.examples[0].audio_path, card.examples[0].audio_path);
                    let memory = rated.memory.unwrap();
                    assert!(memory.stability.is_finite() && memory.stability > 0.0);
                    assert!((1.0..=10.0).contains(&memory.difficulty));
                    let due = parse_rfc3339(&rated.due_at).unwrap().datetime();
                    if rating == "again" {
                        assert_eq!(due, at + Duration::minutes(1));
                    } else {
                        assert!(due >= at + Duration::days(1));
                    }
                    let reviews = store.list_reviews().unwrap();
                    assert_eq!(reviews.len(), total_reviews);
                    let card_reviews = reviews
                        .iter()
                        .filter(|review| review.card_id == card.id)
                        .collect::<Vec<_>>();
                    assert_eq!(card_reviews.len(), ordinal + 1);
                    let review = card_reviews
                        .iter()
                        .find(|review| review.reviewed_at == format_utc(at))
                        .unwrap();
                    assert_eq!(review.rating, rating);
                    assert_eq!(review.scheduled_days, (due - at).whole_days() as u32);
                }
                let before = store.archive().unwrap();
                drop(store);
                store = Store::open(&path).unwrap();
                let after = store.archive().unwrap();
                assert_eq!(
                    serde_json::to_value(&before.cards).unwrap(),
                    serde_json::to_value(&after.cards).unwrap()
                );
                assert_eq!(
                    serde_json::to_value(&before.reviews).unwrap(),
                    serde_json::to_value(&after.reviews).unwrap()
                );
            }
        }
        assert_eq!(total_reviews, 63);
    }

    #[test]
    fn preview_matches_rate_card_and_undo_restores_schedule_while_preserving_text_edits() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::open(temp.path().join("learning.sqlite")).unwrap();
        let card: StudyCard = serde_json::from_value(serde_json::json!({
            "id": "undo-card", "examples": [{"id":"fixture-example", "captureKey":"undo-capture", "savedAt":"2026-01-01T00:00:00Z", "mediaId":"fixture","segmentId":"fixture-cue","startMs":0, "endMs":1000, "sourceCues":[], "audioPath":"fixture-audio.wav"}],
            "term": "phrase", "meaning": "meaning",
            "example": "Example.", "language": "en",
            "dueAt": "2026-01-01T00:00:00Z", "createdAt": "2026-01-01T00:00:00Z",
            "reviewCount": 0, "audioPath": "fixture-audio.wav", "suspended": false,
        }))
        .unwrap();
        store.put_card(&card).unwrap();

        let at = datetime!(2026-01-02 12:00 UTC);
        let preview = preview_review_intervals(&card, 0.9, at).unwrap();
        assert_eq!(preview.again_minutes, 1);
        assert!(preview.hard_days >= 1 && preview.good_days >= preview.hard_days);
        assert!(preview.easy_days >= preview.good_days);

        let receipt = store
            .rate_card_with_receipt(&card.id, "good", 0.9, at)
            .unwrap();
        assert_eq!(receipt.card.review_count, 1);
        let expected_due = format_utc(at + Duration::days(preview.good_days.into()));
        assert_eq!(receipt.card.due_at, expected_due);
        assert_eq!(store.list_reviews().unwrap().len(), 1);

        // An intermediate edit to the card's text must survive undo.
        store
            .edit_card(&EditCard {
                id: card.id.clone(),
                term: "edited phrase".into(),
                meaning: "edited meaning".into(),
                example: "Edited example.".into(),
                translation: None,
                explanation: Some("note".into()),
            })
            .unwrap();

        let undone = store.undo_review(&receipt).unwrap();
        assert_eq!(undone.review_count, 0);
        assert_eq!(undone.due_at, "2026-01-01T00:00:00Z");
        assert!(undone.memory.is_none());
        assert!(undone.last_review.is_none());
        assert_eq!(undone.term, "edited phrase");
        assert_eq!(undone.meaning, "edited meaning");
        assert_eq!(undone.explanation.as_deref(), Some("note"));
        assert!(store.list_reviews().unwrap().is_empty());

        // Double undo is rejected cleanly.
        assert!(store.undo_review(&receipt).is_err());

        // Undo across restore generation is rejected even if a matching review id existed.
        let again_receipt = store
            .rate_card_with_receipt(&card.id, "easy", 0.9, at)
            .unwrap();
        let mut wrong_generation = again_receipt.clone();
        wrong_generation.learning_generation = "different-generation".into();
        assert!(store.undo_review(&wrong_generation).is_err());
    }
}
