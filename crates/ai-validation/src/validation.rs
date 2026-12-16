use arguments::Arguments;
use context::initialize;
use serde_json::{Value, json};
use std::ffi::OsString;
use surtitle_ai::AiError;

type Result<T> = std::result::Result<T, String>;
const FORMAT: &str = "surtitle-isolated-ai-usage-validation";
const MAX_DOCUMENT_BYTES: u64 = 2 * 1024 * 1024;
const MAX_AUDIO_SECONDS: u32 = 240;
mod arguments;
mod campaigns;
mod context;
mod credentials;
mod execution;
mod files;
mod inspection;
mod preparation;
mod review_audio;

const HELP: &str = "Windows Vertex qualification CLI. No command sends automatically.\n\
campaign-prepare --data-root ABS_DIR --jobs-file ABS_JSON\n\
campaign-show --data-root ABS_DIR --campaign-id ID\n\
campaign-approve --data-root ABS_DIR --campaign-id ID --approval-file ABS_JSON\n\
init --data-root ABS_DIR\n\
import-key --data-root ABS_DIR --key-file ABS_JSON\n\
check-key --data-root ABS_DIR --credential-id ID\n\
list-models --data-root ABS_DIR --credential-id ID --location LOCATION\n\
review-audio --review-manifest ABS_JSON --results ABS_REPORT --output ABS_JSON\n\
reparse-audio --results ABS_REPORT --request-id ID --attempt-id ID --audio-file ABS_WAV --output ABS_JSON\n\
prepare --data-root ABS_DIR --credential-id ID --case-id CASE --task-file ABS_JSON\n\
prepare --data-root ABS_DIR --credential-id ID --case-id CASE --audio-file ABS_WAV --adapter transcribe|transcribe-text|audio --language en-US --max-audio-seconds N\n\
show --data-root ABS_DIR --job-id ID\n\
run --data-root ABS_DIR --job-id ID --digest SHA256 --acknowledge-unqualified --approve-send [--retry]\n\
acknowledge-unknown --data-root ABS_DIR --attempt-id ID\n\
refresh-scope --data-root ABS_DIR --job-id ID\n\
report --data-root ABS_DIR [--output ABS_JSON]\n\
Every prepare requires --model-id ID --location LOCATION --max-output-tokens N; optional --response-mode buffered|stream|decisions (default buffered). Use stream for text generation and audio JSON-cue tasks. For decisions use gemini-decision-2 with --max-output-tokens 0 and no thinking flags. For generation you can specify --thinking-level LEVEL OR --thinking-budget N. No model is selected automatically. Text task files use the RequestTask JSON format. Audio requires an explicit --max-audio-seconds from 1 to 240 and complete 16 kHz mono PCM16 WAV within that limit. Each plan has one request. The default scope allows 120 attempts and 90 minutes of audio. Prepare and approve a separate campaign to authorize additional requests and audio. A campaign run requires --campaign-id ID --campaign-digest SHA256 and forbids retries.\n\
Reports include bounded generated non-thought text and finish reasons for diagnosis; generated text may reproduce the supplied source. Credentials and arbitrary provider diagnostics are excluded.";

pub async fn run(mut values: Vec<OsString>) -> Result<Value> {
    if values.is_empty() || values[0] == "--help" || values[0] == "help" {
        return Ok(json!({"help": HELP}));
    }
    let command = values
        .remove(0)
        .into_string()
        .map_err(|_| "Invalid command")?;
    let mut args = Arguments::parse(values)?;
    if command == "reparse-audio" {
        let results = args.path("--results")?;
        let request = args.string("--request-id")?;
        let attempt = args.string("--attempt-id")?;
        let audio = args.path("--audio-file")?;
        let output = args.path("--output")?;
        args.finish()?;
        return review_audio::reparse(&results, &request, &attempt, &audio, &output);
    }
    if command == "review-audio" {
        let manifest = args.path("--review-manifest")?;
        let results = args.path("--results")?;
        let output = args.path("--output")?;
        args.finish()?;
        return review_audio::run(&manifest, &results, &output);
    }
    let root = args.path("--data-root")?;
    if command.starts_with("campaign-") {
        return campaigns::command(&command, &root, args);
    }
    if command == "init" {
        args.finish()?;
        initialize(&root)?;
        return Ok(json!({"dataRoot":root,"networkRequests":0}));
    }
    // Parse every command's sensitive approval arguments before opening the root.
    match command.as_str() {
        "import-key" => credentials::import_key(&root, args),
        "check-key" => credentials::check_key(&root, args),
        "list-models" => credentials::list_models(&root, args).await,
        "prepare" => preparation::prepare(&root, args),
        "run" => execution::execute(&root, args).await,
        "acknowledge-unknown" => execution::acknowledge_unknown(&root, args),
        "refresh-scope" => execution::refresh_scope(&root, args),
        "show" => inspection::show(&root, args),
        "report" => inspection::report_command(&root, args),
        _ => Err("Unknown command; use --help".into()),
    }
}

fn ensure_windows() -> Result<()> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err("Provider validation requires Windows and the DPAPI credential vault".into())
    }
}

fn ai_error(error: AiError) -> String {
    match error {
        AiError::Database(_) | AiError::Io(_) | AiError::Json(_) => {
            "Local validation data could not be processed; no automatic retry was made".into()
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
