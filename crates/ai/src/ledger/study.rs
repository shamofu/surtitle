//! An overlapping selection can be prepared while another quote is still open.
//! Check individual scenes inside the ledger's approval transaction.
use crate::{sha256_bytes, AiError, PreparedJob, RequestTask, Result};
use rusqlite::{params, Connection};
use std::collections::HashSet;

fn keys(task: &RequestTask) -> Result<Vec<String>> {
    match task {
        RequestTask::Decision {
            learning_language,
            scenes,
            card,
        } => scenes
            .iter()
            .map(|s| {
                Ok(sha256_bytes(&serde_json::to_vec(&(
                    "decision",
                    learning_language,
                    card,
                    s,
                ))?))
            })
            .collect(),
        RequestTask::SceneStudy {
            learning_language,
            explanation_language,
            proficiency,
            scenes,
            focus,
        } => scenes
            .iter()
            .map(|s| {
                Ok(sha256_bytes(&serde_json::to_vec(&(
                    "study",
                    learning_language,
                    explanation_language,
                    proficiency,
                    focus,
                    s,
                ))?))
            })
            .collect(),
        _ => Ok(Vec::new()),
    }
}

pub(super) fn check_overlap(db: &Connection, job: &str, plan: &PreparedJob) -> Result<()> {
    if !plan.requests.iter().any(|r| {
        matches!(
            r,
            RequestTask::Decision { .. } | RequestTask::SceneStudy { .. }
        )
    }) {
        return Ok(());
    }
    let mut pending = HashSet::new();
    let mut ordinals =
        db.prepare("SELECT ordinal FROM ai_requests WHERE job_id=? AND state!='completed'")?;
    for row in ordinals.query_map([job], |row| row.get::<_, u32>(0))? {
        let task = plan
            .requests
            .get(row? as usize)
            .ok_or(AiError::PreparationChanged)?;
        for key in keys(task)? {
            if !pending.insert(key) {
                return Err(AiError::Invalid(
                    "Duplicate scene in a study request".into(),
                ));
            }
        }
    }
    let mut others = db.prepare(
        "SELECT j.id,j.plan_json,j.digest FROM ai_jobs j WHERE j.deleted_at_ms IS NULL AND j.id<>?1
         AND json_extract(j.plan_json,'$.binding.media_id')=?2
         AND json_extract(j.plan_json,'$.binding.source_sha256')=?3
         AND json_extract(j.plan_json,'$.requests[0].kind') IN ('decision','scene_study')
         AND (j.state='approved' OR EXISTS(SELECT 1 FROM ai_requests r WHERE r.job_id=j.id
              AND r.state IN ('reserved','completed')))",
    )?;
    let mut relevant = db.prepare(
        "SELECT ordinal FROM ai_requests r JOIN ai_jobs j ON j.id=r.job_id
         WHERE r.job_id=? AND (j.state='approved' OR r.state IN ('reserved','completed'))",
    )?;
    let mut rows = others.query(params![
        job,
        plan.binding.media_id,
        plan.binding.source_sha256
    ])?;
    while let Some(row) = rows.next()? {
        let prior: PreparedJob = serde_json::from_str(&row.get::<_, String>(1)?)?;
        if prior.digest()? != row.get::<_, String>(2)? {
            return Err(AiError::PreparationChanged);
        }
        for index in relevant.query_map([row.get::<_, String>(0)?], |r| r.get::<_, u32>(0))? {
            let task = prior
                .requests
                .get(index? as usize)
                .ok_or(AiError::PreparationChanged)?;
            if keys(task)?.iter().any(|key| pending.contains(key)) {
                return Err(AiError::Invalid(
                    "この場面は処理中または受信済みです。候補を更新してください。 / This scene is already processing or saved. Refresh the selection.".into(),
                ));
            }
        }
    }
    Ok(())
}
