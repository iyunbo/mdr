use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Rewrite Obsidian-style `[[WikiLink]]` syntax inside `content` into
/// standard CommonMark `[text](path)` links so the regular markdown parser
/// can handle them.
///
/// Supported forms:
/// - `[[Foo]]`           → `[Foo](path)`
/// - `[[Foo|Display]]`   → `[Display](path)`
/// - `[[Foo#section]]`   → `[Foo#section](path)`  (anchor kept in display)
/// - `[[Foo.md]]`        → `[Foo](path)`          (`.md` stripped from display)
///
/// Targets are resolved via `tree_index` (a lower-cased file-stem → absolute
/// path map built once from the file tree). When the index lacks the name or
/// is `None`, the link target falls back to `<base_dir>/<name>.md`. Wiki-links
/// inside fenced code blocks or inline code spans are left untouched.
pub fn rewrite(
    content: &str,
    tree_index: Option<&HashMap<String, PathBuf>>,
    base_dir: Option<&Path>,
) -> String {
    let mut out = String::with_capacity(content.len());
    let mut in_fence: Option<(u8, usize)> = None;
    let mut inline_ticks: Option<usize> = None;
    let mut source_offset = 0;
    for line in content.split_inclusive('\n') {
        let remaining = &content[source_offset..];
        source_offset += line.len();
        let trimmed = line.trim_start();
        let delimiter = fence_delimiter(trimmed);
        if inline_ticks.is_none()
            && in_fence.is_none()
            && let Some(opening) = delimiter
        {
            in_fence = Some(opening);
            out.push_str(line);
            continue;
        }
        if let Some((opening_marker, opening_len)) = in_fence {
            if let Some((marker, run_len)) = delimiter
                && marker == opening_marker
                && run_len >= opening_len
            {
                in_fence = None;
            }
            out.push_str(line);
            continue;
        }
        rewrite_line(
            line,
            remaining,
            tree_index,
            base_dir,
            &mut inline_ticks,
            &mut out,
        );
    }
    out
}

fn fence_delimiter(line: &str) -> Option<(u8, usize)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let run_len = line.bytes().take_while(|byte| *byte == marker).count();
    (run_len >= 3).then_some((marker, run_len))
}

fn rewrite_line(
    line: &str,
    remaining: &str,
    tree_index: Option<&HashMap<String, PathBuf>>,
    base_dir: Option<&Path>,
    inline_ticks: &mut Option<usize>,
    out: &mut String,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'`' {
            let run_len = bytes[i..].iter().take_while(|byte| **byte == b'`').count();
            match *inline_ticks {
                None if has_inline_closer(&remaining[i + run_len..], run_len) => {
                    *inline_ticks = Some(run_len);
                }
                None => {}
                Some(opening_len) if opening_len == run_len => *inline_ticks = None,
                Some(_) => {}
            }
            out.push_str(&line[i..i + run_len]);
            i += run_len;
            continue;
        }
        if inline_ticks.is_none()
            && c == b'['
            && bytes.get(i + 1) == Some(&b'[')
            && let Some((inner_len, replacement)) =
                parse_wikilink(&line[i + 2..], tree_index, base_dir)
        {
            out.push_str(&replacement);
            i += 2 + inner_len + 2;
            continue;
        }
        // Copy one full UTF-8 char. `[` and backtick are ASCII so all branches
        // above are safe at this byte position.
        let next = line[i..]
            .char_indices()
            .nth(1)
            .map(|(j, _)| i + j)
            .unwrap_or(line.len());
        out.push_str(&line[i..next]);
        i = next;
    }
}

fn has_inline_closer(after_open: &str, opening_len: usize) -> bool {
    let mut at_line_start = false;
    let mut consumed = 0;
    for segment in after_open.split_inclusive('\n') {
        if at_line_start {
            // Inline code cannot cross a paragraph break. A fence-like run is
            // a hard boundary only when it has a matching block-fence close;
            // this keeps an unpaired mismatched run literal inside an otherwise
            // valid multiline code span without looking through real fences.
            if segment.trim_matches(['\r', '\n']).trim().is_empty() {
                return false;
            }

            if let Some(opening_fence) = fence_delimiter(segment.trim_start())
                && has_matching_fence(&after_open[consumed + segment.len()..], opening_fence)
            {
                return false;
            }
        }

        if contains_backtick_run(segment, opening_len) {
            return true;
        }
        consumed += segment.len();
        at_line_start = segment.ends_with('\n');
    }
    false
}

fn contains_backtick_run(source: &str, expected_len: usize) -> bool {
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let run_len = bytes[i..].iter().take_while(|byte| **byte == b'`').count();
        if run_len == expected_len {
            return true;
        }
        i += run_len;
    }
    false
}

fn has_matching_fence(after_open: &str, (opening_marker, opening_len): (u8, usize)) -> bool {
    after_open.split_inclusive('\n').any(|line| {
        let trimmed = line.trim_start();
        let Some((marker, run_len)) = fence_delimiter(trimmed) else {
            return false;
        };
        marker == opening_marker && run_len >= opening_len && trimmed[run_len..].trim().is_empty()
    })
}

/// Try to parse a wiki-link body that follows `[[`. Returns `(inner_len, replacement)`
/// where `inner_len` is the byte length of the inner text between `[[` and `]]`
/// (the `]]` itself is NOT included in the count — the caller adds 2 for it).
fn parse_wikilink(
    after_open: &str,
    tree_index: Option<&HashMap<String, PathBuf>>,
    base_dir: Option<&Path>,
) -> Option<(usize, String)> {
    let close = after_open.find("]]")?;
    let inner = &after_open[..close];
    if inner.contains('\n') || inner.is_empty() {
        return None;
    }
    let (target_part, alias_part) = match inner.split_once('|') {
        Some((t, a)) => (t.trim(), Some(a.trim())),
        None => (inner.trim(), None),
    };
    if target_part.is_empty() {
        return None;
    }
    let (file_part, anchor) = match target_part.split_once('#') {
        Some((f, a)) => (f.trim(), Some(a.trim())),
        None => (target_part, None),
    };
    let file_stem = strip_markdown_extension(file_part);
    if file_stem.is_empty() {
        return None;
    }

    let resolved = tree_index
        .and_then(|idx| idx.get(&file_stem.to_lowercase()).cloned())
        .or_else(|| base_dir.map(|d| d.join(format!("{}.md", file_stem))));

    let target_for_link = match resolved {
        Some(p) => p.to_string_lossy().into_owned(),
        None => format!("{}.md", file_stem),
    };

    let display = match alias_part {
        Some(a) if !a.is_empty() => a.to_string(),
        _ => match anchor {
            Some(sec) if !sec.is_empty() => format!("{}#{}", file_stem, sec),
            _ => file_stem.to_string(),
        },
    };

    let escaped_display = escape_link_text(&display);
    let escaped_target = escape_link_target(&target_for_link);
    Some((close, format!("[{}]({})", escaped_display, escaped_target)))
}

fn strip_markdown_extension(path: &str) -> &str {
    [".markdown", ".md"]
        .into_iter()
        .find_map(|extension| {
            path.get(path.len().checked_sub(extension.len())?..)
                .filter(|suffix| suffix.eq_ignore_ascii_case(extension))
                .map(|_| &path[..path.len() - extension.len()])
        })
        .unwrap_or(path)
}

fn escape_link_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(']', "\\]")
        .replace('[', "\\[")
}

fn escape_link_target(s: &str) -> String {
    // Angle-bracket form for URLs that contain whitespace or parens.
    // CommonMark angle-bracket targets cannot contain `>`; paths with `>` are
    // exotic enough to leave un-escaped (worst case the link doesn't resolve).
    if s.contains(' ') || s.contains('(') || s.contains(')') {
        format!("<{}>", s)
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(pairs: &[(&str, &str)]) -> HashMap<String, PathBuf> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_lowercase(), PathBuf::from(v)))
            .collect()
    }

    #[test]
    fn rewrites_simple_wikilink_to_markdown_link() {
        let out = rewrite("see [[Foo]] later", None, Some(Path::new("/d")));
        assert_eq!(out, "see [Foo](/d/Foo.md) later");
    }

    #[test]
    fn rewrites_alias_with_pipe() {
        let out = rewrite("read [[Foo|the doc]]!", None, Some(Path::new("/d")));
        assert_eq!(out, "read [the doc](/d/Foo.md)!");
    }

    #[test]
    fn keeps_anchor_in_display_strips_from_target() {
        let out = rewrite("see [[Notes#intro]]", None, Some(Path::new("/d")));
        assert_eq!(out, "see [Notes#intro](/d/Notes.md)");
    }

    #[test]
    fn accepts_explicit_md_extension() {
        let out = rewrite("see [[Foo.md]]", None, Some(Path::new("/d")));
        assert_eq!(out, "see [Foo](/d/Foo.md)");
    }

    #[test]
    fn skips_inside_inline_code() {
        let out = rewrite(
            "plain [[A]] but `code [[B]] here` and [[C]]",
            None,
            Some(Path::new("/d")),
        );
        assert_eq!(
            out,
            "plain [A](/d/A.md) but `code [[B]] here` and [C](/d/C.md)"
        );
    }

    #[test]
    fn multi_backtick_inline_code_protects_wikilinks() {
        let out = rewrite(
            "``code ` [[Hidden]]`` and [[Shown]]",
            None,
            Some(Path::new("/d")),
        );
        assert!(out.contains("``code ` [[Hidden]]``"));
        assert!(out.contains("[Shown](/d/Shown.md)"));
    }

    #[test]
    fn inline_code_closes_only_with_an_equal_backtick_run() {
        let out = rewrite(
            "``code ``` [[StillHidden]]`` and [[Shown]]",
            None,
            Some(Path::new("/d")),
        );
        assert!(out.contains("``code ``` [[StillHidden]]``"));
        assert!(out.contains("[Shown](/d/Shown.md)"));
    }

    #[test]
    fn multiline_single_backtick_code_protects_wikilinks() {
        let out = rewrite(
            "`code\n[[Hidden]]\ncontinued` and [[Shown]]",
            None,
            Some(Path::new("/d")),
        );
        assert_eq!(
            out,
            "`code\n[[Hidden]]\ncontinued` and [Shown](/d/Shown.md)"
        );
    }

    #[test]
    fn multiline_double_backtick_code_protects_wikilinks() {
        let out = rewrite(
            "``code\n[[Hidden]]\ncontinued`` and [[Shown]]",
            None,
            Some(Path::new("/d")),
        );
        assert_eq!(
            out,
            "``code\n[[Hidden]]\ncontinued`` and [Shown](/d/Shown.md)"
        );
    }

    #[test]
    fn unmatched_single_backtick_does_not_hide_following_wikilinks() {
        let out = rewrite("`unmatched\n[[Shown]]\n", None, Some(Path::new("/d")));
        assert_eq!(out, "`unmatched\n[Shown](/d/Shown.md)\n");
    }

    #[test]
    fn unmatched_double_backtick_does_not_hide_following_wikilinks() {
        let out = rewrite("``unmatched\n[[Shown]]\n", None, Some(Path::new("/d")));
        assert_eq!(out, "``unmatched\n[Shown](/d/Shown.md)\n");
    }

    #[test]
    fn inline_closer_lookahead_stops_at_a_blank_paragraph_boundary() {
        let out = rewrite(
            "`unmatched\n[[First]]\n\nlater` and [[Second]]\n",
            None,
            Some(Path::new("/d")),
        );
        assert_eq!(
            out,
            "`unmatched\n[First](/d/First.md)\n\nlater` and [Second](/d/Second.md)\n"
        );
    }

    #[test]
    fn unmatched_inline_run_does_not_steal_a_later_fenced_block() {
        let md = "`unmatched\n[[Shown]]\n```text\n[[Hidden]]\n```\n[[After]]\n";
        let out = rewrite(md, None, Some(Path::new("/d")));
        assert_eq!(
            out,
            "`unmatched\n[Shown](/d/Shown.md)\n```text\n[[Hidden]]\n```\n[After](/d/After.md)\n"
        );
    }

    #[test]
    fn fence_like_mismatched_run_does_not_steal_multiline_inline_code() {
        let out = rewrite(
            "``code\n```\n[[Hidden]]\ncontinued`` and [[Shown]]",
            None,
            Some(Path::new("/d")),
        );
        assert_eq!(
            out,
            "``code\n```\n[[Hidden]]\ncontinued`` and [Shown](/d/Shown.md)"
        );
    }

    #[test]
    fn skips_inside_fenced_code_block() {
        let md = "before [[A]]\n```\nverbatim [[B]] kept\n```\nafter [[C]]\n";
        let out = rewrite(md, None, Some(Path::new("/d")));
        assert!(out.contains("[A](/d/A.md)"));
        assert!(out.contains("verbatim [[B]] kept"));
        assert!(out.contains("[C](/d/C.md)"));
    }

    #[test]
    fn mismatched_fence_marker_does_not_close_block() {
        let md = "````md\n[[Hidden]]\n~~~\n[[StillHidden]]\n```\n[[AlsoHidden]]\n````\n[[Shown]]\n";
        let out = rewrite(md, None, Some(Path::new("/d")));
        assert!(out.contains("[[Hidden]]"));
        assert!(out.contains("[[StillHidden]]"));
        assert!(out.contains("[[AlsoHidden]]"));
        assert!(out.contains("[Shown](/d/Shown.md)"));
    }

    #[test]
    fn longer_matching_fence_run_closes_block() {
        let md = "```md\n[[Hidden]]\n````\n[[Shown]]\n";
        let out = rewrite(md, None, Some(Path::new("/d")));
        assert!(out.contains("[[Hidden]]"));
        assert!(out.contains("[Shown](/d/Shown.md)"));
    }

    #[test]
    fn resolves_via_tree_index_case_insensitively() {
        let map = idx(&[("readme", "/n/sub/readme.md")]);
        let out = rewrite("[[ReadMe]]", Some(&map), Some(Path::new("/n")));
        assert!(out.contains("/n/sub/readme.md"), "got: {out}");
    }

    #[test]
    fn falls_back_to_base_dir_when_no_tree_match() {
        let map: HashMap<String, PathBuf> = HashMap::new();
        let out = rewrite("[[Missing]]", Some(&map), Some(Path::new("/base")));
        assert_eq!(out, "[Missing](/base/Missing.md)");
    }

    #[test]
    fn malformed_wikilinks_left_alone() {
        assert_eq!(rewrite("see [[Foo", None, None), "see [[Foo");
        assert_eq!(rewrite("see [[Fo\no]] x", None, None), "see [[Fo\no]] x");
        assert_eq!(rewrite("[[ ]]", None, None), "[[ ]]");
    }

    #[test]
    fn target_with_space_uses_angle_brackets() {
        let out = rewrite("[[My Notes]]", None, Some(Path::new("/d")));
        assert!(out.contains("</d/My Notes.md>"), "got: {out}");
    }

    #[test]
    fn handles_multibyte_chars_around_wikilink() {
        let out = rewrite("熊 [[Foo]] 老师", None, Some(Path::new("/d")));
        assert_eq!(out, "熊 [Foo](/d/Foo.md) 老师");
    }

    #[test]
    fn explicit_markdown_extensions_are_stripped_case_insensitively() {
        assert_eq!(
            rewrite("[[README.MD]]", None, Some(Path::new("/d"))),
            "[README](/d/README.md)"
        );
        assert_eq!(
            rewrite(
                "[[Guide.MarkDown#intro|Read it]]",
                None,
                Some(Path::new("/d"))
            ),
            "[Read it](/d/Guide.md)"
        );
    }

    #[test]
    fn unsupported_markdown_extensions_are_not_stripped() {
        assert_eq!(
            rewrite("[[Notes.mkd]]", None, Some(Path::new("/d"))),
            "[Notes.mkd](/d/Notes.mkd.md)"
        );
        assert_eq!(
            rewrite("[[Notes.mdown]]", None, Some(Path::new("/d"))),
            "[Notes.mdown](/d/Notes.mdown.md)"
        );
    }
}
