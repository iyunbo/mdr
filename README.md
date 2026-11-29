# mdr — markdown reader for builder

A terminal markdown reader with vi-style keybindings.

![mdr screenshot](docs/assets/screenshot.png)

## Features

- Browse a directory tree, preview markdown files in a side panel
- Pretty rendering: headings with underlines, styled inline code, aligned tables with borders, italics/bold
- Task lists, block quotes, horizontal rules, raw HTML text, and nested inline styles remain visible
- Syntax-highlighted fenced code blocks via `syntect` (200+ languages); falls back to a single color for unknown languages
- PNG, JPEG, GIF, and WebP images via the Kitty graphics protocol (Kitty / Ghostty / WezTerm); other terminals show an alt-text placeholder
- Vi-style keys: `j`/`k`, count prefixes (`5j`, `12k`), `gg`/`G`, `:N` line jump, `/` and `Ctrl+r` search, `n`/`N` repeat
- Long lines wrap to the terminal width; navigation and mouse links follow the wrapped rows
- Follow markdown links between files: `Tab` / `Shift+Tab` selects, `Enter` opens the target. Click a link with the mouse to follow it directly
- Obsidian-style `[[WikiLink]]`, `[[WikiLink|alias]]`, `[[Note#section]]` resolved against the loaded file tree
- URLs are opened in the system browser via `open` / `xdg-open`
- The open document live reloads automatically when it changes on disk
- Configurable theme and key bindings via `~/.config/mdr/config.toml`
- Async file loading with `tokio`

## Install

```sh
cargo install --path .
```

For future version tags, the release workflow builds assets for exactly these
targets:

- `aarch64-apple-darwin`
- `x86_64-apple-darwin`
- `x86_64-unknown-linux-gnu`

Check the [Releases](https://github.com/iyunbo/mdr/releases) page for assets
published with a particular tag.

## Usage

```sh
mdr                  # browse the current directory
mdr path/to/dir      # browse a directory
mdr file.md          # open a file directly
```

## Keys

| Key                | Action                                        |
|--------------------|-----------------------------------------------|
| `j` / `Down`       | move down (accepts count, e.g. `5j`)          |
| `k` / `Up`         | move up                                       |
| `gg`               | jump to first line (`5gg` = jump to line 5)   |
| `G`                | jump to last line                             |
| `:N`               | jump to line N (e.g. `:42<Enter>`)            |
| `Ctrl+d` / `Ctrl+u` | half-page down / up                          |
| `Ctrl+f` / `Ctrl+b` | full page down / up                          |
| `Enter` / `l` / `Right` | activate (open file, expand dir, or follow selected link) |
| `h` / `Left`       | back / collapse directory                     |
| `Tab` / `Shift+Tab`| select next / previous link in the preview    |
| `Ctrl+O` / `[`     | navigate back through opened files            |
| `Ctrl+]` / `]`     | navigate forward through opened files (some terminals swallow `Ctrl+]` — `]` always works) |
| `/` / `Ctrl+r`     | search forward / backward                     |
| `n` / `N`          | repeat last search same / opposite direction  |
| `v`                | toggle copy mode in an open document          |
| `?` / `F1`         | show active keyboard shortcuts                |
| `Esc`              | close help, exit copy mode, or cancel a prompt |
| `q`, `Ctrl+C`      | quit                                          |

Press `?` or `F1` to see your active shortcuts. Use the arrow keys to
scroll and `Esc` to close help. An explicit `search_backward` binding in
your config still takes effect.

To copy text, press `v`, drag to select, then use your terminal's copy
shortcut. Copy mode hides line numbers and lets the terminal handle the
mouse. Press `Esc` or `v` to return to reading.

Use `Tab` or `Shift+Tab` to cycle through links in the preview. Press `Enter`
or click a link to open it. Anchors
(`file.md#section`) strip to the file path. URLs are launched via the system
browser (`open` on macOS, `xdg-open` on Linux). Obsidian wiki-links resolve
by searching the loaded file tree for a matching `.md` filename
(case-insensitive). Because the tree is loaded lazily, nested WikiLinks become
vault-wide only after their directories have been loaded or expanded. When no
tree is loaded, they fall back to a path relative to the current file.

## Config

`~/.config/mdr/config.toml` — every field is optional, and omitted values keep
their defaults. Malformed TOML and unknown or invalid actions, keys, colors, or
syntax themes produce warnings. The first warning appears in the status line;
all warnings are printed to stderr. When different actions normalize to the
same key, mdr warns and the first action in its fixed action order keeps
ownership.

```toml
[theme]
heading_color = "blue"
code_color = "green"
line_number_color = "darkgray"   # default
show_line_numbers = true         # default
image_height = 12                # default — rows reserved per inline image
syntax_highlight = true          # default — set false to disable code-block highlighting
syntax_theme = "base16-ocean.dark"  # any syntect built-in theme name

[ui]
mouse = true             # default — enables mouse navigation while reading

[keys]
quit = "Q"               # string form
down = ["j", "Down"]     # array form (multiple bindings)
```

### Syntax highlight themes

Built-in themes ship with `syntect` and include `base16-ocean.dark` (default,
designed for dark terminals), `base16-ocean.light`, `base16-eighties.dark`,
`base16-mocha.dark`, `InspiredGitHub`, `Solarized (dark)`, `Solarized (light)`.
The defaults assume a **dark terminal background** — on a light background
prefer `InspiredGitHub` or `Solarized (light)`. Set `syntax_highlight = false`
to revert to the single-color `code_color` rendering.

## License

Licensed under the [MIT License](LICENSE).
