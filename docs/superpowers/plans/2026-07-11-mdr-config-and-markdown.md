# mdr Configuration and Markdown Correctness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make partial configuration reliable and visible, then correct nested Markdown styling and selected low-cost syntax/path cases.

**Architecture:** Deserialize user overrides with serde defaults, validate keymaps deterministically through `Action::ALL`, and keep warnings as ordinary startup data. In the parser, restore styles from a stack and handle only events already enabled by the current pulldown-cmark options.

**Tech Stack:** Rust 2024, serde 1, toml 0.8, pulldown-cmark 0.11, ratatui 0.30, unicode-width 0.2.

## Global Constraints

- Preserve existing default colors and key bindings.
- `[ui] mouse = false` must work without `[theme]` or `[keys]`.
- Invalid user entries must not disable valid entries.
- Duplicate keys are deterministic and visible; do not depend on `HashMap` iteration order.
- Do not add full HTML rendering, anchor navigation, or recursive vault crawling.
- Every behavior change begins with a failing focused test.

---

### Task 1: Support partial config and visible load warnings

**Files:**
- Modify: `src/config.rs:4-211`
- Modify: `src/main.rs:39-42`
- Test: `src/config.rs` inline tests

**Interfaces:**
- Consumes: existing `Config::default` values.
- Produces: `LoadedConfig { config, warnings }`, struct-level serde defaults, and startup warning display.

- [ ] **Step 1: Add failing tests for UI-only, theme-only, keys-only, and invalid TOML**

```rust
#[test]
fn ui_only_config_uses_all_other_defaults() {
    let user: Config = toml::from_str("[ui]\nmouse = false\n").unwrap();
    assert!(!user.ui.mouse);
    assert_eq!(user.theme.heading_color, Config::default().theme.heading_color);
    assert!(user.keys.contains_key("quit"));
}

#[test]
fn theme_only_config_uses_field_defaults() {
    let user: Config = toml::from_str("[theme]\nheading_color = 'blue'\n").unwrap();
    assert_eq!(user.theme.heading_color, "blue");
    assert_eq!(user.theme.code_color, Config::default().theme.code_color);
}

#[test]
fn keys_only_config_parses() {
    let user: Config = toml::from_str("[keys]\nquit = 'Q'\n").unwrap();
    assert_eq!(user.keys["quit"].as_slice(), &["Q".to_string()]);
}

#[test]
fn parse_error_returns_defaults_and_a_warning() {
    let loaded = parse_and_merge("[ui\nmouse = false", Config::default());
    assert!(loaded.config.ui.mouse);
    assert!(loaded.warnings[0].contains("Config parse error"));
}
```

- [ ] **Step 2: Run config tests and verify RED**

Run: `cargo test config::tests -- --nocapture`

Expected: UI-only/theme-only/keys-only deserialization fails and `parse_and_merge` is undefined.

- [ ] **Step 3: Implement defaults and a warning-carrying load result**

```rust
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: Config,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub theme: ThemeConfig,
    pub ui: UiConfig,
    pub keys: HashMap<String, KeyBinding>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(default)]
pub struct ThemeConfig {
    pub h1_color: String,
    pub heading_color: String,
    pub code_color: String,
    pub line_number_color: String,
    pub show_line_numbers: bool,
    pub image_height: u16,
    pub syntax_highlight: bool,
    pub syntax_theme: String,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            h1_color: default_h1_color(),
            heading_color: "cyan".into(),
            code_color: "yellow".into(),
            line_number_color: default_line_number_color(),
            show_line_numbers: default_show_line_numbers(),
            image_height: default_image_height(),
            syntax_highlight: default_syntax_highlight(),
            syntax_theme: default_syntax_theme(),
        }
    }
}

fn parse_and_merge(content: &str, defaults: Config) -> LoadedConfig {
    match toml::from_str::<Config>(content) {
        Ok(user) => LoadedConfig { config: merge(defaults, user), warnings: Vec::new() },
        Err(err) => LoadedConfig {
            config: defaults,
            warnings: vec![format!("Config parse error: {err}")],
        },
    }
}
```

`load()` returns `LoadedConfig`. Missing files return defaults with no warning. In `main`, print every warning with `eprintln!`, construct `App` from `loaded.config`, and set `status_message` to the first warning.

- [ ] **Step 4: Run focused and full tests**

Run: `cargo test config::tests && cargo test --all-targets`

Expected: all tests pass.

- [ ] **Step 5: Commit partial config loading**

```sh
git add src/config.rs src/main.rs
git commit -m "fix: support partial configuration overrides"
```

---

### Task 2: Validate keys, colors, and syntax themes deterministically

**Files:**
- Modify: `src/keys.rs:5-130`
- Modify: `src/config.rs:183-211`
- Modify: `src/markdown.rs:76-96,548-586`
- Modify: `src/app.rs:103-146`
- Test: `src/keys.rs`, `src/config.rs`, and `src/markdown.rs` inline tests

**Interfaces:**
- Consumes: `LoadedConfig.warnings` from Task 1.
- Produces: `Action::ALL`, `KeymapResult { keymap, warnings }`, `parse_color`, and `syntax_theme_exists`.

- [ ] **Step 1: Add failing validation tests**

```rust
#[test]
fn duplicate_binding_has_fixed_winner_and_warning() {
    let mut cfg = Config::default();
    cfg.keys.insert("down".into(), KeyBinding::Single("q".into()));
    let result = build_keymap(&cfg);
    assert_eq!(result.keymap[&(KeyCode::Char('q'), KeyModifiers::NONE)], Action::Quit);
    assert!(result.warnings.iter().any(|w| w.contains("q") && w.contains("down")));
}

#[test]
fn invalid_action_and_key_are_reported() {
    let mut cfg = Config::default();
    cfg.keys.insert("teleport".into(), KeyBinding::Single("x".into()));
    cfg.keys.insert("down".into(), KeyBinding::Single("Ctrl++".into()));
    let result = build_keymap(&cfg);
    assert!(result.warnings.iter().any(|w| w.contains("teleport")));
    assert!(result.warnings.iter().any(|w| w.contains("Ctrl++")));
}

#[test]
fn unknown_color_is_rejected_instead_of_becoming_white() {
    assert_eq!(parse_color("not-a-color"), None);
}

#[test]
fn app_reports_invalid_theme_values() {
    let mut cfg = Config::default();
    cfg.theme.heading_color = "not-a-color".into();
    cfg.theme.syntax_theme = "not-a-theme".into();
    let app = App::new(cfg);
    assert!(app.startup_warnings.iter().any(|w| w.contains("not-a-color")));
    assert!(app.startup_warnings.iter().any(|w| w.contains("not-a-theme")));
}
```

- [ ] **Step 2: Run tests and verify RED**

Run: `cargo test keys::tests && cargo test markdown::tests::unknown_color_is_rejected && cargo test app::tests::app_reports_invalid_theme_values`

Expected: `build_keymap` has the wrong return type and `parse_color` is undefined.

- [ ] **Step 3: Implement stable action ordering and warnings**

```rust
impl Action {
    pub const ALL: &'static [(&'static str, Action)] = &[
        ("quit", Action::Quit),
        ("down", Action::Down),
        ("up", Action::Up),
        ("top", Action::Top),
        ("bottom", Action::Bottom),
        ("halfpage_down", Action::HalfPageDown),
        ("halfpage_up", Action::HalfPageUp),
        ("page_down", Action::PageDown),
        ("page_up", Action::PageUp),
        ("activate", Action::Activate),
        ("back", Action::Back),
        ("search_forward", Action::SearchForward),
        ("search_backward", Action::SearchBackward),
        ("repeat_next", Action::RepeatNext),
        ("repeat_prev", Action::RepeatPrev),
        ("line_jump_prompt", Action::LineJumpPrompt),
        ("next_link", Action::NextLink),
        ("prev_link", Action::PrevLink),
        ("nav_back", Action::NavBack),
        ("nav_forward", Action::NavForward),
    ];
}

pub struct KeymapResult {
    pub keymap: HashMap<KeyCombo, Action>,
    pub warnings: Vec<String>,
}
```

Iterate `Action::ALL`, locate aliases through `parse_action`, and use `HashMap::entry`. Preserve the first owner and warn on a later duplicate. After known actions, sort unknown config action names and warn. Return invalid key strings as warnings.

- [ ] **Step 4: Make colors/themes validate without changing rendering fallbacks**

```rust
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
```

Append config warnings for invalid theme colors and syntax themes. Add this
field and drain method to `App` while keeping the existing constructor shape:

```rust
pub startup_warnings: Vec<String>,

pub fn take_startup_warnings(&mut self) -> Vec<String> {
    std::mem::take(&mut self.startup_warnings)
}
```

`App::new` destructures `KeymapResult`, stores `keymap`, and initializes
`startup_warnings` with its warnings. Before constructing `RenderConfig`, append
one warning for each configured color rejected by `parse_color` and append one
warning when `syntax_theme_exists` returns false. In `main`, append
`app.take_startup_warnings()` to `LoadedConfig.warnings`, print every warning,
and set `status_message` from the combined first entry.

- [ ] **Step 5: Run all config/key/markdown tests and commit**

Run: `cargo test config::tests && cargo test keys::tests && cargo test markdown::tests && cargo test --all-targets`

Expected: all tests pass with deterministic warnings.

```sh
git add src/config.rs src/keys.rs src/markdown.rs src/app.rs src/main.rs
git commit -m "fix: validate configuration deterministically"
```

---

### Task 3: Restore nested styles and render selected Markdown events

**Files:**
- Modify: `src/markdown.rs:126-392`
- Test: `src/markdown.rs` inline tests

**Interfaces:**
- Consumes: existing `parse_full_with` event loop.
- Produces: stack-based style restoration plus strikethrough, task, rule, quote, HTML, and footnote output.

- [ ] **Step 1: Add failing nested-style and event tests**

```rust
#[test]
fn nested_emphasis_restores_outer_bold() {
    let result = parse_full("**bold *italic* still bold**");
    let span = result.lines.iter().flat_map(|l| &l.spans)
        .find(|s| s.content.as_ref() == " still bold").unwrap();
    assert!(span.style.add_modifier.contains(Modifier::BOLD));
    assert!(!span.style.add_modifier.contains(Modifier::ITALIC));
}

#[test]
fn strikethrough_task_rule_quote_and_html_are_visible() {
    let result = parse_full("~~gone~~\n\n- [x] done\n\n> quoted\n\n---\n\n<span>raw</span>");
    let text = flatten_text(&result.lines);
    assert!(text.contains("[x] done"));
    assert!(text.contains("│ quoted"));
    assert!(text.contains("────"));
    assert!(text.contains("<span>raw</span>"));
    let gone = result.lines.iter().flat_map(|l| &l.spans)
        .find(|s| s.content.as_ref() == "gone").unwrap();
    assert!(gone.style.add_modifier.contains(Modifier::CROSSED_OUT));
}
```

- [ ] **Step 2: Run focused tests and verify RED**

Run: `cargo test markdown::tests::nested_emphasis_restores_outer_bold && cargo test markdown::tests::strikethrough_task_rule_quote_and_html_are_visible`

Expected: the nested style assertion and visibility assertions fail.

- [ ] **Step 3: Replace style resets with a stack**

```rust
let mut style_stack: Vec<Style> = Vec::new();

fn push_style(stack: &mut Vec<Style>, current: &mut Style, next: Style) {
    stack.push(*current);
    *current = next;
}

fn pop_style(stack: &mut Vec<Style>, current: &mut Style) {
    *current = stack.pop().unwrap_or_default();
}
```

Use `push_style` for `Strong`, `Emphasis`, `Strikethrough`, and `Link`, then `pop_style` for the matching end tag. Keep `PendingLink` only for destination and offsets; remove its `prev_style` field.

- [ ] **Step 4: Add the selected low-cost event arms**

Implement event arms that emit:

```rust
Event::TaskListMarker(done) => push_span(
    Span::styled(if done { "[x] " } else { "[ ] " }, Style::default().fg(Color::DarkGray)),
    &mut spans,
    &mut table,
),
Event::Rule => {
    flush_block(&mut spans, &mut lines);
    lines.push(Line::from(Span::styled("────────────────", Style::default().fg(Color::DarkGray))));
    lines.push(Line::default());
}
Event::Html(raw) | Event::InlineHtml(raw) => push_span(
    Span::styled(raw.to_string(), Style::default().fg(Color::DarkGray)),
    &mut spans,
    &mut table,
),
Event::FootnoteReference(name) => push_span(
    Span::styled(format!("[^{name}]"), Style::default().fg(Color::Cyan)),
    &mut spans,
    &mut table,
),
```

Track quote prefixes with these event transitions:

```rust
let mut quote_depth = 0usize;
let mut quote_prefix_pending = false;

Event::Start(Tag::BlockQuote(_)) => {
    quote_depth += 1;
    quote_prefix_pending = true;
}
Event::End(TagEnd::BlockQuote) => {
    quote_depth = quote_depth.saturating_sub(1);
    quote_prefix_pending = quote_depth > 0;
}
Event::Text(text) => {
    if quote_depth > 0 && quote_prefix_pending {
        push_span(
            Span::styled("│ ".repeat(quote_depth), Style::default().fg(Color::DarkGray)),
            &mut spans,
            &mut table,
        );
        quote_prefix_pending = false;
    }
    push_span(Span::styled(text.to_string(), current_style), &mut spans, &mut table);
}
```

After a hard/soft break or flushed paragraph, set
`quote_prefix_pending = quote_depth > 0`.

- [ ] **Step 5: Run Markdown and full tests, then commit**

Run: `cargo test markdown::tests && cargo test --all-targets`

Expected: all tests pass.

```sh
git add src/markdown.rs
git commit -m "fix: preserve nested markdown styles"
```

---

### Task 4: Correct path extensions and WikiLink code delimiters

**Files:**
- Modify: `src/fs.rs:9-14`
- Modify: `src/wikilink.rs:18-78`
- Modify: `README.md:57-63`
- Test: `src/fs.rs` and `src/wikilink.rs` inline tests

**Interfaces:**
- Consumes: existing `is_markdown_path` and WikiLink `rewrite`.
- Produces: case-insensitive Markdown extensions and delimiter-run-aware code protection.

- [ ] **Step 1: Add failing extension and WikiLink tests**

```rust
#[test]
fn markdown_extensions_are_case_insensitive() {
    assert!(is_markdown_path(Path::new("README.MD")));
    assert!(is_markdown_path(Path::new("note.MarkDown")));
}

#[test]
fn multi_backtick_inline_code_protects_wikilinks() {
    let out = rewrite("``code ` [[Hidden]]`` and [[Shown]]", None, Some(Path::new("/d")));
    assert!(out.contains("``code ` [[Hidden]]``"));
    assert!(out.contains("[Shown](/d/Shown.md)"));
}

#[test]
fn mismatched_fence_marker_does_not_close_block() {
    let md = "````md\n[[Hidden]]\n```\n[[StillHidden]]\n````\n[[Shown]]\n";
    let out = rewrite(md, None, Some(Path::new("/d")));
    assert!(out.contains("[[Hidden]]"));
    assert!(out.contains("[[StillHidden]]"));
    assert!(out.contains("[Shown](/d/Shown.md)"));
}
```

- [ ] **Step 2: Run tests and verify RED**

Run: `cargo test fs::tests::markdown_extensions_are_case_insensitive && cargo test wikilink::tests::multi_backtick_inline_code_protects_wikilinks && cargo test wikilink::tests::mismatched_fence_marker_does_not_close_block`

Expected: extension and rewrite assertions fail.

- [ ] **Step 3: Implement case-insensitive extensions and delimiter runs**

```rust
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
    })
}
```

Replace boolean `in_fence` with `Option<(u8, usize)>`, where the tuple is the fence byte and opening run length. Only an equal byte with a run at least as long closes it. In `rewrite_line`, track `inline_ticks: Option<usize>`; only an equal backtick run closes the inline span.

- [ ] **Step 4: Update README and run plan verification**

Document lazy nested WikiLink discovery in one sentence. Run:

```sh
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Expected: all commands exit 0.

- [ ] **Step 5: Commit path and WikiLink corrections**

```sh
git add src/fs.rs src/wikilink.rs README.md
git commit -m "fix: handle markdown paths and wikilink delimiters"
```
