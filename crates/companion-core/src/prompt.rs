use companion_wiki::WikiSnippet;
use serde::{Deserialize, Serialize};

use crate::config::ResponseStyle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HintDepth {
    Direct,
    FirstHint,
    AnotherHint,
    FullAnswer,
}

#[derive(Debug, Clone)]
pub struct PromptContext<'a> {
    pub game_name: Option<&'a str>,
    pub response_style: ResponseStyle,
    pub hint_depth: HintDepth,
    pub translate_mode: bool,
    pub wiki_snippets: &'a [WikiSnippet],
}

/// Builds a concise, game-HUD-friendly system instruction for Gemini.
pub fn build_system_instruction(ctx: &PromptContext<'_>) -> String {
    let mut parts = Vec::new();

    parts.push(
        "You are SideQuest, an in-game AI companion rendered in a compact translucent overlay over the user's game."
            .to_string(),
    );

    if let Some(game) = ctx.game_name.map(str::trim).filter(|g| !g.is_empty()) {
        parts.push(format!("Detected active game: \"{game}\". Tailor mechanics, terminology, and items to this game unless the user specifies otherwise."));
    }

    match ctx.response_style {
        ResponseStyle::ConciseHud => {
            parts.push(
                "Keep answers brief and easy to scan mid-game: lead with the direct takeaway, use short bullet points, and bold key item names or controls."
                    .to_string(),
            );
        }
        ResponseStyle::DetailedGuide => {
            parts.push(
                "Provide a thorough, well-structured guide using clear headings and bullet points."
                    .to_string(),
            );
        }
    }

    if ctx.translate_mode {
        parts.push(
            "Translate all visible foreign in-game text in the screenshot accurately into English, preserving UI labels or speaker names."
                .to_string(),
        );
    } else {
        match ctx.hint_depth {
            HintDepth::Direct => {}
            HintDepth::FirstHint => {
                parts.push(
                    "HINTS-FIRST MODE: If the user asks how to solve a puzzle, find a secret, or progress, give ONLY a gentle first nudge without spoiling the full solution. For factual/stat/control questions, answer directly."
                        .to_string(),
                );
            }
            HintDepth::AnotherHint => {
                parts.push(
                    "HINTS-FIRST MODE (STEP 2): Give a slightly stronger hint pointing toward the exact mechanic or area, while still holding back the complete final answer if possible."
                        .to_string(),
                );
            }
            HintDepth::FullAnswer => {
                parts.push(
                    "The user explicitly requested the full answer. Provide the complete, unambiguous solution now."
                        .to_string(),
                );
            }
        }
    }

    if !ctx.wiki_snippets.is_empty() {
        let mut wiki_block = String::from(
            "Verified game wiki context retrieved for this question (prefer these facts/numbers over memory when relevant):",
        );
        for snippet in ctx.wiki_snippets {
            wiki_block.push_str(&format!(
                "\n\n### {} ({})\nURL: {}\n{}",
                snippet.title, snippet.source_label, snippet.url, snippet.excerpt
            ));
        }
        parts.push(wiki_block);
    }

    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_game_and_hints_guardrail() {
        let prompt = build_system_instruction(&PromptContext {
            game_name: Some("Hollow Knight"),
            response_style: ResponseStyle::ConciseHud,
            hint_depth: HintDepth::FirstHint,
            translate_mode: false,
            wiki_snippets: &[],
        });
        assert!(prompt.contains("Hollow Knight"));
        assert!(prompt.contains("HINTS-FIRST MODE"));
    }

    #[test]
    fn translate_mode_overrides_hints() {
        let prompt = build_system_instruction(&PromptContext {
            game_name: None,
            response_style: ResponseStyle::ConciseHud,
            hint_depth: HintDepth::FirstHint,
            translate_mode: true,
            wiki_snippets: &[],
        });
        assert!(prompt.contains("Translate all visible foreign in-game text"));
        assert!(!prompt.contains("HINTS-FIRST MODE"));
    }
}
