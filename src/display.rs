use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Debug)]
pub(crate) struct DisplayMap {
    rows: Vec<DisplayRowMeta>,
    logical_starts: Vec<usize>,
    gutter_width: u16,
}

#[derive(Clone, Debug)]
struct DisplayRowMeta {
    logical_line: usize,
    logical_char_start: usize,
    logical_char_end: usize,
    cell_to_char: Vec<usize>,
}

pub(crate) struct DisplayLayout {
    rows: Vec<Line<'static>>,
    map: DisplayMap,
}

#[derive(Clone)]
struct Glyph {
    ch: char,
    style: Style,
    logical_char: usize,
    width: usize,
}

impl DisplayLayout {
    pub(crate) fn build(
        lines: &[Line<'static>],
        width: u16,
        show_line_numbers: bool,
        line_number_color: Color,
    ) -> Self {
        let gutter_width = if show_line_numbers {
            (lines.len().to_string().len().max(2) + 1) as u16
        } else {
            0
        };
        let content_width = usize::from(width.saturating_sub(gutter_width)).max(1);
        let number_style = Style::default().fg(line_number_color);
        let mut rows = Vec::new();
        let mut row_meta = Vec::new();
        let mut logical_starts = Vec::with_capacity(lines.len());

        for (logical_line, line) in lines.iter().enumerate() {
            logical_starts.push(rows.len());
            let glyphs = glyphs_for(line);
            let mut current = Vec::new();
            let mut current_width = 0;
            let mut group_start = 0;

            while group_start < glyphs.len() {
                let is_whitespace = glyphs[group_start].ch.is_whitespace();
                let mut group_end = group_start + 1;
                while group_end < glyphs.len()
                    && glyphs[group_end].ch.is_whitespace() == is_whitespace
                {
                    group_end += 1;
                }

                let group = &glyphs[group_start..group_end];
                let group_width = group.iter().map(|glyph| glyph.width).sum::<usize>();
                if !is_whitespace
                    && group_width <= content_width
                    && !current.is_empty()
                    && current_width + group_width > content_width
                {
                    let first_row = rows.len() == logical_starts[logical_line];
                    emit_row(
                        &mut rows,
                        &mut row_meta,
                        &current,
                        logical_line,
                        first_row,
                        gutter_width,
                        number_style,
                        line.style,
                    );
                    current.clear();
                    current_width = 0;
                }

                for glyph in group {
                    if glyph.width > 0
                        && !current.is_empty()
                        && current_width + glyph.width > content_width
                    {
                        let first_row = rows.len() == logical_starts[logical_line];
                        emit_row(
                            &mut rows,
                            &mut row_meta,
                            &current,
                            logical_line,
                            first_row,
                            gutter_width,
                            number_style,
                            line.style,
                        );
                        current.clear();
                        current_width = 0;
                    }
                    current_width += glyph.width;
                    current.push(glyph.clone());
                }

                group_start = group_end;
            }

            if !current.is_empty() || rows.len() == logical_starts[logical_line] {
                let first_row = rows.len() == logical_starts[logical_line];
                emit_row(
                    &mut rows,
                    &mut row_meta,
                    &current,
                    logical_line,
                    first_row,
                    gutter_width,
                    number_style,
                    line.style,
                );
            }
        }

        Self {
            rows,
            map: DisplayMap {
                rows: row_meta,
                logical_starts,
                gutter_width,
            },
        }
    }

    pub(crate) fn rows(&self) -> &[Line<'static>] {
        &self.rows
    }

    pub(crate) fn map(&self) -> &DisplayMap {
        &self.map
    }

    pub(crate) fn total_rows(&self) -> usize {
        self.map.total_rows()
    }

    pub(crate) fn gutter_width(&self) -> u16 {
        self.map.gutter_width()
    }
}

impl DisplayMap {
    pub(crate) fn row_for_logical(&self, line: usize, char_offset: usize) -> Option<usize> {
        let start = *self.logical_starts.get(line)?;
        let end = self
            .logical_starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.rows.len());
        let rows = self.rows.get(start..end)?;

        rows.iter()
            .position(|row| {
                (row.logical_char_start == row.logical_char_end
                    && char_offset == row.logical_char_start)
                    || (char_offset >= row.logical_char_start && char_offset < row.logical_char_end)
            })
            .map(|offset| start + offset)
            .or_else(|| {
                rows.last()
                    .filter(|row| char_offset == row.logical_char_end)
                    .map(|_| end - 1)
            })
    }

    pub(crate) fn logical_at_cell(&self, row: usize, cell: u16) -> Option<(usize, usize)> {
        let row = self.rows.get(row)?;
        let content_cell = cell.checked_sub(self.gutter_width)?;
        row.cell_to_char
            .get(usize::from(content_cell))
            .copied()
            .map(|logical_char| (row.logical_line, logical_char))
    }

    pub(crate) fn total_rows(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn gutter_width(&self) -> u16 {
        self.gutter_width
    }
}

fn glyphs_for(line: &Line<'static>) -> Vec<Glyph> {
    line.spans
        .iter()
        .flat_map(|span| span.content.chars().map(move |ch| (ch, span.style)))
        .enumerate()
        .map(|(logical_char, (ch, style))| Glyph {
            ch,
            style,
            logical_char,
            width: UnicodeWidthChar::width(ch).unwrap_or(0),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn emit_row(
    rows: &mut Vec<Line<'static>>,
    row_meta: &mut Vec<DisplayRowMeta>,
    glyphs: &[Glyph],
    logical_line: usize,
    first_row: bool,
    gutter_width: u16,
    number_style: Style,
    line_style: Style,
) {
    let mut spans = Vec::new();
    if gutter_width > 0 {
        let gutter = if first_row {
            format!(
                "{:>width$} ",
                logical_line + 1,
                width = usize::from(gutter_width - 1)
            )
        } else {
            " ".repeat(usize::from(gutter_width))
        };
        spans.push(Span::styled(gutter, number_style));
    }

    let mut text = String::new();
    let mut style = None;
    for glyph in glyphs {
        if style.is_some_and(|current| current != glyph.style) {
            spans.push(Span::styled(std::mem::take(&mut text), style.unwrap()));
        }
        style = Some(glyph.style);
        text.push(glyph.ch);
    }
    if let Some(style) = style {
        spans.push(Span::styled(text, style));
    }

    let logical_char_start = glyphs.first().map_or(0, |glyph| glyph.logical_char);
    let logical_char_end = glyphs
        .last()
        .map_or(logical_char_start, |glyph| glyph.logical_char + 1);
    let cell_to_char = glyphs
        .iter()
        .flat_map(|glyph| std::iter::repeat_n(glyph.logical_char, glyph.width))
        .collect();

    rows.push(Line::from(spans).style(line_style));
    row_meta.push(DisplayRowMeta {
        logical_line,
        logical_char_start,
        logical_char_end,
        cell_to_char,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{
        style::Color,
        text::{Line, Span},
    };

    fn flatten(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn wraps_at_whitespace_and_maps_logical_offsets() {
        let lines = vec![Line::from(Span::raw("alpha beta"))];
        let layout = DisplayLayout::build(&lines, 7, false, Color::DarkGray);
        assert_eq!(flatten(layout.rows()), vec!["alpha ", "beta"]);
        assert_eq!(layout.map().row_for_logical(0, 0), Some(0));
        assert_eq!(layout.map().row_for_logical(0, 6), Some(1));
    }

    #[test]
    fn maps_cjk_terminal_cells_to_character_offsets() {
        let lines = vec![Line::from(Span::raw("熊a链接"))];
        let layout = DisplayLayout::build(&lines, 20, false, Color::DarkGray);
        assert_eq!(layout.map().logical_at_cell(0, 0), Some((0, 0)));
        assert_eq!(layout.map().logical_at_cell(0, 1), Some((0, 0)));
        assert_eq!(layout.map().logical_at_cell(0, 2), Some((0, 1)));
    }

    #[test]
    fn continuation_rows_keep_a_blank_gutter() {
        let lines = vec![Line::from(Span::raw("abcdefgh"))];
        let layout = DisplayLayout::build(&lines, 6, true, Color::DarkGray);
        assert_eq!(layout.gutter_width(), 3);
        assert!(flatten(layout.rows())[1].starts_with("   "));
    }

    #[test]
    fn total_rows_is_not_limited_to_u16() {
        let lines = (0..70_000).map(|_| Line::from("x")).collect::<Vec<_>>();
        let layout = DisplayLayout::build(&lines, 10, false, Color::DarkGray);
        assert_eq!(layout.total_rows(), 70_000);
        assert_eq!(layout.map().row_for_logical(69_999, 0), Some(69_999));
    }
}
