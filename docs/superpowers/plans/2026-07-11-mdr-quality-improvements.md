# mdr Quality Improvements Execution Index

> **For agentic workers:** Execute the four plans below in order. Each plan is independently testable and ends with a clean commit.

**Goal:** Deliver the approved 2026-07-10 quality-improvements spec without combining unrelated changes into one review unit.

**Approved spec:** `docs/superpowers/specs/2026-07-10-mdr-quality-improvements-design.md`

## Execution Order

1. `2026-07-11-mdr-load-and-layout.md`
   - Transactional document loading
   - Wrapped-row/CJK display mapping
   - `usize` scrolling and navigation integration
2. `2026-07-11-mdr-config-and-markdown.md`
   - Partial config defaults and deterministic validation
   - Nested styles and low-cost Markdown events
   - Path and WikiLink correctness
3. `2026-07-11-mdr-responsiveness-and-dependencies.md`
   - Dependency feature reduction
   - Background image decoding
   - Measured parser-offload decision
4. `2026-07-11-mdr-release-and-docs.md`
   - CLI exit behavior
   - Three-target releases and version validation
   - Coverage and documentation alignment

## Cross-Plan Gates

- Run `cargo test --all-targets` after every task.
- Run formatting, full tests, Clippy, and release build after every plan.
- Do not begin the next plan with a dirty worktree.
- If the parser benchmark is below the approved 50 ms threshold, record the
  number and do not add asynchronous parser state.
- Configuration-only workflow edits use a failing structural assertion before
  the edit, then the same assertion as verification afterward.

## Approved Spec Coverage

| Spec section | Owning plan/task |
|---|---|
| Transactional document loading and async startup | Load/Layout Tasks 3-4 |
| Wrapped-row, CJK, image, link, and large-scroll mapping | Load/Layout Tasks 1-2 |
| Partial config and deterministic warnings | Config/Markdown Tasks 1-2 |
| Nested styles and low-cost Markdown events | Config/Markdown Task 3 |
| Extensions and WikiLink delimiter handling | Config/Markdown Task 4 |
| Dependency features and background image decode | Responsiveness Tasks 1-3 |
| Measured parser-offload decision | Responsiveness Task 4 |
| CLI exit status | Release/Docs Task 1 |
| Three-target release and tag/version validation | Release/Docs Task 2 |
| Coverage exclusions | Release/Docs Task 3 |
| README and historical document alignment | Release/Docs Task 4 |
| Full verification and evidence handoff | Release/Docs Task 5 |
