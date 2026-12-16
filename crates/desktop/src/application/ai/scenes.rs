//! Ranking, changing levels and revisiting notes are local. Search and study
//! each create a separate request for approval before any billable work.
use super::*;
use std::collections::{HashMap, HashSet};
use surtitle_core::{Media, StudyCard, SubtitleSegment};

#[derive(Clone, Debug)]
pub(crate) struct NoteSource {
    pub(crate) quote: String,
    pub(crate) focus: Option<String>,
    pub(crate) scene: StudyScene,
    pub(crate) media_signature: String,
    pub(crate) proficiency: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ScenePick {
    pub(crate) scene: StudyScene,
    pub(crate) confidence: f64,
    pub(crate) translation: Option<String>,
}

#[derive(Default, Clone, Debug)]
pub(crate) struct SceneList {
    pub(crate) picks: Vec<ScenePick>,
    pub(crate) remaining: usize,
    pub(crate) classified: usize,
    pub(crate) card: Option<ExampleQuery>,
    pub(crate) media_signature: String,
}

pub(crate) fn media_signature(media: &Media) -> Result<String> {
    // Text-only study is still possible when the original media is offline.
    // A replacement at the same path invalidates the old evidence on reuse.
    let file =
        crate::application::transcript::study::source_metadata(std::path::Path::new(&media.path))
            .ok();
    Ok(sha256_bytes(&serde_json::to_vec(&(
        &media.id,
        &media.path,
        file,
        media.audio_stream_index,
        media.subtitle_stream_index,
        &media.learning_language,
        &media.explanation_language,
    ))?))
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewedExample {
    pub(crate) media_id: String,
    pub(crate) media_signature: String,
    pub(crate) card: ExampleQuery,
    pub(crate) pick: ScenePick,
}

impl ReviewedExample {
    pub(crate) fn verify(
        &self,
        db: &surtitle_core::Store,
        probed_stream: Option<u32>,
    ) -> Result<()> {
        let mut media = db.media(&self.media_id)?;
        let card = db.card(&self.card.card_id)?;
        // FFmpeg can establish the initial stream during capture. Only that
        // unresolved → probed transition may follow the user's confirmation.
        if let Some(index) = probed_stream {
            ensure!(
                media.audio_stream_index == Some(index),
                "音声が変わりました。 / Audio stream changed."
            );
            if self.media_signature != media_signature(&media)? {
                media.audio_stream_index = None;
            }
        }
        ensure!(
            query_for(&card, &media)? == self.card
                && self.media_signature == media_signature(&media)?
                && Corpus::new(&db.list_segments(&self.media_id)?).current(&self.pick.scene),
            "カードまたは出典が変わりました。 / The card or source changed."
        );
        Ok(())
    }

    pub(crate) fn request(&self, state: &AppState) -> Result<surtitle_core::SaveCard> {
        let db = lock(&state.db)?;
        self.verify(&db, None)?;
        let language = db.media(&self.media_id)?.learning_language;
        drop(db);
        let choices = list(state, &self.media_id, Some(&self.card.card_id))?;
        ensure!(
            choices.card.as_ref() == Some(&self.card)
                && choices.media_signature == self.media_signature
                && choices
                    .picks
                    .iter()
                    .any(|pick| pick.scene == self.pick.scene
                        && pick.translation == self.pick.translation),
            "用例の候補を選び直してください。 / Review the example again."
        );
        Ok(surtitle_core::SaveCard {
            media_id: self.media_id.clone(),
            segment_id: self.pick.scene.cues[0].id.clone(),
            source_cue_ids: self.pick.scene.cues.iter().map(|c| c.id.clone()).collect(),
            source_range: None,
            term: self.card.term.clone(),
            meaning: self.card.meaning.clone(),
            example: self.pick.scene.text(&language),
            translation: self.pick.translation.clone(),
            explanation: None,
        })
    }
}

fn query_for(card: &StudyCard, media: &Media) -> Result<ExampleQuery> {
    ensure!(
        card.language == media.learning_language,
        "同じ学習言語の教材を選んでください。 / Choose a source in the card's language."
    );
    Ok(ExampleQuery {
        card_id: card.id.clone(),
        term: card.term.clone(),
        meaning: card.meaning.clone(),
        example: card.example.clone(),
    })
}

fn usable(cue: &SubtitleSegment) -> bool {
    surtitle_core::is_usable_subtitle_status(&cue.status) && !cue.text.trim().is_empty()
}

fn source(cue: &SubtitleSegment) -> SourceCue {
    SourceCue {
        id: cue.id.clone(),
        start_ms: cue.start_ms,
        end_ms: cue.end_ms,
        text: cue.text.clone(),
    }
}

/// Keep the same adjacent cues for generation, reuse and stale-source checks.
/// The Decision provider only receives the sentence itself.
pub(super) struct Corpus<'a> {
    all: &'a [SubtitleSegment],
    positions: HashMap<&'a str, usize>,
}

impl<'a> Corpus<'a> {
    pub(super) fn new(all: &'a [SubtitleSegment]) -> Self {
        Self {
            all,
            positions: all
                .iter()
                .enumerate()
                .map(|(i, s)| (s.id.as_str(), i))
                .collect(),
        }
    }

    pub(super) fn cue(&self, id: &str) -> Option<&SubtitleSegment> {
        self.all.get(*self.positions.get(id)?)
    }

    fn scene(&self, first: usize, count: usize) -> Option<StudyScene> {
        let cues = self.all.get(first..first + count)?;
        let start = cues.iter().map(|s| s.start_ms).min()?;
        let end = cues.iter().map(|s| s.end_ms).max()?;
        if count > 64
            || !cues.iter().all(usable)
            || (end.saturating_sub(start) > 180_000
                && !(count == 1 && cues[0].timing_precision == "source_block"))
        {
            return None;
        }
        let mut before: Vec<_> = self.all[..first]
            .iter()
            .rev()
            .take(2)
            .take_while(|c| usable(c))
            .map(source)
            .collect();
        before.reverse();
        Some(StudyScene {
            cues: cues.iter().map(source).collect(),
            before,
            after: self.all[first + count..]
                .iter()
                .take(2)
                .take_while(|c| usable(c))
                .map(source)
                .collect(),
        })
    }

    pub(super) fn current(&self, scene: &StudyScene) -> bool {
        let Some(first) = scene
            .cues
            .first()
            .and_then(|c| self.positions.get(c.id.as_str()))
        else {
            return false;
        };
        self.scene(*first, scene.cues.len()).as_ref() == Some(scene)
    }

    fn sentences(&self, selected: Option<&HashSet<&str>>, manual: bool) -> Result<Vec<StudyScene>> {
        let included = |cue: &SubtitleSegment| {
            usable(cue) && selected.is_none_or(|ids| ids.contains(cue.id.as_str()))
        };
        let mut scenes = Vec::new();
        let mut index = 0;
        while index < self.all.len() {
            let cue = &self.all[index];
            if !included(cue) || cue.timing_precision != "cue" {
                if manual
                    && included(cue)
                    && let Some(scene) = self.scene(index, 1)
                {
                    scenes.push(scene);
                }
                index += 1;
                continue;
            }
            let start = index;
            while index < self.all.len()
                && included(&self.all[index])
                && self.all[index].timing_precision == "cue"
            {
                index += 1;
            }
            for range in surtitle_core::sentence_ranges(&self.all[start..index])? {
                // The learning store's reading order also governs saved audio clips.
                let first = range
                    .segment_ids
                    .iter()
                    .map(|id| self.positions[id.as_str()])
                    .min()
                    .unwrap();
                let count = range.segment_ids.len();
                let last = range
                    .segment_ids
                    .iter()
                    .map(|id| self.positions[id.as_str()])
                    .max()
                    .unwrap();
                if first + count == last + 1
                    && let Some(scene) = self.scene(first, count)
                {
                    scenes.push(scene);
                } else if manual {
                    bail!(
                        "短い連続した字幕を選んでください。 / Select a shorter, contiguous scene."
                    );
                }
            }
        }
        Ok(scenes)
    }

    fn translated(&self, scene: &StudyScene) -> Option<String> {
        let parts = scene
            .cues
            .iter()
            .map(|c| {
                self.all[*self.positions.get(c.id.as_str())?]
                    .translation
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(parts.join(" "))
    }
}

pub(crate) fn check_note(
    db: &surtitle_core::Store,
    media: &Media,
    note: &NoteSource,
    proficiency: &str,
) -> Result<()> {
    ensure!(
        proficiency == note.proficiency
            && media_signature(media)? == note.media_signature
            && Corpus::new(&db.list_segments(&media.id)?).current(&note.scene),
        "学習元が変わりました。場面を選び直してください。 / The scene or context has changed. Select it again."
    );
    Ok(())
}

pub(super) fn verify_sources(
    db: &surtitle_core::Store,
    media: &Media,
    plan: &PreparedJob,
) -> Result<()> {
    ensure!(
        media_signature(media)? == plan.binding.source_sha256,
        "教材または言語が変わりました。 / The source media or languages changed."
    );
    let all = db.list_segments(&media.id)?;
    let corpus = Corpus::new(&all);
    for task in &plan.requests {
        let scenes = match task {
            RequestTask::SceneStudy {
                scenes,
                learning_language,
                explanation_language,
                ..
            } => {
                ensure!(
                    *learning_language == media.learning_language
                        && *explanation_language == media.explanation_language,
                    "The languages changed"
                );
                scenes
            }
            RequestTask::Decision {
                scenes,
                learning_language,
                card,
            } => {
                ensure!(
                    *learning_language == media.learning_language,
                    "The learning language changed"
                );
                if let Some(query) = card {
                    ensure!(
                        query_for(&db.card(&query.card_id)?, media)? == *query,
                        "カードが変更されました。 / The card has changed."
                    );
                }
                scenes
            }
            _ => bail!("Invalid study request"),
        };
        ensure!(
            scenes.iter().all(|s| corpus.current(s)),
            "原文または前後の字幕が変更されました。 / Source subtitles or context changed."
        );
    }
    Ok(())
}

fn level(proficiency: &str) -> &'static str {
    match proficiency {
        "A1" | "A2" => "a2",
        "C1" | "C2" => "c1",
        _ => "b1",
    }
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Default)]
struct History<'a> {
    choices: HashMap<&'a StudyScene, &'a SceneChoice>,
    notes: HashMap<&'a StudyScene, &'a SceneNote>,
}

impl<'a> History<'a> {
    fn index(
        rows: &'a [StudyHistoryEntry],
        media: &Media,
        signature: &str,
        proficiency: &str,
        query: Option<&ExampleQuery>,
        focus: Option<&str>,
    ) -> Result<Self> {
        let mut cache = Self::default();
        for (_, plan, responses) in rows {
            if plan.binding.source_sha256 != signature
                || crate::application::transcript::study::quote_selection(plan)?.is_some()
            {
                continue;
            }
            for (ordinal, output) in responses {
                match (&plan.requests[*ordinal as usize], output) {
                    (
                        RequestTask::Decision {
                            scenes,
                            card,
                            learning_language,
                        },
                        ParsedOutput::Decision { choices },
                    ) if card.as_ref() == query
                        && *learning_language == media.learning_language
                        && choices.len() == scenes.len() =>
                    {
                        for (scene, choice) in scenes.iter().zip(choices) {
                            cache.choices.entry(scene).or_insert(choice);
                        }
                    }
                    (
                        RequestTask::SceneStudy {
                            scenes,
                            focus: saved,
                            learning_language,
                            explanation_language,
                            proficiency: saved_level,
                        },
                        ParsedOutput::SceneStudy { notes },
                    ) if (query.is_some() || saved.as_deref() == focus)
                        && saved_level == proficiency
                        && *learning_language == media.learning_language
                        && *explanation_language == media.explanation_language
                        && notes.len() == scenes.len() =>
                    {
                        for (scene, note) in scenes.iter().zip(notes) {
                            cache.notes.entry(scene).or_insert(note);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(cache)
    }

    fn choice(&self, scene: &StudyScene) -> Option<&SceneChoice> {
        self.choices.get(scene).copied()
    }

    fn note(&self, scene: &StudyScene) -> Option<&SceneNote> {
        self.notes.get(scene).copied()
    }
}

/// Share the same exclusions between the local picker and the paid request.
fn search_targets(
    db: &surtitle_core::Store,
    media: &Media,
    card_id: Option<&str>,
    corpus: &Corpus<'_>,
) -> Result<(Option<ExampleQuery>, Vec<StudyScene>)> {
    let mut seen = HashSet::new();
    let mut exclude = |cues: &[SubtitleSegment]| {
        let scene = StudyScene {
            cues: cues.iter().map(source).collect(),
            before: vec![],
            after: vec![],
        };
        seen.insert(normalized(&scene.text(&media.learning_language)));
    };
    let query = if let Some(id) = card_id {
        let card = db.card(id)?;
        for example in &card.examples {
            exclude(&example.source_cues);
        }
        let query = query_for(&card, media)?;
        seen.insert(normalized(&query.example));
        Some(query)
    } else {
        for card in db.list_cards()? {
            for example in card.examples.iter().filter(|e| e.media_id == media.id) {
                exclude(&example.source_cues);
            }
        }
        for view in db.list_editor_drafts(&media.id)? {
            if !view.stale
                && view.draft.kind == "phrase"
                && view.draft.source_key.starts_with("capture:")
            {
                exclude(&view.draft.source_cues);
            }
        }
        None
    };
    let scenes = corpus
        .sentences(None, false)?
        .into_iter()
        .filter(StudyScene::can_classify)
        .filter(|s| seen.insert(normalized(&s.text(&media.learning_language))))
        .collect();
    Ok((query, scenes))
}

/// Use the same sentence boundaries to reopen local notes and to prepare a batch.
pub(crate) fn selected_scenes<'a>(
    all: &[SubtitleSegment],
    ids: impl Iterator<Item = &'a str>,
) -> Result<Vec<StudyScene>> {
    let selected = ids.collect::<HashSet<_>>();
    Corpus::new(all).sentences(Some(&selected), true)
}

pub(super) fn requests(
    state: &AppState,
    media: &Media,
    all: &[SubtitleSegment],
    cues: &[SourceCue],
    request: &QuoteRequest,
    proficiency: &str,
    focus: Option<&str>,
) -> Result<Vec<RequestTask>> {
    let ids = cues.iter().map(|c| c.id.as_str());
    if request.kind == "study" {
        let mut scenes = if focus.is_some() {
            let corpus = Corpus::new(all);
            let first = corpus.positions[cues[0].id.as_str()];
            vec![
                corpus
                    .scene(first, cues.len())
                    .filter(|s| s.cues == cues)
                    .context("連続した場面を選んでください。 / Select a contiguous scene.")?,
            ]
        } else {
            selected_scenes(all, ids)?
        };
        ensure!(
            (1..=4).contains(&scenes.len()),
            "学ぶ場面を1〜4件選んでください。 / Select one to four scenes."
        );
        let rows = state.ai.study_history(&media.id)?;
        let history = History::index(
            &rows,
            media,
            &media_signature(media)?,
            proficiency,
            None,
            focus,
        )?;
        scenes.retain(|s| history.note(s).is_none());
        ensure!(
            !scenes.is_empty(),
            "学習内容は生成済みです。 / These study notes are already available."
        );
        return Ok(vec![RequestTask::SceneStudy {
            learning_language: media.learning_language.clone(),
            explanation_language: media.explanation_language.clone(),
            proficiency: proficiency.into(),
            scenes,
            focus: focus.map(str::to_owned),
        }]);
    }
    let card_id = match request.kind.as_str() {
        "examples" => Some(
            request
                .example_card_id
                .as_deref()
                .context("カードが見つかりません。 / Card not found.")?,
        ),
        "recommend" => None,
        _ => bail!("Unknown scene search"),
    };
    let selected = ids.collect::<HashSet<_>>();
    let (card, mut scenes) = search_targets(&*lock(&state.db)?, media, card_id, &Corpus::new(all))?;
    let rows = state.ai.study_history(&media.id)?;
    let history = History::index(
        &rows,
        media,
        &media_signature(media)?,
        proficiency,
        card.as_ref(),
        None,
    )?;
    scenes.retain(|s| {
        s.cues.iter().all(|c| selected.contains(c.id.as_str()))
            && history.choice(s).is_none()
            && (card.is_some() || history.note(s).is_none())
    });
    ensure!(
        !scenes.is_empty(),
        "新しく判定する場面はありません。 / There are no new scenes to check."
    );
    Ok(StudyScene::decision_batches(scenes)?
        .into_iter()
        .map(|scenes| RequestTask::Decision {
            learning_language: media.learning_language.clone(),
            card: card.clone(),
            scenes,
        })
        .collect())
}

pub(crate) struct BoundCandidate {
    pub(crate) value: VocabularyCandidate,
    pub(crate) cues: Vec<SubtitleSegment>,
    pub(crate) media_signature: String,
}

pub(crate) struct StudyPanel {
    pub(crate) scenes: std::result::Result<SceneList, String>,
    pub(crate) candidates: Vec<BoundCandidate>,
}

/// Project notes and rankings from the same source and the same ledger read.
pub(super) struct Material {
    pub(super) media: Media,
    pub(super) signature: String,
    pub(super) subtitles: Vec<SubtitleSegment>,
    pub(super) proficiency: String,
    pub(super) rows: Vec<StudyHistoryEntry>,
}

impl Material {
    pub(super) fn read(state: &AppState, media_id: &str) -> Result<Self> {
        let (media, subtitles) = {
            let db = lock(&state.db)?;
            (db.media(media_id)?, db.list_segments(media_id)?)
        };
        Ok(Self {
            signature: media_signature(&media)?,
            media,
            subtitles,
            proficiency: state.settings()?.proficiency,
            rows: state.ai.study_history(media_id)?,
        })
    }
}

pub(crate) fn panel(state: &AppState, media_id: &str, card_id: Option<&str>) -> Result<StudyPanel> {
    let material = Material::read(state, media_id)?;
    let media = &material.media;
    let corpus = Corpus::new(&material.subtitles);
    // A removed example card must not hide local notes for manual study.
    let scenes = rank(state, &material, &corpus, card_id).map_err(err);
    let signature = serde_json::to_string(&(
        &media.path,
        media.audio_stream_index,
        &media.learning_language,
        &media.explanation_language,
    ))?;
    let candidates = results::project_candidates(state, &material, &corpus, None)?
        .into_iter()
        .map(|value| {
            let cues = value
                .source_cue_ids
                .iter()
                .map(|id| {
                    corpus
                        .cue(id)
                        .cloned()
                        .context("元字幕が見つかりません。 / Source subtitle is missing.")
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(BoundCandidate {
                value,
                cues,
                media_signature: signature.clone(),
            })
        })
        .collect::<Result<_>>()?;
    Ok(StudyPanel { scenes, candidates })
}

pub(crate) fn list(state: &AppState, media_id: &str, card_id: Option<&str>) -> Result<SceneList> {
    let material = Material::read(state, media_id)?;
    rank(state, &material, &Corpus::new(&material.subtitles), card_id)
}

fn rank(
    state: &AppState,
    material: &Material,
    corpus: &Corpus<'_>,
    card_id: Option<&str>,
) -> Result<SceneList> {
    let media = &material.media;
    let proficiency = &material.proficiency;
    let (card, scenes) = search_targets(&*lock(&state.db)?, media, card_id, corpus)?;
    let history = History::index(
        &material.rows,
        media,
        &material.signature,
        proficiency,
        card.as_ref(),
        None,
    )?;
    let mut result = SceneList {
        media_signature: material.signature.clone(),
        card,
        ..Default::default()
    };
    let label = if result.card.is_some() {
        "match"
    } else {
        level(proficiency)
    };
    for scene in scenes {
        let note = history.note(&scene);
        if result.card.is_none() && note.is_some() {
            continue;
        }
        let Some(choice) = history.choice(&scene) else {
            result.remaining += 1;
            continue;
        };
        result.classified += 1;
        if choice.choice != label {
            continue;
        }
        let Some(&confidence) = choice.probabilities.get(label) else {
            continue;
        };
        let translation = note
            .map(|note| note.translation.clone())
            .or_else(|| corpus.translated(&scene));
        result.picks.push(ScenePick {
            scene,
            confidence,
            translation,
        });
    }
    result
        .picks
        .sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    if result.card.is_none() {
        result.picks.truncate(4);
    }
    Ok(result)
}
