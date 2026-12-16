use crate::*;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const ARCHIVE_VERSION: u32 = 4;
const MAX_EXAMPLES: usize = 1_000_000;
const MAX_JSON: u64 = 256 * 1024 * 1024;
const MAX_AUDIO: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Clone, Copy)]
struct ExportLimits {
    json: u64,
    audio: u64,
    total: u64,
}
const EXPORT_LIMITS: ExportLimits = ExportLimits {
    json: MAX_JSON,
    audio: MAX_AUDIO,
    total: MAX_TOTAL,
};

/// Count bytes actually written, including a source that grows after metadata
/// inspection. ZIP budgets refer to uncompressed contents, as the importer does.
struct LimitedWriter<'a, W> {
    inner: &'a mut W,
    limit: u64,
    written: u64,
}
impl<W: Write> Write for LimitedWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > self.limit.saturating_sub(self.written) {
            return Err(std::io::Error::other(
                "backup content exceeds its restore limit",
            ));
        }
        let written = self.inner.write(bytes)?;
        self.written += written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Only a successfully finished export replaces the destination. Cleanup is
/// limited to the uniquely created temporary file, never an existing backup.
struct PendingExport {
    path: Option<PathBuf>,
    file: Option<File>,
}
impl PendingExport {
    fn create(destination: &Path) -> Result<Self> {
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let path = parent.join(format!(".surtitle-export-{}.tmp", uuid::Uuid::new_v4()));
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        Ok(Self {
            path: Some(path),
            file: Some(file),
        })
    }
    fn persist(mut self, destination: &Path) -> Result<()> {
        self.file
            .take()
            .context("export file is closed")?
            .sync_all()?;
        std::fs::rename(
            self.path.as_ref().context("export file is missing")?,
            destination,
        )
        .context("Cannot replace the backup; choose a writable destination")?;
        self.path = None;
        Ok(())
    }
}
impl Drop for PendingExport {
    fn drop(&mut self) {
        self.file.take();
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn validate(a: &LearningArchive) -> Result<()> {
    ensure!(
        a.format == "surtitle.learning" && a.schema_version == ARCHIVE_VERSION,
        "unsupported backup format"
    );
    ensure!(
        a.media.len() <= 100_000 && a.cards.len() <= 1_000_000 && a.segments.len() <= 2_000_000,
        "backup exceeds limits"
    );
    let unique = |items: Vec<&str>| -> Result<HashSet<String>> {
        let mut set = HashSet::new();
        for item in items {
            ensure!(
                !item.is_empty() && item.len() < 256 && set.insert(item.to_owned()),
                "duplicate or invalid identifier"
            );
        }
        Ok(set)
    };
    let media = unique(a.media.iter().map(|x| x.id.as_str()).collect())?;
    ensure!(a.editor_drafts.len() <= 100_000, "Too many editor drafts");
    unique(
        a.editor_drafts
            .iter()
            .map(|draft| draft.id.as_str())
            .collect(),
    )?;
    let mut editor_keys = HashSet::new();
    for draft in &a.editor_drafts {
        crate::store::editor_drafts::validate(draft)?;
        ensure!(
            media.contains(&draft.media_id)
                && editor_keys.insert((&draft.media_id, &draft.kind, &draft.source_key)),
            "Orphan or duplicate editor draft"
        );
    }
    ensure!(
        a.draft_study_selections.len() <= 1_000_000,
        "Too many draft study selections"
    );
    unique(
        a.draft_study_selections
            .iter()
            .map(|x| x.id.as_str())
            .collect(),
    )?;
    let media_by_id: std::collections::HashMap<_, _> = a
        .media
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    ensure!(
        a.transcript_issues.len() <= 100_000,
        "Too many transcript range notes"
    );
    unique(
        a.transcript_issues
            .iter()
            .map(|issue| issue.id.as_str())
            .collect(),
    )?;
    for issue in &a.transcript_issues {
        crate::store::transcript_issues::validate(issue)?;
        let source = media_by_id
            .get(issue.media_id.as_str())
            .context("Orphan transcript range note")?;
        ensure!(
            !issue.active || issue.end_ms <= source.duration_ms,
            "Transcript range note exceeds media duration"
        );
    }
    for selection in &a.draft_study_selections {
        let source = media_by_id
            .get(selection.media_id.as_str())
            .context("Orphan draft study selection")?;
        crate::store::draft_study::validate(selection, source)?;
    }
    unique(a.segments.iter().map(|x| x.id.as_str()).collect())?;
    let cards = unique(a.cards.iter().map(|x| x.id.as_str()).collect())?;
    unique(a.subtitle_versions.iter().map(|x| x.id.as_str()).collect())?;
    ensure!(
        a.subtitle_versions.len() <= 100_000,
        "too many saved subtitle versions"
    );
    let mut version_segments = 0usize;
    for version in &a.subtitle_versions {
        ensure!(
            media.contains(&version.media_id) && version.label.len() <= 4096,
            "invalid subtitle version"
        );
        crate::datetime::parse_rfc3339(&version.created_at)?;
        version_segments = version_segments
            .checked_add(version.segments.len())
            .context("subtitle version size overflow")?;
        ensure!(
            version_segments <= 2_000_000,
            "too many saved version subtitles"
        );
        unique(version.segments.iter().map(|s| s.id.as_str()).collect())?;
        for s in &version.segments {
            crate::store::validate_segment(s)?;
            ensure!(
                s.media_id == version.media_id,
                "wrong subtitle version media"
            );
        }
    }
    unique(a.reviews.iter().map(|x| x.id.as_str()).collect())?;
    for s in &a.segments {
        crate::store::validate_segment(s)?;
        ensure!(media.contains(&s.media_id), "orphan subtitle");
    }
    let mut example_ids = HashSet::new();
    let mut capture_keys = HashSet::new();
    for c in &a.cards {
        for example in &c.examples {
            ensure!(
                example_ids.len() < MAX_EXAMPLES
                    && !example.id.is_empty()
                    && example.id.len() < 256
                    && example_ids.insert(&example.id),
                "Too many examples or duplicate example ID"
            );
            let key = &example.capture_key;
            ensure!(
                !key.is_empty() && key.len() <= 4096 && capture_keys.insert(key),
                "Invalid or duplicate captured example"
            );
            validate_example(example)?;
        }
        ensure!(
            c.last_reviewed_example_id
                .as_ref()
                .is_none_or(|id| c.examples.iter().any(|e| &e.id == id)),
            "Review cursor references an example outside its card"
        );
        ensure!(
            !c.term.trim().is_empty() && c.term.len() < 4096 && c.meaning.len() < 64 * 1024,
            "invalid card"
        );
        crate::datetime::parse_rfc3339(&c.due_at)?;
        crate::datetime::parse_rfc3339(&c.created_at)?;
        if let Some(last) = &c.last_review {
            crate::datetime::parse_rfc3339(last)?;
        }
        if let Some(memory) = c.memory {
            ensure!(
                memory.stability.is_finite()
                    && memory.difficulty.is_finite()
                    && memory.stability > 0.
                    && (1.0..=10.0).contains(&memory.difficulty),
                "invalid FSRS memory"
            );
        }
    }
    for r in &a.reviews {
        crate::datetime::parse_rfc3339(&r.reviewed_at)?;
        ensure!(cards.contains(&r.card_id), "orphan review");
        ensure!(
            ["again", "hard", "good", "easy"].contains(&r.rating.as_str()),
            "invalid rating"
        );
    }
    Ok(())
}

fn validate_example(example: &CardExample) -> Result<()> {
    crate::datetime::parse_rfc3339(&example.saved_at)?;
    ensure!(
        !example.media_id.is_empty()
            && example.media_id.len() < 256
            && (1..=64).contains(&example.source_cues.len()),
        "Invalid example source"
    );
    if let Some(range) = example.audio_clip_range {
        range.validate_source(example.start_ms, example.end_ms)?;
    }
    let mut ids = HashSet::new();
    for cue in &example.source_cues {
        crate::store::validate_segment(cue)?;
        ensure!(
            !cue.id.is_empty()
                && cue.id.len() < 256
                && ids.insert(&cue.id)
                && cue.media_id == example.media_id
                && crate::is_usable_subtitle_status(&cue.status),
            "Invalid example source subtitle"
        );
    }
    let first = &example.source_cues[0];
    let start = example
        .source_cues
        .iter()
        .map(|cue| cue.start_ms)
        .min()
        .unwrap();
    let end = example
        .source_cues
        .iter()
        .map(|cue| cue.end_ms)
        .max()
        .unwrap();
    let contained = if example.source_cues.len() == 1 && first.timing_precision == "source_block" {
        example.start_ms >= start && example.end_ms <= end
    } else {
        example.start_ms == start && example.end_ms == end
    };
    ensure!(
        contained
            && first.id == example.segment_id
            && example.start_ms < example.end_ms
            && example.end_ms - example.start_ms <= 180_000,
        "Example source range mismatch"
    );
    Ok(())
}

pub fn export_json(archive: &LearningArchive, path: &Path) -> Result<()> {
    export_json_with_limits(archive, path, EXPORT_LIMITS)
}
fn export_json_with_limits(
    archive: &LearningArchive,
    path: &Path,
    limits: ExportLimits,
) -> Result<()> {
    validate(archive)?;
    let mut portable = archive.clone();
    portable.editor_drafts = portable
        .editor_drafts
        .iter()
        .map(EditorDraft::detached)
        .collect();
    portable.draft_study_selections = portable
        .draft_study_selections
        .iter()
        .map(DraftStudySelection::detached)
        .collect();
    // No arbitrary machine-local file can be reactivated through a backup.
    for example in portable.cards.iter_mut().flat_map(|c| &mut c.examples) {
        example.audio_path = None;
    }
    let mut pending = PendingExport::create(path)?;
    serde_json::to_writer_pretty(
        LimitedWriter {
            inner: pending.file.as_mut().context("export file is closed")?,
            limit: limits.json.min(limits.total),
            written: 0,
        },
        &portable,
    )
    .context("Learning JSON could not be exported within the restore size limit")?;
    pending.persist(path)
}

pub fn export_zip(archive: &LearningArchive, audio_root: &Path, path: &Path) -> Result<()> {
    export_zip_with_limits(archive, audio_root, path, EXPORT_LIMITS)
}
fn export_zip_with_limits(
    archive: &LearningArchive,
    audio_root: &Path,
    path: &Path,
    limits: ExportLimits,
) -> Result<()> {
    validate(archive)?;
    let mut portable = archive.clone();
    portable.editor_drafts = portable
        .editor_drafts
        .iter()
        .map(EditorDraft::detached)
        .collect();
    portable.draft_study_selections = portable
        .draft_study_selections
        .iter()
        .map(DraftStudySelection::detached)
        .collect();
    let audio_context = |term: &str, card_id: &str, example_id: &str| {
        format!(
            "Saved audio for example {example_id} of card '{term}' ({card_id}) is unavailable or invalid; restore its clip before creating an audio backup",
        )
    };
    let mut root = None;
    let mut pending = PendingExport::create(path)?;
    let mut zip = ZipWriter::new(pending.file.as_mut().context("export file is closed")?);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o600);
    let mut total = 0u64;
    for card in &mut portable.cards {
        for example in &mut card.examples {
            let Some(source) = example.audio_path.take() else {
                continue;
            };
            let context = audio_context(&card.term, &card.id, &example.id);
            if root.is_none() {
                root = Some(audio_root.canonicalize().with_context(|| context.clone())?);
            }
            let source = Path::new(&source)
                .canonicalize()
                .with_context(|| context.clone())?;
            ensure!(
                source.starts_with(root.as_ref().context("missing audio root")?),
                "{context}: outside managed storage"
            );
            ensure!(
                source
                    .metadata()
                    .with_context(|| context.clone())?
                    .is_file(),
                "{context}: not a regular file"
            );
            let mut file = File::open(source).with_context(|| context.clone())?;
            let metadata = file.metadata().with_context(|| context.clone())?;
            ensure!(metadata.is_file(), "{context}: not a regular file");
            ensure!(
                metadata.len() <= limits.audio,
                "Audio for card '{}' ({}) exceeds the per-clip restore size limit",
                card.term,
                card.id
            );
            let remaining = limits
                .total
                .checked_sub(total)
                .context("backup exceeds total restore size limit")?;
            ensure!(
                metadata.len() <= remaining,
                "backup exceeds total restore size limit"
            );
            let name = format!("audio/{}.wav", uuid::Uuid::new_v4());
            zip.start_file(&name, options)?;
            let limit = limits.audio.min(remaining);
            let copied = std::io::copy(
                &mut (&mut file).take(limit.saturating_add(1)),
                &mut LimitedWriter {
                    inner: &mut zip,
                    limit,
                    written: 0,
                },
            )
            .with_context(|| context.clone())?;
            ensure!(
                copied == metadata.len(),
                "{context}: size changed during export"
            );
            total = total.checked_add(copied).context("archive size overflow")?;
            example.audio_path = Some(name);
        }
    }
    zip.start_file("learning.json", options)?;
    serde_json::to_writer_pretty(
        LimitedWriter {
            inner: &mut zip,
            limit: limits.json.min(
                limits
                    .total
                    .checked_sub(total)
                    .context("backup exceeds total restore size limit")?,
            ),
            written: 0,
        },
        &portable,
    )
    .context("Learning JSON exceeds the JSON or total restore size limit")?;
    zip.finish()?;
    pending.persist(path)
}

/// Preview performs no writes. Every entry is checked before extraction or DB replacement.
pub fn read_archive(path: &Path) -> Result<LearningArchive> {
    let is_zip = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let mut archive: LearningArchive = if is_zip {
        let mut zip = ZipArchive::new(File::open(path)?)?;
        ensure!(zip.len() <= MAX_EXAMPLES + 1, "too many archive entries");
        let mut total = 0u64;
        let mut names = HashSet::new();
        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            let name = entry.name()?;
            let name = name.as_ref();
            ensure!(names.insert(name.to_owned()), "duplicate ZIP entry");
            ensure!(
                entry.enclosed_name().is_some() && !name.contains('\\') && !name.contains(':'),
                "unsafe ZIP path"
            );
            ensure!(
                entry.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
                "symlinks not allowed"
            );
            let valid = name == "learning.json" || valid_audio_name(name);
            ensure!(valid, "unexpected file in learning backup");
            ensure!(
                entry.size()
                    <= if name == "learning.json" {
                        MAX_JSON
                    } else {
                        MAX_AUDIO
                    },
                "oversized ZIP entry"
            );
            total = total
                .checked_add(entry.size())
                .context("archive size overflow")?;
            ensure!(total <= MAX_TOTAL, "archive exceeds size limit");
        }
        let entry = zip.by_name("learning.json")?;
        let parsed: LearningArchive = decode_archive(entry)?;
        for example in parsed.cards.iter().flat_map(|c| &c.examples) {
            if let Some(audio) = &example.audio_path {
                ensure!(
                    valid_audio_name(audio) && names.remove(audio),
                    "Missing, shared or invalid example audio"
                );
            }
        }
        ensure!(names.len() == 1, "Unreferenced audio in learning backup");
        parsed
    } else {
        ensure!(path.metadata()?.len() <= MAX_JSON, "backup too large");
        let mut parsed: LearningArchive = decode_archive(File::open(path)?)?;
        // JSON contains no audio payload: never trust an arbitrary path from another machine.
        for example in parsed.cards.iter_mut().flat_map(|c| &mut c.examples) {
            example.audio_path = None;
        }
        parsed
    };
    validate(&archive)?;
    archive.editor_drafts = archive
        .editor_drafts
        .iter()
        .map(EditorDraft::detached)
        .collect();
    archive.draft_study_selections = archive
        .draft_study_selections
        .iter()
        .map(DraftStudySelection::detached)
        .collect();
    Ok(archive)
}

fn decode_archive(reader: impl Read) -> Result<LearningArchive> {
    serde_json::from_reader(reader.take(MAX_JSON + 1)).with_context(|| {
        format!("Invalid learning backup; expected surtitle.learning version {ARCHIVE_VERSION}")
    })
}

fn valid_audio_name(name: &str) -> bool {
    name.strip_prefix("audio/")
        .and_then(|s| s.strip_suffix(".wav"))
        .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s))
}

/// Extracts to a new independent directory. Caller restores DB only after this succeeds.
pub fn materialize_audio(
    path: &Path,
    archive: &mut LearningArchive,
    audio_root: &Path,
) -> Result<PathBuf> {
    let target = audio_root.join(format!("restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&target)?;
    if !archive
        .cards
        .iter()
        .flat_map(|c| &c.examples)
        .any(|e| e.audio_path.is_some())
    {
        return Ok(target);
    }
    let mut zip = ZipArchive::new(File::open(path)?)?;
    for example in archive.cards.iter_mut().flat_map(|c| &mut c.examples) {
        if let Some(name) = example.audio_path.take() {
            ensure!(valid_audio_name(&name), "unsafe audio path");
            let destination =
                target.join(Path::new(&name).file_name().context("missing filename")?);
            let mut source = zip.by_name(&name)?;
            ensure!(source.size() <= MAX_AUDIO, "card audio too large");
            let mut output = File::create(&destination)?;
            std::io::copy(&mut (&mut source).take(MAX_AUDIO + 1), &mut output)?;
            ensure!(
                output.metadata()?.len() <= MAX_AUDIO,
                "card audio too large"
            );
            output.sync_all()?;
            example.audio_path = Some(destination.to_string_lossy().into_owned());
        }
    }
    Ok(target)
}

pub fn export_delimited(cards: &[StudyCard], separator: char) -> String {
    fn field(value: &str) -> String {
        // Spreadsheet consumers must not interpret user or model text as formulas.
        let value = if value.starts_with(['\t', '\r'])
            || value.trim_start().starts_with(['=', '+', '-', '@'])
        {
            format!("'{value}")
        } else {
            value.to_owned()
        };
        format!("\"{}\"", value.replace('"', "\"\""))
    }
    let sep = separator.to_string();
    let mut out = vec![
        [
            "term",
            "meaning",
            "example",
            "translation",
            "explanation",
            "language",
            "source",
            "start_ms",
            "end_ms",
            "due_at",
            "card_id",
            "example_id",
            "source_text",
        ]
        .join(&sep),
    ];
    for c in cards {
        let mut write_row = |example: Option<&CardExample>| {
            out.push(
                [
                    c.term.clone(),
                    c.meaning.clone(),
                    c.example.clone(),
                    c.translation.clone().unwrap_or_default(),
                    c.explanation.clone().unwrap_or_default(),
                    c.language.clone(),
                    example.map(|e| e.source_title.clone()).unwrap_or_default(),
                    example.map(|e| e.start_ms.to_string()).unwrap_or_default(),
                    example.map(|e| e.end_ms.to_string()).unwrap_or_default(),
                    c.due_at.clone(),
                    c.id.clone(),
                    example.map(|e| e.id.clone()).unwrap_or_default(),
                    example
                        .and_then(CardExample::original_text)
                        .unwrap_or_default(),
                ]
                .iter()
                .map(|s| field(s))
                .collect::<Vec<_>>()
                .join(&sep),
            );
        };
        if c.examples.is_empty() {
            write_row(None);
        } else {
            for example in &c.examples {
                write_row(Some(example));
            }
        }
    }
    out.join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn setup() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Store::open(dir.path().join("learning.sqlite")).unwrap();
        let media = Media {
            id: "m".into(),
            title: "日本語 & media".into(),
            path: dir.path().join("media.mp4").to_string_lossy().into(),
            kind: "video".into(),
            duration_ms: 21_600_000,
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            created_at: now(),
            last_position_ms: 0,
            audio_stream_index: None,
            subtitle_stream_index: None,
            segment_count: 0,
            card_count: 0,
            status: "ready".into(),
            error: None,
        };
        db.put_media(&media).unwrap();
        let s = crate::subtitles::parse("1\n00:00:01,000 --> 00:00:02,000\nOriginal", "m").unwrap();
        db.set_segments("m", &s).unwrap();
        db.save_card(
            &SaveCard {
                source_range: None,
                media_id: "m".into(),
                segment_id: s[0].id.clone(),
                source_cue_ids: vec![],
                term: "=1+1".into(),
                meaning: "Meaning".into(),
                example: "Original".into(),
                translation: Some("元の文".into()),
                explanation: Some("Saved explanation".into()),
            },
            None,
        )
        .unwrap();
        (dir, db)
    }

    fn no_export_temps(directory: &Path) {
        assert!(std::fs::read_dir(directory).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".surtitle-export-")
        }));
    }

    #[test]
    fn delimited_exports_protect_spreadsheet_fields_and_keep_cards_without_examples() {
        let (_dir, db) = setup();
        let mut card = db.list_cards().unwrap().remove(0);
        card.examples.clear();
        card.meaning = "Say \"yes\", then\tcontinue".into();
        let header = "term,meaning,example,translation,explanation,language,source,start_ms,end_ms,due_at,card_id,example_id,source_text";

        for separator in [',', '\t'] {
            let delimiter = separator.to_string();
            let header = header.replace(',', &delimiter);
            for prefix in ['=', '+', '-', '@', '\t', '\r'] {
                card.term = format!("{prefix}sample");
                let row = [
                    &format!("\"'{prefix}sample\""),
                    "\"Say \"\"yes\"\", then\tcontinue\"",
                    "\"Original\"",
                    "\"元の文\"",
                    "\"Saved explanation\"",
                    "\"en\"",
                    "\"\"",
                    "\"\"",
                    "\"\"",
                    &format!("\"{}\"", card.due_at),
                    &format!("\"{}\"", card.id),
                    "\"\"",
                    "\"\"",
                ]
                .join(&delimiter);
                assert_eq!(
                    export_delimited(std::slice::from_ref(&card), separator),
                    format!("{header}\r\n{row}\r\n"),
                    "separator {separator:?}, field prefix {prefix:?}"
                );
            }
        }
    }

    #[test]
    fn archived_card_timestamps_survive_json_and_zip_verbatim() {
        let (dir, db) = setup();
        let mut archive = db.archive().unwrap();
        archive.cards[0].created_at = "2016-12-31 23:59:60.12500000z".into();
        archive.cards[0].due_at = "9999-12-31T23:59:59.000+09:00".into();
        archive.cards[0].last_review = Some("2017-01-01T00:59:60.250+01:00".into());
        let json = dir.path().join("dates.json");
        let zip = dir.path().join("dates.zip");
        export_json(&archive, &json).unwrap();
        export_zip(&archive, &dir.path().join("audio"), &zip).unwrap();
        for source in [json, zip] {
            let restored = read_archive(&source).unwrap();
            let card = &restored.cards[0];
            assert_eq!(card.created_at, archive.cards[0].created_at);
            assert_eq!(card.due_at, archive.cards[0].due_at);
            assert_eq!(card.last_review, archive.cards[0].last_review);
        }
    }

    #[test]
    fn clip_context_roundtrips_without_changing_source_and_invalid_ranges_fail() {
        let (dir, db) = setup();
        let mut archive = db.archive().unwrap();
        archive.cards[0].examples[0].audio_clip_range = Some(crate::AudioClipRange {
            start_ms: 850,
            end_ms: 2150,
        });
        let destination = dir.path().join("context.json");
        export_json(&archive, &destination).unwrap();
        let restored = read_archive(&destination).unwrap();
        assert_eq!(
            restored.cards[0].examples[0].audio_clip_range,
            archive.cards[0].examples[0].audio_clip_range
        );
        assert_eq!(
            (
                restored.cards[0].examples[0].start_ms,
                restored.cards[0].examples[0].end_ms
            ),
            (1000, 2000)
        );
        assert_eq!(
            serde_json::to_value(&restored.cards[0].examples[0].source_cues).unwrap(),
            serde_json::to_value(&archive.cards[0].examples[0].source_cues).unwrap()
        );
        archive.cards[0].examples[0]
            .audio_clip_range
            .as_mut()
            .unwrap()
            .start_ms = 1001;
        assert!(validate(&archive).is_err());
    }

    fn failed_export_preserves_destinations(
        directory: &Path,
        extension: &str,
        export: impl Fn(&Path) -> Result<()>,
    ) -> String {
        let existing = directory.join(format!("existing.{extension}"));
        let absent = directory.join(format!("new.{extension}"));
        std::fs::write(&existing, b"previous complete backup").unwrap();
        let error = export(&existing).unwrap_err();
        assert_eq!(
            std::fs::read(&existing).unwrap(),
            b"previous complete backup"
        );
        assert!(export(&absent).is_err());
        assert!(!absent.exists());
        no_export_temps(directory);
        format!("{error:#}")
    }

    #[test]
    fn missing_or_invalid_registered_audio_cannot_silently_become_an_audio_less_backup() {
        let (dir, db) = setup();
        let audio = dir.path().join("audio");
        std::fs::create_dir(&audio).unwrap();
        let outside = dir.path().join("outside.wav");
        std::fs::write(&outside, b"owned source clip").unwrap();
        for path in [audio.join("missing.wav"), audio.clone(), outside.clone()] {
            let mut archive = db.archive().unwrap();
            archive.cards[0].examples[0].audio_path = Some(path.to_string_lossy().into_owned());
            let original = serde_json::to_vec(&archive).unwrap();
            let error = failed_export_preserves_destinations(dir.path(), "zip", |destination| {
                export_zip(&archive, &audio, destination)
            });
            assert!(error.contains(&archive.cards[0].id));
            assert!(error.contains(&archive.cards[0].term));
            assert!(error.contains("restore its clip"));
            assert_eq!(serde_json::to_vec(&archive).unwrap(), original);
        }
        assert_eq!(std::fs::read(outside).unwrap(), b"owned source clip");
    }

    #[test]
    fn json_export_enforces_exact_serialized_size_without_replacing_previous_backup() {
        let (dir, db) = setup();
        let archive = db.archive().unwrap();
        let size = serde_json::to_vec_pretty(&archive).unwrap().len() as u64;
        failed_export_preserves_destinations(dir.path(), "json", |destination| {
            export_json_with_limits(
                &archive,
                destination,
                ExportLimits {
                    json: size - 1,
                    ..EXPORT_LIMITS
                },
            )
        });
        let destination = dir.path().join("existing.json");
        export_json_with_limits(
            &archive,
            &destination,
            ExportLimits {
                json: size,
                total: size,
                ..EXPORT_LIMITS
            },
        )
        .unwrap();
        assert_eq!(destination.metadata().unwrap().len(), size);
        assert_eq!(
            serde_json::to_vec(&read_archive(&destination).unwrap()).unwrap(),
            serde_json::to_vec(&archive).unwrap()
        );
        no_export_temps(dir.path());
    }

    #[test]
    fn zip_export_limits_cover_audio_json_and_their_uncompressed_sum() {
        let (dir, db) = setup();
        let audio = dir.path().join("audio");
        std::fs::create_dir(&audio).unwrap();
        let clip = audio.join("clip.wav");
        let samples = vec![0u8; 1024];
        std::fs::write(&clip, &samples).unwrap();
        let mut archive = db.archive().unwrap();
        archive.cards[0].examples[0].audio_path = Some(clip.to_string_lossy().into_owned());
        let reference = dir.path().join("reference.zip");
        export_zip(&archive, &audio, &reference).unwrap();
        let mut zip = ZipArchive::new(File::open(&reference).unwrap()).unwrap();
        let json_size = zip.by_name("learning.json").unwrap().size();
        let audio_size = samples.len() as u64;
        let exact = ExportLimits {
            json: json_size,
            audio: audio_size,
            total: json_size + audio_size,
        };
        for limits in [
            ExportLimits {
                audio: audio_size - 1,
                ..exact
            },
            ExportLimits {
                json: json_size - 1,
                ..exact
            },
            ExportLimits {
                total: exact.total - 1,
                ..exact
            },
            ExportLimits {
                total: audio_size - 1,
                ..exact
            },
        ] {
            failed_export_preserves_destinations(dir.path(), "zip", |destination| {
                export_zip_with_limits(&archive, &audio, destination, limits)
            });
        }
        let destination = dir.path().join("existing.zip");
        export_zip_with_limits(&archive, &audio, &destination, exact).unwrap();
        let restored = read_archive(&destination).unwrap();
        assert_eq!(restored.cards.len(), 1);
        let mut zip = ZipArchive::new(File::open(destination).unwrap()).unwrap();
        let mut actual = Vec::new();
        zip.by_name(restored.cards[0].examples[0].audio_path.as_ref().unwrap())
            .unwrap()
            .read_to_end(&mut actual)
            .unwrap();
        assert_eq!(actual, samples);
        assert_eq!(std::fs::read(clip).unwrap(), samples);
        no_export_temps(dir.path());
    }

    #[test]
    fn failed_final_rename_preserves_directory_and_removes_only_owned_temporary_file() {
        let (dir, db) = setup();
        let archive = db.archive().unwrap();
        let destination = dir.path().join("occupied");
        std::fs::create_dir(&destination).unwrap();
        let sentinel = destination.join("keep.txt");
        std::fs::write(&sentinel, b"existing directory content").unwrap();
        assert!(export_json(&archive, &destination).is_err());
        assert!(export_zip(&archive, &dir.path().join("unused-audio"), &destination).is_err());
        assert_eq!(
            std::fs::read(sentinel).unwrap(),
            b"existing directory content"
        );
        no_export_temps(dir.path());
    }

    #[test]
    fn streaming_budget_rejects_extra_bytes_after_a_successful_partial_write() {
        let mut bytes = Vec::new();
        let mut writer = LimitedWriter {
            inner: &mut bytes,
            limit: 4,
            written: 0,
        };
        writer.write_all(b"clip").unwrap();
        assert!(writer.write_all(b"grew").is_err());
        assert_eq!(writer.written, 4);
        assert_eq!(bytes, b"clip");
    }

    #[test]
    fn snapshots_review_restore_and_backup() {
        let (dir, mut db) = setup();
        let card = db.list_cards().unwrap().remove(0);
        let mut segment = db.list_segments("m").unwrap().remove(0);
        segment.text = "Changed".into();
        db.edit_segment(&segment).unwrap();
        assert_eq!(db.card(&card.id).unwrap().example, "Original");
        assert_eq!(
            db.card(&card.id).unwrap().explanation.as_deref(),
            Some("Saved explanation")
        );
        assert_eq!(
            db.card(&card.id).unwrap().translation.as_deref(),
            Some("元の文")
        );
        let rated = db
            .rate_card(&card.id, "good", 0.9, time::OffsetDateTime::now_utc())
            .unwrap();
        assert!(rated.memory.is_some());
        assert_eq!(rated.review_count, 1);
        let archive = db.archive().unwrap();
        db.rate_card(&card.id, "again", 0.9, time::OffsetDateTime::now_utc())
            .unwrap();
        let backup = dir.path().join("before.sqlite");
        db.restore(&archive, &backup).unwrap();
        assert_eq!(db.card(&card.id).unwrap().review_count, 1);
        assert_eq!(
            Store::open(backup)
                .unwrap()
                .card(&card.id)
                .unwrap()
                .review_count,
            2
        );
    }
    // Include every learning table and the device-local rows that restore clears.
    // Archive equality alone would miss loss of local review/application history.
    fn restore_fixture() -> (tempfile::TempDir, Store, LearningArchive) {
        let (dir, mut db) = setup();
        let card = db.list_cards().unwrap().remove(0);
        db.rate_card(&card.id, "good", 0.9, time::OffsetDateTime::now_utc())
            .unwrap();
        let mut segment = db.list_segments("m").unwrap().remove(0);
        segment.translation = Some("Retained local translation".into());
        db.apply_translations_once("local-paid-job", 0, &"a".repeat(64), &[segment])
            .unwrap();
        let segments = db.list_segments("m").unwrap();
        db.replace_subtitles("m", &segments, Some(1), true, "Retained edition")
            .unwrap();
        db.save_transcript_draft(
            "local-review-job",
            &"b".repeat(64),
            "base-digest",
            &serde_json::json!({"choice":"left"}),
        )
        .unwrap();
        db.save_transcript_range_revision(
            "local-review-job",
            &"b".repeat(64),
            0,
            &"c".repeat(64),
            0,
            &id(),
            &serde_json::json!({"text":"Retained manual range"}),
        )
        .unwrap();
        db.adopt_transcript_once(
            "local-adopted-job",
            &"d".repeat(64),
            &"e".repeat(64),
            "m",
            &crate::store::subtitle_revision(&segments).unwrap(),
            1000,
            2000,
            &segments,
        )
        .unwrap();
        db.begin_transcript_publication(
            "local-publication-job",
            &"f".repeat(64),
            "m",
            &crate::store::subtitle_revision(&db.list_segments("m").unwrap()).unwrap(),
            1000,
            2000,
        )
        .unwrap();
        db.activate_transcript_publication("local-publication-job", &"f".repeat(64))
            .unwrap();
        db.insert_draft_study_selection(&DraftStudySelection {
            id: "local-selection".into(),
            media_id: "m".into(),
            job_id: Some("local-review-job".into()),
            version: 1,
            text: "Retained bookmark".into(),
            start_ms: 1000,
            end_ms: 2000,
            source_start_ms: 1000,
            source_end_ms: 2000,
            cue_ids: vec![segments[0].id.clone()],
            ordinal: Some(0),
            origin: "manual".into(),
            timing: "cue".into(),
            confirmed: true,
            created_at: String::new(),
            updated_at: String::new(),
            source_snapshot: serde_json::json!({"digest":"retained-local-source"}),
        })
        .unwrap();
        db.save_editor_draft(&SaveEditorDraft {
            id: "local-editor".into(),
            media_id: "m".into(),
            kind: "phrase".into(),
            source_key: serde_json::to_string(&vec![&segments[0].id]).unwrap(),
            expected_version: 0,
            fields: [
                ("term", "unfinished"),
                ("meaning", ""),
                ("example", "Retained input"),
                ("explanation", "Notes"),
            ]
            .into_iter()
            .map(|(key, value)| (key.into(), value.into()))
            .collect(),
            source_cues: vec![segments[0].clone()],
        })
        .unwrap();
        db.upsert_transcript_issues(&[TranscriptIssueRecord {
            id: "portable-range-note".into(),
            media_id: "m".into(),
            source_id: "preparation".into(),
            kind: "no_speech".into(),
            start_ms: 1000,
            end_ms: 2000,
            active: true,
            alternatives: vec![],
        }])
        .unwrap();
        let mut incoming = db.archive().unwrap();
        incoming.media[0].title = "Replacement media".into();
        incoming.segments[0].text = "Replacement subtitle".into();
        incoming.cards[0].meaning = "Replacement definition".into();
        incoming.reviews[0].rating = "hard".into();
        validate(&incoming).unwrap();
        (dir, db, incoming)
    }

    type StoredRows = Vec<(String, Vec<Vec<rusqlite::types::Value>>)>;

    fn stored_rows(db: &Store) -> StoredRows {
        let tables = db
            .conn
            .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        tables
            .into_iter()
            .map(|table| {
                let mut statement = db
                    .conn
                    .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))
                    .unwrap();
                let columns = statement.column_count();
                let rows = statement
                    .query_map([], |row| {
                        (0..columns).map(|column| row.get(column)).collect()
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                (table, rows)
            })
            .collect()
    }

    fn assert_retained_after_reopen(db: Store, before: &StoredRows) {
        assert_eq!(&stored_rows(&db), before);
        let path = db.path.clone();
        drop(db);
        assert_eq!(&stored_rows(&Store::open(path).unwrap()), before);
    }

    #[test]
    fn invalid_restore_is_rejected_before_creating_backup_or_changing_rows() {
        let (dir, mut db, mut incoming) = restore_fixture();
        let before = stored_rows(&db);
        incoming.reviews.push(Review {
            id: id(),
            card_id: "absent".into(),
            rating: "good".into(),
            reviewed_at: now(),
            scheduled_days: 1,
        });
        let backup = dir.path().join("backup.sqlite");
        assert!(db.restore(&incoming, &backup).is_err());
        assert!(!backup.exists());
        assert_retained_after_reopen(db, &before);
    }

    #[test]
    fn failed_backup_keeps_all_learning_and_local_rows() {
        let (dir, mut db, incoming) = restore_fixture();
        let before = stored_rows(&db);
        let backup = dir.path().join("backup.sqlite");
        std::fs::create_dir(&backup).unwrap();
        let sentinel = backup.join("keep.txt");
        std::fs::write(&sentinel, b"existing backup destination").unwrap();
        assert!(db.restore(&incoming, &backup).is_err());
        assert_eq!(
            std::fs::read(sentinel).unwrap(),
            b"existing backup destination"
        );
        assert_retained_after_reopen(db, &before);
    }

    #[test]
    fn review_insert_failure_rolls_back_all_rows_and_retains_complete_backup() {
        let (dir, mut db, incoming) = restore_fixture();
        let before = stored_rows(&db);
        assert!(before.iter().all(|(_, rows)| !rows.is_empty()));
        // Reviews are inserted last, after deleting local state and inserting
        // replacement media, subtitles, cards, bookmarks and subtitle versions.
        db.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_restore_review BEFORE INSERT ON main.reviews
                 BEGIN SELECT RAISE(ABORT, 'forced restore review insert failure'); END;",
            )
            .unwrap();
        let backup = dir.path().join("before.sqlite");
        let error = db.restore(&incoming, &backup).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("forced restore review insert failure")
        );
        assert_eq!(stored_rows(&Store::open(backup).unwrap()), before);
        assert_retained_after_reopen(db, &before);
    }
    #[test]
    fn result_application_markers_stay_local_and_restore_clears_them() {
        let (dir, mut db) = setup();
        let mut segment = db.list_segments("m").unwrap().remove(0);
        segment.translation = Some("保存済み翻訳".into());
        let hash = "a".repeat(64);
        db.apply_translations_once("local-paid-job", 0, &hash, &[segment])
            .unwrap();
        assert!(db.ai_result_applied("local-paid-job", 0, &hash).unwrap());
        let archive = db.archive().unwrap();
        assert!(
            !serde_json::to_string(&archive)
                .unwrap()
                .contains("local-paid-job")
        );
        let backup = dir.path().join("before-restore.sqlite");
        db.restore(&archive, &backup).unwrap();
        assert!(!db.ai_result_applied("local-paid-job", 0, &hash).unwrap());
        assert!(
            Store::open(backup)
                .unwrap()
                .ai_result_applied("local-paid-job", 0, &hash)
                .unwrap()
        );
        assert_eq!(
            db.list_segments("m").unwrap()[0].translation.as_deref(),
            Some("保存済み翻訳")
        );
    }
    #[test]
    fn restores_and_exports_all_examples_with_independent_audio_and_shared_history() {
        let (dir, mut db) = setup();
        let audio = dir.path().join("audio");
        std::fs::create_dir(&audio).unwrap();
        let first_clip = audio.join("first.wav");
        let second_clip = audio.join("second.wav");
        std::fs::write(&first_clip, b"first audio").unwrap();
        std::fs::write(&second_clip, b"second audio").unwrap();
        let mut card = db.list_cards().unwrap().remove(0);
        card.example = "Edited example.".into();
        card.translation = Some("Edited first translation.".into());
        card.examples[0].audio_path = Some(first_clip.to_string_lossy().into_owned());
        db.put_card(&card).unwrap();

        let mut media = db.media("m").unwrap();
        media.id = "other".into();
        media.title = "Second work".into();
        db.put_media(&media).unwrap();
        let cues = crate::subtitles::parse(
            "1\n00:00:03,000 --> 00:00:04,000\nSecond original.",
            "other",
        )
        .unwrap();
        db.set_segments("other", &cues).unwrap();
        let request = SaveCard {
            media_id: media.id.clone(),
            segment_id: cues[0].id.clone(),
            source_cue_ids: vec![],
            source_range: None,
            term: card.term.clone(),
            meaning: card.meaning.clone(),
            example: String::new(),
            translation: Some("Translation of the second scene.".into()),
            explanation: None,
        };
        db.promote_card_with_source_snapshot(
            &request,
            &db.card_source_snapshot(&request).unwrap(),
            Some(second_clip.to_string_lossy().into_owned()),
            None,
            None,
            &CardDestination::Existing(card.id.clone()),
        )
        .unwrap();
        db.rate_card(&card.id, "good", 0.9, time::OffsetDateTime::now_utc())
            .unwrap();
        db.remove_media("other").unwrap();
        let archive = db.archive().unwrap();
        let card = &archive.cards[0];
        let examples = &card.examples;
        assert_eq!(examples.len(), 2);
        let json = dir.path().join("portable.json");
        export_json(&archive, &json).unwrap();
        let restored = read_archive(&json).unwrap();
        assert!(
            restored.cards[0]
                .examples
                .iter()
                .all(|e| e.audio_path.is_none())
        );
        assert_eq!(
            restored.cards[0].examples[1].original_text().as_deref(),
            Some("Second original.")
        );
        assert_eq!(
            restored.cards[0].last_reviewed_example_id,
            card.last_reviewed_example_id
        );
        assert_eq!(restored.reviews[0].card_id, card.id);
        assert_eq!(
            restored.cards[0].examples[1].translation.as_deref(),
            Some("Translation of the second scene.")
        );
        let zip = dir.path().join("portable.zip");
        export_zip(&archive, &audio, &zip).unwrap();
        let mut restored = read_archive(&zip).unwrap();
        materialize_audio(&zip, &mut restored, &audio).unwrap();
        db.restore(&restored, &dir.path().join("before.sqlite"))
            .unwrap();
        let restored = db.card(&card.id).unwrap();
        assert_eq!(restored.review_count, 1);
        assert_eq!(
            restored.example_translation(&restored.examples[0]),
            Some("Edited first translation.")
        );
        assert_eq!(
            restored.example_translation(&restored.examples[1]),
            Some("Translation of the second scene.")
        );
        assert_eq!(
            restored.last_reviewed_example_id,
            card.last_reviewed_example_id
        );
        for ((actual, expected), bytes) in restored
            .examples
            .iter()
            .zip(examples)
            .zip([b"first audio".as_slice(), b"second audio"])
        {
            assert_eq!(actual.id, expected.id);
            assert_eq!(actual.original_text(), expected.original_text());
            assert_eq!(
                std::fs::read(actual.audio_path.as_ref().unwrap()).unwrap(),
                bytes
            );
        }
        for separator in [',', '\t'] {
            let csv = export_delimited(&archive.cards, separator);
            let lines: Vec<_> = csv.lines().collect();
            assert_eq!(lines.len(), 3);
            assert!(
                lines[0].ends_with(
                    &["card_id", "example_id", "source_text"].join(&separator.to_string())
                )
            );
            for (row, example) in lines[1..].iter().zip(examples) {
                assert!(row.contains(&format!("\"{}\"", card.id)));
                assert!(row.contains(&format!("\"{}\"", example.id)));
                assert!(row.contains("\"Edited example.\""));
                assert!(row.ends_with(&format!("\"{}\"", example.original_text().unwrap())));
            }
        }
    }

    #[test]
    fn rejects_development_archives_without_changing_the_archive_or_store() {
        let (dir, mut db) = setup();
        let before = stored_rows(&db);
        let mut archive = db.archive().unwrap();
        for version in [1, 2, 3, ARCHIVE_VERSION + 1] {
            archive.schema_version = version;
            let backup = dir.path().join("untouched.sqlite");
            assert!(db.restore(&archive, &backup).is_err());
            assert!(!backup.exists());
            let mut document = serde_json::to_value(&archive).unwrap();
            let card = document["cards"][0].as_object_mut().unwrap();
            card.remove("examples");
            card.insert("sourceCues".into(), serde_json::json!([]));
            let json = dir.path().join("development.json");
            let zip = dir.path().join("development.zip");
            let content = serde_json::to_vec(&document).unwrap();
            std::fs::write(&json, &content).unwrap();
            let mut writer = ZipWriter::new(File::create(&zip).unwrap());
            writer
                .start_file("learning.json", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&content).unwrap();
            writer.finish().unwrap();
            for path in [json, zip] {
                let original = std::fs::read(&path).unwrap();
                assert!(read_archive(&path).is_err());
                assert_eq!(std::fs::read(&path).unwrap(), original);
            }
        }
        assert_retained_after_reopen(db, &before);
    }

    #[test]
    fn archive_requires_explicit_example_bounds_and_unambiguous_identity() {
        let (dir, db) = setup();
        let mut archive = db.archive().unwrap();
        let example = &mut archive.cards[0].examples[0];
        example.start_ms = 0;
        example.source_cues[0].start_ms = 0;
        example.source_cues[0].timing_precision = "source_block".into();
        let path = dir.path().join("example.json");
        export_json(&archive, &path).unwrap();
        for field in ["startMs", "endMs", "captureKey"] {
            let mut malformed = serde_json::to_value(&archive).unwrap();
            malformed["cards"][0]["examples"][0]
                .as_object_mut()
                .unwrap()
                .remove(field);
            std::fs::write(&path, serde_json::to_vec(&malformed).unwrap()).unwrap();
            assert!(read_archive(&path).is_err());
        }
        let mut other = archive.cards[0].clone();
        other.id = id();
        archive.cards.push(other);
        assert!(validate(&archive).is_err());
        archive.cards[1].examples[0].id = id();
        assert!(validate(&archive).is_err());
        archive.cards.pop();
        archive.cards[0].last_reviewed_example_id = Some("other-card-example".into());
        assert!(validate(&archive).is_err());
    }

    #[test]
    fn zip_roundtrip_and_path_traversal() {
        let (dir, mut db) = setup();
        let audio = dir.path().join("audio");
        std::fs::create_dir(&audio).unwrap();
        let original_audio = audio.join("snapshot.wav");
        let samples = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";
        std::fs::write(&original_audio, samples).unwrap();
        let mut card = db.list_cards().unwrap().remove(0);
        card.examples[0].audio_path = Some(original_audio.to_string_lossy().into_owned());
        db.put_card(&card).unwrap();
        let path = dir.path().join("backup.zip");
        export_zip(&db.archive().unwrap(), &audio, &path).unwrap();
        let mut restored = read_archive(&path).unwrap();
        assert_eq!(restored.cards.len(), 1);
        assert!(
            restored.cards[0].examples[0]
                .audio_path
                .as_deref()
                .unwrap()
                .starts_with("audio/")
        );
        let extraction = materialize_audio(&path, &mut restored, &audio).unwrap();
        let restored_audio = Path::new(restored.cards[0].examples[0].audio_path.as_ref().unwrap());
        assert!(restored_audio.starts_with(&extraction));
        assert_eq!(std::fs::read(restored_audio).unwrap(), samples);
        db.restore(&restored, &dir.path().join("before-audio-restore.sqlite"))
            .unwrap();
        assert_eq!(db.card(&card.id).unwrap().explanation, card.explanation);
        assert_eq!(std::fs::read(original_audio).unwrap(), samples);
        let json = dir.path().join("learning.json");
        export_json(&db.archive().unwrap(), &json).unwrap();
        assert!(
            read_archive(&json).unwrap().cards[0].examples[0]
                .audio_path
                .is_none()
        );
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("../evil.exe", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"evil").unwrap();
        zip.finish().unwrap();
        assert!(read_archive(&path).is_err());
    }
}
