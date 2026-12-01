#![no_main]

use libfuzzer_sys::fuzz_target;
use surtitle_core::subtitles;

fuzz_target!(|input: &[u8]| {
    let Ok(text) = std::str::from_utf8(input) else {
        return;
    };
    if let Ok(cues) = subtitles::parse(text, "fuzz") {
        assert!(cues.iter().all(|cue| cue.start_ms < cue.end_ms));
        assert!(cues.is_sorted_by_key(|cue| cue.start_ms));
    }
});
