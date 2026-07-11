# Markdown parser release measurement

Date: 2026-07-11

## Fixture and measured path

The temporary ignored release-only test used this literal fixture and asserted
the logical-line total before timing:

````rust
let group = "# Heading\n\nParagraph with **bold** and [[Target]].\n\n```rust\nfn main() {}\n```\n\n- list item\nFinal line.\n";
assert_eq!(group.lines().count(), 10);
let content = group.repeat(1_000);
assert_eq!(content.lines().count(), 10_000);
````

The ten-line group contains a fenced Rust block. The timed region exercised a
cache-miss equivalent of the current synchronous path:

```rust
let started = std::time::Instant::now();
let rewritten = crate::wikilink::rewrite(&content, None, None);
let parsed = parse_full_with(&rewritten, &RenderConfig::default(), None);
let elapsed = started.elapsed().as_millis();
```

`RenderConfig::default()` has syntax highlighting enabled, so the fenced Rust
body went through syntax highlighting.

## Machine and command

- CPU: Apple M4
- Architecture: arm64
- OS: macOS 26.5.2 (build 25F84)
- Rust: `rustc 1.95.0 (59807616e 2026-04-14) (Homebrew)`
- Cargo: `cargo 1.95.0 (f2d3ce0bd 2026-03-21) (Homebrew)`
- Working directory: `/Users/verrerie/git/mdr/.worktrees/mdr-quality-improvements`

Each run was executed separately and serially with the same command:

```sh
cargo test --release measure_large_markdown_parse -- --ignored --nocapture
```

## Results

The exact printed values, in run order, were:

1. `parser_elapsed_ms=48`
2. `parser_elapsed_ms=26`
3. `parser_elapsed_ms=26`
4. `parser_elapsed_ms=25`
5. `parser_elapsed_ms=26`

Numeric median: **26 ms**

Threshold: **50 ms**

## Decision

**keep synchronous cache**
