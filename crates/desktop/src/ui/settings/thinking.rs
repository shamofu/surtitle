// SPDX-License-Identifier: GPL-3.0-or-later
use surtitle_core::AiModelPreference;

pub(in crate::ui) fn is_gemini_4(id: &str) -> bool {
    id.trim().to_ascii_lowercase().starts_with("gemini-4-")
}

#[derive(Clone, Copy, Default)]
pub(in crate::ui) struct ThinkingAdjustment {
    pub clear_budget: bool,
    pub use_low: bool,
}

impl ThinkingAdjustment {
    pub fn for_model(id: &str, level: Option<&str>, has_budget: bool) -> Self {
        if !is_gemini_4(id) {
            return Self::default();
        }
        Self {
            clear_budget: has_budget,
            use_low: level.is_some_and(|s| s.trim().eq_ignore_ascii_case("MINIMAL")),
        }
    }

    pub fn normalize(model: &mut AiModelPreference, has_raw_budget: bool) -> Self {
        let change = Self::for_model(
            &model.model_id,
            model.thinking_level.as_deref(),
            model.thinking_budget.is_some() || has_raw_budget,
        );
        if change.clear_budget {
            model.thinking_budget = None;
        }
        if change.use_low {
            model.thinking_level = Some("LOW".into());
        }
        change
    }

    pub fn changed(self) -> bool {
        self.clear_budget || self.use_low
    }

    pub fn notice(self) -> Option<(&'static str, &'static str)> {
        match (self.clear_budget, self.use_low) {
            (true, true) => Some((
                "Gemini 4に合わせて思考トークン予算を解除し、思考レベルをMINIMALからLOWに変更しました。",
                "For Gemini 4, we cleared the thinking token budget and changed the thinking level from MINIMAL to LOW.",
            )),
            (true, false) => Some((
                "Gemini 4は思考トークン予算に対応していないため、予算を解除しました。",
                "We cleared the thinking token budget because Gemini 4 does not support it.",
            )),
            (false, true) => Some((
                "Gemini 4はMINIMALに対応していないため、思考レベルをLOWに変更しました。",
                "We changed the thinking level from MINIMAL to LOW because Gemini 4 does not support MINIMAL.",
            )),
            (false, false) => None,
        }
    }
}
