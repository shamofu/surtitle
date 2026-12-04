# Notebook and FSRS review

Notebook and FSRS review lets a learner audition saved candidate clips, promote a candidate into a new or existing review card, review due cards with the answer concealed until revealed, rate cards on the FSRS 1 to 4 scale, undo the last rating, and suspend or delete cards.

## Sub-features

- `notebook-promote` previews candidate audio, edits term and meaning, and saves a new card with an extracted WAV clip.
- `review-conceal-reveal` hides term, source text, meaning, and rating controls until the learner clicks **Reveal** or presses `Space` when audio is available (or shows term and context while hiding meaning when audio is unavailable).
- `review-rate-undo` records an FSRS rating (`1` Again through `4` Easy), advances to completion, and restores the exact card and schedule on undo (`review-undo` or `Z`).
- `card-manage` suspends and resumes a saved card, plays its clip in the edit form, and deletes the card only after native confirmation.

## How to get to it (user POV)

- Choose **Study notebook** (`nav-cards`) or **Review** (`nav-review`) in the top navigation bar, press `B` from **Study**, or click **Open notebook (B)** after saving a candidate.
- Switch between **Candidates** (`notebook-candidates`) and **Review cards** (`notebook-cards`), then start review via **Review** (`notebook-review`).
- During review with page focus, press `Space` to reveal, `1` through `4` to rate, `R` to replay audio, `E` to edit, and `Z` to undo.
- Open any card editor via `edit-card-<card-id>` under **Review cards**.

## Driving it with surtitle-verify

Preconditions:

- `surtitle-verify doctor` reports `"healthy": true`.
- An isolated instance was started with `-SeedFixture`, producing `<session>` containing due card `fixture-card` (`term: "at home"`, `meaning: "くつろいで、気楽に"`, no audio clip) and media `fixture-media`.
- Alternatively, for a candidate with extracted card audio, first save a candidate from **Study** as in [Study player and candidates](./study-player-and-candidates.md) (or run `native/windows/ui-e2e.ps1 -Scenario 10-learning`).

- **Open Notebook and inspect seeded card.** Navigate to **Notebook** and **Review cards**. Run `surtitle-verify click -Session <session> -Id nav-cards` and `surtitle-verify click -Session <session> -Id notebook-cards`. `surtitle-verify wait -Session <session> -Id edit-card-fixture-card -Enabled` succeeds, and `surtitle-verify db -Session <session>` reports `"cardCount": 1` and `"reviewCount": 0`.
- **Start review and confirm answer concealment.** Open **Review** from the top navigation bar (or switch back to `notebook-candidates` and choose `notebook-review`). Run `surtitle-verify click -Session <session> -Id nav-review` and `surtitle-verify wait -Session <session> -Id review-reveal -Enabled`. Capture the before-reveal state with `surtitle-verify snapshot -Session <session> -Name review-before-reveal`. Confirm `review-rate-good` and the meaning `くつろいで、気楽に` are absent before reveal (`wait-gone -Id review-rate-good` and `wait-gone -Name "くつろいで、気楽に"`).
- **Reveal answer and rate Good.** Choose **Reveal**, verify the meaning and FSRS interval buttons appear, and rate **Good**. Run `surtitle-verify click -Session <session> -Id review-reveal`, `surtitle-verify wait -Session <session> -Name "くつろいで、気楽に"`, `surtitle-verify wait -Session <session> -Id review-rate-good -Name "3 Good (*" -LikeName -Enabled`, `surtitle-verify snapshot -Session <session> -Name review-revealed`, and `surtitle-verify click -Session <session> -Id review-rate-good`. `surtitle-verify wait -Session <session> -Id review-return -Enabled` confirms completion, and `surtitle-verify db -Session <session> -Out review-after-rate` reports `"reviewCount": 1`.
- **Undo the rating and re-rate.** Undo the last rating and verify the card returns unrevealed. Run `surtitle-verify click -Session <session> -Id review-undo` and `surtitle-verify wait -Session <session> -Id review-reveal -Enabled`. `surtitle-verify db -Session <session> -Out review-after-undo` reports `"reviewCount": 0`. Reveal and rate `review-rate-good` again so `"reviewCount": 1` persists.
- **Suspend and resume a card.** Return to **Notebook**, open `edit-card-fixture-card`, and toggle suspension. Run `surtitle-verify click -Session <session> -Id nav-cards`, `surtitle-verify click -Session <session> -Id notebook-cards`, `surtitle-verify click -Session <session> -Id edit-card-fixture-card`, `surtitle-verify click -Session <session> -Id suspend-card -Name "Suspend review"`, and `surtitle-verify click -Session <session> -Id suspend-card -Name "Resume review"`. `surtitle-verify wait -Session <session> -Id suspend-card -Name "Suspend review"` confirms resumption.
- **Candidate audio promotion with DXGI capture.** To prove candidate preview, audio clip extraction, and the pinned save button with DXGI Desktop Duplication screenshots (`candidate-before-preview.png` and `candidate-before-save.png`), run `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 10-learning`.
- **Proof.** Retain `review-before-reveal.{uia.txt,png}`, `review-revealed.{uia.txt,png}`, `review-after-rate.db.json`, and `review-after-undo.db.json` under `work/test-results/verify/<run-id>/`.

## Gotchas

- `notebook-review` (**Start review**) renders only on the **Candidates** tab when no candidates remain and at least one card is due. From **Review cards** or any other screen, use `nav-review` in the top navigation bar.
- `seed_fixture` creates a text-only card (`audioPath: None`), so before reveal Surtitle intentionally shows the term (`at home`) and source sentence while concealing only the meaning (`くつろいで、気楽に`). Cards with an extracted WAV clip hide term, source sentence, and meaning before reveal (tested in `10-learning`).
- Deleting a card (`delete-card`) opens a native Win32 confirmation dialog (`IDNO = 7`, `IDYES = 6`). Use `native/windows/ui-e2e.ps1 -Scenario 50-management` or inspect `Get-FileDialog` when automating deletion.
- Japanese IME preedit cancellation (`Esc` keeping the dialog open) requires a host with a Japanese IME installed and is covered by `pwsh -NoProfile -STA -File native/windows/ui-e2e.ps1 -Scenario 50-management -JapaneseIme`.
