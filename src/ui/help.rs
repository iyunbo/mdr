use crate::display::DisplayLayout;
use crate::keys::{Action, KeyCombo, binding_labels};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::collections::HashMap;

pub fn render(frame: &mut Frame, scroll: &mut usize, keymap: &HashMap<KeyCombo, Action>) {
    let area = frame.area();
    let [title, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(u16::from(area.height > 2)),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new("Keyboard shortcuts").style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        title,
    );

    let lines: Vec<Line<'static>> = Action::ALL
        .iter()
        .filter_map(|&(_, action)| {
            let labels = binding_labels(keymap, action);
            if labels.is_empty() {
                return None;
            }
            let keys = labels.join(" / ");
            let label_width = if body.width >= 60 { 22 } else { 0 };
            Some(Line::from(vec![
                Span::styled(
                    format!("{keys:<label_width$}"),
                    Style::default().fg(Color::Cyan),
                ),
                Span::raw(format!("  {}", description(action))),
            ]))
        })
        .collect();
    let layout = DisplayLayout::build(&lines, body.width, false, Color::Reset);
    let height = usize::from(body.height);
    *scroll = (*scroll).min(layout.total_rows().saturating_sub(height));
    let end = scroll.saturating_add(height).min(layout.total_rows());
    frame.render_widget(Paragraph::new(layout.rows()[*scroll..end].to_vec()), body);

    let hint = if layout.total_rows() > height {
        "Esc Close · Up/Down Scroll"
    } else {
        "Esc Close"
    };
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(Color::Gray)),
        footer,
    );
}

fn description(action: Action) -> &'static str {
    match action {
        Action::Quit => "Quit",
        Action::Down => "Move down",
        Action::Up => "Move up",
        Action::Top => "Go to the first line or file",
        Action::Bottom => "Go to the last line or file",
        Action::HalfPageDown => "Go down half a page",
        Action::HalfPageUp => "Go up half a page",
        Action::PageDown => "Go down one page",
        Action::PageUp => "Go up one page",
        Action::Activate => "Open a file or link, or expand a directory",
        Action::Back => "Go back or collapse a directory",
        Action::SearchForward => "Search forward",
        Action::SearchBackward => "Search backward",
        Action::RepeatNext => "Repeat the search",
        Action::RepeatPrev => "Repeat the search in the other direction",
        Action::LineJumpPrompt => "Jump to a line number",
        Action::NextLink => "Select the next link",
        Action::PrevLink => "Select the previous link",
        Action::NavBack => "Go to the previous file in history",
        Action::NavForward => "Go to the next file in history",
        Action::CopyMode => "Copy mode",
        Action::Help => "Show keyboard shortcuts",
    }
}
