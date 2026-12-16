use super::*;
use rusqlite::{Transaction, TransactionBehavior};

pub(super) fn initialize(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS editor_drafts (
            id TEXT PRIMARY KEY, media_id TEXT NOT NULL REFERENCES media(id) ON DELETE CASCADE,
            kind TEXT NOT NULL, source_key TEXT NOT NULL,
            version INTEGER NOT NULL CHECK(version>0), data TEXT NOT NULL,
            UNIQUE(media_id,kind,source_key));",
    )?;
    Ok(())
}

pub(crate) fn validate(draft: &EditorDraft) -> Result<()> {
    ensure!(
        !draft.id.is_empty()
            && draft.id.len() <= 128
            && draft
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && !draft.media_id.is_empty()
            && draft.media_id.len() <= 128
            && !draft.source_key.is_empty()
            && draft.source_key.len() <= 4096
            && (1..=i64::MAX as u64).contains(&draft.version),
        "Invalid editor draft identity"
    );
    let keys: &[&str] = match draft.kind.as_str() {
        "phrase"
            if draft.fields.contains_key("audioStart") || draft.fields.contains_key("audioEnd") =>
        {
            &[
                "term",
                "meaning",
                "example",
                "explanation",
                "audioStart",
                "audioEnd",
            ]
        }
        "phrase" => &["term", "meaning", "example", "explanation"],
        "subtitle"
            if draft
                .fields
                .get("authorTimes")
                .is_some_and(|value| value == "1") =>
        {
            &["start", "end", "text", "translation", "authorTimes"]
        }
        "subtitle" => &["start", "end", "text", "translation"],
        _ => anyhow::bail!("Unknown editor draft kind"),
    };
    let detached_review = !draft.binding_verified
        && draft.kind == "subtitle"
        && draft.source_cues.is_empty()
        && draft.id.starts_with("review-")
        && draft.source_key == draft.id;
    ensure!(
        draft.fields.len()
            == keys.len()
                + usize::from(
                    detached_review
                        && draft
                            .fields
                            .get("confirmedNoSpeech")
                            .is_some_and(|v| v == "true")
                )
                + usize::from(draft.kind == "phrase" && draft.fields.contains_key("translation"),)
            && keys.iter().all(|key| draft.fields.contains_key(*key))
            && draft.fields.iter().all(|(key, value)| value.len()
                <= if detached_review && key == "text" {
                    1024 * 1024
                } else if detached_review {
                    256 * 1024
                } else {
                    64 * 1024
                }),
        "Invalid editor draft fields"
    );
    ensure!(
        (!draft.source_cues.is_empty() || detached_review) && draft.source_cues.len() <= 64,
        "Invalid editor draft source"
    );
    let mut ids = std::collections::HashSet::new();
    for cue in &draft.source_cues {
        validate_segment(cue)?;
        ensure!(
            cue.media_id == draft.media_id && ids.insert(&cue.id),
            "Invalid editor draft cue"
        );
    }
    ensure!(
        draft.kind != "subtitle" || draft.source_cues.len() == 1 || detached_review,
        "A subtitle editor needs one source cue"
    );
    ensure!(
        draft.source_media_signature.len() <= 32 * 1024,
        "Invalid editor source signature"
    );
    let created = crate::datetime::parse_rfc3339(&draft.created_at)?;
    let updated = crate::datetime::parse_rfc3339(&draft.updated_at)?;
    ensure!(updated >= created, "Invalid editor draft timestamps");
    Ok(())
}

fn signature(media: &Media) -> Result<String> {
    Ok(serde_json::to_string(&(
        &media.path,
        &media.learning_language,
        media.audio_stream_index,
    ))?)
}

fn audio_field_timestamp(value: &str) -> Result<u64> {
    let value = value.trim();
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    ensure!(
        fraction.is_empty()
            || (fraction.len() <= 3 && fraction.bytes().all(|byte| byte.is_ascii_digit())),
        "Invalid card audio timestamp"
    );
    ensure!(!value.ends_with('.'), "Invalid card audio timestamp");
    let parts = whole.split(':').collect::<Vec<_>>();
    ensure!(
        (1..=3).contains(&parts.len()),
        "Invalid card audio timestamp"
    );
    let mut seconds = 0_u64;
    for (index, part) in parts.iter().enumerate() {
        ensure!(
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()),
            "Invalid card audio timestamp"
        );
        let amount = part.parse::<u64>()?;
        ensure!(
            index == 0 || (part.len() <= 2 && amount < 60),
            "Invalid card audio timestamp"
        );
        seconds = seconds
            .checked_mul(60)
            .and_then(|seconds| seconds.checked_add(amount))
            .context("Card audio timestamp is too large")?;
    }
    let milliseconds = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>()? * 10_u64.pow(3 - fraction.len() as u32)
    };
    seconds
        .checked_mul(1000)
        .and_then(|whole| whole.checked_add(milliseconds))
        .context("Card audio timestamp is too large")
}

impl Store {
    pub fn editor_draft(&self, id: &str) -> Result<EditorDraft> {
        let draft: EditorDraft = self.one("SELECT data FROM editor_drafts WHERE id=?", id)?;
        validate(&draft)?;
        Ok(draft)
    }

    pub fn editor_draft_stale(&self, draft: &EditorDraft) -> Result<bool> {
        if !draft.binding_verified {
            return Ok(true);
        }
        let media = self.media(&draft.media_id)?;
        let original: (String, String, Option<u32>) =
            serde_json::from_str(&draft.source_media_signature)?;
        if original.0 != media.path
            || original.1 != media.learning_language
            || original
                .2
                .is_some_and(|track| Some(track) != media.audio_stream_index)
        {
            return Ok(true);
        }
        for original in &draft.source_cues {
            let Ok(current) = self.segment(&original.id) else {
                return Ok(true);
            };
            if serde_json::to_value(&current)? != serde_json::to_value(original)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn editor_draft_view(&self, draft: EditorDraft) -> Result<EditorDraftView> {
        let stale = self.editor_draft_stale(&draft)?;
        Ok(EditorDraftView { draft, stale })
    }

    pub fn study_candidates(&self) -> Result<Vec<EditorDraftView>> {
        let rows: Vec<EditorDraft> = self.all("SELECT data FROM editor_drafts WHERE kind='phrase' AND source_key LIKE 'capture:%' ORDER BY rowid")?;
        rows.into_iter()
            .map(|draft| self.editor_draft_view(draft))
            .collect()
    }

    pub fn capture_candidate(
        &self,
        cues: &[SubtitleSegment],
        selection: Option<&str>,
    ) -> Result<CaptureResult> {
        let first = cues.first().context("Select subtitles first")?;
        let example = cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let term = selection
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or(&example);
        ensure!(
            example.contains(term),
            "The selected text is outside these subtitles"
        );
        let mut fields: std::collections::BTreeMap<String, String> = [
            ("term".into(), term.to_owned()),
            ("meaning".into(), String::new()),
            ("example".into(), example),
            ("explanation".into(), String::new()),
        ]
        .into();
        if cues.len() == 1 && first.timing_precision == "source_block" {
            let [start, end] = first.listen_range();
            for (name, time) in [
                ("audioStart", start),
                ("audioEnd", end.min(start.saturating_add(180_000))),
            ] {
                fields.insert(name.into(), format!("{}.{:03}", time / 1000, time % 1000));
            }
        }
        self.save_study_candidate(cues, fields)
    }

    pub fn save_study_candidate(
        &self,
        cues: &[SubtitleSegment],
        fields: std::collections::BTreeMap<String, String>,
    ) -> Result<CaptureResult> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let first = cues.first().context("Select subtitles first")?;
        let term = fields.get("term").context("Missing candidate phrase")?;
        let ids: Vec<_> = cues.iter().map(|cue| cue.id.clone()).collect();
        let segments = self.list_segments(&first.media_id)?;
        let current = crate::confirmed_cue_range(&segments, &first.media_id, &ids)?;
        ensure!(
            serde_json::to_value(current.cues)? == serde_json::to_value(cues)?,
            "The selected subtitles have changed"
        );
        let track = self.media(&first.media_id)?.audio_stream_index;
        let anchors: Vec<_> = ids.iter().map(String::as_str).collect();
        let key = super::cards::subtitle_capture_key(&first.media_id, track, &anchors, term)?;
        if let Some((card_id, example_id)) = self.saved_capture(&key)? {
            tx.commit()?;
            return Ok(CaptureResult::AlreadySaved {
                card_id,
                example_id,
            });
        }
        let unresolved = super::cards::subtitle_capture_key(&first.media_id, None, &anchors, term)?;
        if let Some(existing) = self.conn.query_row(
            "SELECT data FROM editor_drafts WHERE media_id=?1 AND kind='phrase' AND source_key IN (?2,?3) ORDER BY source_key=?2 DESC LIMIT 1",
            params![first.media_id, key, unresolved], |row| row.get::<_, String>(0)
        ).optional()? {
            let view = self.editor_draft_view(serde_json::from_str(&existing)?)?;
            tx.commit()?;
            return Ok(CaptureResult::Candidate { view, created: false });
        }
        let saved = self.write_editor_draft(&SaveEditorDraft {
            id: id(),
            media_id: first.media_id.clone(),
            kind: "phrase".into(),
            source_key: key,
            expected_version: 0,
            fields,
            source_cues: cues.to_vec(),
        })?;
        tx.commit()?;
        Ok(CaptureResult::Candidate {
            view: saved,
            created: true,
        })
    }

    pub fn list_editor_drafts(&self, media_id: &str) -> Result<Vec<EditorDraftView>> {
        let mut query = self
            .conn
            .prepare("SELECT data FROM editor_drafts WHERE media_id=? ORDER BY rowid")?;
        let rows = query
            .query_map([media_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|json| {
                let draft: EditorDraft = serde_json::from_str(json)?;
                validate(&draft)?;
                self.editor_draft_view(draft)
            })
            .collect()
    }

    pub fn save_editor_draft(&self, request: &SaveEditorDraft) -> Result<EditorDraftView> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let saved = self.write_editor_draft(request)?;
        tx.commit()?;
        Ok(saved)
    }

    fn write_editor_draft(&self, request: &SaveEditorDraft) -> Result<EditorDraftView> {
        let mut draft = if request.expected_version == 0 {
            EditorDraft {
                id: request.id.clone(),
                media_id: request.media_id.clone(),
                kind: request.kind.clone(),
                source_key: request.source_key.clone(),
                version: 1,
                fields: request.fields.clone(),
                source_cues: request.source_cues.clone(),
                source_media_signature: signature(&self.media(&request.media_id)?)?,
                binding_verified: true,
                created_at: now(),
                updated_at: now(),
            }
        } else {
            let mut current = self.editor_draft(&request.id)?;
            ensure!(
                current.version == request.expected_version,
                "Editor draft changed; reload it without discarding your input"
            );
            ensure!(
                current.media_id == request.media_id
                    && current.kind == request.kind
                    && current.source_key == request.source_key,
                "Editor draft identity changed"
            );
            current.version = current
                .version
                .checked_add(1)
                .context("Editor draft version overflow")?;
            current.fields = request.fields.clone();
            current
        };
        draft.updated_at = now().max(draft.updated_at.clone());
        validate(&draft)?;
        if request.expected_version == 0 {
            self.conn.execute("INSERT INTO editor_drafts(id,media_id,kind,source_key,version,data) VALUES(?,?,?,?,?,?)",
                params![draft.id, draft.media_id, draft.kind, draft.source_key, draft.version as i64, serde_json::to_string(&draft)?])?;
        } else {
            self.conn.execute(
                "UPDATE editor_drafts SET version=?,data=? WHERE id=?",
                params![
                    draft.version as i64,
                    serde_json::to_string(&draft)?,
                    draft.id
                ],
            )?;
        }
        self.editor_draft_view(draft)
    }

    pub fn rebind_editor_draft(
        &self,
        reference: &EditorDraftVersion,
        source_cues: &[SubtitleSegment],
    ) -> Result<EditorDraftView> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut draft = self.editor_draft(&reference.id)?;
        ensure!(
            draft.version == reference.version,
            "Editor draft changed; reload it"
        );
        draft.source_cues = source_cues.to_vec();
        draft.fields.remove("confirmedNoSpeech");
        if let Some(term_digest) = draft
            .source_key
            .strip_prefix("capture:")
            .and_then(|key| key.split_once(':'))
            .map(|(_, term)| term)
        {
            draft.source_key = super::cards::capture_key_for_term(
                &draft.media_id,
                self.media(&draft.media_id)?.audio_stream_index,
                &source_cues
                    .iter()
                    .map(|cue| cue.id.as_str())
                    .collect::<Vec<_>>(),
                term_digest,
            )?;
        } else {
            draft.source_key =
                serde_json::to_string(&source_cues.iter().map(|cue| &cue.id).collect::<Vec<_>>())?;
        }
        if draft.kind == "phrase" {
            let ids = source_cues
                .iter()
                .map(|cue| cue.id.clone())
                .collect::<Vec<_>>();
            crate::confirmed_cue_range(
                &self.list_segments(&draft.media_id)?,
                &draft.media_id,
                &ids,
            )?;
        }
        draft.source_media_signature = signature(&self.media(&draft.media_id)?)?;
        draft.binding_verified = true;
        draft.version = draft
            .version
            .checked_add(1)
            .context("Editor draft version overflow")?;
        draft.updated_at = now().max(draft.updated_at.clone());
        validate(&draft)?;
        ensure!(
            !self.editor_draft_stale(&draft)?,
            "The source changed again; reload the current subtitles"
        );
        tx.execute(
            "UPDATE editor_drafts SET source_key=?,version=?,data=? WHERE id=?",
            params![
                draft.source_key,
                draft.version as i64,
                serde_json::to_string(&draft)?,
                draft.id
            ],
        )?;
        tx.commit()?;
        self.editor_draft_view(draft)
    }

    pub fn delete_editor_draft(&self, reference: &EditorDraftVersion) -> Result<()> {
        let removed = self.conn.execute(
            "DELETE FROM editor_drafts WHERE id=? AND version=?",
            params![reference.id, reference.version as i64],
        )?;
        ensure!(
            removed == 1,
            "Editor draft changed; reload it before discarding"
        );
        Ok(())
    }

    fn checked_editor_draft(
        &self,
        reference: &EditorDraftVersion,
        kind: &str,
    ) -> Result<EditorDraft> {
        let draft = self.editor_draft(&reference.id)?;
        ensure!(
            draft.version == reference.version && draft.kind == kind,
            "Editor draft changed; reload it"
        );
        ensure!(
            !self.editor_draft_stale(&draft)?,
            "The source changed; reconnect this draft to the current subtitles"
        );
        Ok(draft)
    }

    pub fn commit_subtitle_editor_draft(
        &self,
        reference: &EditorDraftVersion,
        segment: &SubtitleSegment,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let draft = self.checked_editor_draft(reference, "subtitle")?;
        ensure!(
            draft.source_cues[0].id == segment.id && draft.media_id == segment.media_id,
            "Subtitle editor source changed"
        );
        let source = &draft.source_cues[0];
        if source.timing_precision == "source_block" {
            if segment.timing_precision == "cue" {
                let authored = (
                    audio_field_timestamp(&draft.fields["start"])?,
                    audio_field_timestamp(&draft.fields["end"])?,
                );
                ensure!(
                    authored == (segment.start_ms, segment.end_ms)
                        && source.start_ms <= segment.start_ms
                        && segment.end_ms <= source.end_ms
                        && (draft.fields.contains_key("authorTimes")
                            || authored != (source.start_ms, source.end_ms)),
                    "Confirm the excerpt's start and end within its original audio"
                );
            } else {
                ensure!(
                    (source.start_ms, source.end_ms, source.reading)
                        == (segment.start_ms, segment.end_ms, segment.reading),
                    "An untimed passage must retain its original source interval"
                );
            }
        }
        self.edit_segment(segment)?;
        self.delete_editor_draft(reference)?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_card_from_editor_draft(
        &self,
        reference: &EditorDraftVersion,
        request: &SaveCard,
        audio_path: Option<String>,
        range: Option<AudioClipRange>,
    ) -> Result<StudyCard> {
        let source = self.card_source_snapshot(request)?;
        self.save_card_with_source_snapshot(request, &source, audio_path, range, Some(reference))
    }

    pub(super) fn check_phrase_editor_draft(
        &self,
        reference: &EditorDraftVersion,
        request: &SaveCard,
    ) -> Result<EditorDraft> {
        let draft = self.checked_editor_draft(reference, "phrase")?;
        let ids = if request.source_cue_ids.is_empty() {
            vec![request.segment_id.clone()]
        } else {
            request.source_cue_ids.clone()
        };
        ensure!(
            draft.media_id == request.media_id
                && draft.source_cues.iter().map(|cue| &cue.id).eq(ids.iter()),
            "Phrase editor source changed"
        );
        if let Some(start) = draft.fields.get("audioStart") {
            let persisted_range = AudioClipRange {
                start_ms: audio_field_timestamp(start)?,
                end_ms: audio_field_timestamp(&draft.fields["audioEnd"])?,
            };
            ensure!(
                request.source_range == Some(persisted_range),
                "Card audio range changed; save the current draft before creating the card"
            );
        }
        Ok(draft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Store, SubtitleSegment) {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Store::open(directory.path().join("learning.sqlite")).unwrap();
        let media: Media = serde_json::from_value(serde_json::json!({
            "id":"media", "title":"Example", "path":directory.path().join("source.mp4"),
            "kind":"video", "durationMs":10000, "learningLanguage":"en", "explanationLanguage":"ja",
            "createdAt":now(), "lastPositionMs":0, "segmentCount":1, "cardCount":0,
            "status":"ready", "error":null, "audioStreamIndex":1, "subtitleStreamIndex":null
        }))
        .unwrap();
        let cue: SubtitleSegment = serde_json::from_value(serde_json::json!({
            "id":"cue", "mediaId":"media", "startMs":100, "endMs":1000,
            "text":"Original text", "translation":null, "status":"confirmed"
        }))
        .unwrap();
        db.put_media(&media).unwrap();
        db.set_segments("media", std::slice::from_ref(&cue))
            .unwrap();
        (directory, db, cue)
    }

    #[test]
    fn repeated_capture_keeps_edits_and_each_selected_phrase_has_its_own_identity() {
        let (_directory, mut db, cue) = fixture();
        let cues = std::slice::from_ref(&cue);
        let CaptureResult::Candidate {
            view: first,
            created,
        } = db.capture_candidate(cues, Some("Original")).unwrap()
        else {
            panic!("expected candidate")
        };
        assert!(created);
        let CaptureResult::Candidate {
            view: second,
            created,
        } = db.capture_candidate(cues, Some("text")).unwrap()
        else {
            panic!("expected candidate")
        };
        assert!(created);
        assert_ne!(first.draft.id, second.draft.id);
        let mut fields = first.draft.fields.clone();
        fields.insert("meaning".into(), "My explanation".into());
        db.save_editor_draft(&SaveEditorDraft {
            id: first.draft.id.clone(),
            media_id: cue.media_id.clone(),
            kind: "phrase".into(),
            source_key: first.draft.source_key,
            expected_version: first.draft.version,
            fields,
            source_cues: cues.to_vec(),
        })
        .unwrap();
        let CaptureResult::Candidate {
            view: again,
            created,
        } = db.capture_candidate(cues, Some("Original")).unwrap()
        else {
            panic!("expected candidate")
        };
        assert!(!created);
        assert_eq!(again.draft.fields["meaning"], "My explanation");
        assert!(
            db.delete_editor_draft(&EditorDraftVersion {
                id: first.draft.id,
                version: first.draft.version
            })
            .is_err()
        );
        db.delete_editor_draft(&EditorDraftVersion {
            id: second.draft.id,
            version: second.draft.version,
        })
        .unwrap();
        assert_eq!(db.study_candidates().unwrap()[0].draft.id, again.draft.id);
        let mut replaced = cue.clone();
        replaced.text = "New source".into();
        db.set_segments(&cue.media_id, &[replaced]).unwrap();
        assert!(db.capture_candidate(cues, None).is_err());
        assert!(db.study_candidates().unwrap()[0].stale);
    }

    fn request(cue: &SubtitleSegment) -> SaveEditorDraft {
        SaveEditorDraft {
            id: "editor-1".into(),
            media_id: "media".into(),
            kind: "subtitle".into(),
            source_key: "cue".into(),
            expected_version: 0,
            source_cues: vec![cue.clone()],
            fields: [
                ("start", "00:"),
                ("end", ""),
                ("text", "Unfinished"),
                ("translation", ""),
            ]
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()))
            .collect(),
        }
    }

    #[test]
    fn untimed_passage_becomes_a_subtitle_only_with_authored_editor_times() {
        let (_dir, mut db, mut source) = fixture();
        source.timing_precision = "source_block".into();
        source.reading = Some(TranscriptReading {
            submission_start_ms: source.start_ms,
            submission_end_ms: source.end_ms,
            ordinal: 1,
            listen_range_ms: Some([200, 800]),
        });
        db.set_segments("media", std::slice::from_ref(&source))
            .unwrap();
        let mut edit = request(&source);
        edit.fields.insert("authorTimes".into(), "1".into());
        edit.fields.insert("start".into(), String::new());
        let saved = db.save_editor_draft(&edit).unwrap().draft;
        let reference = EditorDraftVersion {
            id: saved.id.clone(),
            version: saved.version,
        };
        let mut timed = source.clone();
        timed.text = "Edited passage".into();
        timed.timing_precision = "cue".into();
        timed.reading.as_mut().unwrap().listen_range_ms = None;
        timed.start_ms = 220;
        timed.end_ms = 740;
        assert!(db.commit_subtitle_editor_draft(&reference, &timed).is_err());
        assert_eq!(
            db.segment(&source.id).unwrap().timing_precision,
            "source_block"
        );
        edit.expected_version = saved.version;
        edit.fields.insert("start".into(), "0.220".into());
        edit.fields.insert("end".into(), "0.740".into());
        let saved = db.save_editor_draft(&edit).unwrap().draft;
        db.commit_subtitle_editor_draft(
            &EditorDraftVersion {
                id: saved.id,
                version: saved.version,
            },
            &timed,
        )
        .unwrap();
        let updated = db.segment(&source.id).unwrap();
        assert_eq!(
            (
                updated.start_ms,
                updated.end_ms,
                updated.timing_precision.as_str()
            ),
            (220, 740, "cue")
        );
        assert!(updated.reading.unwrap().listen_range_ms.is_none());
    }

    #[test]
    fn incomplete_input_survives_restart_and_stale_updates_do_not_overwrite() {
        let (directory, db, cue) = fixture();
        let mut request = request(&cue);
        let saved = db.save_editor_draft(&request).unwrap();
        assert!(!saved.stale);
        drop(db);
        let db = Store::open(directory.path().join("learning.sqlite")).unwrap();
        assert_eq!(
            db.list_editor_drafts("media").unwrap()[0].draft.fields["start"],
            "00:"
        );
        request.expected_version = 1;
        request.fields.insert("text".into(), "Newer input".into());
        assert_eq!(db.save_editor_draft(&request).unwrap().draft.version, 2);
        request.fields.insert("text".into(), "Stale input".into());
        assert!(db.save_editor_draft(&request).is_err());
        assert!(
            db.delete_editor_draft(&EditorDraftVersion {
                id: request.id.clone(),
                version: 1
            })
            .is_err()
        );
        assert_eq!(
            db.editor_draft(&request.id).unwrap().fields["text"],
            "Newer input"
        );
    }

    #[test]
    fn source_changes_keep_input_and_require_explicit_rebind_before_atomic_commit() {
        let (_directory, db, mut cue) = fixture();
        let saved = db.save_editor_draft(&request(&cue)).unwrap();
        cue.text = "Changed source".into();
        db.edit_segment(&cue).unwrap();
        let reference = EditorDraftVersion {
            id: saved.draft.id,
            version: 1,
        };
        assert!(db.list_editor_drafts("media").unwrap()[0].stale);
        assert!(db.commit_subtitle_editor_draft(&reference, &cue).is_err());
        let rebound = db
            .rebind_editor_draft(&reference, std::slice::from_ref(&cue))
            .unwrap();
        assert_eq!(rebound.draft.fields["text"], "Unfinished");
        assert!(!rebound.stale);
        let reference = EditorDraftVersion {
            id: reference.id,
            version: 2,
        };
        let mut invalid = cue.clone();
        invalid.end_ms = invalid.start_ms;
        assert!(
            db.commit_subtitle_editor_draft(&reference, &invalid)
                .is_err()
        );
        assert!(db.editor_draft(&reference.id).is_ok());
        cue.text = "User finished text".into();
        db.commit_subtitle_editor_draft(&reference, &cue).unwrap();
        assert!(db.list_editor_drafts("media").unwrap().is_empty());
        assert_eq!(db.segment("cue").unwrap().text, "User finished text");
        assert!(db.commit_subtitle_editor_draft(&reference, &cue).is_err());
    }

    #[test]
    fn learning_archives_preserve_drafts_without_reactivating_source_bindings() {
        let (directory, mut db, cue) = fixture();
        db.save_editor_draft(&request(&cue)).unwrap();
        let archive = db.archive().unwrap();
        assert_eq!(archive.schema_version, crate::transfer::ARCHIVE_VERSION);
        assert!(!archive.editor_drafts[0].binding_verified);
        for extension in ["json", "zip"] {
            let path = directory.path().join(format!("learning.{extension}"));
            if extension == "json" {
                crate::transfer::export_json(&archive, &path).unwrap();
            } else {
                crate::transfer::export_zip(&archive, directory.path(), &path).unwrap();
            }
            let restored = crate::transfer::read_archive(&path).unwrap();
            assert_eq!(restored.editor_drafts[0].fields["start"], "00:");
            assert!(!restored.editor_drafts[0].binding_verified);
            db.restore(
                &restored,
                &directory.path().join(format!("before-{extension}.sqlite")),
            )
            .unwrap();
            assert!(db.list_editor_drafts("media").unwrap()[0].stale);
        }
    }

    #[test]
    fn phrase_rebind_moves_source_identity_and_final_save_consumes_draft_once() {
        let (_directory, mut db, cue) = fixture();
        let mut request = request(&cue);
        request.kind = "phrase".into();
        request.fields = [
            ("term", "hello"),
            ("meaning", "greeting"),
            ("example", "Hello"),
            ("explanation", "Notes"),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();
        let saved = db.save_editor_draft(&request).unwrap();
        let mut replacement = cue.clone();
        replacement.id = "replacement".into();
        db.set_segments("media", std::slice::from_ref(&replacement))
            .unwrap();
        let reference = EditorDraftVersion {
            id: saved.draft.id,
            version: 1,
        };
        assert!(db.list_editor_drafts("media").unwrap()[0].stale);
        let rebound = db.rebind_editor_draft(&reference, &[replacement]).unwrap();
        assert_eq!(rebound.draft.source_key, "[\"replacement\"]");
        assert_eq!(rebound.draft.fields["meaning"], "greeting");
        let reference = EditorDraftVersion {
            id: reference.id,
            version: 2,
        };
        let card_request: SaveCard = serde_json::from_value(serde_json::json!({
            "mediaId":"media", "segmentId":"replacement", "term":"hello", "meaning":"greeting", "example":"Hello"
        })).unwrap();
        db.save_card_from_editor_draft(&reference, &card_request, None, None)
            .unwrap();
        assert!(db.list_editor_drafts("media").unwrap().is_empty());
        assert!(
            db.save_card_from_editor_draft(&reference, &card_request, None, None)
                .is_err()
        );
        assert_eq!(db.list_cards().unwrap().len(), 1);
    }
}
