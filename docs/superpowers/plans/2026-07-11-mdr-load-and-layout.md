# mdr Transactional Loading and Display Layout Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make failed loads reversible and make every scroll/link/image coordinate agree with wrapped terminal rows and Unicode cell widths.

**Architecture:** Add a private `PendingLoad` transaction to `App` and a focused `display` module that produces explicit visual rows plus a reusable `DisplayMap`. Keep the existing state machine and parser cache; preview renders a viewport slice without `Paragraph::wrap()`.

**Tech Stack:** Rust 2024, ratatui 0.30, crossterm 0.29, unicode-width 0.2, Tokio 1, existing inline unit tests.

## Global Constraints

- Keep `mdr` as one Rust binary with the existing `App` state machine.
- Add a failing regression test before every behavior change.
- Do not add a renderer trait hierarchy, event bus, worker pool, or source split based only on line count.
- Preserve existing key bindings and visible behavior except for incorrect wrapping, coordinates, load failure, and large-row behavior.
- Document scroll positions are `usize`; terminal dimensions remain `u16` only at the rendering boundary.

---

### Task 1: Build the DisplayLayout primitive

**Files:**
- Create: `src/display.rs`
- Modify: `src/main.rs:1-10`
- Test: `src/display.rs` inline tests

**Interfaces:**
- Consumes: `ratatui::text::Line<'static>`, terminal content width, line-number settings.
- Produces: `DisplayLayout::build`, `DisplayLayout::rows`, `DisplayLayout::map`, and `DisplayMap` coordinate methods used by `app.rs` and `ui/preview.rs`.

- [ ] **Step 1: Add failing tests for ASCII word wrapping, CJK cells, gutters, and rows beyond `u16::MAX`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{style::Color, text::{Line, Span}};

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
```

Add this test helper in the same module:

```rust
fn flatten(lines: &[Line<'static>]) -> Vec<String> {
    lines.iter().map(|line| {
        line.spans.iter().map(|span| span.content.as_ref()).collect()
    }).collect()
}
```

- [ ] **Step 2: Run the focused tests and verify RED**

Run: `cargo test display::tests -- --nocapture`

Expected: compilation fails because `mod display` and `DisplayLayout` do not exist.

- [ ] **Step 3: Implement explicit styled-row wrapping and coordinate maps**

Add `mod display;` to `src/main.rs`. Implement these exact public interfaces in `src/display.rs`:

```rust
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

impl DisplayLayout {
    pub(crate) fn build(
        lines: &[Line<'static>],
        width: u16,
        show_line_numbers: bool,
        line_number_color: Color,
    ) -> Self;
    pub(crate) fn rows(&self) -> &[Line<'static>];
    pub(crate) fn map(&self) -> &DisplayMap;
    pub(crate) fn total_rows(&self) -> usize;
    pub(crate) fn gutter_width(&self) -> u16;
}

impl DisplayMap {
    pub(crate) fn row_for_logical(&self, line: usize, char_offset: usize) -> Option<usize>;
    pub(crate) fn logical_at_cell(&self, row: usize, cell: u16) -> Option<(usize, usize)>;
    pub(crate) fn total_rows(&self) -> usize;
    pub(crate) fn gutter_width(&self) -> u16;
}
```

Use an internal `Glyph { ch, style, logical_char, width }`, group consecutive whitespace/non-whitespace glyphs, place a whole non-whitespace token on the next row when it fits there, and hard-wrap only tokens wider than the content width. For each visible cell occupied by a glyph, append its `logical_char` to `cell_to_char`; zero-width characters append to the current span without consuming a cell. Emit at least one row for every logical line.

- [ ] **Step 4: Run display tests and the complete suite**

Run: `cargo test display::tests && cargo test --all-targets`

Expected: all display tests pass and the existing 107 tests remain green.

- [ ] **Step 5: Commit the display primitive**

```sh
git add src/display.rs src/main.rs
git commit -m "feat: add terminal display layout mapping"
```

---

### Task 2: Integrate visual rows with preview, navigation, links, and images

**Files:**
- Modify: `src/app.rs:42-88,152-236,383-470,518-698`
- Modify: `src/ui/mod.rs:68-94`
- Modify: `src/ui/preview.rs:13-192`
- Test: `src/app.rs` and `src/ui/preview.rs` inline tests

**Interfaces:**
- Consumes: `DisplayLayout` and cloned `DisplayMap` from Task 1.
- Produces: `App::set_display_map`, visual-row scrolling/search/link mapping, and viewport-only preview rendering.

- [ ] **Step 1: Add failing App tests for wrapped search/link rows, CJK mouse cells, and `usize` scroll**

```rust
use ratatui::style::Color;

#[test]
fn link_click_uses_visual_row_and_cjk_cells() {
    let mut app = App::new(Config::default());
    app.set_content(None, "熊熊 [target](file.md)".to_string(), Some(PathBuf::from("/tmp")));
    let parsed = app.parse_current();
    let layout = crate::display::DisplayLayout::build(
        &parsed.lines, 10, false, Color::DarkGray,
    );
    app.set_display_map(layout.map().clone(), Rect::new(0, 0, 10, 4));
    let row = app.display_map.as_ref().unwrap().row_for_logical(0, 3).unwrap();
    let terminal_row = row.saturating_sub(app.scroll) as u16;
    assert_eq!(app.link_at_terminal(7, terminal_row), Some(0));
}

#[test]
fn goto_bottom_uses_wrapped_visual_rows() {
    let mut app = App::new(Config::default());
    app.set_content(None, "abcdefghij".to_string(), None);
    let parsed = app.parse_current();
    let layout = crate::display::DisplayLayout::build(
        &parsed.lines, 4, false, Color::DarkGray,
    );
    app.set_display_map(layout.map().clone(), Rect::new(0, 0, 4, 2));
    app.goto_bottom(2);
    assert_eq!(app.scroll, 1);
}

#[test]
fn scroll_can_exceed_u16_max() {
    let mut app = App::new(Config::default());
    app.scroll = 70_000usize;
    assert_eq!(app.scroll, 70_000usize);
}
```

- [ ] **Step 2: Run the focused tests and verify RED**

Run: `cargo test app::tests::link_click_uses_visual_row_and_cjk_cells && cargo test app::tests::goto_bottom_uses_wrapped_visual_rows && cargo test app::tests::scroll_can_exceed_u16_max`

Expected: compilation fails because `scroll` is `u16`, `display_map` is absent, and `set_display_map` does not exist.

- [ ] **Step 3: Convert scroll state and install the last display map**

Change these fields and signatures consistently:

```rust
pub scroll: usize,
pub last_preview_body: Option<Rect>,
pub display_map: Option<crate::display::DisplayMap>,

// src/ui/preview.rs
pub scroll: usize,

pub struct HistoryEntry {
    pub path: PathBuf,
    pub scroll: usize,
}

pub fn set_display_map(&mut self, map: crate::display::DisplayMap, body: Rect) {
    self.last_preview_body = Some(body);
    self.last_gutter_width = map.gutter_width();
    self.display_map = Some(map);
    self.clamp_scroll();
}

fn total_display_rows(&mut self) -> usize {
    self.display_map.as_ref().map(DisplayMap::total_rows)
        .unwrap_or_else(|| self.parse_current().lines.len())
}
```

Invalidate `display_map` whenever parse content or tree caches are invalidated. Translate logical search results and `LinkRef` offsets with `row_for_logical`; translate mouse rows/cells with `logical_at_cell`. Keep `goto_line` logical-line based while all page/bottom motions use visual rows.

- [ ] **Step 4: Replace Paragraph wrapping with explicit viewport rows**

In `preview::render`, build a `DisplayLayout` from highlighted logical lines, calculate:

```rust
let start = params.scroll.min(layout.total_rows());
let end = start.saturating_add(body_area.height as usize).min(layout.total_rows());
let visible = layout.rows()[start..end].to_vec();
frame.render_widget(Paragraph::new(visible), body_area);
```

Return the cloned `DisplayMap` in `RenderedPreview`. In `ui::render_preview`, call `app.set_display_map(rendered.map, rendered.body_area)`. Remove both `Wrap { trim: false }` calls. Map each `ImageRef::line_offset` through `row_for_logical` before computing on-screen image rectangles.

- [ ] **Step 5: Run focused and complete tests**

Run: `cargo test app::tests && cargo test ui::preview::tests && cargo test display::tests && cargo test --all-targets`

Expected: all tests pass; the old wrap test is updated to assert the same rendered CJK cells through `DisplayLayout`.

- [ ] **Step 6: Commit the rendering integration**

```sh
git add src/app.rs src/ui/mod.rs src/ui/preview.rs src/display.rs
git commit -m "fix: align navigation with wrapped display rows"
```

---

### Task 3: Make document loads transactional

**Files:**
- Modify: `src/app.rs:71-101,473-591,700-703`
- Modify: `src/main.rs:96-410`
- Test: `src/app.rs` and `src/main.rs` inline tests

**Interfaces:**
- Consumes: `usize` history scroll from Task 2 and existing `LoadMsg` channel.
- Produces: `App::begin_open_load`, `App::history_target`, `App::begin_history_load`, success commit through `set_content`, and rollback through `set_error`.

- [ ] **Step 1: Add failing tests for open failure, history failure, and successful history commit**

```rust
fn app_with_history(names: &[&str]) -> App {
    let mut app = App::new(Config::default());
    for name in names {
        app.set_content(
            Some(PathBuf::from(format!("/n/{name}.md"))),
            (*name).to_string(),
            Some(PathBuf::from("/n")),
        );
    }
    app
}

#[test]
fn failed_open_restores_standalone_document() {
    let mut app = App::new(Config::default());
    app.set_content(Some(PathBuf::from("/n/A.md")), "A".into(), Some(PathBuf::from("/n")));
    app.begin_open_load();
    app.set_error("missing".into());
    assert_eq!(app.state, AppState::Viewing);
    assert_eq!(app.content.as_deref(), Some("A"));
    assert_eq!(app.current_path(), Some(&PathBuf::from("/n/A.md")));
}

#[test]
fn failed_history_load_does_not_move_history_cursor() {
    let mut app = app_with_history(&["A", "B"]);
    let (pos, _, scroll) = app.history_target(NavDir::Back).unwrap();
    app.begin_history_load(pos, scroll);
    app.set_error("missing".into());
    assert_eq!(app.history_pos, Some(1));
    assert_eq!(app.content.as_deref(), Some("B"));
}

#[test]
fn successful_history_load_commits_without_appending() {
    let mut app = app_with_history(&["A", "B"]);
    app.history[0].scroll = 7;
    let (pos, path, scroll) = app.history_target(NavDir::Back).unwrap();
    app.begin_history_load(pos, scroll);
    app.set_content(Some(path), "A reloaded".into(), Some(PathBuf::from("/n")));
    assert_eq!(app.history.len(), 2);
    assert_eq!(app.history_pos, Some(0));
    assert_eq!(app.scroll, 7);
}
```

- [ ] **Step 2: Run the focused tests and verify RED**

Run: `cargo test app::tests::failed_open && cargo test app::tests::failed_history && cargo test app::tests::successful_history`

Expected: compilation fails because the transactional APIs do not exist.

- [ ] **Step 3: Replace paired flags with one pending transaction**

Implement in `app.rs`:

```rust
#[derive(Debug, Clone)]
enum PendingLoad {
    Open { previous_state: AppState },
    History {
        previous_state: AppState,
        target_pos: usize,
        target_scroll: usize,
    },
}

pub fn begin_open_load(&mut self) {
    self.pending_load = Some(PendingLoad::Open { previous_state: self.state });
    self.state = AppState::Loading;
    self.load_error = None;
}

pub fn history_target(&mut self, dir: NavDir) -> Option<(usize, PathBuf, usize)> {
    self.save_scroll_to_history();
    let pos = self.history_pos?;
    let target = match dir {
        NavDir::Back => pos.checked_sub(1)?,
        NavDir::Forward if pos + 1 < self.history.len() => pos + 1,
        NavDir::Forward => return None,
    };
    let entry = self.history.get(target)?;
    Some((target, entry.path.clone(), entry.scroll))
}

pub fn begin_history_load(&mut self, target_pos: usize, target_scroll: usize) {
    self.pending_load = Some(PendingLoad::History {
        previous_state: self.state,
        target_pos,
        target_scroll,
    });
    self.state = AppState::Loading;
    self.load_error = None;
}
```

In `set_content`, `take()` the transaction. `Open` uses normal `push_history`; `History` assigns `history_pos` and target scroll without truncating or appending. In `set_error`, restore `previous_state`, clear `pending_load`, keep content/history, and set `load_error`. Delete `suppress_history_push` and `pending_scroll`.

- [ ] **Step 4: Update main dispatch to begin the correct transaction**

Change `spawn_load_path` to accept `LoadIntent`:

```rust
#[derive(Debug, Clone, Copy)]
enum LoadIntent {
    Open,
    History { target_pos: usize, target_scroll: usize },
}
```

Before spawning, call `begin_open_load` or `begin_history_load`. Change `nav_step` to call `history_target` and pass the returned target. Continue switching the watcher only after `LoadMsg::Content` succeeds.

- [ ] **Step 5: Run focused and complete tests**

Run: `cargo test app::tests && cargo test tests:: && cargo test --all-targets`

Expected: all transactional tests pass; update/delete old tests that asserted content is cleared or history moves before success.

- [ ] **Step 6: Commit transactional loading**

```sh
git add src/app.rs src/main.rs
git commit -m "fix: make document loading transactional"
```

---

### Task 4: Route direct-file startup through the async loader

**Files:**
- Modify: `src/main.rs:37-94`
- Modify: `src/fs.rs:4-20`
- Test: `src/main.rs` and `src/fs.rs` inline tests

**Interfaces:**
- Consumes: `LoadIntent::Open` and transactional loading from Task 3.
- Produces: non-blocking direct-file startup and `read_file(&Path)` without UTF-8 conversion.

- [ ] **Step 1: Add a failing non-UTF-8-path unit test on Unix and a startup classification test**

```rust
#[cfg(unix)]
#[test]
fn read_file_accepts_non_utf8_path() {
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().unwrap();
    let name = std::ffi::OsString::from_vec(vec![b'n', 0x80, b'.', b'm', b'd']);
    let path = dir.path().join(name);
    std::fs::write(&path, "ok").unwrap();
    assert_eq!(read_file(&path).unwrap(), "ok");
}
```

- [ ] **Step 2: Run the test and verify RED**

Run: `cargo test fs::tests::read_file_accepts_non_utf8_path`

Expected: compilation fails because `read_file` accepts `&str`.

- [ ] **Step 3: Change synchronous file reads to `&Path` and initialize direct files as loading**

```rust
pub fn read_file(path: &Path) -> Result<String, AppError> {
    Ok(std::fs::read_to_string(path)?)
}
```

In `main`, validate that the CLI path exists and is a file, create the channel and terminal, then call `spawn_load_path(..., LoadIntent::Open)` instead of reading before terminal initialization. Directory startup remains synchronous because it builds the first browser tree; surface its error with a non-zero return path in Plan 4.

- [ ] **Step 4: Run full verification for this plan**

Run:

```sh
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Expected: all commands exit 0.

- [ ] **Step 5: Commit async startup**

```sh
git add src/main.rs src/fs.rs
git commit -m "perf: load startup documents asynchronously"
```
