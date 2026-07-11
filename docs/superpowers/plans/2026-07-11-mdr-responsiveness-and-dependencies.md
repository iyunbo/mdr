# mdr Responsiveness and Dependency Hygiene Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove unused dependency features, keep image decoding out of draw, and make an evidence-based decision about parser offloading.

**Architecture:** Reuse Tokio's existing runtime and the current main-loop channel. Preview reports missing image paths; the event loop decodes each path once with `spawn_blocking`, then installs the resulting protocol on the UI thread.

**Tech Stack:** Rust 2024, Tokio 1 with minimal features, image 0.25, ratatui-image 11 alpha, std mpsc/HashSet.

## Global Constraints

- No generic worker pool, event bus, or network image fetching.
- Keep PNG, JPEG, GIF, and WebP support.
- Keep the 32-entry decoded protocol cache.
- Use one `HashSet<PathBuf>` to prevent duplicate in-flight image decodes.
- Only offload Markdown parsing if the approved release benchmark reaches 50 ms.

---

### Task 1: Reduce Tokio and image feature graphs

**Files:**
- Modify: `Cargo.toml:20-46`
- Modify: `Cargo.lock`
- Test: dependency-tree structural checks

**Interfaces:**
- Consumes: current async filesystem/spawn usage and direct image format list.
- Produces: Tokio `rt-multi-thread,macros,fs,time` and ratatui-image `crossterm` features only.

- [ ] **Step 1: Capture the failing dependency assertions before editing**

Run:

```sh
cargo tree -e features -i tokio | rg 'tokio feature "(net|signal|process)"'
cargo tree -e features -i image | rg 'image feature "(avif|exr|tiff)"'
```

Expected: both commands find unwanted features and exit 0.

- [ ] **Step 2: Apply minimal dependency features**

Use these manifest entries:

```toml
tokio = { version = "1", features = ["rt-multi-thread", "macros", "fs", "time"] }

[dependencies.ratatui-image]
version = "11.0.0-alpha.2"
default-features = false
features = ["crossterm"]
```

Keep the direct `image` dependency unchanged with `png`, `jpeg`, `gif`, and `webp`.

- [ ] **Step 3: Verify unwanted features disappeared and behavior still builds**

Run:

```sh
! cargo tree -e features -i tokio | rg 'tokio feature "(net|signal|process)"'
! cargo tree -e features -i image | rg 'image feature "(avif|exr|tiff)"'
cargo test --all-targets
cargo build --release
```

Expected: both negative assertions and both Cargo commands exit 0.

- [ ] **Step 4: Commit dependency hygiene**

```sh
git add Cargo.toml Cargo.lock
git commit -m "build: trim unused dependency features"
```

---

### Task 2: Request image decoding without blocking preview draw

**Files:**
- Modify: `src/main.rs:31-35,96-145,386-410`
- Modify: `src/app.rs:42-89,103-146`
- Modify: `src/ui/mod.rs:68-94`
- Modify: `src/ui/preview.rs:24-251`
- Test: `src/app.rs` and `src/ui/preview.rs` inline tests

**Interfaces:**
- Consumes: missing image paths from `ImageRef`, existing `Picker`, and `LoadMsg` channel.
- Produces: `AppMsg::ImageDecoded`, `App::queue_image_decode`, `App::take_image_requests`, and `App::install_decoded_image`.

- [ ] **Step 1: Add failing tests that draw only queues each missing image once**

```rust
#[test]
fn missing_image_is_queued_once_without_decoding_in_draw() {
    let mut app = App::new(Config::default());
    let path = PathBuf::from("/tmp/not-read-during-draw.png");
    app.queue_image_decode(path.clone());
    app.queue_image_decode(path.clone());
    assert_eq!(app.take_image_requests(), vec![path]);
    assert!(app.take_image_requests().is_empty());
}

#[test]
fn preview_returns_visible_missing_image_paths() {
    let path = PathBuf::from("/tmp/missing.png");
    let lines = vec![Line::from("[image]")];
    let layout = crate::display::DisplayLayout::build(
        &lines, 10, false, Color::DarkGray,
    );
    let images = vec![ImageRef { path: path.clone(), line_offset: 0, height: 1 }];
    let requests = visible_image_requests(
        Rect::new(0, 0, 10, 2), 0, layout.map(), &images, &HashMap::new(),
    );
    assert_eq!(requests, vec![path]);
}
```

- [ ] **Step 2: Run tests and verify RED**

Run: `cargo test app::tests::missing_image_is_queued_once_without_decoding_in_draw && cargo test ui::preview::tests::preview_returns_visible_missing_image_paths`

Expected: request APIs and `RenderedPreview.image_requests` are undefined.

- [ ] **Step 3: Replace synchronous preview decode with requests**

Add to `App`:

```rust
pub image_requests: Vec<PathBuf>,
pub pending_images: HashSet<PathBuf>,

pub fn queue_image_decode(&mut self, path: PathBuf) {
    if !self.image_cache.contains_key(&path) && self.pending_images.insert(path.clone()) {
        self.image_requests.push(path);
    }
}

pub fn take_image_requests(&mut self) -> Vec<PathBuf> {
    std::mem::take(&mut self.image_requests)
}

pub fn image_decode_failed(&mut self, path: &Path) {
    self.pending_images.remove(path);
}
```

In preview, delete `load_image` and add:

```rust
fn visible_image_requests(
    body: Rect,
    scroll: usize,
    map: &DisplayMap,
    images: &[ImageRef],
    cache: &HashMap<PathBuf, StatefulProtocol>,
) -> Vec<PathBuf> {
    let viewport_end = scroll.saturating_add(body.height as usize);
    images.iter().filter_map(|image| {
        if cache.contains_key(&image.path) {
            return None;
        }
        let start = map.row_for_logical(image.line_offset, 0)?;
        let last_logical = image.line_offset.saturating_add(image.height as usize).saturating_sub(1);
        let end = map.row_for_logical(last_logical, 0).unwrap_or(start).saturating_add(1);
        (start < viewport_end && end > scroll).then(|| image.path.clone())
    }).collect()
}
```

When a Kitty picker is active, append the helper's paths once to
`RenderedPreview.image_requests`; continue rendering alt placeholders until a
protocol is installed. `ui::render_preview` passes returned paths to
`queue_image_decode`.

- [ ] **Step 4: Run focused tests and commit request-side behavior**

Run: `cargo test app::tests::missing_image_is_queued_once_without_decoding_in_draw && cargo test ui::preview::tests`

Expected: tests pass and no filesystem/image decode occurs in preview draw.

```sh
git add src/app.rs src/ui/mod.rs src/ui/preview.rs
git commit -m "refactor: queue image decoding outside draw"
```

---

### Task 3: Decode requested images with spawn_blocking

**Files:**
- Modify: `src/main.rs:31-35,96-145`
- Modify: `src/app.rs:42-89`
- Modify: `src/ui/preview.rs:232-251`
- Test: `src/app.rs` and `src/main.rs` inline tests

**Interfaces:**
- Consumes: request queue from Task 2.
- Produces: channel messages containing `Result<DynamicImage, String>` and UI-thread protocol installation.

- [ ] **Step 1: Add a failing test for successful and failed completion cleanup**

```rust
#[tokio::test]
async fn decode_image_reads_valid_file_off_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one-pixel.png");
    image::DynamicImage::new_rgba8(1, 1).save(&path).unwrap();
    let decoded = decode_image(path).await.unwrap();
    assert_eq!((decoded.width(), decoded.height()), (1, 1));
}
```

- [ ] **Step 2: Run the focused test and verify RED**

Run: `cargo test tests::decode_image_reads_valid_file_off_thread`

Expected: compilation fails because `decode_image` does not exist.

- [ ] **Step 3: Add image messages and background decode**

Rename `LoadMsg` to `AppMsg` and add:

```rust
ImageDecoded {
    path: PathBuf,
    result: Result<image::DynamicImage, String>,
},
```

Implement the tested helper:

```rust
async fn decode_image(path: PathBuf) -> Result<image::DynamicImage, String> {
    tokio::task::spawn_blocking(move || {
        image::ImageReader::open(&path)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|err| err.to_string())
            .and_then(|reader| reader.decode().map_err(|err| err.to_string()))
    })
    .await
    .map_err(|err| err.to_string())?
}

fn spawn_image_decode(tx: &mpsc::Sender<AppMsg>, path: PathBuf) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = decode_image(path.clone()).await;
        let _ = tx.send(AppMsg::ImageDecoded { path, result });
    });
}
```

When the main loop receives the message, remove the path from `pending_images`. On success, call `picker.new_resize_protocol(image)`, evict one arbitrary non-matching entry if the cache already has 32 entries, and insert the protocol. On failure, keep the alt placeholder and do not show a persistent document load error.

- [ ] **Step 4: Run complete tests and commit**

Run: `cargo test --all-targets`

Expected: all tests pass.

```sh
git add src/main.rs src/app.rs src/ui/preview.rs src/watcher.rs
git commit -m "perf: decode preview images off the UI thread"
```

---

### Task 4: Measure parser cost and obey the 50 ms gate

**Files:**
- Create when threshold is reached: `src/document_loader.rs`
- Modify when threshold is reached: `src/main.rs`, `src/app.rs`, `src/markdown.rs`, `src/wikilink.rs`
- Create: `docs/performance/2026-07-11-parser-measurement.md`
- Test: release-mode measurement plus existing parser tests

**Interfaces:**
- Consumes: `markdown::parse_full_with`, WikiLink rewrite, `RenderConfig`, and tree index.
- Produces: a recorded release measurement; `document_loader::parse` only when median time is at least 50 ms.

- [ ] **Step 1: Generate a deterministic 10,000-line fixture outside the repository and measure five release runs**

Add this temporary ignored test to `src/markdown.rs`:

```rust
#[test]
#[ignore]
fn measure_large_markdown_parse() {
    let group = "# Heading\n\nParagraph with **bold** and [[Target]].\n\n~~~rust\nfn main() {}\n~~~\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let content = group.repeat(2_000);
    let started = std::time::Instant::now();
    let parsed = parse_full_with(&content, &RenderConfig::default(), None);
    let elapsed = started.elapsed().as_millis();
    assert!(!parsed.lines.is_empty());
    eprintln!("parser_elapsed_ms={elapsed}");
}
```

Run:

```sh
cargo test --release measure_large_markdown_parse -- --ignored --nocapture
```

Repeat five times and record all values plus the median.

- [ ] **Step 2: Write the measurement report with literal evidence**

Use `apply_patch` to create
`docs/performance/2026-07-11-parser-measurement.md`. Include the exact five
`parser_elapsed_ms` values printed in Step 1, their numeric median, the fixed
`50 ms` threshold, and exactly one decision: `keep synchronous cache` when the
median is below 50, otherwise `offload rewrite/parse/highlight with
spawn_blocking`. Do not leave symbolic values or both decisions in the report.

- [ ] **Step 3a: If the median is below 50 ms, remove the temporary ignored benchmark and commit only the report**

Run: `cargo test --all-targets`

```sh
git add docs/performance/2026-07-11-parser-measurement.md
git commit -m "docs: record markdown parser measurement"
```

- [ ] **Step 3b: If the median is at least 50 ms, write a failing loader equivalence test**

```rust
#[tokio::test]
async fn background_parse_matches_direct_parse() {
    let content = "# Title\n\n```rust\nfn main() {}\n```".to_string();
    let context = DocumentParseContext {
        render: RenderConfig::default(),
        tree_index: HashMap::new(),
        base_dir: None,
    };
    let background = parse_document(content.clone(), context.clone()).await.unwrap();
    let direct = markdown::parse_full_with(&content, &context.render, context.base_dir.as_deref());
    assert_eq!(flatten(&background.lines), flatten(&direct.lines));
}
```

Run: `cargo test document_loader::tests::background_parse_matches_direct_parse`

Expected: compilation fails because `document_loader` does not exist.

- [ ] **Step 4b: Implement only the measured parser offload**

Define:

```rust
#[derive(Clone)]
pub(crate) struct DocumentParseContext {
    pub render: RenderConfig,
    pub tree_index: HashMap<String, PathBuf>,
    pub base_dir: Option<PathBuf>,
}

pub(crate) async fn parse_document(
    content: String,
    context: DocumentParseContext,
) -> Result<ParseResult, tokio::task::JoinError> {
    tokio::task::spawn_blocking(move || {
        let rewritten = wikilink::rewrite(
            &content,
            Some(&context.tree_index),
            context.base_dir.as_deref(),
        );
        markdown::parse_full_with(&rewritten, &context.render, context.base_dir.as_deref())
    }).await
}
```

Add the context snapshot and cache installation methods to `App`:

```rust
pub(crate) fn document_parse_context(&mut self) -> DocumentParseContext {
    self.ensure_tree_index();
    DocumentParseContext {
        render: self.render_cfg.clone(),
        tree_index: self.tree_index.clone().unwrap_or_default(),
        base_dir: self.base_dir.clone(),
    }
}

pub(crate) fn install_parsed(&mut self, parsed: ParseResult) {
    self.cached_parse = Some(Rc::new(parsed));
}
```

Snapshot the context before spawning the document load. Carry the parsed result
in the success message and call `install_parsed` after `set_content`; do not add
cancellation, retries, or a general job abstraction.

- [ ] **Step 5: Run final verification and commit the threshold branch**

Run:

```sh
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

If Step 3b/4b was used:

```sh
git add src/document_loader.rs src/main.rs src/app.rs src/markdown.rs src/wikilink.rs docs/performance/2026-07-11-parser-measurement.md
git commit -m "perf: parse large documents off the UI thread"
```
