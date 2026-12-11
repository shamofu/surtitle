use super::*;
use surtitle_core::CardExample;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExampleKey {
    pub card: String,
    pub example: String,
    pub generation: String,
    pub review_count: u32,
    pub due_at: String,
}

impl ExampleKey {
    pub fn new(card: &StudyCard, example: &CardExample, generation: &str) -> Self {
        Self {
            card: card.id.clone(),
            example: example.id.clone(),
            generation: generation.into(),
            review_count: card.review_count,
            due_at: card.due_at.clone(),
        }
    }
}

pub(super) fn select_review_example<'a>(
    card: &'a StudyCard,
    media: Option<&str>,
    available: &BTreeSet<String>,
    failed: &BTreeSet<String>,
) -> Option<(&'a CardExample, bool)> {
    let start = card
        .last_reviewed_example_id
        .as_ref()
        .and_then(|id| card.examples.iter().position(|example| &example.id == id))
        .map_or(0, |index| index + 1);
    let scoped = card.examples[start..]
        .iter()
        .chain(&card.examples[..start])
        .filter(|example| media.is_none_or(|id| example.media_id == id));
    scoped
        .clone()
        .find(|example| available.contains(&example.id) && !failed.contains(&example.id))
        .map(|example| (example, true))
        .or_else(|| scoped.into_iter().next().map(|example| (example, false)))
}

pub(super) fn study_target(example: &CardExample) -> super::super::session::StudyTarget {
    super::super::session::StudyTarget {
        media_id: example.media_id.clone(),
        cue_id: (!example.segment_id.is_empty()).then(|| example.segment_id.clone()),
        position_ms: example
            .audio_clip_range
            .map(|range| range.start_ms)
            .or_else(|| (example.end_ms > example.start_ms).then_some(example.start_ms)),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Both notebook editors share the same explicit destination list"
)]
pub(in crate::ui) fn destination_picker(
    search: &Entity<InputState>,
    cards: &[StudyCard],
    language: &str,
    exclude: Option<&str>,
    disabled: bool,
    ja: bool,
    cx: &gpui_kit::App,
    on_select: impl Fn(String, &mut Window, &mut gpui_kit::App) + 'static,
) -> gpui_kit::AnyElement {
    let surfaces = super::super::style::surfaces(cx);
    let query = search.read(cx).value().trim().to_lowercase();
    let mut choices = column()
        .id("card-destinations")
        .max_h(px(240.))
        .overflow_y_scroll()
        .gap_1()
        .p_1()
        .rounded(px(RADIUS_SM))
        .bg(surfaces.card)
        .border_1()
        .border_color(surfaces.card_border);
    let select = std::rc::Rc::new(on_select);
    let mut contexts = BTreeMap::new();
    let mut matches = Vec::new();
    for (index, card) in cards.iter().enumerate().filter(|(_, card)| {
        card.language == language
            && exclude != Some(card.id.as_str())
            && (card.term.to_lowercase().contains(&query)
                || card.meaning.to_lowercase().contains(&query))
    }) {
        let label = format!("{}  ·  {}", card.term, card.meaning);
        let context = card
            .examples
            .first()
            .map(|example| {
                let source = example.original_text().unwrap_or_default();
                let excerpt: String = source.chars().take(70).collect();
                [example.source_title.clone(), excerpt]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| card.created_at.clone());
        *contexts
            .entry((label.clone(), context.clone()))
            .or_insert(0) += 1;
        matches.push((index, &card.id, label, context));
    }
    let found = !matches.is_empty();
    for (index, id, label, context) in matches {
        let id = id.clone();
        let context = if contexts[&(label.clone(), context.clone())] > 1 {
            format!("{context} · {id}")
        } else {
            context
        };
        let accessible = format!("{label}. {context}");
        let select = select.clone();
        choices = choices.child(
            button(("choose-card", index))
                .ghost()
                .justify_start()
                .accessibility_id(format!("choose-card-{id}"))
                .h_auto()
                .min_h(px(36.))
                .py_1()
                .accessibility_label(accessible)
                .child(
                    column()
                        .min_w_0()
                        .items_start()
                        .child(div().whitespace_normal().child(label))
                        .child(muted(context).whitespace_normal()),
                )
                .disabled(disabled)
                .on_click(move |_, window, cx| select(id.clone(), window, cx)),
        );
    }
    if !found {
        choices = choices.child(muted(if ja {
            "該当するカードがありません"
        } else {
            "No matching cards"
        }));
    }
    column()
        .gap_1()
        .child(
            Input::new(search)
                .accessibility_id("card-destination-search")
                .aria_label(if ja {
                    "見出し表現・語義で検索"
                } else {
                    "Search by headword or meaning"
                })
                .disabled(disabled),
        )
        .child(choices)
        .into_any_element()
}
