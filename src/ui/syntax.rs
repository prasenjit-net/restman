//! Colored text, laid out from the tokens of [`crate::format`].
use super::theme;
use crate::format::{Language, Token, tokens};
use eframe::egui::{
    self, Color32, FontId, TextBuffer, Ui,
    cache::{ComputerMut, FrameCache},
    text::{LayoutJob, TextFormat},
};
use restman_engine::{Variables, references};
use std::{ops::Range, sync::Arc};

pub(crate) const CODE_SIZE: f32 = 13.0;
pub(crate) const LINE_HEIGHT: f32 = 21.0;

fn token_color(token: Token) -> Color32 {
    let colors = theme::colors();
    match token {
        Token::Plain => colors.ink,
        Token::Key => colors.key,
        Token::Text | Token::Pattern => colors.string,
        Token::Number => colors.number,
        Token::Keyword => colors.keyword,
        Token::Comment => colors.comment,
        Token::Reference => colors.accent_text,
    }
}

pub(crate) fn code(text: &str, language: Language) -> LayoutJob {
    marked(text, language, &[])
}

/// With some parts on a background: what a search has found, and whether it is
/// the current match.
pub(crate) fn marked(text: &str, language: Language, marks: &[(Range<usize>, bool)]) -> LayoutJob {
    let colors = theme::colors();
    let mut marks = marks.iter().peekable();
    let mut job = LayoutJob::default();
    for (range, token) in tokens(text, language) {
        let mut format = TextFormat::simple(FontId::monospace(CODE_SIZE), token_color(token));
        format.line_height = Some(LINE_HEIGHT);
        let mut at = range.start;
        while at < range.end {
            while marks.next_if(|(mark, _)| mark.end <= at).is_some() {}
            let mark = marks.peek().filter(|(mark, _)| mark.start < range.end);
            let mut format = format.clone();
            let end = match mark {
                Some((mark, _)) if mark.start > at => mark.start,
                Some((mark, current)) => {
                    if *current {
                        format.background = colors.accent;
                        format.color = colors.on_accent;
                    } else {
                        format.background = colors.accent.gamma_multiply(0.28);
                    }
                    mark.end.min(range.end)
                }
                None => range.end,
            };
            job.append(&text[at..end], 0.0, format);
            at = end;
        }
    }
    job
}

#[derive(Default)]
struct Highlighter;

impl ComputerMut<(&str, Language, bool), LayoutJob> for Highlighter {
    fn compute(&mut self, (text, language, _light): (&str, Language, bool)) -> LayoutJob {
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
                .get((text.as_str(), language, theme::is_light()))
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
    template(variables, font, false)
}

/// The same for addresses, with the query toned down.
pub(crate) fn address_layouter(
    variables: &Variables,
    font: FontId,
) -> impl FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<egui::Galley> {
    template(variables, font, true)
}

fn template(
    variables: &Variables,
    font: FontId,
    address: bool,
) -> impl FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<egui::Galley> {
    move |ui, text, _| {
        let colors = theme::colors();
        let text = text.as_str();
        let query = match text.find('?') {
            Some(at) if address => at,
            _ => text.len(),
        };
        let mut job = LayoutJob::default();
        let mut append = |part: &str, color, background| {
            let mut format = TextFormat::simple(font.clone(), color);
            format.background = background;
            job.append(part, 0.0, format);
        };
        let plain = |append: &mut dyn FnMut(&str, Color32, Color32), start: usize, end: usize| {
            let middle = query.clamp(start, end);
            append(&text[start..middle], colors.ink, Color32::TRANSPARENT);
            append(&text[middle..end], colors.dim, Color32::TRANSPARENT);
        };
        let mut position = 0;
        for (start, end) in references(text) {
            let name = &text[start + 2..end - 2];
            let known = variables.get(name).is_some() || name.starts_with('$');
            plain(&mut append, position, start);
            if known {
                append(&text[start..end], colors.accent_text, colors.selected);
            } else {
                append(
                    &text[start..end],
                    colors.bad,
                    colors.bad.gamma_multiply(0.13),
                );
            }
            position = end;
        }
        plain(&mut append, position, text.len());
        // An empty job would have no height for the cursor.
        job.break_on_newline = false;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }
}
