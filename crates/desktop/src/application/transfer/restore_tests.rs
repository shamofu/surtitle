#[cfg(all(windows, feature = "e2e-test"))]
use super::super::playback::load_media_locked;
use super::*;
#[cfg(all(windows, feature = "e2e-test"))]
use crate::player::Control;
use surtitle_core::LearningArchive;
use surtitle_core::{Media, SaveCard, SubtitleSegment};

fn seed(state: &AppState, source: &Path) -> LearningArchive {
    let mut db = lock(&state.db).unwrap();
    db.put_media(&Media {
        id: "restore-media".into(),
        title: "Restore fixture".into(),
        path: source.to_string_lossy().into_owned(),
        kind: "video".into(),
        duration_ms: 3000,
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        created_at: surtitle_core::now(),
        last_position_ms: 600,
        segment_count: 2,
        card_count: 0,
        status: "ready".into(),
        error: None,
        audio_stream_index: Some(1),
        subtitle_stream_index: None,
    })
    .unwrap();
    db.set_segments(
        "restore-media",
        &[
            SubtitleSegment {
                reading: None,
                timing_precision: "cue".into(),
                id: "restore-a".into(),
                media_id: "restore-media".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "Restored original.".into(),
                translation: None,
                status: "confirmed".into(),
                review_issues: vec![],
            },
            SubtitleSegment {
                reading: None,
                timing_precision: "cue".into(),
                id: "restore-b".into(),
                media_id: "restore-media".into(),
                start_ms: 1100,
                end_ms: 2800,
                text: "Restored next sentence.".into(),
                translation: None,
                status: "confirmed".into(),
                review_issues: vec![],
            },
        ],
    )
    .unwrap();
    db.archive().unwrap()
}

#[test]
fn committed_restore_remains_successful_when_preferences_cleanup_cannot_be_saved() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().to_path_buf()).unwrap();
    let source = temporary.path().join("source.wav");
    std::fs::write(&source, b"isolated fixture").unwrap();
    let archive = seed(&state, &source);
    let before_generation = lock(&state.db).unwrap().learning_generation().unwrap();
    {
        let db = lock(&state.db).unwrap();
        let mut media = db.media("restore-media").unwrap();
        media.last_position_ms = 2300;
        db.put_media(&media).unwrap();
    }
    // An owned temporary directory at the preferences destination reliably
    // rejects atomic file replacement on Windows, without changing any ACL.
    let preferences_path = state.root.join("preferences.json");
    if preferences_path.is_file() {
        std::fs::remove_file(&preferences_path).unwrap();
    }
    std::fs::create_dir(&preferences_path).unwrap();
    let result = restore_learning_archive(&state, &archive);
    assert_eq!(
        lock(&state.db)
            .unwrap()
            .media("restore-media")
            .unwrap()
            .last_position_ms,
        600
    );
    assert_ne!(
        lock(&state.db).unwrap().learning_generation().unwrap(),
        before_generation
    );
    assert!(
        result.is_ok(),
        "Database replacement committed, but returned {result:?}"
    );
    let result = result.unwrap();
    assert_eq!(result.warnings.len(), 1);
    assert!(result.warnings[0].contains("Could not clear old AI continuation settings"));
    let checkpoint = state.changes.checkpoint().unwrap();
    assert_eq!(checkpoint.revision, 1);
    assert_eq!(
        checkpoint.domains[0].domain,
        super::super::changes::ChangeDomain::Restore
    );
}

#[test]
fn restore_result_wire_reports_explicit_post_commit_warnings() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/command-results.json")).unwrap();
    assert_eq!(
        serde_json::to_value(RestoreResult {
            warnings: vec!["cleanup failed".into()]
        })
        .unwrap(),
        fixture["restore_learning"]
    );
}

#[test]
fn restore_preserves_operational_files_and_backs_up_replaced_learning() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().to_path_buf()).unwrap();
    let source = temporary.path().join("source.wav");
    std::fs::write(&source, b"local fixture").unwrap();
    let archive = seed(&state, &source);
    let credential_marker = state.root.join("credentials/untouched.fixture");
    let tool_marker = state.root.join("tools/untouched.fixture");
    std::fs::write(&credential_marker, b"test marker, not a credential").unwrap();
    std::fs::write(&tool_marker, b"test marker, not an executable").unwrap();
    {
        let mut preferences = state.preferences.test_value().unwrap();
        preferences.settings.vertex_project = "untouched-project".into();
        preferences.credential_id = Some("untouched-placeholder".into());
        preferences.tools.ffmpeg = surtitle_tools::ToolSelection::External {
            path: tool_marker.clone(),
        };
        state.preferences.save_test_value(&preferences).unwrap();
    }
    let preferences = std::fs::read(state.root.join("preferences.json")).unwrap();
    let costs = surtitle_tools::sha256_file(&state.root.join("data-v1/ai-usage.sqlite")).unwrap();
    let summary = serde_json::to_value(state.ai.summary().unwrap()).unwrap();
    {
        let db = lock(&state.db).unwrap();
        let mut media = db.media("restore-media").unwrap();
        media.last_position_ms = 2300;
        db.put_media(&media).unwrap();
    }
    restore_learning_archive(&state, &archive).unwrap();
    assert_eq!(
        lock(&state.db)
            .unwrap()
            .media("restore-media")
            .unwrap()
            .last_position_ms,
        600
    );
    let backups = std::fs::read_dir(state.root.join("backups"))
        .unwrap()
        .collect::<std::io::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        surtitle_core::Store::open(backups[0].path())
            .unwrap()
            .media("restore-media")
            .unwrap()
            .last_position_ms,
        2300
    );
    assert_eq!(
        std::fs::read(state.root.join("preferences.json")).unwrap(),
        preferences
    );
    assert_eq!(
        surtitle_tools::sha256_file(&state.root.join("data-v1/ai-usage.sqlite")).unwrap(),
        costs
    );
    assert_eq!(
        serde_json::to_value(state.ai.summary().unwrap()).unwrap(),
        summary
    );
    assert_eq!(
        std::fs::read(credential_marker).unwrap(),
        b"test marker, not a credential"
    );
    assert_eq!(
        std::fs::read(tool_marker).unwrap(),
        b"test marker, not an executable"
    );
}

#[test]
fn zip_preview_tokens_are_single_use_and_restore_independent_audio_and_reviews() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().join("data")).unwrap();
    let source = temporary.path().join("source.wav");
    std::fs::write(&source, b"local source fixture").unwrap();
    seed(&state, &source);
    let audio = state.root.join("card-audio/saved.wav");
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&32036u32.to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
    wave.extend_from_slice(&32000u32.to_le_bytes());
    wave.resize(32044, 0);
    std::fs::write(&audio, &wave).unwrap();
    let card = lock(&state.db)
        .unwrap()
        .save_card_with_audio_range(
            &SaveCard {
                source_range: None,
                media_id: "restore-media".into(),
                segment_id: "restore-a".into(),
                source_cue_ids: vec!["restore-a".into()],
                term: "restored".into(),
                meaning: "Kept definition".into(),
                example: "Restored original.".into(),
                translation: None,
                explanation: None,
            },
            Some(audio.to_string_lossy().into_owned()),
            Some(surtitle_core::AudioClipRange {
                start_ms: 0,
                end_ms: 1000,
            }),
        )
        .unwrap();
    lock(&state.db)
        .unwrap()
        .rate_card(&card.id, "good", 0.9, time::OffsetDateTime::now_utc())
        .unwrap();
    let archived = lock(&state.db).unwrap().archive().unwrap();
    let zip = temporary.path().join("日本語 & portable.zip");
    surtitle_core::transfer::export_zip(&archived, &state.root.join("card-audio"), &zip).unwrap();
    let original_zip = std::fs::read(&zip).unwrap();
    let stale = preview_restore_at(&state, &zip).unwrap();
    assert_eq!(
        (
            stale.media_count,
            stale.card_count,
            stale.example_count,
            stale.review_count,
            stale.audio_count
        ),
        (1, 1, 1, 1, 1)
    );
    let mut changed = original_zip.clone();
    changed.push(0);
    std::fs::write(&zip, changed).unwrap();
    assert!(
        take_restore_archive(&state, &stale.token)
            .unwrap_err()
            .to_string()
            .contains("changed after preview")
    );
    std::fs::write(&zip, &original_zip).unwrap();
    assert!(
        take_restore_archive(&state, &stale.token)
            .unwrap_err()
            .to_string()
            .contains("expired")
    );
    assert_eq!(
        std::fs::read_dir(state.root.join("card-audio"))
            .unwrap()
            .count(),
        1
    );
    let mut edited = archived.segments[0].clone();
    edited.text = "Changed after export.".into();
    lock(&state.db).unwrap().edit_segment(&edited).unwrap();
    let preview = preview_restore_at(&state, &zip).unwrap();
    let plan = take_restore_plan(&state, &preview.token).unwrap();
    // Deterministically replace the selected ZIP after its confirmation hash check.
    // Both ZIPs use the same audio entry name, so reopening the original
    // pathname here would silently import the wrong audio into the approved card.
    let mut replacement_wave = wave.clone();
    replacement_wave[44..].fill(1);
    let mut replacement = surtitle_core::transfer::read_archive(&zip).unwrap();
    replacement.cards[0].meaning = "Unapproved replacement".into();
    let replacement_zip = temporary.path().join("replacement.zip");
    {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&replacement_zip).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer
            .start_file(
                replacement.cards[0].examples[0]
                    .audio_path
                    .as_ref()
                    .unwrap(),
                options,
            )
            .unwrap();
        writer.write_all(&replacement_wave).unwrap();
        writer.start_file("learning.json", options).unwrap();
        serde_json::to_writer(&mut writer, &replacement).unwrap();
        writer.finish().unwrap();
    }
    std::fs::write(&zip, std::fs::read(replacement_zip).unwrap()).unwrap();
    let ready = materialize_restore_plan(&state, plan).unwrap();
    assert!(
        take_restore_archive(&state, &preview.token)
            .unwrap_err()
            .to_string()
            .contains("expired")
    );
    restore_learning_archive(&state, &ready).unwrap();
    let restored = lock(&state.db).unwrap().archive().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.segments).unwrap(),
        serde_json::to_value(&archived.segments).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&restored.reviews).unwrap(),
        serde_json::to_value(&archived.reviews).unwrap()
    );
    let mut restored_card = restored.cards[0].clone();
    let restored_audio =
        std::path::PathBuf::from(restored_card.examples[0].audio_path.take().unwrap());
    assert!(restored_audio.starts_with(state.root.join("card-audio")) && restored_audio != audio);
    let mut original_card = archived.cards[0].clone();
    original_card.examples[0].audio_path = None;
    assert_eq!(
        serde_json::to_value(restored_card).unwrap(),
        serde_json::to_value(original_card).unwrap()
    );
    assert_eq!(std::fs::read(&restored_audio).unwrap(), wave);
    assert_eq!(std::fs::read(&audio).unwrap(), wave);
    assert_eq!(
        std::fs::read_dir(state.root.join("restore-previews"))
            .unwrap()
            .count(),
        0
    );
    let backup = std::fs::read_dir(state.root.join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        surtitle_core::Store::open(backup)
            .unwrap()
            .segment("restore-a")
            .unwrap()
            .text,
        edited.text
    );
}

#[cfg(all(windows, feature = "e2e-test"))]
#[test]
#[ignore = "run by required Windows native CI; requires SURTITLE_TEST_FFMPEG and prepared native DLLs"]
fn real_mpv_restore_reconciles_resume_audio_subtitles_and_stale_ticks() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    };
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    fn pump() {
        unsafe {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    fn wait(
        state: &AppState,
        stage: &str,
        predicate: impl Fn(&PlayerState) -> bool,
    ) -> PlayerState {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(10);
        let mut max_poll = Duration::ZERO;
        loop {
            pump();
            let poll_started = Instant::now();
            let current = state.player_state().unwrap();
            max_poll = max_poll.max(poll_started.elapsed());
            assert!(current.error.is_none(), "{stage}: {:?}", current.error);
            if predicate(&current) {
                eprintln!(
                    "{stage}: reached after {:?}; max poll {max_poll:?}; position={}ms paused={}",
                    started.elapsed(),
                    current.position_ms,
                    current.paused
                );
                return current;
            }
            assert!(
                Instant::now() < deadline,
                "{stage}: player did not reach expected state; max poll {max_poll:?}: {current:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn action(state: &AppState, action: &str) {
        let mut playback = state.playback.operation().unwrap();
        playback
            .control(&Control {
                action: action.into(),
                value: None,
                start_ms: None,
                end_ms: None,
                bounds: None,
                track_kind: None,
            })
            .unwrap();
    }
    struct Window(windows_sys::Win32::Foundation::HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }
    struct Ticker {
        stop: Arc<AtomicBool>,
        completed: Arc<AtomicU64>,
        handle: Option<std::thread::JoinHandle<Vec<Duration>>>,
    }
    impl Ticker {
        fn start(state: &AppState) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let completed = Arc::new(AtomicU64::new(0));
            let worker_stop = stop.clone();
            let worker_completed = completed.clone();
            let worker_state = state.clone();
            let ticker = Self {
                stop,
                completed,
                handle: Some(std::thread::spawn(move || {
                    let mut timings = Vec::new();
                    while !worker_stop.load(Ordering::Acquire) {
                        let started = Instant::now();
                        worker_state.playback_tick(true).unwrap();
                        timings.push(started.elapsed());
                        worker_completed.fetch_add(1, Ordering::Release);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    timings
                })),
            };
            ticker.wait_for_ticks("start restore stress");
            ticker
        }
        fn wait_for_ticks(&self, stage: &str) {
            // One tick may already be in flight at this checkpoint. Requiring
            // two completions also proves a tick started after the checkpoint.
            let target = self.completed.load(Ordering::Acquire) + 2;
            let deadline = Instant::now() + Duration::from_secs(10);
            while self.completed.load(Ordering::Acquire) < target {
                pump();
                assert!(
                    Instant::now() < deadline,
                    "{stage}: persisted ticks stalled"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    impl Drop for Ticker {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let mut timings = self.handle.take().unwrap().join().unwrap();
            timings.sort_unstable();
            eprintln!(
                "restore stress: {} persisted ticks; p50={:?} p95={:?} max={:?}",
                timings.len(),
                timings.get(timings.len() / 2),
                timings.get(timings.len() * 95 / 100),
                timings.last()
            );
        }
    }
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("日本語 & restore.mkv");
    let executable = std::path::PathBuf::from(
        std::env::var_os("SURTITLE_TEST_FFMPEG").expect("explicit FFmpeg path"),
    );
    let snapshot = surtitle_tools::ToolSnapshot::capture(
        surtitle_tools::resolve_external(surtitle_tools::ToolKind::FfmpegPair, &executable)
            .unwrap(),
    )
    .unwrap();
    snapshot.verify().unwrap();
    let output = std::process::Command::new(&snapshot.tool.executable)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=32x32:r=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=16000",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=16000",
            "-t",
            "3",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
    let parent = Window(unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            32,
            32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    });
    assert!(!parent.0.is_null());
    let state = Services::open(temporary.path().join("data")).unwrap();
    let archive = seed(&state, &source.canonicalize().unwrap());
    state
        .preferences
        .update(|preferences| {
            preferences.settings.sentence_pause = true;
            preferences.playback.volume = 37.5;
            Ok(())
        })
        .unwrap();
    let preferences_before = std::fs::read(state.root.join("preferences.json")).unwrap();
    let costs_before = serde_json::to_value(state.ai.summary().unwrap()).unwrap();
    let resources = crate::runtime::test_resources();
    state
        .initialize_player(&resources, parent.0 as isize, || {})
        .unwrap();
    wait(&state, "apply saved volume before first media", |current| {
        current.volume == 37.5
    });
    {
        let mut playback = state.playback.operation().unwrap();
        let db = lock(&state.db).unwrap();
        let mut media = db.media("restore-media").unwrap();
        media.last_position_ms = 2200;
        media.audio_stream_index = Some(2);
        db.put_media(&media).unwrap();
        let mut subtitle = db.segment("restore-a").unwrap();
        subtitle.text = "Old unpunctuated caption".into();
        subtitle.end_ms = 2600;
        db.edit_segment(&subtitle).unwrap();
        drop(db);
        load_media_locked(&state, &mut playback, "restore-media").unwrap();
    }
    let old = wait(&state, "load pre-restore media", |current| {
        current.ready && current.position_ms >= 2100
    });
    assert_eq!(old.volume, 37.5);
    assert_eq!(
        old.tracks
            .iter()
            .find(|track| track.kind == "audio" && track.selected)
            .and_then(|track| track.ff_index),
        Some(2)
    );
    wait(&state, "load pre-restore subtitles", |_| {
        state
            .playback
            .operation()
            .unwrap()
            .subtitle_text()
            .is_some_and(|text| text.contains("Old unpunctuated caption"))
    });
    let previous_subtitle = state.playback.operation().unwrap().subtitle_text();
    let mut before_failure = lock(&state.db).unwrap().archive().unwrap();
    before_failure.exported_at.clear();
    let mut assert_failed_restore_recovered = |stage| {
        let mut after_failure = lock(&state.db).unwrap().archive().unwrap();
        after_failure.exported_at.clear();
        assert_eq!(
            serde_json::to_value(after_failure).unwrap(),
            serde_json::to_value(&before_failure).unwrap()
        );
        let recovered = wait(&state, stage, |current| {
            current.ready && current.paused && (2100..=2400).contains(&current.position_ms)
        });
        assert_eq!(
            recovered
                .tracks
                .iter()
                .find(|track| track.kind == "audio" && track.selected)
                .and_then(|track| track.ff_index),
            Some(2)
        );
        assert_eq!(
            state
                .playback
                .operation()
                .unwrap()
                .current_media()
                .as_deref(),
            Some("restore-media")
        );
        wait(&state, "retain subtitles after failed restore", |_| {
            state.playback.operation().unwrap().subtitle_text() == previous_subtitle
        });
        for _ in 0..3 {
            pump();
            let persisted = state.playback_tick(true).unwrap();
            assert!(
                persisted.error.is_none()
                    && persisted.ready
                    && persisted.paused
                    && (2100..=2400).contains(&persisted.position_ms)
            );
            // Persist the recovered native clock, allowing decoder rounding but
            // preserving every old learning row and audio/subtitle selection.
            let expected_media = before_failure
                .media
                .iter_mut()
                .find(|media| media.id == "restore-media")
                .unwrap();
            expected_media.last_position_ms = persisted.position_ms;
            expected_media.duration_ms = persisted.duration_ms;
            let mut after_persist = lock(&state.db).unwrap().archive().unwrap();
            after_persist.exported_at.clear();
            assert_eq!(
                serde_json::to_value(after_persist).unwrap(),
                serde_json::to_value(&before_failure).unwrap()
            );
            assert_eq!(
                state.playback.operation().unwrap().subtitle_text(),
                previous_subtitle
            );
        }
    };
    // A file at the backup-directory path deterministically rejects backup
    // creation after the player has stopped, without relying on ACL behavior.
    let backup_directory = state.root.join("backups");
    std::fs::remove_dir(&backup_directory).unwrap();
    std::fs::write(&backup_directory, b"blocked backup destination").unwrap();
    assert!(restore_learning_archive(&state, &archive).is_err());
    assert_eq!(
        std::fs::read(&backup_directory).unwrap(),
        b"blocked backup destination"
    );
    assert_failed_restore_recovered("reopen after backup failure");
    std::fs::remove_file(&backup_directory).unwrap();
    std::fs::create_dir(&backup_directory).unwrap();
    // A main-schema trigger also applies to the application's existing DB
    // connection. Reject the second subtitle after replacement rows were written.
    let connection = rusqlite::Connection::open(&lock(&state.db).unwrap().path).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER fail_restore_segment BEFORE INSERT ON segments
             WHEN NEW.id='restore-b'
             BEGIN SELECT RAISE(ABORT, 'forced native restore insert failure'); END;",
        )
        .unwrap();
    let failure = restore_learning_archive(&state, &archive).unwrap_err();
    connection
        .execute_batch("DROP TRIGGER fail_restore_segment;")
        .unwrap();
    drop(connection);
    assert!(
        failure
            .to_string()
            .contains("forced native restore insert failure")
    );
    assert_failed_restore_recovered("reopen after transaction failure");
    let ticker = Ticker::start(&state);
    restore_learning_archive(&state, &archive).unwrap();
    let restored = wait(&state, "restore resume and audio", |current| {
        current.ready && (500..=800).contains(&current.position_ms)
    });
    assert!(restored.paused);
    assert_eq!(restored.volume, 37.5);
    assert_eq!(
        restored
            .tracks
            .iter()
            .find(|track| track.kind == "audio" && track.selected)
            .and_then(|track| track.ff_index),
        Some(1)
    );
    wait(&state, "restore subtitle text", |_| {
        state
            .playback
            .operation()
            .unwrap()
            .subtitle_text()
            .as_deref()
            == Some("Restored original.")
    });
    for _ in 0..40 {
        pump();
        state.playback_tick(true).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    ticker.wait_for_ticks("persist restored resume");
    // The 1ms worker stresses restore/persistence ordering while paused. Join
    // it before testing the real decoder clock: each FULL SQLite commit holds
    // the playback coordinator and can delay every poll on a busy disk.
    // Production persists about once a second, not on every stress tick.
    drop(ticker);
    assert!(
        (500..=800).contains(
            &lock(&state.db)
                .unwrap()
                .media("restore-media")
                .unwrap()
                .last_position_ms
        )
    );
    action(&state, "play");
    wait(&state, "pause at restored sentence end", |current| {
        current.paused && (1000..=1300).contains(&current.position_ms)
    });
    assert_eq!(
        std::fs::read(state.root.join("preferences.json")).unwrap(),
        preferences_before
    );
    assert_eq!(
        serde_json::to_value(state.ai.summary().unwrap()).unwrap(),
        costs_before
    );

    let mut missing = archive.clone();
    missing.media[0].path = temporary
        .path()
        .join("missing.mkv")
        .to_string_lossy()
        .into_owned();
    let ticker = Ticker::start(&state);
    restore_learning_archive(&state, &missing).unwrap();
    ticker.wait_for_ticks("persist after missing-source restore");
    let stopped = state.playback_tick(true).unwrap();
    assert!(!stopped.ready && stopped.paused && !stopped.surface_visible);
    assert!(
        state
            .playback
            .operation()
            .unwrap()
            .current_media()
            .is_none()
    );
    assert_eq!(
        lock(&state.db)
            .unwrap()
            .media("restore-media")
            .unwrap()
            .last_position_ms,
        600
    );
    restore_learning_archive(&state, &archive).unwrap();
    {
        let mut playback = state.playback.operation().unwrap();
        load_media_locked(&state, &mut playback, "restore-media").unwrap();
    }
    wait(&state, "reload after missing source", |current| {
        current.ready
    });
    let mut removed = archive;
    removed.media.clear();
    removed.segments.clear();
    restore_learning_archive(&state, &removed).unwrap();
    ticker.wait_for_ticks("persist after removed-media restore");
    drop(ticker);
    assert!(
        state
            .playback
            .operation()
            .unwrap()
            .current_media()
            .is_none()
    );
    assert!(!state.playback_tick(true).unwrap().ready);
    assert!(lock(&state.db).unwrap().list_media().unwrap().is_empty());
    let data_directory = state.root.clone();
    state.shutdown();
    drop(state);
    // Open a new services instance to prove this comes from preferences on disk,
    // rather than the previous player's retained in-memory state.
    let reopened = Services::open(data_directory).unwrap();
    reopened
        .initialize_player(&resources, parent.0 as isize, || {})
        .unwrap();
    wait(&reopened, "restore volume after app restart", |current| {
        current.volume == 37.5
    });
    assert_eq!(
        std::fs::read(reopened.root.join("preferences.json")).unwrap(),
        preferences_before
    );
    reopened.shutdown();
}
