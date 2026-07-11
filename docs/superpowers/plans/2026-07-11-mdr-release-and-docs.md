# mdr Release, Coverage, and Documentation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make CLI failures script-visible, publish three verified binary targets, and align coverage and user documentation with the implemented product.

**Architecture:** Return typed startup errors from one classification boundary, validate release tags before release creation, and keep documentation changes limited to behavior delivered by the preceding plans.

**Tech Stack:** Rust 2024, clap 4, GitHub Actions, taiki-e release actions, cargo-llvm-cov alias, Markdown docs.

## Global Constraints

- Publish `aarch64-apple-darwin`, `x86_64-apple-darwin`, and `x86_64-unknown-linux-gnu`.
- Reject `vX.Y.Z` tags that do not match the Cargo package version before creating a release.
- Do not add Windows packaging or a coverage percentage gate.
- Keep README concise and do not claim unsupported Markdown or image behavior.
- Configuration/workflow changes use failing structural checks before edits and the same checks after edits.

---

### Task 1: Return non-zero status for startup failures

**Files:**
- Modify: `src/main.rs:25-94`
- Modify: `src/error.rs:3-13`
- Test: `src/main.rs` inline tests and release-binary smoke check

**Interfaces:**
- Consumes: async direct-file startup from Plan 1.
- Produces: `classify_startup(&Cli) -> Result<Startup, AppError>` and process failure through `main`.

- [ ] **Step 1: Add failing tests for missing path and directory classification**

```rust
#[test]
fn missing_cli_path_is_an_error() {
    let cli = Cli { path: Some(PathBuf::from("/definitely/missing/mdr.md")) };
    let err = classify_startup(&cli).unwrap_err();
    assert!(err.to_string().contains("Path does not exist"));
}

#[test]
fn existing_directory_is_classified_for_browsing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        classify_startup(&Cli { path: Some(dir.path().to_path_buf()) }).unwrap(),
        Startup::Directory(_)
    ));
}
```

- [ ] **Step 2: Run focused tests and verify RED**

Run: `cargo test tests::missing_cli_path_is_an_error && cargo test tests::existing_directory_is_classified_for_browsing`

Expected: `Startup` and `classify_startup` are undefined.

- [ ] **Step 3: Implement one startup classification boundary**

```rust
#[derive(Debug)]
enum Startup {
    File(PathBuf),
    Directory(PathBuf),
}

fn classify_startup(cli: &Cli) -> Result<Startup, AppError> {
    let path = cli.path.clone().unwrap_or(std::env::current_dir()?);
    if path.is_file() {
        Ok(Startup::File(path))
    } else if path.is_dir() {
        Ok(Startup::Directory(path))
    } else {
        Err(AppError::Other(format!("Path does not exist: {}", path.display())))
    }
}
```

Move operational startup into `async fn run_cli(cli: Cli) -> Result<(), Box<dyn std::error::Error>>`. `main` propagates errors instead of printing and returning `Ok(())`. Keep terminal restoration after `run` returns.

- [ ] **Step 4: Verify the real binary returns failure**

Run:

```sh
cargo build --release
set +e
target/release/mdr /definitely/missing/mdr.md
rc=$?
set -e
test "$rc" -ne 0
```

Expected: the final assertion exits 0 because `mdr` returned non-zero.

- [ ] **Step 5: Run full tests and commit**

Run: `cargo test --all-targets`

```sh
git add src/main.rs src/error.rs
git commit -m "fix: return failure for invalid startup paths"
```

---

### Task 2: Validate release versions and publish three targets

**Files:**
- Modify: `.github/workflows/release.yml:13-42`
- Test: structural shell assertions and `cargo metadata`

**Interfaces:**
- Consumes: pushed tag and Cargo package metadata.
- Produces: `validate` job, gated `create-release`, and three-entry upload matrix.

- [ ] **Step 1: Run failing structural assertions against the current workflow**

Run:

```sh
! rg -q 'x86_64-apple-darwin' .github/workflows/release.yml
! rg -q 'x86_64-unknown-linux-gnu' .github/workflows/release.yml
! rg -q 'cargo metadata --no-deps' .github/workflows/release.yml
```

Expected: all three negative assertions exit 0, proving the entries are absent.

- [ ] **Step 2: Add a validation job before release creation**

```yaml
  validate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - shell: bash
        run: |
          version=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[0].version')
          tag_version=${GITHUB_REF_NAME#v}
          test "$tag_version" = "$version" || {
            echo "tag $GITHUB_REF_NAME does not match Cargo version $version" >&2
            exit 1
          }
```

Set `create-release.needs: validate` and keep `upload.needs: create-release`.

- [ ] **Step 3: Expand the upload matrix**

```yaml
        include:
          - target: aarch64-apple-darwin
            os: macos-latest
          - target: x86_64-apple-darwin
            os: macos-latest
          - target: x86_64-unknown-linux-gnu
            os: ubuntu-latest
```

- [ ] **Step 4: Verify workflow structure**

Run:

```sh
rg -q 'x86_64-apple-darwin' .github/workflows/release.yml
rg -q 'x86_64-unknown-linux-gnu' .github/workflows/release.yml
rg -q 'cargo metadata --no-deps' .github/workflows/release.yml
rg -q 'needs: validate' .github/workflows/release.yml
cargo metadata --no-deps --format-version 1 | jq -e '.packages[0].version == "0.4.6"'
```

If `actionlint` exists, also run `actionlint .github/workflows/release.yml`; do not install it in this task.

- [ ] **Step 5: Commit release coverage**

```sh
git add .github/workflows/release.yml
git commit -m "ci: publish macOS and Linux release binaries"
```

---

### Task 3: Include tested UI and main code in coverage

**Files:**
- Modify: `.cargo/config.toml:1-3`
- Test: cargo alias expansion and coverage when local LLVM tools exist

**Interfaces:**
- Consumes: existing inline main/UI tests.
- Produces: `coverage = "llvm-cov"` without wholesale exclusions.

- [ ] **Step 1: Prove the current alias excludes tested modules**

Run: `rg -q 'ignore-filename-regex.*ui/.*main' .cargo/config.toml`

Expected: exit 0.

- [ ] **Step 2: Replace the alias**

```toml
[alias]
coverage = "llvm-cov"
```

- [ ] **Step 3: Verify the exclusion is gone**

Run:

```sh
! rg -q 'ignore-filename-regex' .cargo/config.toml
cargo test --all-targets
```

Then run `cargo coverage --summary-only`. If it reports missing `llvm-tools-preview`, record that exact limitation; do not modify the Rust toolchain without permission.

- [ ] **Step 4: Commit coverage configuration**

```sh
git add .cargo/config.toml
git commit -m "test: include UI and main in coverage"
```

---

### Task 4: Align README and historical design documents

**Files:**
- Modify: `README.md`
- Modify: `docs/superpowers/specs/2026-04-10-mdr-design.md:1-8`
- Modify: `docs/superpowers/plans/2026-04-10-mdr-implementation.md:1-12`
- Test: documentation assertions plus CLI help smoke check

**Interfaces:**
- Consumes: behavior delivered by all preceding plans.
- Produces: accurate feature/config/release documentation and historical banners.

- [ ] **Step 1: Run failing documentation assertions before editing**

Run:

```sh
! rg -q 'live reload|live-reload' README.md
! rg -q 'x86_64-unknown-linux-gnu' README.md
! rg -q 'Historical learning artifact' docs/superpowers/specs/2026-04-10-mdr-design.md
! rg -q 'Historical learning artifact' docs/superpowers/plans/2026-04-10-mdr-implementation.md
```

Expected: all assertions exit 0 because the statements are absent.

- [ ] **Step 2: Update README with only shipped behavior**

Add these feature bullets:

```markdown
- Long lines wrap to the terminal width; navigation and mouse links follow the wrapped rows.
- The open document reloads automatically when it changes on disk.
- Common task lists, block quotes, rules, raw HTML text, and nested inline styles remain visible.
```

In Install, list the three exact prebuilt targets and retain `cargo install --path .`. In Config, state that every field is optional, invalid entries produce warnings, and duplicate keys keep the first action in documented action order. State that images support PNG, JPEG, GIF, and WebP.

- [ ] **Step 3: Mark the original learning documents as historical**

Add immediately below each title:

```markdown
> **Historical learning artifact:** This document records the original 2026-04-10 build path. It is not the current implementation tracker; use the dated quality-improvement spec and plans for current work.
```

- [ ] **Step 4: Verify documentation and the full product**

Run:

```sh
rg -q 'live reload|live-reload' README.md
rg -q 'x86_64-unknown-linux-gnu' README.md
rg -q 'Historical learning artifact' docs/superpowers/specs/2026-04-10-mdr-design.md
rg -q 'Historical learning artifact' docs/superpowers/plans/2026-04-10-mdr-implementation.md
target/release/mdr --help
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
git diff --check
```

Expected: all commands exit 0.

- [ ] **Step 5: Commit documentation alignment**

```sh
git add README.md docs/superpowers/specs/2026-04-10-mdr-design.md docs/superpowers/plans/2026-04-10-mdr-implementation.md
git commit -m "docs: align usage and release documentation"
```

---

### Task 5: Final cross-plan verification

**Files:**
- Verify only; if a command exposes a regression, return to that task's red-green cycle.

**Interfaces:**
- Consumes: all commits from the four plans.
- Produces: one evidence-backed final status.

- [ ] **Step 1: Run the complete verification suite**

```sh
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
git diff --check
git status --short --branch
```

Expected: formatting/lint/build exit 0, all tests pass, diff check is clean, and no uncommitted files remain.

- [ ] **Step 2: Re-run product-specific structural checks**

```sh
! cargo tree -e features -i tokio | rg 'tokio feature "(net|signal|process)"'
! cargo tree -e features -i image | rg 'image feature "(avif|exr|tiff)"'
rg -q 'x86_64-apple-darwin' .github/workflows/release.yml
rg -q 'x86_64-unknown-linux-gnu' .github/workflows/release.yml
```

Expected: all assertions exit 0.

- [ ] **Step 3: Report test count, build result, parser median/decision, release targets, dependency feature result, and coverage status**

Do not claim coverage if `cargo coverage` was blocked by missing `llvm-tools-preview`.
