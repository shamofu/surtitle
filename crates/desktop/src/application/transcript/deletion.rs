//! A ledger tombstone revokes execution first. A durable ticket then carries
//! cross-store cleanup through interruption, including a process restart.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use surtitle_core::EditorDraft;

fn live_bindings(state: &AppState) -> Result<Vec<TranscriptJob>> {
    let mut bindings = Vec::new();
    for entry in fs::read_dir(bindings_root(state)?)? {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("Invalid transcript binding name")?;
        if !state.ai.job_exists(id)? {
            continue;
        }
        let binding: TranscriptJob = read_json(&path)?;
        ensure!(binding.job_id == id, "Transcript binding identity changed");
        bindings.push(binding);
    }
    Ok(bindings)
}

fn owners(
    state: &AppState,
    bindings: &[TranscriptJob],
    id: &str,
    directory: &Path,
) -> Result<BTreeSet<String>> {
    let mut jobs: BTreeSet<_> = state.ai.jobs_using_audio(directory)?.into_iter().collect();
    jobs.extend(
        bindings
            .iter()
            .filter(|b| b.preparation_id == id)
            .map(|b| b.job_id.clone()),
    );
    Ok(jobs)
}

fn check_repairs(state: &AppState, bindings: &[TranscriptJob], deleting: &[String]) -> Result<()> {
    for binding in bindings {
        if let Some(parent) = &binding.repair_parent
            && deleting.contains(&parent.job_id)
            && !deleting.contains(&binding.job_id)
        {
            anyhow::bail!(
                "参照中の修復ジョブを先に削除してください。 / Delete the referencing repair job first: {}",
                binding.job_id
            );
        }
    }
    for receipt in receipts(state)? {
        if let Some(parent) = repair_parent(&receipt)?
            && deleting.contains(&parent.job_id)
            && !bindings
                .iter()
                .any(|b| b.preparation_id == receipt.id && deleting.contains(&b.job_id))
        {
            anyhow::bail!(
                "参照中の修復用音声を先に削除してください。 / Delete the referencing repair preparation first: {}",
                receipt.id
            );
        }
    }
    Ok(())
}

fn directory_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .context("Invalid prepared audio directory name")
}

pub(crate) fn delete_job(state: &AppState, id: &str) -> Result<()> {
    retire_job(state, id, false)
}

pub(crate) fn discard_quote(state: &AppState, id: &str) -> Result<()> {
    retire_job(state, id, true)
}

fn retire_job(state: &AppState, id: &str, free_only: bool) -> Result<()> {
    uuid_id(id)?;
    let _review = lock(&state.ai_session.transcript_review)?;
    let jobs = [id.to_owned()];
    if !state.ai.job_was_deleted(id)? {
        let plan = state.ai.prepared_job(id)?;
        let Some(audio) = plan.requests.iter().find_map(audio_attachment) else {
            state.ai.retire_jobs(&jobs, None, None, free_only)?;
            return finish_jobs(state, &jobs);
        };
        let bindings = live_bindings(state)?;
        check_repairs(state, &bindings, &jobs)?;
        let binding = bindings.iter().find(|b| b.job_id == id);
        let directory = audio.path.parent().context("Audio directory missing")?;
        // A retired job must stay deletable even when its external tool/audio files have disappeared.
        // Only an app-owned receipt can authorize removing a directory.
        let candidates = receipts(state)?;
        let mut matching = candidates.iter().filter(|receipt| {
            binding.map_or_else(
                || receipt.directory == directory,
                |b| b.preparation_id == receipt.id,
            )
        });
        let receipt = matching.next();
        ensure!(matching.next().is_none(), "Duplicate audio preparation ID");
        state.ai.retire_jobs(
            &jobs,
            receipt
                .map(|r| r.id.as_str())
                .or_else(|| binding.map(|b| b.preparation_id.as_str())),
            receipt.map(|r| directory_name(&r.directory)).transpose()?,
            free_only,
        )?;
    }
    finish_jobs(state, &jobs)
}

pub(crate) fn delete_preparation(state: &AppState, id: &str) -> Result<()> {
    uuid_id(id)?;
    let _review = lock(&state.ai_session.transcript_review)?;
    if state.ai.preparation_was_deleted(id)? {
        if let Some((_, name)) = state
            .ai
            .pending_preparation_cleanup()?
            .into_iter()
            .find(|(pending, _)| pending == id)
        {
            remove_preparation(state, id, &name)?;
        }
        return Ok(());
    }
    let receipt = load_receipt(state, id)?;
    let bindings = live_bindings(state)?;
    let jobs: Vec<_> = owners(state, &bindings, id, &receipt.directory)?
        .into_iter()
        .collect();
    check_repairs(state, &bindings, &jobs)?;
    let name = directory_name(&receipt.directory)?;
    state.ai.retire_jobs(&jobs, Some(id), Some(name), true)?;
    finish_jobs(state, &jobs)?;
    remove_preparation(state, id, name)
}

fn finish_jobs(state: &AppState, jobs: &[String]) -> Result<()> {
    for ticket in state.ai.pending_job_cleanup()? {
        if jobs.contains(&ticket.job_id) {
            cleanup(state, &ticket)?;
        }
    }
    Ok(())
}

fn cleanup(state: &AppState, ticket: &DeletedJobCleanup) -> Result<()> {
    let id = ticket.job_id.as_str();
    let binding_path = binding_path(state, id)?;
    let binding: Option<TranscriptJob> = if binding_path.try_exists()? {
        Some(read_json(&binding_path)?)
    } else {
        None
    };
    let preparation_id = ticket
        .preparation_id
        .as_deref()
        .or_else(|| binding.as_ref().map(|b| b.preparation_id.as_str()));
    let mut db = lock(&state.db)?;
    let mut workspace = lock(&state.workspace)?;
    let mut drafts = Vec::new();
    let (manual, history) =
        db.authored_transcript_history::<ManualRangeRevision, TranscriptDraft>(id)?;
    for revision in manual {
        match revision.content {
            ManualTranscriptContent::ConfirmedNoSpeech => {
                let mut draft = detached_row(
                    ticket,
                    &revision.id,
                    0,
                    Row {
                        start: seconds(revision.binding.request_start_ms),
                        end: seconds(revision.binding.request_end_ms),
                        text: String::new(),
                    },
                    &revision.created_at,
                )?;
                draft
                    .fields
                    .insert("confirmedNoSpeech".into(), "true".into());
                drafts.push(draft);
            }
            ManualTranscriptContent::Subtitles { segments } => {
                for (i, s) in segments.into_iter().enumerate() {
                    drafts.push(detached_row(
                        ticket,
                        &revision.id,
                        i,
                        s.into(),
                        &revision.created_at,
                    )?);
                }
            }
        }
    }
    for draft in history {
        for conflict in draft.conflicts {
            if let Some(BoundaryChoice::Manual { segments }) = conflict.resolution {
                for (i, s) in segments.into_iter().enumerate() {
                    drafts.push(detached_row(
                        ticket,
                        &conflict.id,
                        i,
                        s.into(),
                        &surtitle_core::now(),
                    )?);
                }
            }
        }
    }
    let generation = db.learning_generation()?;
    let media_exists = db
        .list_media()?
        .iter()
        .any(|media| media.id == ticket.media_id);
    if media_exists {
        for raw in workspace.list(&generation)?.into_iter().filter(|d| {
            d.kind == "transcript_review" && d.fields.get("jobId").is_some_and(|job| job == id)
        }) {
            let source = raw.archive_id.as_deref().unwrap_or(&raw.entity_id);
            add_raw_rows(ticket, source, &raw.fields, &raw.updated_at, &mut drafts)?;
            if let Some(recovered) = raw.fields.get("recovery") {
                add_raw_rows(
                    ticket,
                    source,
                    &serde_json::from_str(recovered)?,
                    &raw.updated_at,
                    &mut drafts,
                )?;
            }
        }
    }
    db.detach_ai_result(id, &drafts)?;
    if media_exists {
        workspace.remove_retired_review_inputs(id)?;
    }
    drop(workspace);
    drop(db);
    state.preferences.update(|p| {
        p.quotes.remove(id);
        p.quote_generations.remove(id);
        p.ai_continuations
            .retain(|_, item| item.quote_id.as_deref() != Some(id));
        Ok(())
    })?;
    crate::application::ai::runtime::remove_history(state, id)?;
    if let Some(prep) = preparation_id {
        let directory = match &ticket.directory_name {
            Some(name) => Some(state.root.join("data-v1/prepared").join(name)),
            None => receipts(state)?
                .into_iter()
                .find(|r| r.id == prep)
                .map(|r| r.directory),
        };
        if let Some(directory) = directory
            && owners(state, &live_bindings(state)?, prep, &directory)?.is_empty()
        {
            remove_preparation(state, prep, directory_name(&directory)?)?;
        }
    }
    match fs::remove_file(binding_path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => (),
    }
    state.ai.finish_job_cleanup(id)?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
struct Row {
    start: String,
    end: String,
    text: String,
}

impl From<ReviewText> for Row {
    fn from(s: ReviewText) -> Self {
        Self {
            start: seconds(s.start_ms),
            end: seconds(s.end_ms),
            text: s.text,
        }
    }
}

fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

fn add_raw_rows(
    ticket: &DeletedJobCleanup,
    source: &str,
    fields: &BTreeMap<String, String>,
    updated: &str,
    drafts: &mut Vec<EditorDraft>,
) -> Result<()> {
    let no_speech = fields.get("confirmedNoSpeech").is_some_and(|v| v == "true");
    let mut has_rows = false;
    if let Some(rows) = fields.get("rows") {
        // Older workspace files can contain an incomplete serialized row list.
        // Preserve such input verbatim as editable text.
        let rows = serde_json::from_str::<Vec<Row>>(rows).unwrap_or_else(|_| {
            vec![Row {
                start: String::new(),
                end: String::new(),
                text: rows.clone(),
            }]
        });
        for (i, row) in rows.into_iter().enumerate() {
            has_rows = true;
            let mut draft = detached_row(ticket, source, i, row, updated)?;
            if no_speech {
                draft
                    .fields
                    .insert("confirmedNoSpeech".into(), "true".into());
            }
            drafts.push(draft);
        }
    }
    if no_speech && !has_rows {
        let mut draft = detached_row(
            ticket,
            source,
            0,
            Row {
                start: String::new(),
                end: String::new(),
                text: String::new(),
            },
            updated,
        )?;
        draft
            .fields
            .insert("confirmedNoSpeech".into(), "true".into());
        drafts.push(draft);
    }
    Ok(())
}

fn detached_row(
    ticket: &DeletedJobCleanup,
    source: &str,
    i: usize,
    row: Row,
    updated: &str,
) -> Result<EditorDraft> {
    let key = format!(
        "review-{}",
        sha256_bytes(&serde_json::to_vec(&(&ticket.job_id, source, i, &row))?)
    );
    Ok(EditorDraft {
        id: key.clone(),
        source_key: key,
        media_id: ticket.media_id.clone(),
        kind: "subtitle".into(),
        version: 1,
        fields: [
            ("start".into(), row.start),
            ("end".into(), row.end),
            ("text".into(), row.text),
            ("translation".into(), String::new()),
        ]
        .into(),
        source_media_signature: String::new(),
        source_cues: vec![],
        binding_verified: false,
        created_at: updated.into(),
        updated_at: updated.into(),
    })
}

fn remove_preparation(state: &AppState, id: &str, name: &str) -> Result<()> {
    uuid_id(id)?;
    ensure!(
        Path::new(name).components().count() == 1
            && matches!(
                Path::new(name).components().next(),
                Some(std::path::Component::Normal(_))
            ),
        "Invalid prepared audio path"
    );
    let data_root = state.root.join("data-v1");
    let root = data_root.join("prepared");
    if root.try_exists()? {
        verify_owned_directory(&state.root, &data_root)?;
        verify_owned_directory(&data_root, &root)?;
    }
    let path = root.join(name);
    let trash = root.join(format!(".deleted-{id}"));
    state.ai.begin_preparation_cleanup(id, name)?;
    if path.try_exists()? {
        verify_owned_directory(&root, &path)?;
        let receipt: AudioPreparationReceipt = read_json(&path.join("receipt.json"))?;
        ensure!(
            receipt.id == id && receipt.directory.canonicalize()? == path.canonicalize()?,
            "Audio preparation ownership changed"
        );
        fs::rename(&path, &trash)?;
    }
    state.preferences.update(|p| {
        p.ai_continuations
            .retain(|_, item| item.preparation_id.as_deref() != Some(id));
        Ok(())
    })?;
    if trash.try_exists()? {
        remove_trash(&root, &trash)?;
    }
    state.ai.finish_preparation_cleanup(id)?;
    Ok(())
}

fn verify_owned_directory(parent: &Path, path: &Path) -> Result<()> {
    ensure!(
        !fs::symlink_metadata(path)?.file_type().is_symlink()
            && path.canonicalize()? == parent.canonicalize()?.join(directory_name(path)?),
        "Directory is outside its owned location"
    );
    Ok(())
}

fn remove_trash(root: &Path, trash: &Path) -> Result<()> {
    ensure!(
        directory_name(trash)?
            .strip_prefix(".deleted-")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()),
        "Invalid retired audio directory"
    );
    verify_owned_directory(root, trash)?;
    fs::remove_dir_all(trash)?;
    Ok(())
}

pub(crate) fn recover(state: &AppState) -> Result<()> {
    for ticket in state.ai.pending_job_cleanup()? {
        if let Err(error) = cleanup(state, &ticket) {
            let operation = state.operations.start(
                "cleanup",
                "削除を完了できませんでした / Could not finish deletion",
                crate::application::operations::OperationContext {
                    media_id: Some(&ticket.media_id),
                    ..Default::default()
                },
            )?;
            operation.finish(&Err::<(), _>(error), false, None);
        }
    }
    for (id, name) in state.ai.pending_preparation_cleanup()? {
        if let Err(error) = remove_preparation(state, &id, &name) {
            let op = state.operations.start(
                "cleanup",
                "削除を完了できませんでした / Could not finish deletion",
                Default::default(),
            )?;
            op.finish(&Err::<(), _>(error), false, None);
        }
    }
    Ok(())
}
