//! Opt-in evidence for the isolated native learning E2E.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    sync::{OnceLock, mpsc},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Serialize)]
#[serde(
    tag = "stage",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum CandidateEvent {
    CandidateFormOpened,
    CardCommitReturned,
    CandidateSnapshotReceived {
        candidate_count: usize,
        card_count: usize,
    },
    BeforeReviewFocus,
    AfterReviewFocus,
}

impl CandidateEvent {
    pub(crate) fn record(self) {
        static WRITER: OnceLock<Option<mpsc::Sender<(OffsetDateTime, CandidateEvent)>>> =
            OnceLock::new();
        let utc = OffsetDateTime::now_utc();
        let writer = WRITER.get_or_init(|| {
            let path = PathBuf::from(std::env::var_os("SURTITLE_E2E_CANDIDATE_TIMELINE")?);
            if !path.is_absolute() {
                eprintln!("Candidate timeline requires an absolute path");
                return None;
            }
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("candidate-timeline".into())
                .spawn(move || {
                    if let Err(error) = write_timeline(path, rx) {
                        eprintln!("Could not write candidate timeline: {error:#}");
                    }
                })
                .map_err(|error| eprintln!("Could not start candidate timeline: {error}"))
                .ok()?;
            Some(tx)
        });
        if let Some(writer) = writer {
            // Never wait for the filesystem on the fixture's GUI thread.
            let _ = writer.send((utc, self));
        }
    }
}

fn write_timeline(
    path: PathBuf,
    events: mpsc::Receiver<(OffsetDateTime, CandidateEvent)>,
) -> Result<()> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        utc: String,
        process_id: u32,
        #[serde(flatten)]
        event: CandidateEvent,
    }

    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .context("opening candidate timeline")?;
    for (utc, event) in events {
        let entry = Entry {
            utc: utc.format(&Rfc3339)?,
            process_id: std::process::id(),
            event,
        };
        let mut line = serde_json::to_vec(&entry)?;
        line.push(b'\n');
        file.write_all(&line)?;
    }
    Ok(())
}
