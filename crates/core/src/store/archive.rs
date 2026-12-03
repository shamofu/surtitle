use super::*;

impl Store {
    pub fn archive(&self) -> Result<LearningArchive> {
        Ok(LearningArchive {
            format: "surtitle.learning".into(),
            schema_version: crate::transfer::ARCHIVE_VERSION,
            exported_at: now(),
            media: self.list_media()?,
            segments: self.all(&format!(
                "SELECT data FROM segments ORDER BY media_id,{SUBTITLE_READING_ORDER}"
            ))?,
            cards: self.list_cards()?,
            reviews: self.list_reviews()?,
            subtitle_versions: self.all("SELECT data FROM subtitle_versions ORDER BY rowid")?,
            draft_study_selections: self
                .all::<DraftStudySelection>(
                    "SELECT data FROM draft_study_selections ORDER BY rowid",
                )?
                .iter()
                .map(DraftStudySelection::detached)
                .collect(),
            editor_drafts: self
                .all::<EditorDraft>("SELECT data FROM editor_drafts ORDER BY rowid")?
                .iter()
                .map(EditorDraft::detached)
                .collect(),
            transcript_issues: self
                .all("SELECT data FROM transcript_issues ORDER BY media_id,start_ms,id")?,
        })
    }
    pub fn backup(&self, path: &Path) -> Result<()> {
        self.conn
            .backup("main", path, None::<fn(rusqlite::backup::Progress)>)?;
        Ok(())
    }
    pub fn restore(&mut self, archive: &LearningArchive, backup_path: &Path) -> Result<()> {
        crate::transfer::validate(archive)?;
        self.backup(backup_path)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE learning_metadata SET value=? WHERE key='generation'",
            [id()],
        )?;
        tx.execute_batch(
            "DELETE FROM transcript_publications; DELETE FROM transcript_issues; DELETE FROM editor_drafts; DELETE FROM draft_study_selections; DELETE FROM transcript_range_selections; DELETE FROM transcript_range_revisions; DELETE FROM transcript_draft_heads; DELETE FROM transcript_adoptions; DELETE FROM transcript_drafts; DELETE FROM ai_result_applications; DELETE FROM reviews; DELETE FROM cards; DELETE FROM segments; DELETE FROM media;",
        )?;
        for m in &archive.media {
            tx.execute(
                "INSERT INTO media VALUES(?,?)",
                params![m.id, serde_json::to_string(m)?],
            )?;
        }
        for s in &archive.segments {
            tx.execute(
                "INSERT INTO segments VALUES(?,?,?,?)",
                params![
                    s.id,
                    s.media_id,
                    s.start_ms as i64,
                    serde_json::to_string(s)?
                ],
            )?;
        }
        for c in &archive.cards {
            tx.execute(
                "INSERT INTO cards VALUES(?,?)",
                params![c.id, serde_json::to_string(c)?],
            )?;
        }
        for selection in &archive.draft_study_selections {
            let selection = selection.detached();
            tx.execute(
                "INSERT INTO draft_study_selections(id,media_id,version,data) VALUES(?,?,?,?)",
                params![
                    selection.id,
                    selection.media_id,
                    selection.version as i64,
                    serde_json::to_string(&selection)?
                ],
            )?;
        }
        for version in &archive.subtitle_versions {
            tx.execute(
                "INSERT INTO subtitle_versions(id,media_id,data) VALUES(?,?,?)",
                params![
                    version.id,
                    version.media_id,
                    serde_json::to_string(version)?
                ],
            )?;
        }
        for draft in &archive.editor_drafts {
            let draft = draft.detached();
            tx.execute("INSERT INTO editor_drafts(id,media_id,kind,source_key,version,data) VALUES(?,?,?,?,?,?)",
                params![draft.id, draft.media_id, draft.kind, draft.source_key, draft.version as i64, serde_json::to_string(&draft)?])?;
        }
        super::transcript_issues::upsert_transcript_issues_on(&tx, &archive.transcript_issues)?;
        for r in &archive.reviews {
            tx.execute(
                "INSERT INTO reviews VALUES(?,?,?)",
                params![r.id, r.card_id, serde_json::to_string(r)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
