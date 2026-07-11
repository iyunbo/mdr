# mdr Quality Improvements Design

**Date:** 2026-07-10
**Status:** Approved in conversation
**Scope:** Correctness, small product improvements, performance hygiene, release coverage, and documentation alignment

## Goal

Improve `mdr`'s reliability and daily usability without replacing its current
single-binary architecture or introducing general-purpose frameworks. The work
must preserve existing key bindings and rendering behavior except where the
current behavior is incorrect, incomplete, or undocumented.

## Constraints

- Keep `mdr` as one Rust binary with the existing `App` state machine.
- Prefer focused helpers and small data types over broad module rewrites.
- Add a failing regression test before every behavior change.
- Keep file loading and image decoding responsive without adding a worker-pool
  abstraction.
- Support macOS Apple Silicon, macOS Intel, and Linux x86_64 release binaries.
- Preserve terminal-native text selection through `[ui].mouse = false` and make
  that partial configuration work by itself.
- Do not add network image fetching, full HTML rendering, anchor navigation, or
  a complete CommonMark conformance project.

## Chosen Approach

Use targeted fixes with two shared models:

1. `PendingLoad` owns the temporary state for an asynchronous document load and
   commits navigation history only after success.
2. `DisplayLayout` owns the mapping between parsed Markdown lines and terminal
   rows after wrapping, line-number gutters, and Unicode display widths.

The alternatives were rejected for the following reasons:

- Scattered patches would leave several independent definitions of scroll and
  link coordinates, making future regressions likely.
- A library/renderer architecture rewrite would improve theoretical separation
  but is unnecessary for the current product and test surface.

## 1. Transactional Document Loading

### Current problem

`set_loading()` removes the current content before an asynchronous read has
succeeded. History navigation also moves `history_pos` before the target file
is available. A failed read can therefore remove the visible document, leave
the app in an empty browser, and retain stale `pending_scroll` or history flags.

### State model

Replace the independent `suppress_history_push` and `pending_scroll` flags with
one pending transaction:

```rust
enum PendingLoad {
    Open {
        previous_state: AppState,
    },
    History {
        previous_state: AppState,
        target_pos: usize,
        target_scroll: usize,
    },
}
```

`PendingLoad` is a private `app.rs` implementation detail. One value owns all
temporary load state.

### Data flow

1. Opening a tree item or local link records `PendingLoad::Open`, preserves the
   existing content, clears the previous load error, and displays `Loading`.
2. Back/forward navigation computes a target without changing `history_pos`,
   records `PendingLoad::History`, and starts the read.
3. A successful open commits the new document and appends history.
4. A successful history load changes `history_pos` to `target_pos` without
   appending or truncating history, then restores `target_scroll`.
5. A failure restores `previous_state`, leaves content/history untouched,
   clears the pending transaction, and displays the error.
6. Live reload remains an in-place operation and never creates a pending
   navigation transaction.

Only one user-initiated document load can be active because `Loading` ignores
additional navigation actions. No cancellation framework is required.

### Startup and errors

- A direct file argument uses the existing asynchronous load path after the TUI
  is initialized, so a large file shows `Loading` instead of blocking startup.
- A missing path or initial read failure exits with a non-zero status.
- Failure to walk the current directory is surfaced instead of silently showing
  an empty browser.
- The watcher continues watching the old document until a new load succeeds.

## 2. Unified Display Layout

### Current problem

`ratatui::Paragraph` wraps into visual terminal rows, while `App` stores scroll,
links, images, search results, and mouse coordinates in logical parser lines or
Unicode character counts. Wrapped lines and wide CJK characters therefore make
navigation and clicking disagree with the rendered screen.

### Layout model

Add a focused `src/display.rs` module. It converts styled logical lines into
explicit visual rows before `Paragraph` renders them.

```rust
pub(crate) struct DisplayLayout {
    rows: Vec<Line<'static>>,
    row_meta: Vec<DisplayRowMeta>,
    logical_starts: Vec<usize>,
    gutter_width: u16,
}

struct DisplayRowMeta {
    logical_line: usize,
    logical_char_start: usize,
    cell_to_char: Vec<usize>,
}
```

`DisplayLayout` exposes these crate-private operations:

```rust
impl DisplayLayout {
    pub(crate) fn build(
        lines: &[Line<'static>],
        width: u16,
        show_line_numbers: bool,
        line_number_color: Color,
    ) -> Self;
    pub(crate) fn rows(&self) -> &[Line<'static>];
    pub(crate) fn total_rows(&self) -> usize;
    pub(crate) fn row_for_logical(&self, line: usize, char_offset: usize) -> Option<usize>;
    pub(crate) fn logical_at_cell(&self, row: usize, cell: u16) -> Option<(usize, usize)>;
    pub(crate) fn gutter_width(&self) -> u16;
}
```

The mapping supports:

- logical line and character offset to visual row;
- visual row and terminal cell to logical line and character offset;
- logical image row to visual row;
- total visual row count.

### Wrapping behavior

- Wrap on terminal cell width, not byte or character count.
- Prefer the last whitespace that fits; hard-wrap a token that is wider than
  the available content width.
- Preserve span styles while splitting.
- Use `unicode-width` for CJK and other wide characters.
- Keep combining characters with the preceding visible character when
  calculating width.
- Render a line-number gutter on the first visual row and an equal-width blank
  gutter on continuation rows.
- Never pass already wrapped rows through `Paragraph::wrap()` again.

### App integration

- Change document scroll and history scroll values from `u16` to `usize`.
- Store the last rendered layout mapping in `App`; refresh it after content,
  width, line-number setting, or selected-link changes.
- `G`, half/full-page motions, search jumps, link cycling, images, and mouse
  hit testing all use visual rows from this mapping.
- Mouse columns are terminal cells. The mapping converts them to logical
  character offsets before checking link ranges.
- Render only the viewport slice of visual rows. This avoids the existing
  65,535-row limit even though terminal rectangles use `u16` dimensions.

## 3. Configuration Defaults and Validation

### Partial overrides

Apply serde defaults at the `Config`, `ThemeConfig`, and `UiConfig` levels so
each of these files is valid:

```toml
[ui]
mouse = false
```

```toml
[theme]
heading_color = "blue"
```

```toml
[keys]
quit = "Q"
```

Missing values retain defaults. User key actions continue to merge by action
name rather than replacing the entire default map.

### Validation

Config loading returns the effective config plus human-readable warnings.
Warnings cover:

- TOML parse failures;
- unknown action names;
- invalid key strings;
- two actions bound to the same normalized key combination;
- unknown color names or syntax themes.

Invalid entries are ignored while valid entries remain active. `Action::ALL`
defines one fixed slice in enum declaration order; keymap construction iterates
that slice, and the first action owning a normalized key wins. A duplicate
produces a warning naming both actions rather than depending on `HashMap`
iteration order. The first status line in the TUI reports the warning; full
details are also written to stderr before entering the alternate screen.

## 4. Markdown Rendering Corrections

### Nested styles

Replace unconditional style reset with a small stack that restores the exact
outer style after `Strong`, `Emphasis`, `Strikethrough`, and `Link` end events.
Nested examples such as `**bold *italic* still bold**` must retain the outer
modifier.

### Low-cost Markdown events

Handle the events already emitted by the enabled parser options:

- strikethrough with `Modifier::CROSSED_OUT`;
- task-list markers as `[ ]` and `[x]`;
- horizontal rules as a visible dim separator;
- block quotes with a dim `│ ` prefix per quote depth;
- inline/raw HTML as visible dim text instead of silently dropping it;
- footnote references as visible `[^name]` text when emitted by the current
  `pulldown-cmark` version.

Links inside tables remain styled but not keyboard-selectable in this scope.
Anchor-only navigation and heading-anchor jumps remain out of scope.

### Path and WikiLink polish

- Recognize `.md` and `.markdown` extensions case-insensitively.
- Change synchronous file helpers to accept `&Path`, avoiding lossy conversion
  of non-UTF-8 CLI paths.
- Track fenced-code delimiter character and run length when rewriting
  WikiLinks, so a different fence marker does not close the block.
- Track inline-code backtick run lengths, so WikiLinks inside multi-backtick
  code spans remain untouched.
- Keep the existing lazy tree index behavior, but document that nested
  WikiLinks become vault-wide only after a directory has been loaded/expanded;
  a recursive vault crawler is intentionally out of scope.

## 5. Responsiveness and Dependency Hygiene

### Dependency features

- Replace `tokio = { features = ["full"] }` with only the runtime, macros,
  filesystem, and timing features actually used.
- Remove `ratatui-image/image-defaults`; retain the explicitly supported PNG,
  JPEG, GIF, and WebP formats through the direct `image` dependency.

### Main-thread work

- Initial file reads use the existing async loader.
- Image file opening and decoding move to `tokio::task::spawn_blocking`.
  `Picker::new_resize_protocol` remains on the UI thread after a decoded
  `DynamicImage` returns.
- A `HashSet<PathBuf>` prevents duplicate image decode requests. The existing
  32-entry protocol cache remains the memory bound.
- Markdown parsing remains cached and synchronous initially. During
  implementation, measure a generated 10,000-line Markdown document with
  syntax highlighting. If parsing takes at least 50 ms in a release build,
  move only rewrite/parse/highlight into `spawn_blocking` using a cloned render
  config and WikiLink index. Record the measured result in the implementation
  report either way.

This measurement gate avoids adding asynchronous parser state without evidence
while still addressing the known synchronous image decode.

## 6. Release, CI, and Coverage

### Release matrix

Publish these targets:

| Target | Runner |
|---|---|
| `aarch64-apple-darwin` | `macos-latest` |
| `x86_64-apple-darwin` | `macos-latest` |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` |

A validation job runs before release creation and compares the pushed `vX.Y.Z`
tag with `package.version` from `cargo metadata`. A mismatch fails without
creating a GitHub Release.

README installation text must distinguish the three prebuilt targets and keep
`cargo install --path .` as the source-build option.

### Coverage

Change the local coverage alias so tested code in `ui/` and `main.rs` is no
longer excluded wholesale. Terminal initialization that cannot run under a
test backend may remain uncovered; no coverage percentage gate is introduced.

## 7. Documentation Alignment

- Document live reload, long-line wrapping, config warnings, supported image
  formats, the three release targets, and the added Markdown rendering.
- Mark the 2026-04-10 design and implementation documents as historical learning
  artifacts rather than current trackers.
- Keep the current README concise; do not add an exhaustive CommonMark support
  matrix.

## Testing Strategy

Every behavior change follows red-green-refactor. Required regression coverage:

1. Failed local-link load restores a standalone document.
2. Failed history navigation leaves `history_pos`, scroll, and content intact.
3. Successful history navigation commits exactly once and restores visual-row
   scroll.
4. Wrapped ASCII and CJK content use correct bottom/page navigation.
5. A link after a wrapped row is reachable by keyboard and mouse.
6. A CJK prefix before a link maps terminal cells correctly.
7. Files over 65,535 visual rows can address rows beyond the old `u16` limit.
8. UI-only, theme-only, and keys-only config files merge with defaults.
9. Invalid TOML and duplicate/invalid bindings produce deterministic warnings.
10. Nested bold/emphasis/link/strikethrough restore outer styles.
11. Task markers, rules, block quotes, HTML, and case-insensitive extensions
    render or resolve as specified.
12. Multi-backtick inline code and mismatched fence markers protect WikiLinks.
13. Missing CLI paths return a non-zero exit code.
14. Preview tests request image decoding without performing decode during draw.
15. Release workflow structure includes all three targets and version validation.

Final verification commands:

```sh
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Run `cargo coverage --summary-only` when `llvm-tools-preview` is available. Its
absence may be reported as an environment limitation but must not be hidden.

## Non-Goals

- No recursive eager vault scan or duplicate-WikiLink disambiguation UI.
- No in-document anchor navigation.
- No network image download.
- No Windows release binary in this iteration.
- No new plugin system, renderer trait hierarchy, event bus, or worker pool.
- No source-file split performed solely to reduce line count.

## Success Criteria

- A failed load never removes or misidentifies the previously open document.
- All navigation and mouse behavior agrees with wrapped terminal rows and CJK
  cell widths.
- Documented partial configuration examples work independently and invalid
  configuration is visible.
- Common nested styles and the selected low-cost Markdown events render
  correctly.
- Image decoding no longer runs inside the draw path.
- The release workflow covers Apple Silicon, Intel macOS, and x86_64 Linux and
  rejects version/tag mismatches.
- The full formatting, test, lint, and release-build verification suite passes
  with a clean Git worktree after the implementation commits.
