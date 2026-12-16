//! In-process provider for fixture builds. Only the wire response and authentication
//! are simulated. Approval, source verification, parsing and settlement are real.
use super::*;
use serde_json::json;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MockScenario {
    Success,
    MissingUsage,
    RateLimitedOnce,
    UnknownOutcome,
    PartialFailure,
    HoldResponse,
}

impl std::str::FromStr for MockScenario {
    type Err = AiError;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "success" => Ok(Self::Success),
            "missing-usage" => Ok(Self::MissingUsage),
            "rate-limited-once" => Ok(Self::RateLimitedOnce),
            "unknown-outcome" => Ok(Self::UnknownOutcome),
            "partial-failure" => Ok(Self::PartialFailure),
            "hold-response" => Ok(Self::HoldResponse),
            _ => Err(AiError::Invalid("Unknown SURTITLE_E2E_AI_SCENARIO".into())),
        }
    }
}

pub struct MockProvider {
    store: AiStore,
    scenario: MockScenario,
    observer: ExecutionObserver,
}

impl MockProvider {
    pub fn new(store: AiStore, scenario: MockScenario, observer: ExecutionObserver) -> Self {
        Self {
            store,
            scenario,
            observer,
        }
    }

    pub async fn execute_next_scoped_with_guard(
        &self,
        job_id: &str,
        approval_id: &str,
        before_send: impl FnMut() -> Result<()>,
    ) -> Result<Option<ExecutionResult>> {
        execute_observed_with_io(
            &self.store,
            self,
            self,
            job_id,
            Some(approval_id),
            before_send,
            Some(&self.observer),
        )
        .await
    }
}

impl Authorization for MockProvider {
    async fn access_token(&self, _: &ReservedRequest) -> Result<Zeroizing<String>> {
        Ok(Zeroizing::new(String::new()))
    }
}

pub(super) struct MockResponse {
    status: u16,
    body: Option<Vec<u8>>,
}

impl ResponseBody for MockResponse {
    fn status(&self) -> u16 {
        self.status
    }

    async fn chunk(&mut self) -> std::result::Result<Option<Vec<u8>>, ()> {
        Ok(self.body.take())
    }
}

impl Transport for MockProvider {
    type Response = MockResponse;

    async fn send(
        &self,
        request: &ReservedRequest,
        _: &str,
        _: &str,
        _: &Value,
    ) -> std::result::Result<MockResponse, ()> {
        if self.scenario == MockScenario::HoldResponse {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return Err(());
        }
        // Leave time for the native window to paint the waiting page.
        tokio::time::sleep(Duration::from_millis(450)).await;
        let status = match self.scenario {
            MockScenario::UnknownOutcome => return Err(()),
            MockScenario::PartialFailure
                if request.ordinal == 1
                    && self
                        .store
                        .quote(&request.job_id)
                        .map_err(|_| ())?
                        .usage
                        .started_sends
                        == 2 =>
            {
                400
            }
            MockScenario::RateLimitedOnce
                if self
                    .store
                    .quote(&request.job_id)
                    .map_err(|_| ())?
                    .usage
                    .started_sends
                    == 1 =>
            {
                429
            }
            _ => 200,
        };
        let body = if status == 200 {
            wire_response(request, self.scenario != MockScenario::MissingUsage)
        } else {
            b"{}".to_vec()
        };
        Ok(MockResponse {
            status,
            body: Some(body),
        })
    }
}

fn vocabulary_item(term: &str, sources: Vec<String>) -> Value {
    json!({"items":[{"term":term,"meaning":"模擬の語義","explanation":"Offline mock explanation.",
        "example":"Offline mock example.","sourceCueIds":sources}]})
}

fn structured_answer(task: &RequestTask, subtitle: &str) -> Value {
    match task {
        RequestTask::Translation { cues, .. } => {
            let translations = cues.iter().enumerate().map(|(index, cue)| json!({
                "id": format!("S{}",index + 1), "translation": format!("模擬訳：{}",cue.text)
            })).collect::<Vec<_>>();
            json!({"translations": translations})
        }
        RequestTask::Explanation { term, cues, .. } => {
            let ids = (1..=cues.len()).map(|index| format!("S{index}")).collect();
            vocabulary_item(term, ids)
        }
        RequestTask::Vocabulary { cues, .. } => {
            let term = cues
                .first()
                .and_then(|cue| cue.text.split_whitespace().next())
                .unwrap_or("Mock")
                .chars()
                .take(64)
                .collect::<String>();
            vocabulary_item(&term, vec!["S1".into()])
        }
        RequestTask::SceneStudy {
            scenes,
            learning_language,
            focus,
            ..
        } => {
            let notes = scenes.iter().enumerate().map(|(index, scene)| {
                let target = scene.text(learning_language);
                let term = focus.as_deref().unwrap_or_else(|| target.split_whitespace().next().unwrap_or_default());
                json!({"id":format!("S{}",index + 1),"translation":format!("模擬訳：{target}"),"quote":target,"term":term,
                    "meaning":"模擬の語義","tip":"Offline mock study tip."})
            }).collect::<Vec<_>>();
            json!({"notes":notes})
        }
        RequestTask::AudioTranscription { audio, .. } => {
            // This endpoint expects JSON cues. Use a fixed authored fixture cue
            // only when it fits in the submitted interval.
            if audio.duration_ms >= 900 {
                json!({"cues":[{"startMs":100,"endMs":900,"text":subtitle}]})
            } else {
                json!({"cues":[]})
            }
        }
        _ => Value::Null,
    }
}

fn wire_response(request: &ReservedRequest, report_usage: bool) -> Vec<u8> {
    if let RequestTask::Decision { scenes, card, .. } = &request.task {
        let (choice, probabilities) = if card.is_some() {
            (
                "match",
                json!({"match":0.90,"different":0.05,"unclear":0.05}),
            )
        } else {
            ("b1", json!({"a2":0.05,"b1":0.85,"c1":0.05,"other":0.05}))
        };
        let answers: std::collections::BTreeMap<_, _> = (1..=scenes.len())
            .map(|index| {
                (
                    format!("S{index}"),
                    json!({"type":"choice","choice":choice,"probabilities":probabilities}),
                )
            })
            .collect();
        let mut raw = json!({"answers":answers});
        if report_usage {
            raw["usage"] =
                json!({"total_input_tokens":12,"total_output_tokens":0,"total_tokens":12});
        }
        return raw.to_string().into_bytes();
    }
    let number = request.ordinal + 1;
    let subtitle = format!("Mock subtitle {number}.");
    let part = if let RequestTask::TranscribePreview { audio, .. } = &request.task {
        let mut tx = json!({"text":subtitle,"finished":true});
        if audio.duration_ms >= 900 {
            tx["words"] = json!([
                {"word":"Mock","startOffset":"0.1s","endOffset":"0.3s"},
                {"word":"subtitle","startOffset":"0.4s","endOffset":"0.65s"},
                {"word":number.to_string(),"startOffset":"0.7s","endOffset":"0.9s"}]);
        }
        json!({"audioTranscription":tx})
    } else {
        json!({"text":structured_answer(&request.task, &subtitle).to_string()})
    };
    let mut raw = json!({"candidates":[{"finishReason":"STOP","content":{"parts":[part]}}]});
    if report_usage {
        raw["usageMetadata"] = json!({"promptTokenCount":12,"candidatesTokenCount":1});
    }
    match request.execution.response_mode {
        ResponseMode::StreamGenerateContent => format!("data: {raw}\n\n").into_bytes(),
        ResponseMode::GenerateContent => raw.to_string().into_bytes(),
        ResponseMode::Decisions => unreachable!("Decisions response handled above"),
    }
}
