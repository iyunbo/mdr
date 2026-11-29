use crate::config::Config;
use crossterm::event::{KeyCode, KeyModifiers};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Quit,
    Down,
    Up,
    Top,
    Bottom,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Activate,
    Back,
    SearchForward,
    SearchBackward,
    RepeatNext,
    RepeatPrev,
    LineJumpPrompt,
    NextLink,
    PrevLink,
    NavBack,
    NavForward,
    CopyMode,
    Help,
}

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
        ("copy_mode", Action::CopyMode),
        ("help", Action::Help),
    ];
}

pub type KeyCombo = (KeyCode, KeyModifiers);

/// Normalize a (KeyCode, KeyModifiers) pair so character keys never
/// carry the SHIFT modifier — the case is already encoded in the char,
/// but terminals report shifted ASCII as `Char('G') + SHIFT` on most
/// platforms which would otherwise miss a `G` keymap entry.
pub fn normalize_combo(code: KeyCode, mods: KeyModifiers) -> KeyCombo {
    if code == KeyCode::BackTab {
        return (KeyCode::Tab, mods | KeyModifiers::SHIFT);
    }
    let mut m = mods;
    if matches!(code, KeyCode::Char(_)) {
        m.remove(KeyModifiers::SHIFT);
    }
    (code, m)
}

/// Parse a key string. Supports plain keys (`q`, `Enter`, `Down`) and
/// modifier prefixes joined by `+` (e.g. `Ctrl+d`, `Shift+Tab`).
pub fn parse_key(s: &str) -> Option<KeyCombo> {
    let mut mods = KeyModifiers::NONE;
    let mut tokens: Vec<&str> = s.split('+').collect();
    let last = tokens.pop()?;
    if last.is_empty() && !tokens.is_empty() {
        // s ended with `+` (e.g. `Ctrl++`); not supported.
        return None;
    }
    for tok in tokens {
        match tok.trim().to_lowercase().as_str() {
            "ctrl" | "control" => mods |= KeyModifiers::CONTROL,
            "shift" => mods |= KeyModifiers::SHIFT,
            "alt" | "meta" | "opt" | "option" => mods |= KeyModifiers::ALT,
            _ => return None,
        }
    }
    let code = parse_key_code(last)?;
    Some(normalize_combo(code, mods))
}

fn parse_key_code(s: &str) -> Option<KeyCode> {
    match s {
        "Enter" | "enter" => Some(KeyCode::Enter),
        "Esc" | "esc" | "Escape" | "escape" => Some(KeyCode::Esc),
        "Up" | "up" => Some(KeyCode::Up),
        "Down" | "down" => Some(KeyCode::Down),
        "Left" | "left" => Some(KeyCode::Left),
        "Right" | "right" => Some(KeyCode::Right),
        "Tab" | "tab" => Some(KeyCode::Tab),
        "Space" | "space" => Some(KeyCode::Char(' ')),
        "Backspace" | "backspace" => Some(KeyCode::Backspace),
        "Home" | "home" => Some(KeyCode::Home),
        "End" | "end" => Some(KeyCode::End),
        "PageUp" | "pageup" => Some(KeyCode::PageUp),
        "PageDown" | "pagedown" => Some(KeyCode::PageDown),
        "F1" | "f1" => Some(KeyCode::F(1)),
        s => {
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Some(KeyCode::Char(c))
        }
    }
}

pub fn parse_action(s: &str) -> Option<Action> {
    match s {
        "quit" => Some(Action::Quit),
        "down" | "scroll_down" => Some(Action::Down),
        "up" | "scroll_up" => Some(Action::Up),
        "top" => Some(Action::Top),
        "bottom" | "end" => Some(Action::Bottom),
        "halfpage_down" | "half_page_down" => Some(Action::HalfPageDown),
        "halfpage_up" | "half_page_up" => Some(Action::HalfPageUp),
        "page_down" | "pagedown" => Some(Action::PageDown),
        "page_up" | "pageup" => Some(Action::PageUp),
        "activate" | "open" => Some(Action::Activate),
        "back" => Some(Action::Back),
        "search_forward" => Some(Action::SearchForward),
        "search_backward" => Some(Action::SearchBackward),
        "repeat_next" => Some(Action::RepeatNext),
        "repeat_prev" => Some(Action::RepeatPrev),
        "line_jump_prompt" | "goto_line" => Some(Action::LineJumpPrompt),
        "next_link" => Some(Action::NextLink),
        "prev_link" => Some(Action::PrevLink),
        "nav_back" | "history_back" => Some(Action::NavBack),
        "nav_forward" | "history_forward" => Some(Action::NavForward),
        "copy_mode" => Some(Action::CopyMode),
        "help" => Some(Action::Help),
        _ => None,
    }
}

pub fn binding_labels(keymap: &HashMap<KeyCombo, Action>, action: Action) -> Vec<String> {
    let mut labels: Vec<String> = keymap
        .iter()
        .filter(|&(_, bound_action)| *bound_action == action)
        .map(|(&(code, mods), _)| {
            let mut label = String::new();
            for (modifier, prefix) in [
                (KeyModifiers::CONTROL, "Ctrl+"),
                (KeyModifiers::ALT, "Alt+"),
                (KeyModifiers::SHIFT, "Shift+"),
            ] {
                if mods.contains(modifier) {
                    label.push_str(prefix);
                }
            }
            label.push_str(&code.to_string());
            label
        })
        .collect();
    if action == Action::Top && !keymap.contains_key(&(KeyCode::Char('g'), KeyModifiers::NONE)) {
        labels.push("gg".into());
    }
    if action == Action::Quit && !keymap.contains_key(&(KeyCode::Char('c'), KeyModifiers::CONTROL))
    {
        labels.push("Ctrl+c".into());
    }
    labels.sort_unstable();
    labels
}

pub struct KeymapResult {
    pub keymap: HashMap<KeyCombo, Action>,
    pub warnings: Vec<String>,
}

pub fn build_keymap(config: &Config) -> KeymapResult {
    let mut keymap = HashMap::new();
    let mut owners = HashMap::new();
    let mut warnings = Vec::new();

    for &(action_name, action) in Action::ALL {
        let mut configured_names: Vec<&str> = config
            .keys
            .keys()
            .filter(|name| parse_action(name) == Some(action))
            .map(String::as_str)
            .collect();
        configured_names.sort_by_key(|name| (*name != action_name, *name));

        for configured_name in configured_names {
            let binding = &config.keys[configured_name];
            for key_str in binding.as_slice() {
                let Some(combo) = parse_key(key_str) else {
                    warnings.push(format!(
                        "Invalid key '{key_str}' for action '{configured_name}'"
                    ));
                    continue;
                };
                if matches!(combo, (KeyCode::Char('1'..='9'), KeyModifiers::NONE)) {
                    warnings.push(format!(
                        "Key '{key_str}' for action '{configured_name}' is reserved for count prefixes"
                    ));
                    continue;
                }
                if let Some(&(owner_name, owner_action)) = owners.get(&combo) {
                    if owner_action != action {
                        warnings.push(format!(
                            "Duplicate key '{key_str}' for action '{configured_name}'; already owned by '{owner_name}'"
                        ));
                    }
                    continue;
                }
                keymap.insert(combo, action);
                owners.insert(combo, (action_name, action));
            }
        }
    }

    // The new default must not take a key that an existing config already uses.
    if !config.keys.contains_key("search_backward") {
        keymap
            .entry((KeyCode::Char('r'), KeyModifiers::CONTROL))
            .or_insert(Action::SearchBackward);
    }

    let mut unknown_actions: Vec<&str> = config
        .keys
        .keys()
        .filter(|name| parse_action(name).is_none())
        .map(String::as_str)
        .collect();
    unknown_actions.sort_unstable();
    warnings.extend(
        unknown_actions
            .into_iter()
            .map(|name| format!("Unknown action '{name}'")),
    );

    KeymapResult { keymap, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_key_chars_and_specials() {
        assert_eq!(
            parse_key("q"),
            Some((KeyCode::Char('q'), KeyModifiers::NONE))
        );
        assert_eq!(
            parse_key("Enter"),
            Some((KeyCode::Enter, KeyModifiers::NONE))
        );
        assert_eq!(parse_key("Esc"), Some((KeyCode::Esc, KeyModifiers::NONE)));
        assert_eq!(parse_key("Down"), Some((KeyCode::Down, KeyModifiers::NONE)));
        assert_eq!(parse_key("ab"), None);
        assert_eq!(parse_key(""), None);
    }

    #[test]
    fn test_parse_key_with_modifiers() {
        assert_eq!(
            parse_key("Ctrl+d"),
            Some((KeyCode::Char('d'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            parse_key("ctrl+u"),
            Some((KeyCode::Char('u'), KeyModifiers::CONTROL))
        );
        assert_eq!(
            parse_key("Shift+Tab"),
            Some((KeyCode::Tab, KeyModifiers::SHIFT))
        );
        assert_eq!(
            parse_key("Alt+Enter"),
            Some((KeyCode::Enter, KeyModifiers::ALT))
        );
    }

    #[test]
    fn test_normalize_strips_shift_from_char_keys() {
        // Capital G typed as Shift+g should match a 'G' binding.
        let (code, mods) = normalize_combo(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(code, KeyCode::Char('G'));
        assert_eq!(mods, KeyModifiers::NONE);
        // SHIFT is preserved on non-Char keys (e.g. Shift+Tab).
        let (code, mods) = normalize_combo(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(code, KeyCode::Tab);
        assert_eq!(mods, KeyModifiers::SHIFT);
        // Terminals can report Shift+Tab as BackTab.
        assert_eq!(
            normalize_combo(KeyCode::BackTab, KeyModifiers::SHIFT),
            (code, mods)
        );
    }

    #[test]
    fn test_build_keymap_from_default_config() {
        let cfg = Config::default();
        let result = build_keymap(&cfg);
        let map = result.keymap;
        assert_eq!(
            map.get(&(KeyCode::Char('q'), KeyModifiers::NONE)),
            Some(&Action::Quit)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('j'), KeyModifiers::NONE)),
            Some(&Action::Down)
        );
        assert_eq!(
            map.get(&(KeyCode::Down, KeyModifiers::NONE)),
            Some(&Action::Down)
        );
        assert_eq!(
            map.get(&(KeyCode::Enter, KeyModifiers::NONE)),
            Some(&Action::Activate)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('G'), KeyModifiers::NONE)),
            Some(&Action::Bottom)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('d'), KeyModifiers::CONTROL)),
            Some(&Action::HalfPageDown)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('u'), KeyModifiers::CONTROL)),
            Some(&Action::HalfPageUp)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('f'), KeyModifiers::CONTROL)),
            Some(&Action::PageDown)
        );
        assert_eq!(
            map.get(&(KeyCode::Char('b'), KeyModifiers::CONTROL)),
            Some(&Action::PageUp)
        );
        assert_eq!(
            map.get(&(KeyCode::Char(':'), KeyModifiers::NONE)),
            Some(&Action::LineJumpPrompt)
        );
        assert_eq!(
            map.get(&(KeyCode::Tab, KeyModifiers::NONE)),
            Some(&Action::NextLink)
        );
        // `g` is no longer a single-key binding; the chord is handled in main.rs.
        assert_eq!(map.get(&(KeyCode::Char('g'), KeyModifiers::NONE)), None);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn default_backward_search_keeps_an_explicit_ctrl_r_binding() {
        let mut config = Config::default();
        config.keys.insert(
            "nav_back".into(),
            crate::config::KeyBinding::Single("Ctrl+r".into()),
        );

        let result = build_keymap(&config);

        assert_eq!(
            result
                .keymap
                .get(&(KeyCode::Char('r'), KeyModifiers::CONTROL)),
            Some(&Action::NavBack)
        );
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn count_prefix_is_not_advertised_as_a_shortcut() {
        let mut config = Config::default();
        config.keys.insert(
            "help".into(),
            crate::config::KeyBinding::Multiple(vec!["1".into(), "F1".into()]),
        );

        let result = build_keymap(&config);

        assert_eq!(binding_labels(&result.keymap, Action::Help), ["F1"]);
        assert_eq!(result.warnings.len(), 1);
    }

    #[test]
    fn action_all_has_declaration_order() {
        assert_eq!(
            Action::ALL,
            &[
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
                ("copy_mode", Action::CopyMode),
                ("help", Action::Help),
            ]
        );
    }

    #[test]
    fn duplicate_binding_has_fixed_winner_and_warning() {
        let mut cfg = Config::default();
        cfg.keys
            .insert("down".into(), crate::config::KeyBinding::Single("q".into()));

        let result = build_keymap(&cfg);

        assert_eq!(
            result.keymap[&(KeyCode::Char('q'), KeyModifiers::NONE)],
            Action::Quit
        );
        assert_eq!(
            result.warnings,
            ["Duplicate key 'q' for action 'down'; already owned by 'quit'"]
        );
    }

    #[test]
    fn action_aliases_remain_supported() {
        let mut cfg = Config::default();
        cfg.keys.insert(
            "scroll_down".into(),
            crate::config::KeyBinding::Single("x".into()),
        );
        cfg.keys.insert(
            "history_back".into(),
            crate::config::KeyBinding::Single("y".into()),
        );

        let result = build_keymap(&cfg);

        assert_eq!(
            result.keymap[&(KeyCode::Char('x'), KeyModifiers::NONE)],
            Action::Down
        );
        assert_eq!(
            result.keymap[&(KeyCode::Char('y'), KeyModifiers::NONE)],
            Action::NavBack
        );
    }

    #[test]
    fn invalid_actions_and_keys_are_reported_in_stable_order() {
        let mut cfg = Config::default();
        cfg.keys.insert(
            "up".into(),
            crate::config::KeyBinding::Single("Ctrl++".into()),
        );
        cfg.keys.insert(
            "down".into(),
            crate::config::KeyBinding::Single("Alt++".into()),
        );
        cfg.keys
            .insert("zeta".into(), crate::config::KeyBinding::Single("z".into()));
        cfg.keys.insert(
            "alpha".into(),
            crate::config::KeyBinding::Single("a".into()),
        );

        let result = build_keymap(&cfg);

        assert_eq!(
            result.warnings,
            [
                "Invalid key 'Alt++' for action 'down'",
                "Invalid key 'Ctrl++' for action 'up'",
                "Unknown action 'alpha'",
                "Unknown action 'zeta'",
            ]
        );
    }
}
