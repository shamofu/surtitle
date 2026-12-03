use anyhow::Result;
use std::path::{Path, PathBuf};

/// Newly extracted audio belongs to the save operation until its database commit succeeds.
pub(crate) struct PendingCardAudio {
    path: PathBuf,
    committed: bool,
}

impl PendingCardAudio {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            committed: false,
        }
    }

    /// Keep this clip only when the committed example adopted it. A duplicate save keeps its original clip.
    pub(crate) fn commit_with(
        mut self,
        save: impl FnOnce(&Path) -> Result<surtitle_core::CardPromotion>,
    ) -> Result<surtitle_core::CardPromotion> {
        let saved = save(&self.path)?;
        self.committed = saved.added;
        Ok(saved)
    }
}

impl Drop for PendingCardAudio {
    fn drop(&mut self) {
        if !self.committed {
            // Cleanup must not replace the source, database or lock error from the save.
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
#[path = "pending_card_audio_tests.rs"]
mod tests;
