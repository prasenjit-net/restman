//! Colored text, laid out from the tokens of [`crate::format`].
use super::theme;
use crate::format::{Language, Token, tokens};
use eframe::egui::{
    self, Color32, FontId, TextBuffer, Ui,
    cache::{ComputerMut, FrameCache},
    text::{LayoutJob, TextFormat},
};
use restman_engine::{Variables, references};
use std::sync::Arc;

pub(crate) const CODE_SIZE: f32 = 12.5;

fn token_color(token: Token) -> Color32 {
    match token {
        Token::Plain => theme::TEXT,
        Token::Key => Color32::from_rgb(156, 220, 254),
        Token::Text => Color32::from_rgb(206, 145, 120),
        Token::Number => Color32::from_rgb(181, 206, 168),
        Token::Keyword => Color32::from_rgb(86, 156, 214),
        Token::Comment => Color32::from_rgb(106, 153, 85),
        Token::Reference => theme::REFERENCE,
    }
}

pub(crate) fn code(text: &str, language: Language) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (range, token) in tokens(text, language) {
        let format = TextFormat::simple(FontId::monospace(CODE_SIZE), token_color(token));
        job.append(&text[range], 0.0, format);
    }
    job
}

#[derive(Default)]
struct Highlighter;

impl ComputerMut<(&str, Language), LayoutJob> for Highlighter {
    fn compute(&mut self, (text, language): (&str, Language)) -> LayoutJob {
        code(text, language)
    }
}

/// A layouter for multi-line code editors. Colors are only worked out anew when
/// the text changes.
pub(crate) fn code_layouter(
    language: Language,
) -> impl FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<egui::Galley> {
    move |ui, text, width| {
        let mut job = ui.memory_mut(|memory| {
            memory
                .caches
                .cache::<FrameCache<LayoutJob, Highlighter>>()
                .get((text.as_str(), language))
                .clone()
        });
        job.wrap.max_width = width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }
}

/// A layouter for single-line fields that marks `{{references}}`, those without
/// a value in red.
pub(crate) fn template_layouter(
    variables: &Variables,
    font: FontId,
) -> impl FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<egui::Galley> {
    move |ui, text, _| {
        let text = text.as_str();
        let mut job = LayoutJob::default();
        let mut append = |part: &str, color| {
            job.append(part, 0.0, TextFormat::simple(font.clone(), color));
        };
        let mut position = 0;
        for (start, end) in references(text) {
            let name = &text[start + 2..end - 2];
            let known = variables.get(name).is_some() || name.starts_with('$');
            append(&text[position..start], theme::TEXT);
            let color = if known {
                theme::REFERENCE
            } else {
                theme::ERROR
            };
            append(&text[start..end], color);
            position = end;
        }
        append(&text[position..], theme::TEXT);
        // An empty job would have no height for the cursor.
        job.break_on_newline = false;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }
}
