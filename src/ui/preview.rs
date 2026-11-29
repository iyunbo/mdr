use crate::display::{DisplayLayout, DisplayMap};
use crate::markdown::{ImageRef, LinkRef};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use ratatui_image::{StatefulImage, picker::Picker, protocol::StatefulProtocol};
use std::collections::HashMap;
use std::path::PathBuf;

pub struct PreviewParams<'a> {
    pub lines: &'a [Line<'static>],
    pub images: &'a [ImageRef],
    pub links: &'a [LinkRef],
    pub selected_link: Option<usize>,
    pub scroll: usize,
    pub title: &'a str,
    pub copy_mode: bool,
    pub show_line_numbers: bool,
    pub line_number_color: Color,
}

pub struct RenderedPreview {
    pub body_area: Rect,
    pub map: DisplayMap,
    pub image_requests: Vec<PathBuf>,
}

pub fn render(
    frame: &mut Frame,
    area: Rect,
    params: PreviewParams<'_>,
    picker: Option<&Picker>,
    image_cache: &mut HashMap<PathBuf, StatefulProtocol>,
) -> RenderedPreview {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(0)])
        .split(area);
    let title_area = chunks[0];
    let body_area = chunks[1];

    let title_text = if params.copy_mode {
        "Copy mode · Drag to select · Esc to exit"
    } else {
        params.title
    };
    let title = Paragraph::new(title_text).style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(title, title_area);

    let selected = params
        .selected_link
        .and_then(|i| params.links.get(i))
        .filter(|link| link.line < params.lines.len());

    let highlighted: Vec<Line<'static>> = params
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| match selected {
            Some(link) if link.line == i => highlight_range(line, link.col_start, link.col_end),
            _ => line.clone(),
        })
        .collect();
    let layout = DisplayLayout::build(
        &highlighted,
        body_area.width,
        params.show_line_numbers,
        params.line_number_color,
    );
    let start = params.scroll.min(layout.total_rows());
    let end = start
        .saturating_add(body_area.height as usize)
        .min(layout.total_rows());
    let mut visible = layout.rows()[start..end].to_vec();
    if params.copy_mode {
        // Remove the gutter after wrapping so the same rows stay in view.
        if layout.gutter_width() > 0 {
            for line in &mut visible {
                line.spans.remove(0);
            }
        }
    } else {
        suppress_image_gutters(&mut visible, start, &layout, params.images);
    }
    frame.render_widget(Paragraph::new(visible), body_area);

    let image_requests = if let Some(picker) = picker
        && picker.protocol_type() == ratatui_image::picker::ProtocolType::Kitty
    {
        render_images(
            frame,
            body_area,
            params.images,
            params.scroll,
            layout.map(),
            image_cache,
        );
        visible_image_requests(
            body_area,
            params.scroll,
            layout.map(),
            params.images,
            image_cache,
        )
    } else {
        Vec::new()
    };

    RenderedPreview {
        body_area,
        map: layout.map().clone(),
        image_requests,
    }
}

fn visible_image_requests(
    body: Rect,
    scroll: usize,
    map: &DisplayMap,
    images: &[ImageRef],
    cache: &HashMap<PathBuf, StatefulProtocol>,
) -> Vec<PathBuf> {
    if body.width == 0 || body.height == 0 {
        return Vec::new();
    }
    let viewport_end = scroll.saturating_add(body.height as usize);
    images
        .iter()
        .filter_map(|image| {
            if cache.contains_key(&image.path) {
                return None;
            }
            let start = map.row_for_logical(image.line_offset, 0)?;
            let end = start.saturating_add(usize::from(image.height));
            (start < viewport_end && end > scroll).then(|| image.path.clone())
        })
        .collect()
}

fn suppress_image_gutters(
    visible: &mut [Line<'static>],
    visible_start: usize,
    layout: &DisplayLayout,
    images: &[ImageRef],
) {
    let gutter_width = layout.gutter_width();
    if gutter_width == 0 {
        return;
    }
    let visible_end = visible_start.saturating_add(visible.len());
    let map = layout.map();

    for image in images {
        let logical_end = image.line_offset.saturating_add(image.height as usize);
        for logical_line in image.line_offset..logical_end {
            let Some(row_start) = map.row_for_logical(logical_line, 0) else {
                continue;
            };
            let row_end = map
                .row_for_logical(logical_line.saturating_add(1), 0)
                .unwrap_or_else(|| layout.total_rows());
            for display_row in row_start.max(visible_start)..row_end.min(visible_end) {
                let line = &mut visible[display_row - visible_start];
                if let Some(gutter) = line.spans.first_mut() {
                    *gutter = Span::styled(" ".repeat(gutter_width as usize), gutter.style);
                }
            }
        }
    }
}

fn render_images(
    frame: &mut Frame,
    body: Rect,
    images: &[ImageRef],
    scroll: usize,
    map: &DisplayMap,
    image_cache: &mut HashMap<PathBuf, StatefulProtocol>,
) {
    let scroll = i64::try_from(scroll).unwrap_or(i64::MAX);
    let body_top = i64::from(body.y);
    let body_bottom = i64::from(body.y.saturating_add(body.height));

    for img in images {
        let Some(display_row) = image_display_row(map, img.line_offset) else {
            continue;
        };
        let display_row = i64::try_from(display_row).unwrap_or(i64::MAX);
        let on_screen_y = body_top.saturating_add(display_row).saturating_sub(scroll);
        let on_screen_bottom = on_screen_y.saturating_add(i64::from(img.height));
        if on_screen_bottom <= body_top || on_screen_y >= body_bottom {
            continue;
        }
        let visible_top = on_screen_y.max(body_top);
        let visible_bottom = on_screen_bottom.min(body_bottom);
        if visible_top >= visible_bottom {
            continue;
        }
        let rect = Rect {
            x: body.x,
            y: visible_top as u16,
            width: body.width,
            height: (visible_bottom - visible_top) as u16,
        };
        if rect.width == 0 || rect.height == 0 {
            continue;
        }

        let Some(state) = image_cache.get_mut(&img.path) else {
            continue;
        };
        frame.render_stateful_widget(StatefulImage::new(), rect, state);
    }
}

fn image_display_row(map: &DisplayMap, logical_line: usize) -> Option<usize> {
    map.row_for_logical(logical_line, 0)
}

/// Apply `Modifier::REVERSED` to the character range `[col_start, col_end)` of
/// `line`, splitting spans as needed. Used to highlight the currently selected
/// link in the preview pane.
fn highlight_range(line: &Line<'static>, col_start: usize, col_end: usize) -> Line<'static> {
    if col_start >= col_end {
        return line.clone();
    }
    let mut out: Vec<Span<'static>> = Vec::with_capacity(line.spans.len() + 2);
    let mut col = 0usize;
    for span in &line.spans {
        let span_chars = span.content.chars().count();
        let span_start = col;
        let span_end = col + span_chars;
        col = span_end;
        if span_chars == 0 || span_end <= col_start || span_start >= col_end {
            out.push(span.clone());
            continue;
        }
        let chars: Vec<char> = span.content.chars().collect();
        let pre_len = col_start.saturating_sub(span_start);
        let mid_end = (col_end - span_start).min(span_chars);
        if pre_len > 0 {
            let s: String = chars[..pre_len].iter().collect();
            out.push(Span::styled(s, span.style));
        }
        let mid: String = chars[pre_len..mid_end].iter().collect();
        out.push(Span::styled(
            mid,
            span.style.add_modifier(Modifier::REVERSED),
        ));
        if mid_end < span_chars {
            let s: String = chars[mid_end..].iter().collect();
            out.push(Span::styled(s, span.style));
        }
    }
    Line::from(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn preview_returns_visible_missing_image_paths() {
        let path = PathBuf::from("/tmp/missing.png");
        let lines = vec![Line::from("[image]")];
        let layout = crate::display::DisplayLayout::build(&lines, 10, false, Color::DarkGray);
        let images = vec![ImageRef {
            path: path.clone(),
            line_offset: 0,
            height: 1,
        }];

        let requests = visible_image_requests(
            Rect::new(0, 0, 10, 2),
            0,
            layout.map(),
            &images,
            &HashMap::new(),
        );

        assert_eq!(requests, vec![path]);
    }

    #[test]
    fn preview_requests_only_missing_images_intersecting_the_viewport() {
        let lines = vec![Line::from("0"), Line::from("1"), Line::from("2")];
        let layout = crate::display::DisplayLayout::build(&lines, 10, false, Color::DarkGray);
        let spanning_path = PathBuf::from("spanning.png");
        let below_path = PathBuf::from("below.png");
        let cached_path = PathBuf::from("cached.png");
        let images = vec![
            ImageRef {
                path: spanning_path.clone(),
                line_offset: 0,
                height: 2,
            },
            ImageRef {
                path: below_path,
                line_offset: 2,
                height: 1,
            },
            ImageRef {
                path: cached_path.clone(),
                line_offset: 1,
                height: 1,
            },
        ];
        let mut cache = HashMap::new();
        cache.insert(
            cached_path,
            Picker::halfblocks().new_resize_protocol(image::DynamicImage::new_rgba8(1, 1)),
        );

        let requests =
            visible_image_requests(Rect::new(0, 0, 10, 1), 1, layout.map(), &images, &cache);

        assert_eq!(requests, vec![spanning_path]);
    }

    #[test]
    fn visible_image_request_bounds_saturate_for_large_scroll_values() {
        let path = PathBuf::from("small.png");
        let lines = vec![Line::from("image")];
        let layout = crate::display::DisplayLayout::build(&lines, 10, false, Color::DarkGray);
        let images = vec![ImageRef {
            path,
            line_offset: 0,
            height: 1,
        }];

        let requests = visible_image_requests(
            Rect::new(0, 0, 10, u16::MAX),
            usize::MAX,
            layout.map(),
            &images,
            &HashMap::new(),
        );

        assert!(requests.is_empty());
    }

    #[test]
    fn does_not_request_wrapped_image_after_render_rectangle_leaves_viewport() {
        let path = PathBuf::from("wrapped-placeholder.png");
        let lines = vec![Line::from("abcdefghij"), Line::from("")];
        let layout = crate::display::DisplayLayout::build(&lines, 4, false, Color::DarkGray);
        let images = vec![ImageRef {
            path,
            line_offset: 0,
            height: 2,
        }];

        assert_eq!(layout.map().row_for_logical(1, 0), Some(3));
        let requests = visible_image_requests(
            Rect::new(0, 0, 4, 1),
            2,
            layout.map(),
            &images,
            &HashMap::new(),
        );

        assert!(requests.is_empty());
    }

    #[test]
    fn does_not_request_images_for_zero_height_body() {
        let path = PathBuf::from("zero-height.png");
        let lines = vec![Line::from("0"), Line::from("1")];
        let layout = crate::display::DisplayLayout::build(&lines, 4, false, Color::DarkGray);
        let images = vec![ImageRef {
            path,
            line_offset: 0,
            height: 2,
        }];

        let requests = visible_image_requests(
            Rect::new(0, 0, 4, 0),
            1,
            layout.map(),
            &images,
            &HashMap::new(),
        );

        assert!(requests.is_empty());
    }

    #[test]
    fn does_not_request_images_for_zero_width_body() {
        let path = PathBuf::from("zero-width.png");
        let lines = vec![Line::from("image")];
        let layout = crate::display::DisplayLayout::build(&lines, 4, false, Color::DarkGray);
        let images = vec![ImageRef {
            path,
            line_offset: 0,
            height: 1,
        }];

        let requests = visible_image_requests(
            Rect::new(0, 0, 0, 1),
            0,
            layout.map(),
            &images,
            &HashMap::new(),
        );

        assert!(requests.is_empty());
    }

    #[test]
    fn wraps_long_preview_lines_instead_of_truncating() {
        let mut terminal = Terminal::new(TestBackend::new(10, 4)).unwrap();
        let lines = vec![Line::from(Span::raw("一二三四五六"))];
        let mut image_cache = HashMap::new();

        terminal
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    PreviewParams {
                        lines: &lines,
                        images: &[],
                        links: &[],
                        selected_link: None,
                        scroll: 0,
                        title: "t",
                        copy_mode: false,
                        show_line_numbers: false,
                        line_number_color: Color::DarkGray,
                    },
                    None,
                    &mut image_cache,
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer.cell((0, 1)).unwrap().symbol(), "一");
        assert_eq!(buffer.cell((8, 1)).unwrap().symbol(), "五");
        assert_eq!(buffer.cell((0, 2)).unwrap().symbol(), "六");
    }

    #[test]
    fn image_offset_uses_wrapped_visual_row() {
        let lines = vec![Line::from("abcdefghij"), Line::from("")];
        let layout = crate::display::DisplayLayout::build(&lines, 4, false, Color::DarkGray);
        assert_eq!(image_display_row(layout.map(), 1), Some(3));
    }

    #[test]
    fn image_rows_suppress_line_number_gutters_without_kitty() {
        let mut terminal = Terminal::new(TestBackend::new(8, 6)).unwrap();
        let lines = vec![
            Line::from("ok"),
            Line::from("abcdef"),
            Line::from(""),
            Line::from("after"),
        ];
        let images = vec![ImageRef {
            path: PathBuf::from("missing.png"),
            line_offset: 1,
            height: 2,
        }];
        let mut image_cache = HashMap::new();

        terminal
            .draw(|frame| {
                render(
                    frame,
                    frame.area(),
                    PreviewParams {
                        lines: &lines,
                        images: &images,
                        links: &[],
                        selected_link: None,
                        scroll: 0,
                        title: "t",
                        copy_mode: false,
                        show_line_numbers: true,
                        line_number_color: Color::DarkGray,
                    },
                    None,
                    &mut image_cache,
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer.cell((1, 1)).unwrap().symbol(), "1");
        assert_eq!(buffer.cell((1, 2)).unwrap().symbol(), " ");
        assert_eq!(buffer.cell((1, 3)).unwrap().symbol(), " ");
        assert_eq!(buffer.cell((1, 4)).unwrap().symbol(), " ");
        assert_eq!(buffer.cell((1, 5)).unwrap().symbol(), "4");
    }
}
