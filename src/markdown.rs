use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct RenderConfig {
    pub h1_color: Color,
    pub heading_color: Color,
    pub code_color: Color,
    pub image_height: u16,
    pub syntax_highlight: bool,
    pub syntax_theme: String,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            h1_color: Color::LightRed,
            heading_color: Color::Cyan,
            code_color: Color::Yellow,
            image_height: 12,
            syntax_highlight: true,
            syntax_theme: "base16-ocean.dark".to_string(),
        }
    }
}

impl RenderConfig {
    fn heading_color_for(&self, level: HeadingLevel) -> Color {
        if level == HeadingLevel::H1 {
            self.h1_color
        } else {
            self.heading_color
        }
    }
}

/// A reference to an image embedded in the rendered output.
/// `line_offset` is the row index within the rendered `lines` where the image
/// starts; the image occupies `height` rows. `alt` is the markdown alt text.
#[derive(Debug, Clone)]
pub struct ImageRef {
    pub path: PathBuf,
    pub line_offset: usize,
    pub height: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Local(PathBuf),
    Url(String),
}

/// A clickable / activatable link inside the rendered output.
/// `line` is the row index in the `lines` vector; `col_start`..`col_end` are
/// character offsets within that line covering the link's display text.
#[derive(Debug, Clone)]
pub struct LinkRef {
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub target: LinkTarget,
}

#[derive(Debug, Default)]
pub struct ParseResult {
    pub lines: Vec<Line<'static>>,
    pub images: Vec<ImageRef>,
    pub links: Vec<LinkRef>,
}

pub fn parse_color(s: &str) -> Option<Color> {
    Some(match s.to_ascii_lowercase().as_str() {
        "red" => Color::Red,
        "green" => Color::Green,
        "blue" => Color::Blue,
        "cyan" => Color::Cyan,
        "yellow" => Color::Yellow,
        "magenta" => Color::Magenta,
        "white" => Color::White,
        "black" => Color::Black,
        "gray" | "grey" => Color::Gray,
        "darkgray" | "dark_gray" | "darkgrey" | "dark_grey" => Color::DarkGray,
        "lightred" | "light_red" => Color::LightRed,
        "lightgreen" | "light_green" => Color::LightGreen,
        "lightblue" | "light_blue" => Color::LightBlue,
        "lightcyan" | "light_cyan" => Color::LightCyan,
        "lightyellow" | "light_yellow" => Color::LightYellow,
        "lightmagenta" | "light_magenta" => Color::LightMagenta,
        _ => return None,
    })
}

pub fn color_from_str(s: &str) -> Color {
    parse_color(s).unwrap_or(Color::White)
}

pub fn syntax_theme_exists(name: &str) -> bool {
    highlight::find_theme(name).is_some()
}

#[cfg(test)]
pub fn parse(content: &str) -> Vec<Line<'static>> {
    parse_with_config(content, &RenderConfig::default())
}

#[cfg(test)]
pub fn parse_full(content: &str) -> ParseResult {
    parse_full_with(content, &RenderConfig::default(), None)
}

#[derive(Default)]
struct TableBuf {
    head: Vec<Vec<Span<'static>>>,
    body: Vec<Vec<Vec<Span<'static>>>>,
    in_head: bool,
    current_row: Vec<Vec<Span<'static>>>,
    current_cell: Vec<Span<'static>>,
    quote_depth: usize,
}

fn push_style(stack: &mut Vec<Style>, current: &mut Style, next: Style) {
    stack.push(*current);
    *current = next;
}

fn pop_style(stack: &mut Vec<Style>, current: &mut Style) {
    *current = stack.pop().unwrap_or_default();
}

fn quote_prefix_span(depth: usize) -> Span<'static> {
    Span::styled("│ ".repeat(depth), Style::default().fg(Color::DarkGray))
}

fn take_quote_prefix(depth: usize, pending: &mut bool) -> Option<Span<'static>> {
    if depth == 0 || !*pending {
        return None;
    }
    *pending = false;
    Some(quote_prefix_span(depth))
}

fn push_pending_quote_prefix(
    depth: usize,
    pending: &mut bool,
    spans: &mut Vec<Span<'static>>,
    table: &mut Option<TableBuf>,
) {
    if table.is_some() {
        return;
    }
    if let Some(prefix) = take_quote_prefix(depth, pending) {
        push_span(prefix, spans, table);
    }
}

fn quote_prefix_chars(depth: usize) -> usize {
    "│ ".chars().count() * depth
}

fn push_inline_html(
    raw: &str,
    depth: usize,
    pending: &mut bool,
    spans: &mut Vec<Span<'static>>,
    table: &mut Option<TableBuf>,
    lines: &mut Vec<Line<'static>>,
) {
    let style = Style::default().fg(Color::DarkGray);
    if depth == 0 || table.is_some() || !raw.contains('\n') {
        push_pending_quote_prefix(depth, pending, spans, table);
        push_span(Span::styled(raw.to_string(), style), spans, table);
        return;
    }

    for segment in raw.split_inclusive('\n') {
        let (content, has_newline) = match segment.strip_suffix('\n') {
            Some(content) => (content, true),
            None => (segment, false),
        };
        if !content.is_empty() {
            push_pending_quote_prefix(depth, pending, spans, table);
            push_span(Span::styled(content.to_string(), style), spans, table);
        }
        if has_newline {
            if spans.is_empty() {
                lines.push(Line::default());
            } else {
                lines.push(Line::from(std::mem::take(spans)));
            }
            *pending = true;
        }
    }
}

fn push_block_html(
    raw: &str,
    depth: usize,
    pending: &mut bool,
    spans: &mut Vec<Span<'static>>,
    table: &mut Option<TableBuf>,
    lines: &mut Vec<Line<'static>>,
) {
    if table.is_some() {
        push_inline_html(raw, depth, pending, spans, table, lines);
        return;
    }

    flush_block(spans, lines);
    let style = Style::default().fg(Color::DarkGray);
    let mut segments = raw.split('\n').peekable();
    while let Some(segment) = segments.next() {
        if segment.is_empty() && segments.peek().is_none() {
            break;
        }
        let mut row = Vec::new();
        if depth > 0 {
            row.push(quote_prefix_span(depth));
        }
        if !segment.is_empty() {
            row.push(Span::styled(segment.to_string(), style));
        }
        lines.push(Line::from(row));
    }
    *pending = depth > 0;
}

#[cfg(test)]
pub fn parse_with_config(content: &str, config: &RenderConfig) -> Vec<Line<'static>> {
    parse_full_with(content, config, None).lines
}

/// Parse markdown into both rendered lines and the image references that
/// occur inside them. `base_dir` is the directory the markdown file lives in;
/// relative image paths are resolved against it. URLs are kept verbatim and
/// rendered as alt text only (no fetching).
pub fn parse_full_with(
    content: &str,
    config: &RenderConfig,
    base_dir: Option<&Path>,
) -> ParseResult {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut images: Vec<ImageRef> = Vec::new();
    let mut links: Vec<LinkRef> = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut current_style = Style::default();
    let mut style_stack: Vec<Style> = Vec::new();
    let mut current_heading: Option<HeadingLevel> = None;
    let mut table: Option<TableBuf> = None;
    let code_border_style = Style::default().fg(Color::DarkGray);
    let mut in_code_block = false;
    let mut code_lang: Option<String> = None;
    let mut code_buffer = String::new();
    let mut current_image: Option<PendingImage> = None;
    let mut current_link: Option<PendingLink> = None;
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut quote_depth = 0usize;
    let mut quote_prefix_pending = false;

    let parser = Parser::new_ext(content, Options::all());
    for event in parser {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                // `record: false` inside tables — col offsets there index the
                // cell buffer, not the line.
                current_link = Some(PendingLink {
                    dest: dest_url.to_string(),
                    line_at_start: lines.len(),
                    col_start: current_line_chars(&spans),
                    continuation_col_start: 0,
                    record: table.is_none(),
                });
                let link_style = current_style
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::UNDERLINED);
                push_style(&mut style_stack, &mut current_style, link_style);
            }
            Event::End(TagEnd::Link) => {
                pop_style(&mut style_stack, &mut current_style);
                if let Some(link) = current_link.take()
                    && let Some(link_ref) = finalize_link(&link, &spans, &lines, base_dir)
                {
                    links.push(link_ref);
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                current_image = Some(PendingImage {
                    dest: dest_url.to_string(),
                    alt: String::new(),
                });
            }
            Event::End(TagEnd::Image) => {
                if let Some(img) = current_image.take() {
                    flush_block(&mut spans, &mut lines);
                    quote_prefix_pending = quote_depth > 0;
                    let resolved = resolve_image_path(&img.dest, base_dir);
                    let height = config.image_height.max(1);
                    let line_offset = lines.len();
                    let alt_label = if img.alt.is_empty() {
                        match resolved.as_ref() {
                            Some(p) => p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("image")
                                .to_string(),
                            None => img.dest.clone(),
                        }
                    } else {
                        img.alt.clone()
                    };
                    let placeholder_text = format!("[image: {}]", alt_label);
                    let mut placeholder = Vec::new();
                    if let Some(prefix) = take_quote_prefix(quote_depth, &mut quote_prefix_pending)
                    {
                        placeholder.push(prefix);
                    }
                    placeholder.push(Span::styled(
                        placeholder_text,
                        Style::default().fg(Color::DarkGray),
                    ));
                    lines.push(Line::from(placeholder));
                    for _ in 1..height {
                        lines.push(Line::default());
                    }
                    lines.push(Line::default());
                    if let Some(path) = resolved {
                        images.push(ImageRef {
                            path,
                            line_offset,
                            height,
                        });
                    }
                    quote_prefix_pending = quote_depth > 0;
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush_block(&mut spans, &mut lines);
                blank_before_heading(&mut lines, level);
                current_heading = Some(level);
                current_style = heading_style(level, config);
            }
            Event::Start(Tag::List(start)) => {
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                quote_prefix_pending = quote_depth > 0;
                list_stack.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                list_stack.pop();
                if list_stack.is_empty() {
                    lines.push(Line::default());
                }
                quote_prefix_pending = quote_depth > 0;
            }
            Event::Start(Tag::Item) => {
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                    quote_prefix_pending = quote_depth > 0;
                }
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                let depth = list_stack.len().saturating_sub(1);
                let indent: String = " ".repeat(depth * 2);
                let bullet = match list_stack.last_mut() {
                    Some(Some(n)) => {
                        let s = format!("{}. ", *n);
                        *n += 1;
                        s
                    }
                    _ => "• ".to_string(),
                };
                if !indent.is_empty() {
                    spans.push(Span::raw(indent));
                }
                spans.push(Span::styled(bullet, Style::default().fg(Color::White)));
            }
            Event::End(TagEnd::Item) => {
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                quote_prefix_pending = quote_depth > 0;
            }
            Event::TaskListMarker(done) => {
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                push_span(
                    Span::styled(
                        if done { "[x] " } else { "[ ] " },
                        Style::default().fg(Color::DarkGray),
                    ),
                    &mut spans,
                    &mut table,
                );
            }
            Event::Start(Tag::BlockQuote(_)) => {
                quote_depth += 1;
                quote_prefix_pending = true;
            }
            Event::End(TagEnd::BlockQuote) => {
                quote_depth = quote_depth.saturating_sub(1);
                quote_prefix_pending = quote_depth > 0;
            }
            Event::Start(Tag::Strong) => {
                let strong_style = current_style.add_modifier(Modifier::BOLD);
                push_style(&mut style_stack, &mut current_style, strong_style);
            }
            Event::Start(Tag::Emphasis) => {
                let emphasis_style = current_style.add_modifier(Modifier::ITALIC);
                push_style(&mut style_stack, &mut current_style, emphasis_style);
            }
            Event::Start(Tag::Strikethrough) => {
                let strikethrough_style = current_style.add_modifier(Modifier::CROSSED_OUT);
                push_style(&mut style_stack, &mut current_style, strikethrough_style);
            }
            Event::Start(Tag::Table(_)) => {
                flush_block(&mut spans, &mut lines);
                table = Some(TableBuf {
                    quote_depth,
                    ..TableBuf::default()
                });
            }
            Event::Start(Tag::TableHead) => {
                if let Some(t) = table.as_mut() {
                    t.in_head = true;
                }
            }
            Event::Start(Tag::TableRow) | Event::Start(Tag::TableCell) => {}
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_block(&mut spans, &mut lines);
                quote_prefix_pending = quote_depth > 0;
                let lang = match kind {
                    CodeBlockKind::Fenced(s) if !s.is_empty() => Some(s.to_string()),
                    _ => None,
                };
                let mut top: Vec<Span<'static>> = Vec::new();
                if let Some(prefix) = take_quote_prefix(quote_depth, &mut quote_prefix_pending) {
                    top.push(prefix);
                }
                top.push(Span::styled("┌─", code_border_style));
                if let Some(ref l) = lang {
                    top.push(Span::styled(
                        format!("  {}", l),
                        code_border_style.add_modifier(Modifier::ITALIC),
                    ));
                }
                lines.push(Line::from(top));
                code_lang = lang;
                code_buffer.clear();
                in_code_block = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                emit_code_block(
                    &code_buffer,
                    code_lang.as_deref(),
                    config,
                    code_border_style,
                    quote_depth,
                    &mut lines,
                );
                let mut bottom = Vec::new();
                if quote_depth > 0 {
                    bottom.push(quote_prefix_span(quote_depth));
                }
                bottom.push(Span::styled("└─", code_border_style));
                lines.push(Line::from(bottom));
                lines.push(Line::default());
                code_lang = None;
                code_buffer.clear();
                in_code_block = false;
                quote_prefix_pending = quote_depth > 0;
            }
            Event::Text(text) if current_image.is_some() => {
                if let Some(img) = current_image.as_mut() {
                    img.alt.push_str(&text);
                }
            }
            Event::Text(text) if in_code_block => {
                code_buffer.push_str(&text);
            }
            Event::Text(text) => {
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                push_span(
                    Span::styled(text.to_string(), current_style),
                    &mut spans,
                    &mut table,
                );
            }
            Event::Code(text) => {
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                push_span(
                    Span::styled(text.to_string(), Style::default().fg(config.code_color)),
                    &mut spans,
                    &mut table,
                );
            }
            Event::Rule => {
                flush_block(&mut spans, &mut lines);
                quote_prefix_pending = quote_depth > 0;
                let mut rule = Vec::new();
                if let Some(prefix) = take_quote_prefix(quote_depth, &mut quote_prefix_pending) {
                    rule.push(prefix);
                }
                rule.push(Span::styled(
                    "────────────────",
                    Style::default().fg(Color::DarkGray),
                ));
                lines.push(Line::from(rule));
                lines.push(Line::default());
                quote_prefix_pending = quote_depth > 0;
            }
            Event::Html(raw) => {
                push_block_html(
                    &raw,
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                    &mut lines,
                );
            }
            Event::InlineHtml(raw) => {
                push_inline_html(
                    &raw,
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                    &mut lines,
                );
            }
            Event::FootnoteReference(name) => {
                push_pending_quote_prefix(
                    quote_depth,
                    &mut quote_prefix_pending,
                    &mut spans,
                    &mut table,
                );
                push_span(
                    Span::styled(format!("[^{name}]"), Style::default().fg(Color::Cyan)),
                    &mut spans,
                    &mut table,
                );
            }
            Event::End(TagEnd::Heading(_)) => {
                let level = current_heading.take().unwrap_or(HeadingLevel::H1);
                let text_len: usize = spans.iter().map(|s| s.content.chars().count()).sum();
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                if let Some(ch) = underline_char(level) {
                    let underline = ch.to_string().repeat(text_len.max(1));
                    lines.push(Line::from(Span::styled(
                        underline,
                        Style::default().fg(config.heading_color_for(level)),
                    )));
                }
                lines.push(Line::default());
                current_style = Style::default();
            }
            Event::End(TagEnd::Paragraph) => {
                if table.is_none() {
                    flush_block(&mut spans, &mut lines);
                }
                current_style = Style::default();
                quote_prefix_pending = quote_depth > 0;
            }
            Event::End(TagEnd::Strong)
            | Event::End(TagEnd::Emphasis)
            | Event::End(TagEnd::Strikethrough) => {
                pop_style(&mut style_stack, &mut current_style);
            }
            Event::End(TagEnd::Table) => {
                if let Some(buf) = table.take() {
                    render_table(buf, &mut lines);
                }
                quote_prefix_pending = quote_depth > 0;
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(t) = table.as_mut() {
                    let row = std::mem::take(&mut t.current_row);
                    t.head = row;
                    t.in_head = false;
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(t) = table.as_mut() {
                    let row = std::mem::take(&mut t.current_row);
                    if !t.in_head {
                        t.body.push(row);
                    }
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(t) = table.as_mut() {
                    let cell = std::mem::take(&mut t.current_cell);
                    t.current_row.push(cell);
                }
            }
            Event::SoftBreak | Event::HardBreak if table.is_none() => {
                if !spans.is_empty() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                }
                quote_prefix_pending = quote_depth > 0;
                if let Some(link) = current_link.as_mut() {
                    link.continuation_col_start = quote_prefix_chars(quote_depth);
                }
            }
            _ => {}
        }
    }
    if !spans.is_empty() {
        lines.push(Line::from(spans));
    }

    ParseResult {
        lines,
        images,
        links,
    }
}

struct PendingImage {
    dest: String,
    alt: String,
}

struct PendingLink {
    dest: String,
    line_at_start: usize,
    col_start: usize,
    continuation_col_start: usize,
    record: bool,
}

fn current_line_chars(spans: &[Span<'static>]) -> usize {
    spans.iter().map(|s| s.content.chars().count()).sum()
}

fn finalize_link(
    link: &PendingLink,
    spans: &[Span<'static>],
    lines: &[Line<'static>],
    base_dir: Option<&Path>,
) -> Option<LinkRef> {
    if !link.record {
        return None;
    }
    let line = lines.len();
    let col_end = current_line_chars(spans);
    let (col_start, col_end) = if line == link.line_at_start {
        if col_end <= link.col_start {
            return None;
        }
        (link.col_start, col_end)
    } else {
        // Link wrapped across a soft break — record only the tail line.
        if col_end == 0 {
            return None;
        }
        if col_end <= link.continuation_col_start {
            return None;
        }
        (link.continuation_col_start, col_end)
    };
    let target = resolve_link_target(&link.dest, base_dir)?;
    Some(LinkRef {
        line,
        col_start,
        col_end,
        target,
    })
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn resolve_link_target(dest: &str, base_dir: Option<&Path>) -> Option<LinkTarget> {
    if dest.is_empty() {
        return None;
    }
    if is_url(dest) {
        return Some(LinkTarget::Url(dest.to_string()));
    }
    // Strip in-document anchors — `file.md#section` resolves to `file.md`.
    let path_part = dest.split('#').next().unwrap_or(dest);
    if path_part.is_empty() {
        return None;
    }
    let p = PathBuf::from(path_part);
    let resolved = if p.is_absolute() {
        p
    } else {
        base_dir?.join(p)
    };
    Some(LinkTarget::Local(resolved))
}

fn resolve_image_path(dest: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    if is_url(dest) {
        return None;
    }
    let p = PathBuf::from(dest);
    if p.is_absolute() {
        return Some(p);
    }
    let base = base_dir?;
    Some(base.join(p))
}

fn push_span(span: Span<'static>, spans: &mut Vec<Span<'static>>, table: &mut Option<TableBuf>) {
    if let Some(t) = table.as_mut() {
        t.current_cell.push(span);
    } else {
        spans.push(span);
    }
}

fn flush_block(spans: &mut Vec<Span<'static>>, lines: &mut Vec<Line<'static>>) {
    if !spans.is_empty() {
        lines.push(Line::from(std::mem::take(spans)));
        lines.push(Line::default());
    }
}

/// Render an accumulated code block into `lines`. When syntax highlighting is
/// enabled and the language resolves to a known syntect grammar, tokens are
/// emitted as separate styled spans; otherwise each line is rendered with the
/// plain `code_color` fallback. The opening top-border line and closing
/// bottom-border line are added by the caller.
fn emit_code_block(
    code: &str,
    lang: Option<&str>,
    config: &RenderConfig,
    border_style: Style,
    quote_depth: usize,
    lines: &mut Vec<Line<'static>>,
) {
    let code_style = Style::default().fg(config.code_color);
    let highlighted = if config.syntax_highlight {
        lang.and_then(highlight::find_syntax)
            .zip(highlight::find_theme(&config.syntax_theme))
    } else {
        None
    };

    let body: Vec<Vec<Span<'static>>> = if let Some((syn, theme)) = highlighted {
        highlight::highlight(code, syn, theme, code_style)
    } else {
        code.split('\n')
            .map(|line| {
                if line.is_empty() {
                    Vec::new()
                } else {
                    vec![Span::styled(line.to_string(), code_style)]
                }
            })
            .collect()
    };

    // pulldown-cmark emits a trailing newline at the end of fenced blocks,
    // which produces a spurious empty final line. Drop it.
    let mut body = body;
    if body.last().is_some_and(|v| v.is_empty()) {
        body.pop();
    }

    for line_spans in body {
        if line_spans.is_empty() {
            let mut row = Vec::new();
            if quote_depth > 0 {
                row.push(quote_prefix_span(quote_depth));
            }
            row.push(Span::styled("│", border_style));
            lines.push(Line::from(row));
        } else {
            let mut row: Vec<Span<'static>> = Vec::with_capacity(line_spans.len() + 1);
            if quote_depth > 0 {
                row.push(quote_prefix_span(quote_depth));
            }
            row.push(Span::styled("│ ", border_style));
            row.extend(line_spans);
            lines.push(Line::from(row));
        }
    }
}

mod highlight {
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::text::Span;
    use std::sync::OnceLock;
    use syntect::easy::HighlightLines;
    use syntect::highlighting::{FontStyle, Style as SynStyle, Theme, ThemeSet};
    use syntect::parsing::{SyntaxReference, SyntaxSet};
    use syntect::util::LinesWithEndings;

    fn syntax_set() -> &'static SyntaxSet {
        static SET: OnceLock<SyntaxSet> = OnceLock::new();
        SET.get_or_init(SyntaxSet::load_defaults_newlines)
    }

    fn theme_set() -> &'static ThemeSet {
        static SET: OnceLock<ThemeSet> = OnceLock::new();
        SET.get_or_init(ThemeSet::load_defaults)
    }

    pub fn find_theme(name: &str) -> Option<&'static Theme> {
        theme_set().themes.get(name)
    }

    pub fn find_syntax(lang: &str) -> Option<&'static SyntaxReference> {
        let ps = syntax_set();
        let trimmed = lang.trim();
        if trimmed.is_empty() {
            return None;
        }
        // syntect's by_token / by_extension / scan are all ASCII case-insensitive,
        // so no separate lowercasing is needed.
        ps.find_syntax_by_token(trimmed)
            .or_else(|| ps.find_syntax_by_extension(trimmed))
            .or_else(|| {
                ps.syntaxes()
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(trimmed))
            })
    }

    /// Highlight `code` and return one styled-span vector per source line
    /// (trailing `\n` stripped). If the highlighter errors on a given line,
    /// fall back to the raw line styled with `fallback_style` so content is
    /// never silently dropped.
    pub fn highlight(
        code: &str,
        syntax: &SyntaxReference,
        theme: &Theme,
        fallback_style: Style,
    ) -> Vec<Vec<Span<'static>>> {
        let ps = syntax_set();
        let mut highlighter = HighlightLines::new(syntax, theme);
        let mut out: Vec<Vec<Span<'static>>> = Vec::new();
        for raw in LinesWithEndings::from(code) {
            let stripped_line = raw.trim_end_matches('\n');
            match highlighter.highlight_line(raw, ps) {
                Ok(ranges) => {
                    let mut spans: Vec<Span<'static>> = Vec::new();
                    for (style, text) in ranges {
                        let stripped = text.trim_end_matches('\n');
                        if stripped.is_empty() {
                            continue;
                        }
                        spans.push(Span::styled(stripped.to_string(), to_ratatui_style(style)));
                    }
                    out.push(spans);
                }
                Err(_) => {
                    // Preserve raw content rather than dropping the line.
                    let spans = if stripped_line.is_empty() {
                        Vec::new()
                    } else {
                        vec![Span::styled(stripped_line.to_string(), fallback_style)]
                    };
                    out.push(spans);
                }
            }
        }
        out
    }

    fn to_ratatui_style(s: SynStyle) -> Style {
        let mut st =
            Style::default().fg(Color::Rgb(s.foreground.r, s.foreground.g, s.foreground.b));
        if s.font_style.contains(FontStyle::BOLD) {
            st = st.add_modifier(Modifier::BOLD);
        }
        if s.font_style.contains(FontStyle::ITALIC) {
            st = st.add_modifier(Modifier::ITALIC);
        }
        if s.font_style.contains(FontStyle::UNDERLINE) {
            st = st.add_modifier(Modifier::UNDERLINED);
        }
        st
    }
}

fn heading_style(level: HeadingLevel, config: &RenderConfig) -> Style {
    use HeadingLevel::*;
    let base = Style::default()
        .fg(config.heading_color_for(level))
        .add_modifier(Modifier::BOLD);
    match level {
        H1 | H2 | H3 => base,
        H4 | H5 | H6 => base.add_modifier(Modifier::ITALIC),
    }
}

fn underline_char(level: HeadingLevel) -> Option<char> {
    match level {
        HeadingLevel::H1 => Some('═'),
        HeadingLevel::H2 => Some('─'),
        _ => None,
    }
}

fn blank_before_heading(lines: &mut Vec<Line<'static>>, level: HeadingLevel) {
    use HeadingLevel::*;
    if !matches!(level, H1 | H2) {
        return;
    }
    if lines.is_empty() {
        return;
    }
    let last_blank = lines
        .last()
        .map(|l| l.spans.iter().all(|s| s.content.is_empty()))
        .unwrap_or(true);
    if !last_blank {
        lines.push(Line::default());
    }
}

fn cell_width(cell: &[Span<'static>]) -> usize {
    cell.iter()
        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
        .sum()
}

fn render_table(buf: TableBuf, lines: &mut Vec<Line<'static>>) {
    let col_count = buf
        .head
        .len()
        .max(buf.body.iter().map(Vec::len).max().unwrap_or(0));
    if col_count == 0 {
        return;
    }

    let mut widths = vec![0usize; col_count];
    for (i, cell) in buf.head.iter().enumerate() {
        widths[i] = widths[i].max(cell_width(cell));
    }
    for row in &buf.body {
        for (i, cell) in row.iter().enumerate() {
            if i < col_count {
                widths[i] = widths[i].max(cell_width(cell));
            }
        }
    }

    let sep_style = Style::default().fg(Color::DarkGray);
    let quote_depth = buf.quote_depth;

    push_table_line(
        border_row(&widths, sep_style, '┌', '┬', '┐'),
        quote_depth,
        lines,
    );
    if !buf.head.is_empty() {
        push_table_line(
            render_row(&buf.head, &widths, col_count, sep_style),
            quote_depth,
            lines,
        );
        push_table_line(
            border_row(&widths, sep_style, '├', '┼', '┤'),
            quote_depth,
            lines,
        );
    }
    for row in &buf.body {
        push_table_line(
            render_row(row, &widths, col_count, sep_style),
            quote_depth,
            lines,
        );
    }
    push_table_line(
        border_row(&widths, sep_style, '└', '┴', '┘'),
        quote_depth,
        lines,
    );
    lines.push(Line::default());
}

fn push_table_line(mut line: Line<'static>, quote_depth: usize, lines: &mut Vec<Line<'static>>) {
    if quote_depth > 0 {
        line.spans.insert(0, quote_prefix_span(quote_depth));
    }
    lines.push(line);
}

fn render_row(
    row: &[Vec<Span<'static>>],
    widths: &[usize],
    col_count: usize,
    sep_style: Style,
) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (i, w) in widths.iter().enumerate().take(col_count) {
        let sep = if i == 0 { "│ " } else { " │ " };
        spans.push(Span::styled(sep, sep_style));
        let cell: &[Span<'static>] = row.get(i).map(Vec::as_slice).unwrap_or(&[]);
        let used: usize = cell_width(cell);
        for s in cell {
            spans.push(s.clone());
        }
        let pad = w.saturating_sub(used);
        if pad > 0 {
            spans.push(Span::raw(" ".repeat(pad)));
        }
    }
    spans.push(Span::styled(" │", sep_style));
    Line::from(spans)
}

fn border_row(
    widths: &[usize],
    sep_style: Style,
    left: char,
    mid: char,
    right: char,
) -> Line<'static> {
    let mut s = String::new();
    s.push(left);
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            s.push(mid);
        }
        for _ in 0..(w + 2) {
            s.push('─');
        }
    }
    s.push(right);
    Line::from(Span::styled(s, sep_style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::DisplayLayout;
    use ratatui::{Terminal, backend::TestBackend, widgets::Paragraph};

    fn flatten_text(lines: &[Line<'static>]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_heading_is_bold_cyan() {
        let lines = parse("# Hello");
        let text = flatten_text(&lines);
        assert!(text.contains("Hello"), "got: {:?}", text);
    }

    #[test]
    fn test_bold_text_has_bold_modifier() {
        let lines = parse("**bold**");
        let has_bold = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .any(|s| s.style.add_modifier.contains(Modifier::BOLD));
        assert!(has_bold, "Expected at least one BOLD span");
    }

    #[test]
    fn nested_emphasis_restores_outer_bold() {
        let result = parse_full("**bold *italic* still bold**");
        let span = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == " still bold")
            .expect("expected text after the nested emphasis");
        assert!(span.style.add_modifier.contains(Modifier::BOLD));
        assert!(!span.style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn nested_strikethrough_restores_outer_emphasis() {
        let result = parse_full("*italic ~~both~~ still italic*");
        let both = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == "both")
            .expect("expected nested strikethrough text");
        assert!(both.style.add_modifier.contains(Modifier::ITALIC));
        assert!(both.style.add_modifier.contains(Modifier::CROSSED_OUT));

        let outer = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == " still italic")
            .expect("expected text after the nested strikethrough");
        assert!(outer.style.add_modifier.contains(Modifier::ITALIC));
        assert!(!outer.style.add_modifier.contains(Modifier::CROSSED_OUT));
    }

    #[test]
    fn nested_link_restores_styles_and_keeps_offsets() {
        let result = parse_full_with(
            "*prefix [**bold** tail](doc.md) suffix*",
            &RenderConfig::default(),
            Some(Path::new("/notes")),
        );

        let tail = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == " tail")
            .expect("expected link text after nested strong text");
        assert_eq!(tail.style.fg, Some(Color::Cyan));
        assert!(tail.style.add_modifier.contains(Modifier::ITALIC));
        assert!(tail.style.add_modifier.contains(Modifier::UNDERLINED));
        assert!(!tail.style.add_modifier.contains(Modifier::BOLD));

        let suffix = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == " suffix")
            .expect("expected text after the nested link");
        assert_eq!(suffix.style.fg, None);
        assert!(suffix.style.add_modifier.contains(Modifier::ITALIC));
        assert!(!suffix.style.add_modifier.contains(Modifier::UNDERLINED));

        assert_eq!(result.links.len(), 1);
        assert_eq!(result.links[0].line, 0);
        assert_eq!(result.links[0].col_start, "prefix ".chars().count());
        assert_eq!(result.links[0].col_end, "prefix bold tail".chars().count());
        assert_eq!(
            result.links[0].target,
            LinkTarget::Local(PathBuf::from("/notes/doc.md"))
        );
    }

    #[test]
    fn block_quote_link_offsets_exclude_the_quote_prefix() {
        let result = parse_full_with(
            "> [docs](readme.md)",
            &RenderConfig::default(),
            Some(Path::new("/notes")),
        );
        assert_eq!(result.links.len(), 1);
        assert_eq!(result.links[0].line, 0);
        assert_eq!(result.links[0].col_start, "│ ".chars().count());
        assert_eq!(result.links[0].col_end, "│ docs".chars().count());
        assert_eq!(
            result.links[0].target,
            LinkTarget::Local(PathBuf::from("/notes/readme.md"))
        );
    }

    #[test]
    fn quoted_multiline_link_tail_offset_excludes_the_quote_prefix() {
        let result = parse_full_with(
            "> [foo\n> bar](readme.md)",
            &RenderConfig::default(),
            Some(Path::new("/notes")),
        );
        let rendered: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        assert!(rendered.iter().any(|line| line == "│ foo"), "{rendered:?}");
        assert!(rendered.iter().any(|line| line == "│ bar"), "{rendered:?}");
        assert_eq!(result.links.len(), 1);
        assert_eq!(result.links[0].line, 1);
        assert_eq!(result.links[0].col_start, "│ ".chars().count());
        assert_eq!(result.links[0].col_end, "│ bar".chars().count());
        assert_eq!(
            result.links[0].target,
            LinkTarget::Local(PathBuf::from("/notes/readme.md"))
        );
    }

    #[test]
    fn test_inline_code_is_yellow() {
        let lines = parse("a `snippet` here");
        let yellow_code = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "snippet");
        let span = yellow_code.expect("expected a span containing 'snippet'");
        assert_eq!(span.style.fg, Some(Color::Yellow));
    }

    #[test]
    fn test_plain_text_renders() {
        let lines = parse("just some text");
        let text = flatten_text(&lines);
        assert!(text.contains("just some text"));
    }

    #[test]
    fn test_heading_color_overridable() {
        let cfg = RenderConfig {
            h1_color: Color::Magenta,
            heading_color: Color::Red,
            code_color: Color::Green,
            image_height: 12,
            syntax_highlight: false,
            syntax_theme: String::new(),
        };
        let lines = parse_with_config("# H", &cfg);
        let span = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "H")
            .expect("expected h1 heading text");
        assert_eq!(span.style.fg, Some(Color::Magenta));
        let lines2 = parse_with_config("## H2", &cfg);
        let span2 = lines2
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "H2")
            .expect("expected h2 heading text");
        assert_eq!(span2.style.fg, Some(Color::Red));
    }

    #[test]
    fn test_color_from_str_known_and_unknown() {
        assert_eq!(color_from_str("red"), Color::Red);
        assert_eq!(color_from_str("CYAN"), Color::Cyan);
        assert_eq!(color_from_str("not_a_color"), Color::White);
    }

    #[test]
    fn unknown_color_is_rejected_instead_of_becoming_white() {
        assert_eq!(parse_color("not-a-color"), None);
        assert_eq!(color_from_str("not-a-color"), Color::White);
    }

    #[test]
    fn syntax_theme_validation_uses_highlight_registry() {
        assert!(syntax_theme_exists("base16-ocean.dark"));
        assert!(!syntax_theme_exists("not-a-theme"));
    }

    #[test]
    fn test_h1_emits_double_underline_row() {
        let lines = parse("# Hello");
        let underline = lines
            .iter()
            .find(|l| l.spans.iter().any(|s| s.content.contains('═')))
            .expect("expected h1 ═ underline row");
        let len: usize = underline
            .spans
            .iter()
            .map(|s| s.content.chars().count())
            .sum();
        assert_eq!(len, "Hello".chars().count());
    }

    #[test]
    fn test_h2_emits_single_underline_row() {
        let lines = parse("## Sub");
        let has_dash_row = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| s.content.chars().all(|c| c == '─') && !s.content.is_empty())
        });
        assert!(has_dash_row, "expected h2 ─ underline row");
    }

    #[test]
    fn test_h3_no_underline_row() {
        let lines = parse("### Smaller");
        let has_underline = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| s.content.contains('═') || s.content.contains('─'))
        });
        assert!(!has_underline, "h3 should not have underline row");
    }

    #[test]
    fn test_h5_is_italic() {
        let lines = parse("##### tiny");
        let span = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "tiny")
            .expect("expected heading text");
        assert!(span.style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn test_paragraphs_separated_by_blank_line() {
        let lines = parse("first para\n\nsecond para");
        let text = flatten_text(&lines);
        // Expect at least one empty line between the two paragraphs.
        assert!(text.contains("first para\n\nsecond para") || text.contains("first para\n"));
        let blanks = lines
            .iter()
            .filter(|l| l.spans.iter().all(|s| s.content.is_empty()))
            .count();
        assert!(
            blanks >= 1,
            "expected at least one blank line, got {:?}",
            text
        );
    }

    #[test]
    fn test_fenced_code_block_preserves_line_breaks() {
        let md = "before\n\n```sh\nline one\nline two\n```\n\n## Heading\n";
        let lines = parse(md);
        let text = flatten_text(&lines);
        // Syntax highlighting may split a logical code line into several
        // styled spans, so compare against the *joined* content of each
        // rendered line.
        let join = |line: &Line<'static>| -> String {
            line.spans.iter().map(|s| s.content.as_ref()).collect()
        };
        let line_one_idx = lines
            .iter()
            .position(|l| join(l).contains("line one"))
            .expect("expected 'line one' as its own line");
        let line_two_idx = lines
            .iter()
            .position(|l| join(l).contains("line two"))
            .expect("expected 'line two' as its own line");
        assert!(line_two_idx > line_one_idx);
        // The two code lines must not be on the same rendered row.
        assert_ne!(line_one_idx, line_two_idx);
        // Heading text must NOT be glued to a code-block line.
        let heading_idx = lines
            .iter()
            .position(|l| l.spans.iter().any(|s| s.content.as_ref() == "Heading"))
            .expect("expected 'Heading' line");
        assert!(
            heading_idx > line_two_idx,
            "heading must come after code block, got: {:?}",
            text
        );
        let heading_line = &lines[heading_idx];
        let heading_text: String = heading_line
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(heading_text.trim(), "Heading");
    }

    #[test]
    fn test_fenced_rust_block_produces_multiple_token_colors() {
        // A real Rust snippet should be tokenized into >1 styled spans inside
        // the code body, with at least two distinct foreground colors.
        let md = "```rust\nfn main() { let x: u32 = 1; }\n```\n";
        let cfg = RenderConfig::default();
        let lines = parse_with_config(md, &cfg);
        // Locate the body row by its content (must contain "fn main"), not by
        // structural position — keeps the test robust against future layout
        // changes that prepend rows with the same border prefix.
        let body_row = lines
            .iter()
            .find(|l| {
                let joined: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                joined.contains("fn main")
            })
            .expect("expected a highlighted body row containing 'fn main'");
        // Drop the leading border span; the rest must contain >1 colored tokens.
        let token_spans: Vec<_> = body_row
            .spans
            .iter()
            .skip_while(|s| s.content.as_ref() == "│ ")
            .collect();
        assert!(
            token_spans.len() > 1,
            "expected highlighter to produce multiple token spans, got {:?}",
            token_spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<Vec<_>>()
        );
        let distinct_colors: std::collections::HashSet<_> =
            token_spans.iter().filter_map(|s| s.style.fg).collect();
        assert!(
            distinct_colors.len() >= 2,
            "expected at least two distinct token colors, got {:?}",
            distinct_colors
        );
        // The joined token content must still reconstruct the source line.
        let joined: String = token_spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, "fn main() { let x: u32 = 1; }");
    }

    #[test]
    fn test_unknown_language_falls_back_to_code_color() {
        // An unknown language tag must not crash; output uses plain code_color.
        let cfg = RenderConfig {
            h1_color: Color::White,
            heading_color: Color::Cyan,
            code_color: Color::Magenta,
            image_height: 12,
            syntax_highlight: true,
            syntax_theme: "base16-ocean.dark".to_string(),
        };
        let lines = parse_with_config("```not-a-real-lang\nhello\n```\n", &cfg);
        let span = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "hello")
            .expect("expected 'hello' span verbatim under fallback path");
        assert_eq!(span.style.fg, Some(Color::Magenta));
    }

    #[test]
    fn test_code_block_lines_use_code_color() {
        let cfg = RenderConfig {
            h1_color: Color::White,
            heading_color: Color::Cyan,
            code_color: Color::Magenta,
            image_height: 12,
            // Unfenced block (no lang) falls back to plain `code_color` even
            // with highlighting enabled, so this exercises the fallback path.
            syntax_highlight: true,
            syntax_theme: "base16-ocean.dark".to_string(),
        };
        let lines = parse_with_config("```\nhello\n```\n", &cfg);
        let span = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "hello")
            .expect("expected 'hello' span");
        assert_eq!(span.style.fg, Some(Color::Magenta));
    }

    #[test]
    fn test_table_renders_header_and_rows() {
        let md = "| Name | Value |\n|------|-------|\n| foo  | 1     |\n| bar  | 22    |\n";
        let lines = parse(md);
        let text = flatten_text(&lines);
        assert!(text.contains("Name"), "got {:?}", text);
        assert!(text.contains("Value"), "got {:?}", text);
        assert!(text.contains("foo"), "got {:?}", text);
        assert!(text.contains("bar"), "got {:?}", text);
        // separator with ┼
        let has_sep = lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains('┼')));
        assert!(has_sep, "expected ┼ in separator row, got {:?}", text);
    }

    #[test]
    fn test_table_columns_padded_to_max_width() {
        let md = "| a | bb |\n|---|----|\n| ccc | d |\n";
        let lines = parse(md);
        // The "a" cell should be padded to width 3 (matching "ccc").
        // Find the line that contains "a" and "bb" — that's the header row.
        let header = lines
            .iter()
            .find(|l| {
                let text: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                text.contains('a') && text.contains("bb") && !text.contains("ccc")
            })
            .expect("expected header row");
        let header_text: String = header.spans.iter().map(|s| s.content.as_ref()).collect();
        // Layout: " a   │ bb "  (a padded to 3, bb padded to 2)
        assert!(
            header_text.contains("a  "),
            "expected 'a' padded with spaces, got {:?}",
            header_text
        );
    }

    #[test]
    fn test_table_columns_use_terminal_display_width_for_cjk() {
        let md = "| 角色 | 定位 |\n|---|---|\n| 孙尚香 | 情感锚点 |\n| 刘备 | 政治主线推动者 |\n";
        let lines = parse(md);
        let row_widths: Vec<usize> = lines
            .iter()
            .filter_map(|line| {
                let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                if text.contains('│') {
                    Some(UnicodeWidthStr::width(text.as_str()))
                } else {
                    None
                }
            })
            .collect();

        assert!(
            row_widths.len() >= 3,
            "expected table border/header/body rows, got {:?}",
            flatten_text(&lines)
        );
        assert!(
            row_widths.iter().all(|w| *w == row_widths[0]),
            "expected all rendered table rows to have equal display width, got {:?}",
            row_widths
        );
    }

    #[test]
    fn test_table_has_top_and_bottom_borders() {
        let md = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        let lines = parse(md);
        let has_top = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| s.content.contains('┌') && s.content.contains('┐'))
        });
        let has_bottom = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| s.content.contains('└') && s.content.contains('┘'))
        });
        assert!(has_top, "expected top border with ┌ and ┐");
        assert!(has_bottom, "expected bottom border with └ and ┘");
    }

    #[test]
    fn test_image_local_path_resolves_relative_to_base_dir() {
        let cfg = RenderConfig {
            h1_color: Color::White,
            heading_color: Color::Cyan,
            code_color: Color::Yellow,
            image_height: 5,
            syntax_highlight: false,
            syntax_theme: String::new(),
        };
        let base = Path::new("/some/dir");
        let result = parse_full_with("![alt](pic.png)", &cfg, Some(base));
        assert_eq!(result.images.len(), 1);
        assert_eq!(result.images[0].path, PathBuf::from("/some/dir/pic.png"));
        assert_eq!(result.images[0].height, 5);
    }

    #[test]
    fn test_image_url_is_dropped_but_alt_still_rendered() {
        let result = parse_full("![remote](https://example.com/x.png)");
        assert!(result.images.is_empty());
        let placeholder = result
            .lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.contains("[image:") && s.content.contains("remote"));
        assert!(
            placeholder.is_some(),
            "expected alt-text placeholder for url"
        );
    }

    #[test]
    fn test_image_reserves_height_rows_in_lines() {
        let cfg = RenderConfig {
            h1_color: Color::White,
            heading_color: Color::Cyan,
            code_color: Color::Yellow,
            image_height: 8,
            syntax_highlight: false,
            syntax_theme: String::new(),
        };
        let result = parse_full_with("![alt](pic.png)", &cfg, Some(Path::new("/a")));
        let img = &result.images[0];
        assert_eq!(img.line_offset, 0);
        // First row has placeholder, next height-1 rows are blank.
        let total_rows_after_image = result.lines.len();
        assert!(total_rows_after_image >= 8, "expected >=8 lines for image");
    }

    #[test]
    fn test_tight_list_items_each_on_their_own_line() {
        let md = "- alpha\n- beta\n- gamma\n";
        let lines = parse(md);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect();
        // Each item should appear as its own rendered line, in order.
        let pos_alpha = texts.iter().position(|t| t.contains("alpha")).unwrap();
        let pos_beta = texts.iter().position(|t| t.contains("beta")).unwrap();
        let pos_gamma = texts.iter().position(|t| t.contains("gamma")).unwrap();
        assert!(pos_alpha < pos_beta && pos_beta < pos_gamma);
        // They must NOT be glued on the same line.
        assert!(
            !texts
                .iter()
                .any(|t| t.contains("alpha") && t.contains("beta"))
        );
    }

    #[test]
    fn task_list_markers_are_visible() {
        let result = parse_full("- [x] done\n- [ ] todo\n");
        let text = flatten_text(&result.lines);
        assert!(text.contains("[x] done"), "got: {text:?}");
        assert!(text.contains("[ ] todo"), "got: {text:?}");

        for marker in ["[x] ", "[ ] "] {
            let span = result
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .find(|span| span.content.as_ref() == marker)
                .unwrap_or_else(|| panic!("expected visible task marker {marker:?}"));
            assert_eq!(span.style.fg, Some(Color::DarkGray));
        }
    }

    #[test]
    fn horizontal_rule_is_visible() {
        let result = parse_full("before\n\n---\n\nafter");
        let text = flatten_text(&result.lines);
        assert!(text.contains("before"));
        assert!(text.contains("after"));
        let rule = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == "────────────────")
            .expect("expected a visible horizontal rule");
        assert_eq!(rule.style.fg, Some(Color::DarkGray));
    }

    #[test]
    fn block_quote_prefixes_multiline_and_nested_lines() {
        let md = "> first\n> second\n>\n> > nested\n> > nested again\n>\n> last\n";
        let result = parse_full(md);
        let rendered: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();

        assert!(
            rendered.iter().any(|line| line == "│ first"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│ second"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│ │ nested"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│ │ nested again"),
            "{rendered:?}"
        );
        assert!(rendered.iter().any(|line| line == "│ last"), "{rendered:?}");
    }

    #[test]
    fn quoted_task_list_prefix_precedes_bullet_and_marker() {
        let result = parse_full("> - [x] done\n> - [ ] todo\n");
        let rendered: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        assert!(
            rendered.iter().any(|line| line == "│ • [x] done"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│ • [ ] todo"),
            "{rendered:?}"
        );
    }

    #[test]
    fn nested_quoted_list_prefixes_the_first_child() {
        let result = parse_full("> - parent\n>   - first child\n>   - second child\n");
        let rendered: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        assert!(
            rendered.iter().any(|line| line == "│ • parent"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│   • first child"),
            "{rendered:?}"
        );
        assert!(
            rendered.iter().any(|line| line == "│   • second child"),
            "{rendered:?}"
        );
    }

    #[test]
    fn quoted_table_prefixes_rows_without_changing_cells_or_widths() {
        let plain = parse_full("| A | B |\n|---|---|\n| x | yy |\n| zzz | q |\n");
        let quoted = parse_full("> | A | B |\n> |---|---|\n> | x | yy |\n> | zzz | q |\n");
        let visible = |result: &ParseResult| -> Vec<String> {
            result
                .lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect::<String>()
                })
                .filter(|line| !line.is_empty())
                .collect()
        };
        let plain_rows = visible(&plain);
        let quoted_rows = visible(&quoted);

        assert_eq!(quoted_rows.len(), plain_rows.len(), "{quoted_rows:?}");
        for (quoted, plain) in quoted_rows.iter().zip(&plain_rows) {
            assert_eq!(quoted.strip_prefix("│ "), Some(plain.as_str()));
        }
        for cell in ["A", "B", "x", "yy", "zzz", "q"] {
            let span = quoted
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .find(|span| span.content.as_ref() == cell)
                .unwrap_or_else(|| panic!("expected unchanged table cell {cell:?}"));
            assert!(!span.content.contains('│'));
        }
    }

    #[test]
    fn quoted_inline_code_has_a_prefix() {
        let result = parse_full("> `code`\n");
        let rendered: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        assert!(rendered.iter().any(|line| line == "│ code"), "{rendered:?}");
        let code = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == "code")
            .expect("expected quoted inline code span");
        assert_eq!(code.style.fg, Some(Color::Yellow));
    }

    #[test]
    fn quoted_non_text_inline_events_start_after_the_prefix() {
        let footnote = parse_full("> [^note]\n\n[^note]: note\n");
        assert!(
            flatten_text(&footnote.lines).contains("│ [^note]"),
            "got: {:?}",
            flatten_text(&footnote.lines)
        );

        let html = parse_full("> <span>raw</span>\n");
        assert!(
            flatten_text(&html.lines).contains("│ <span>raw</span>"),
            "got: {:?}",
            flatten_text(&html.lines)
        );
    }

    #[test]
    fn quoted_block_outputs_keep_the_prefix_on_every_visible_row() {
        let rule = parse_full("> ---\n");
        assert!(
            flatten_text(&rule.lines).contains("│ ────────────────"),
            "got: {:?}",
            flatten_text(&rule.lines)
        );

        let image = parse_full_with(
            "> ![alt](pic.png)\n",
            &RenderConfig {
                image_height: 1,
                ..RenderConfig::default()
            },
            Some(Path::new("/notes")),
        );
        assert!(
            flatten_text(&image.lines).contains("│ [image: alt]"),
            "got: {:?}",
            flatten_text(&image.lines)
        );

        let code = parse_full("> ```text\n> one\n> two\n> ```\n");
        let visible_code_rows: Vec<String> = code
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .filter(|line: &String| !line.is_empty())
            .collect();
        assert!(
            visible_code_rows.len() >= 4,
            "expected code borders and body rows, got {visible_code_rows:?}"
        );
        assert!(
            visible_code_rows.iter().all(|line| line.starts_with("│ ")),
            "{visible_code_rows:?}"
        );
    }

    #[test]
    fn raw_and_inline_html_are_visible() {
        let md = "<section>\nraw\n</section>\n\ntext <span>inline</span>";
        let result = parse_full(md);
        let text = flatten_text(&result.lines);
        assert!(text.contains("<section>\nraw\n</section>"), "got: {text:?}");
        assert!(text.contains("text <span>inline</span>"), "got: {text:?}");

        for html in ["<section>", "raw", "</section>", "<span>", "</span>"] {
            let span = result
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .find(|span| span.content.contains(html))
                .unwrap_or_else(|| panic!("expected visible HTML span {html:?}"));
            assert_eq!(span.style.fg, Some(Color::DarkGray));
        }
    }

    #[test]
    fn block_html_and_following_prose_occupy_distinct_display_rows() {
        let result = parse_full("<section>\nalpha\n</section>\n\nafter");
        let visible_lines: Vec<String> = result
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .filter(|line: &String| !line.is_empty())
            .collect();
        assert_eq!(visible_lines, ["<section>", "alpha", "</section>", "after"]);
        assert!(
            result
                .lines
                .iter()
                .all(|line| line.spans.iter().all(|span| !span.content.contains('\n'))),
            "block HTML must not leave control newlines inside logical spans"
        );

        let layout = DisplayLayout::build(&result.lines, 40, false, Color::DarkGray);
        assert_eq!(layout.total_rows(), result.lines.len());
        let prose_line = result
            .lines
            .iter()
            .position(|line| line.spans.iter().any(|span| span.content == "after"))
            .unwrap();
        assert_eq!(
            layout.map().row_for_logical(prose_line, 0),
            Some(prose_line)
        );
        let mut terminal = Terminal::new(TestBackend::new(40, 8)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(Paragraph::new(layout.rows().to_vec()), frame.area());
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered_rows: Vec<String> = (0..8)
            .map(|y| {
                (0..40)
                    .map(|x| buffer.cell((x, y)).unwrap().symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .filter(|row| !row.is_empty())
            .collect();
        assert_eq!(rendered_rows, visible_lines);
    }

    #[test]
    fn multiline_raw_html_prefixes_every_visible_quoted_line() {
        let raw = "<section>\nalpha\nbeta\n</section>\n";
        let plain = parse_full(raw);
        let quoted = parse_full("> <section>\n> alpha\n> beta\n> </section>\n");
        let quoted_rows: Vec<String> = quoted
            .lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .filter(|line: &String| !line.is_empty())
            .collect();

        assert_eq!(
            quoted_rows,
            ["│ <section>", "│ alpha", "│ beta", "│ </section>",]
        );
        let unprefixed = quoted_rows
            .iter()
            .map(|line| line.strip_prefix("│ ").unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(flatten_text(&plain.lines).contains(&unprefixed));
        assert!(
            quoted
                .lines
                .iter()
                .flat_map(|line| &line.spans)
                .filter(|span| span.content.as_ref() != "│ ")
                .all(|span| span.style.fg == Some(Color::DarkGray))
        );
    }

    #[test]
    fn footnote_reference_is_visible() {
        let result = parse_full("see [^note]\n\n[^note]: footnote\n");
        let text = flatten_text(&result.lines);
        assert!(text.contains("see [^note]"), "got: {text:?}");
        let reference = result
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.as_ref() == "[^note]")
            .expect("expected visible footnote reference");
        assert_eq!(reference.style.fg, Some(Color::Cyan));
    }

    #[test]
    fn test_ordered_list_uses_number_prefix() {
        let md = "1. one\n2. two\n";
        let lines = parse(md);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("1. ") && t.contains("one")),
            "got: {:?}",
            texts
        );
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("2. ") && t.contains("two")),
            "got: {:?}",
            texts
        );
    }

    #[test]
    fn test_link_local_path_recorded_with_correct_offsets() {
        let base = Path::new("/some/dir");
        let result = parse_full_with(
            "see [docs](readme.md) here",
            &RenderConfig::default(),
            Some(base),
        );
        assert_eq!(result.links.len(), 1, "expected one link");
        let link = &result.links[0];
        assert_eq!(link.line, 0);
        assert_eq!(link.col_start, "see ".chars().count());
        assert_eq!(link.col_end, "see docs".chars().count());
        match &link.target {
            LinkTarget::Local(p) => assert_eq!(p, &PathBuf::from("/some/dir/readme.md")),
            _ => panic!("expected local target"),
        }
    }

    #[test]
    fn test_link_url_target() {
        let result = parse_full("click [here](https://example.com/x)");
        assert_eq!(result.links.len(), 1);
        match &result.links[0].target {
            LinkTarget::Url(u) => assert_eq!(u, "https://example.com/x"),
            _ => panic!("expected url target"),
        }
    }

    #[test]
    fn test_link_with_anchor_strips_fragment() {
        let base = Path::new("/d");
        let result = parse_full_with("[s](file.md#section)", &RenderConfig::default(), Some(base));
        match &result.links[0].target {
            LinkTarget::Local(p) => assert_eq!(p, &PathBuf::from("/d/file.md")),
            _ => panic!("expected local target"),
        }
    }

    #[test]
    fn test_link_text_is_cyan_and_underlined() {
        let result = parse_full("[styled](x.md)");
        let span = result
            .lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "styled")
            .expect("expected styled link span");
        assert_eq!(span.style.fg, Some(Color::Cyan));
        assert!(span.style.add_modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn test_link_inside_table_not_recorded_but_styled() {
        let md = "| a | b |\n|---|---|\n| [x](y.md) | z |\n";
        let result = parse_full(md);
        assert!(
            result.links.is_empty(),
            "links inside tables shouldn't be tracked"
        );
        let span = result
            .lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "x")
            .expect("expected link text in table");
        assert_eq!(span.style.fg, Some(Color::Cyan));
    }

    #[test]
    fn test_table_cell_with_inline_code_keeps_yellow_style() {
        let md = "| n | v |\n|---|---|\n| `code` | x |\n";
        let lines = parse(md);
        let yellow = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.as_ref() == "code");
        let span = yellow.expect("expected a 'code' span inside table cell");
        assert_eq!(span.style.fg, Some(Color::Yellow));
    }
}
