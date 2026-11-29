use super::*;
fn task() -> RequestTask {
    RequestTask::Explanation {
        term: "look forward to".into(),
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        proficiency: "B1".into(),
        cues: vec![
            SourceCue {
                id: "cue".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "I look forward to it.".into(),
            },
            SourceCue {
                id: "other".into(),
                start_ms: 1000,
                end_ms: 2000,
                text: "Thanks.".into(),
            },
        ],
        context_cues: vec![],
    }
}
fn output(term: &str, ids: Vec<&str>) -> String {
    json!({"items":[{"term":term,"meaning":"楽しみにする","explanation":"Contextual explanation","example":"I look forward to the trip.","sourceCueIds":ids}]}).to_string()
}
#[test]
fn term_and_proficiency_are_bound_to_request() {
    let t = task();
    t.validate().unwrap();
    let body = t.body(None).unwrap();
    let prompt = body["contents"][0]["parts"][0]["text"].as_str().unwrap();
    assert!(prompt.contains("B1"));
    assert!(parse_output(&t, &output("look forward to", vec!["cue"])).is_ok());
}
#[test]
fn invented_term_or_citation_is_rejected() {
    let t = task();
    for raw in [
        output("look after", vec!["cue"]),
        output("look forward to", vec!["invented"]),
        output("look forward to", vec!["other"]),
    ] {
        assert!(parse_output(&t, &raw).is_err());
    }
}
#[test]
fn absent_selected_term_cannot_be_quoted() {
    let mut t = task();
    if let RequestTask::Explanation { term, .. } = &mut t {
        *term = "unrelated".into();
    }
    assert!(t.estimate(0).is_err());
}
#[test]
fn split_expression_requires_every_contributing_cue_without_relaxing_citations() {
    let t = RequestTask::Explanation {
        term: "look forward to".into(),
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        proficiency: "A2".into(),
        cues: vec![
            SourceCue {
                id: "T02-en-19".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "We can still look".into(),
            },
            SourceCue {
                id: "T02-en-20".into(),
                start_ms: 1000,
                end_ms: 2000,
                text: "forward to the trip, even though it has been delayed.".into(),
            },
        ],
        context_cues: vec![],
    };
    t.validate().unwrap();
    let body = t.body(None).unwrap();
    let request: Value =
        serde_json::from_str(body["contents"][0]["parts"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(request["term"], "look forward to");
    assert_eq!(request["proficiency"], "A2");
    assert_eq!(request["subtitles"][0]["text"], "We can still look");
    assert_eq!(
        request["subtitles"][1]["text"],
        "forward to the trip, even though it has been delayed."
    );
    assert!(parse_output(
        &t,
        &output("look forward to", vec!["T02-en-19", "T02-en-20"])
    )
    .is_ok());
    for citations in [
        vec!["T02-en-19"],
        vec!["T02-en-20"],
        vec!["T02-en-19", "unknown"],
    ] {
        assert!(parse_output(&t, &output("look forward to", citations)).is_err());
    }
}

#[test]
fn text_rejection_diagnostics_distinguish_structure_from_source_without_raw_errors() {
    let selected = task();
    for (raw, expected) in [
        ("{unfinished".to_owned(), OutputFailureReason::InvalidJson),
        (
            r#"{"items":"provider-controlled diagnostic"}"#.to_owned(),
            OutputFailureReason::InvalidFields,
        ),
        (
            output("look after", vec!["cue"]),
            OutputFailureReason::InvalidSource,
        ),
        (
            output("look forward to", vec!["invented"]),
            OutputFailureReason::InvalidSource,
        ),
        (
            output("look forward to", vec!["other"]),
            OutputFailureReason::InvalidSource,
        ),
    ] {
        assert_eq!(parse_text_output(&selected, &raw).unwrap_err(), expected);
    }
    assert!(parse_text_output(&selected, &output("look forward to", vec!["cue"])).is_ok());
}

#[test]
fn short_alias_ids_round_trip_uuid_cues_and_cjk_cross_cue_terms_match() {
    let uuid_a = "550e8400-e29b-41d4-a716-446655440000";
    let uuid_b = "6ba7b810-9dad-11d1-80b4-00c04fd430c8";
    let explanation = RequestTask::Explanation {
        term: "白紙に戻った".into(),
        learning_language: "ja".into(),
        explanation_language: "en".into(),
        proficiency: "B1".into(),
        cues: vec![
            SourceCue {
                id: uuid_a.into(),
                start_ms: 0,
                end_ms: 1000,
                text: "話し合いは一度白紙に".into(),
            },
            SourceCue {
                id: uuid_b.into(),
                start_ms: 1000,
                end_ms: 2000,
                text: "戻った。".into(),
            },
        ],
        context_cues: vec![SourceCue {
            id: "ctx-uuid".into(),
            start_ms: 2000,
            end_ms: 3000,
            text: "次の話題です。".into(),
        }],
    };
    explanation.validate().unwrap();
    let body = explanation.body(None).unwrap();
    let input: Value =
        serde_json::from_str(body["contents"][0]["parts"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(input["subtitles"][0]["id"], "S1");
    assert_eq!(input["subtitles"][1]["id"], "S2");
    assert!(input["surroundingContext"][0].get("id").is_none());
    let ParsedOutput::Vocabulary { items } = parse_text_output(
        &explanation,
        &output("「白紙に戻った」", vec!["S1", "S2"]),
    )
    .unwrap() else {
        panic!("expected vocabulary output");
    };
    assert_eq!(items[0].term, "白紙に戻った");
    assert_eq!(items[0].source_cue_ids, vec![uuid_a, uuid_b]);
}

#[test]
fn vocabulary_keeps_valid_items_when_one_item_is_invalid_and_dedups_sources() {
    let vocab = RequestTask::Vocabulary {
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        proficiency: Some("B1".into()),
        cues: vec![
            SourceCue {
                id: "uuid-1".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "I look forward to it.".into(),
            },
            SourceCue {
                id: "uuid-2".into(),
                start_ms: 1000,
                end_ms: 2000,
                text: "Take your time.".into(),
            },
        ],
        context_cues: vec![],
        max_items: 2,
    };
    let raw = json!({
        "items": [
            {"term": "bad item", "meaning": " ", "explanation": "x", "example": "y", "sourceCueIds": ["S1"]},
            {"term": "hallucinated", "meaning": "x", "explanation": "y", "example": "z", "sourceCueIds": ["S99"]},
            {"term": "look forward to", "meaning": "楽しみにする", "explanation": "期待を表す", "example": "I look forward to it.", "sourceCueIds": ["S1", "S1"]},
            {"term": "take your time", "meaning": "ゆっくりどうぞ", "explanation": "急がない表現", "example": "Take your time.", "sourceCueIds": ["S2"]},
            {"term": "extra item", "meaning": "余分", "explanation": "余分", "example": "Extra.", "sourceCueIds": ["S1"]}
        ]
    })
    .to_string();
    let ParsedOutput::Vocabulary { items } = parse_text_output(&vocab, &raw).unwrap() else {
        panic!("expected vocabulary output");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].term, "look forward to");
    assert_eq!(items[0].source_cue_ids, vec!["uuid-1"]);
    assert_eq!(items[1].term, "take your time");
    assert_eq!(items[1].source_cue_ids, vec!["uuid-2"]);
}
