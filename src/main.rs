mod app;
mod config;
mod display;
mod error;
mod fs;
mod keys;
mod markdown;
mod ui;
mod watcher;
mod wikilink;

use app::{App, AppState, NavDir, SearchDirection};
use clap::Parser;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use error::AppError;
use keys::Action;
use markdown::LinkTarget;
use std::io::stdout;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "mdr", version, about = "A terminal markdown reader")]
struct Cli {
    path: Option<PathBuf>,
}

#[derive(Debug)]
enum Startup {
    File(PathBuf),
    Directory(PathBuf),
}

pub enum AppMsg {
    Content {
        path: PathBuf,
        content: String,
    },
    Reload {
        path: PathBuf,
        content: String,
    },
    Error(String),
    ImageDecoded {
        path: PathBuf,
        result: Result<image::DynamicImage, String>,
    },
}

#[derive(Debug, Clone, Copy)]
enum LoadIntent {
    Open,
    History {
        target_pos: usize,
        target_scroll: usize,
    },
}

fn combine_startup_warnings(app: &mut App, mut warnings: Vec<String>) -> Vec<String> {
    warnings.extend(app.take_startup_warnings());
    app.status_message = warnings.first().cloned();
    warnings
}

fn classify_startup(cli: &Cli) -> Result<Startup, AppError> {
    classify_startup_with(cli, std::env::current_dir)
}

fn classify_startup_with<F>(cli: &Cli, current_dir: F) -> Result<Startup, AppError>
where
    F: FnOnce() -> std::io::Result<PathBuf>,
{
    let path = match &cli.path {
        Some(path) => path.clone(),
        None => current_dir()?,
    };
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::MissingPath(path));
        }
        Err(error) => return Err(error.into()),
    };
    if metadata.is_file() {
        Ok(Startup::File(path))
    } else if metadata.is_dir() {
        Ok(Startup::Directory(path))
    } else {
        Err(AppError::MissingPath(path))
    }
}

fn prepare_startup(app: &mut App, startup: Startup) -> Result<Option<PathBuf>, AppError> {
    match startup {
        Startup::File(path) => Ok(Some(path)),
        Startup::Directory(path) => {
            app.tree = Some(fs::walk_dir(&path)?);
            app.state = AppState::Browsing;
            Ok(None)
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    run_cli(Cli::parse()).await
}

async fn run_cli(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let startup = classify_startup(&cli)?;
    let config::LoadedConfig { config, warnings } = config::load();
    let mut app = App::new(config);
    let startup_warnings = combine_startup_warnings(&mut app, warnings);
    for warning in &startup_warnings {
        eprintln!("{warning}");
    }

    let startup_file = prepare_startup(&mut app, startup)?;

    let (tx, rx) = mpsc::channel::<AppMsg>();
    let mut file_watcher = watcher::FileWatcher::new(tx.clone()).ok();
    if let (Some(w), Some(p)) = (file_watcher.as_mut(), app.current_path()) {
        w.watch(p);
    }
    let mut terminal = ratatui::init();
    app.picker = ratatui_image::picker::Picker::from_query_stdio().ok();
    let mut initial_load_pending = startup_file.is_some();
    if let Some(path) = startup_file {
        start_direct_file_load(&mut app, &tx, path);
    }
    let mouse_enabled = app.config.ui.mouse;
    if mouse_enabled {
        let _ = execute!(stdout(), EnableMouseCapture);
    }
    let result = run(
        &mut terminal,
        &mut app,
        tx,
        rx,
        file_watcher.as_mut(),
        &mut initial_load_pending,
    );
    if mouse_enabled {
        let _ = execute!(stdout(), DisableMouseCapture);
    }
    ratatui::restore();
    result
}

fn run(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    tx: mpsc::Sender<AppMsg>,
    rx: mpsc::Receiver<AppMsg>,
    mut file_watcher: Option<&mut watcher::FileWatcher>,
    initial_load_pending: &mut bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut needs_redraw = true;
    while app.running {
        while let Ok(msg) = rx.try_recv() {
            let message_needs_redraw =
                handle_app_msg(app, msg, initial_load_pending, file_watcher.as_deref_mut())?;
            // Keep the terminal's selection stable while the file or images update.
            needs_redraw |= message_needs_redraw && !app.copy_mode;
        }

        if needs_redraw {
            terminal.draw(|frame| ui::draw(frame, app))?;
            dispatch_image_requests(app, &tx);
            needs_redraw = false;
        }

        if !event::poll(Duration::from_millis(50))? {
            continue;
        }
        let term_size = terminal.size().unwrap_or_default();
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let was_copying = app.copy_mode;
                handle_key(app, key, &tx, term_size.height);
                if app.config.ui.mouse && was_copying != app.copy_mode {
                    if app.copy_mode {
                        execute!(stdout(), DisableMouseCapture)?;
                    } else {
                        execute!(stdout(), EnableMouseCapture)?;
                    }
                }
                needs_redraw |= !was_copying || !app.copy_mode;
            }
            Event::Mouse(m) => {
                needs_redraw |= handle_mouse(app, m, &tx);
            }
            Event::Resize(_, _) => needs_redraw = true,
            _ => {}
        }
    }
    Ok(())
}

fn handle_app_msg(
    app: &mut App,
    msg: AppMsg,
    initial_load_pending: &mut bool,
    file_watcher: Option<&mut watcher::FileWatcher>,
) -> Result<bool, AppError> {
    match msg {
        AppMsg::Content { path, content } => {
            let base_dir = path.parent().map(|p| p.to_path_buf());
            app.set_content(Some(path.clone()), content, base_dir);
            if let Some(watcher) = file_watcher {
                watcher.watch(&path);
            }
            *initial_load_pending = false;
            Ok(true)
        }
        AppMsg::Reload { path, content } => {
            app.reload_content(path, content);
            Ok(true)
        }
        AppMsg::Error(error) if *initial_load_pending => Err(AppError::Other(error)),
        AppMsg::Error(error) => {
            app.set_error(error);
            Ok(true)
        }
        AppMsg::ImageDecoded { path, result } => Ok(handle_image_decoded(app, path, result)),
    }
}

fn handle_mouse(app: &mut App, m: MouseEvent, tx: &mpsc::Sender<AppMsg>) -> bool {
    if app.copy_mode || m.modifiers.contains(KeyModifiers::SHIFT) {
        return false;
    }
    if let Some(scroll) = &mut app.help_scroll {
        match m.kind {
            MouseEventKind::ScrollDown => *scroll = scroll.saturating_add(1),
            MouseEventKind::ScrollUp => *scroll = scroll.saturating_sub(1),
            _ => return false,
        }
        return true;
    }
    if app.state == AppState::Loading {
        return false;
    }
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let Some(idx) = app.link_at_terminal(m.column, m.row) else {
                return false;
            };
            app.selected_link = Some(idx);
            app.status_message = None;
            activate_link(app, tx);
        }
        MouseEventKind::ScrollDown => {
            app.status_message = None;
            match app.state {
                AppState::Viewing => app.scroll_down(),
                AppState::Browsing => app.cursor_down(),
                AppState::Loading => unreachable!(),
            }
        }
        MouseEventKind::ScrollUp => {
            app.status_message = None;
            match app.state {
                AppState::Viewing => app.scroll_up(),
                AppState::Browsing => app.cursor_up(),
                AppState::Loading => unreachable!(),
            }
        }
        _ => return false,
    }
    true
}

fn handle_key(app: &mut App, key: KeyEvent, tx: &mpsc::Sender<AppMsg>, term_height: u16) {
    let action = app
        .keymap
        .get(&keys::normalize_combo(key.code, key.modifiers))
        .copied();
    if app.copy_mode {
        if key.kind == KeyEventKind::Press {
            if key.code == KeyCode::Esc || action == Some(Action::CopyMode) {
                app.copy_mode = false;
            } else if action == Some(Action::Quit)
                || (key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL)
            {
                app.quit();
            }
        }
        return;
    }
    if let Some(scroll) = &mut app.help_scroll {
        let page = usize::from(term_height.saturating_sub(2).max(1));
        match key.code {
            KeyCode::Esc => app.help_scroll = None,
            KeyCode::Down => *scroll = scroll.saturating_add(1),
            KeyCode::Up => *scroll = scroll.saturating_sub(1),
            KeyCode::PageDown => *scroll = scroll.saturating_add(page),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
            KeyCode::Home => *scroll = 0,
            KeyCode::End => *scroll = usize::MAX,
            KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => app.quit(),
            _ if action == Some(Action::Quit) => app.quit(),
            _ => {}
        }
        return;
    }

    // Search input mode captures all keys.
    if app.search_input.is_some() {
        match key.code {
            KeyCode::Esc => app.cancel_search(),
            KeyCode::Enter => app.confirm_search(),
            KeyCode::Backspace => app.search_input_pop(),
            KeyCode::Char(c) => app.search_input_push(c),
            _ => {}
        }
        return;
    }

    // `:N` line-jump prompt captures all keys.
    if app.line_prompt.is_some() {
        match key.code {
            KeyCode::Esc => app.cancel_line_prompt(),
            KeyCode::Enter => app.confirm_line_prompt(),
            KeyCode::Backspace => app.line_prompt_pop(),
            KeyCode::Char(c) => app.line_prompt_push(c),
            _ => {}
        }
        return;
    }

    if action == Some(Action::Help) {
        app.help_scroll = Some(0);
        return;
    }

    // `gg` chord — first `g` is recorded as pending; second `g` jumps to top
    // (or to line N if a count prefix is buffered, e.g. `5gg`).
    if app.pending_g {
        app.pending_g = false;
        if matches!(key.code, KeyCode::Char('g')) && key.modifiers == KeyModifiers::NONE {
            let count = app.take_count() as usize;
            app.status_message = None;
            if count > 1 {
                app.goto_line(count);
            } else {
                let half_page = ((term_height.saturating_sub(2) / 2) as usize).max(1);
                let page = (term_height.saturating_sub(2) as usize).max(1);
                dispatch(app, Action::Top, tx, 1, half_page, page);
            }
            return;
        }
        // Non-`g` key after a pending `g` cancels the chord; fall through and
        // process the key normally below.
    }

    // Number prefix: digits accumulate into the count buffer (no modifiers).
    if key.modifiers == KeyModifiers::NONE
        && let KeyCode::Char(c) = key.code
        && app.push_count_digit(c)
    {
        return;
    }

    // First half of the `gg` chord — only when no other binding owns `g`.
    if key.code == KeyCode::Char('g') && key.modifiers == KeyModifiers::NONE && action.is_none() {
        app.pending_g = true;
        return;
    }

    let had_count = !app.count_buffer.is_empty();
    let count = app.take_count() as usize;

    if let Some(action) = action {
        if action == Action::CopyMode && key.kind != KeyEventKind::Press {
            return;
        }
        // Clear ephemeral status the moment a real action fires.
        app.status_message = None;
        let half_page = ((term_height.saturating_sub(2) / 2) as usize).max(1);
        let page = (term_height.saturating_sub(2) as usize).max(1);
        if action == Action::Bottom && had_count {
            app.goto_line(count);
        } else {
            dispatch(app, action, tx, count, half_page, page);
        }
        return;
    }

    // Hardcoded fallback: Ctrl+C always quits, even if not in keymap.
    if matches!(key.code, KeyCode::Char('c')) && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.quit();
    }
}

fn dispatch(
    app: &mut App,
    action: Action,
    tx: &mpsc::Sender<AppMsg>,
    count: usize,
    half_page: usize,
    page: usize,
) {
    let count = count.max(1);
    match (app.state, action) {
        (_, Action::Quit) => app.quit(),
        (AppState::Loading, _) => {}
        (AppState::Viewing, Action::Down) => repeat(count, || app.scroll_down()),
        (AppState::Viewing, Action::Up) => repeat(count, || app.scroll_up()),
        (AppState::Viewing, Action::Top) => app.scroll_top(),
        (_, Action::Bottom) => app.goto_bottom(page),
        (_, Action::HalfPageDown) => app.half_page_down(half_page * count),
        (_, Action::HalfPageUp) => app.half_page_up(half_page * count),
        (_, Action::PageDown) => app.half_page_down(page * count),
        (_, Action::PageUp) => app.half_page_up(page * count),
        (AppState::Viewing, Action::Back) => {
            if app.tree.is_some() {
                app.state = AppState::Browsing;
            }
        }
        (AppState::Viewing, Action::Activate) => activate_link(app, tx),
        (AppState::Browsing, Action::Down) => repeat(count, || app.cursor_down()),
        (AppState::Browsing, Action::Up) => repeat(count, || app.cursor_up()),
        (AppState::Browsing, Action::Top) => app.cursor_top(),
        (AppState::Browsing, Action::Activate) => activate_selected(app, tx),
        (AppState::Browsing, Action::Back) => app.collapse_selected(),
        (_, Action::SearchForward) => app.start_search(SearchDirection::Forward),
        (_, Action::SearchBackward) => app.start_search(SearchDirection::Backward),
        (_, Action::RepeatNext) => app.repeat_search(false),
        (_, Action::RepeatPrev) => app.repeat_search(true),
        (_, Action::LineJumpPrompt) => app.start_line_prompt(),
        (AppState::Viewing, Action::NextLink) => app.cycle_link(1, page),
        (AppState::Viewing, Action::PrevLink) => app.cycle_link(-1, page),
        (AppState::Viewing, Action::CopyMode) => app.copy_mode = true,
        (_, Action::NextLink | Action::PrevLink | Action::CopyMode | Action::Help) => {}
        (_, Action::NavBack) => nav_step(app, tx, NavDir::Back),
        (_, Action::NavForward) => nav_step(app, tx, NavDir::Forward),
    }
}

fn nav_step(app: &mut App, tx: &mpsc::Sender<AppMsg>, dir: NavDir) {
    match app.history_target(dir) {
        Some((target_pos, path, target_scroll)) => {
            spawn_load_path(
                app,
                tx,
                path,
                LoadIntent::History {
                    target_pos,
                    target_scroll,
                },
            );
        }
        None => {
            let msg = match dir {
                NavDir::Back => "Already at oldest file",
                NavDir::Forward => "Already at newest file",
            };
            app.status_message = Some(msg.to_string());
        }
    }
}

fn repeat<F: FnMut()>(count: usize, mut f: F) {
    for _ in 0..count {
        f();
    }
}

fn activate_selected(app: &mut App, tx: &mpsc::Sender<AppMsg>) {
    let Some(node) = app.selected_node() else {
        return;
    };
    match node {
        fs::FileNode::Dir { .. } => {
            if let Err(e) = app.toggle_selected() {
                app.load_error = Some(e.to_string());
            }
        }
        fs::FileNode::File(_) if node.is_markdown() => {
            spawn_load(app, tx);
        }
        _ => {}
    }
}

fn activate_link(app: &mut App, tx: &mpsc::Sender<AppMsg>) {
    let Some(link) = app.current_link() else {
        return;
    };
    match link.target {
        LinkTarget::Local(path) => {
            if !fs::is_markdown_path(&path) {
                app.status_message = Some(format!("Not a markdown file: {}", path.display()));
                return;
            }
            // Existence is verified by the async read; failure surfaces via
            // AppMsg::Error → status bar.
            spawn_load_path(app, tx, path, LoadIntent::Open);
        }
        LinkTarget::Url(url) => match open_url(&url) {
            Ok(()) => app.status_message = Some(format!("Opening: {}", url)),
            Err(e) => app.status_message = Some(format!("Open failed: {}", e)),
        },
    }
}

fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

fn spawn_load_path(app: &mut App, tx: &mpsc::Sender<AppMsg>, path: PathBuf, intent: LoadIntent) {
    let tx = tx.clone();
    let path_for_msg = path.clone();
    match intent {
        LoadIntent::Open => app.begin_open_load(),
        LoadIntent::History {
            target_pos,
            target_scroll,
        } => app.begin_history_load(target_pos, target_scroll),
    }
    tokio::spawn(async move {
        let msg = match fs::read_file_async(path).await {
            Ok(content) => AppMsg::Content {
                path: path_for_msg,
                content,
            },
            Err(e) => AppMsg::Error(e.to_string()),
        };
        let _ = tx.send(msg);
    });
}

fn start_direct_file_load(app: &mut App, tx: &mpsc::Sender<AppMsg>, path: PathBuf) {
    spawn_load_path(app, tx, path, LoadIntent::Open);
}

fn spawn_load(app: &mut App, tx: &mpsc::Sender<AppMsg>) {
    let Some(node) = app.selected_node().cloned() else {
        return;
    };
    let fs::FileNode::File(path) = &node else {
        return;
    };
    let path = path.clone();
    spawn_load_path(app, tx, path, LoadIntent::Open);
}

async fn decode_image(path: PathBuf) -> Result<image::DynamicImage, String> {
    tokio::task::spawn_blocking(move || {
        let reader = image::ImageReader::open(&path).map_err(|error| error.to_string())?;
        let reader = reader
            .with_guessed_format()
            .map_err(|error| error.to_string())?;
        reader.decode().map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn spawn_image_decode(tx: &mpsc::Sender<AppMsg>, path: PathBuf) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = decode_image(path.clone()).await;
        let _ = tx.send(AppMsg::ImageDecoded { path, result });
    });
}

fn dispatch_image_requests(app: &mut App, tx: &mpsc::Sender<AppMsg>) {
    dispatch_image_requests_with(app, |path| spawn_image_decode(tx, path));
}

fn dispatch_image_requests_with<F>(app: &mut App, mut spawn: F)
where
    F: FnMut(PathBuf),
{
    for path in app.take_image_requests() {
        spawn(path);
    }
}

fn handle_image_decoded(
    app: &mut App,
    path: PathBuf,
    result: Result<image::DynamicImage, String>,
) -> bool {
    match result {
        Ok(image) => app.install_decoded_image(path, image),
        Err(_) => {
            app.image_decode_failed(&path);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use ratatui::{Terminal, backend::TestBackend};
    use std::fs as stdfs;
    use std::path::Path;

    #[cfg(unix)]
    struct PermissionRestore {
        path: PathBuf,
        permissions: stdfs::Permissions,
    }

    #[cfg(unix)]
    impl Drop for PermissionRestore {
        fn drop(&mut self) {
            let _ = stdfs::set_permissions(&self.path, self.permissions.clone());
        }
    }

    #[cfg(unix)]
    fn make_unreadable(path: &Path) -> PermissionRestore {
        use std::os::unix::fs::PermissionsExt;

        let permissions = stdfs::metadata(path).unwrap().permissions();
        stdfs::set_permissions(path, stdfs::Permissions::from_mode(0o000)).unwrap();
        PermissionRestore {
            path: path.to_path_buf(),
            permissions,
        }
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    #[test]
    fn shortcut_help_scrolls_and_returns_to_the_same_document_position() {
        let mut app = App::new(Config::default());
        app.set_content(None, "First paragraph\n\nSecond paragraph".into(), None);
        app.scroll = 1;
        app.status_message = Some("No match".into());
        app.count_buffer = "3".into();
        let (tx, _) = mpsc::channel();
        let mut terminal = Terminal::new(TestBackend::new(64, 8)).unwrap();

        handle_key(&mut app, key('?'), &tx, 8);
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        assert!(
            terminal
                .backend()
                .to_string()
                .contains("Keyboard shortcuts")
        );

        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::End, KeyModifiers::NONE),
            &tx,
            8,
        );
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("Copy mode"));

        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &tx,
            8,
        );
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("Second paragraph"));
        assert_eq!(app.scroll, 1);
        assert_eq!(app.status_message.as_deref(), Some("No match"));
        assert_eq!(app.count_buffer, "3");
    }

    #[test]
    fn backward_search_opens_with_ctrl_r() {
        let mut app = App::new(Config::default());
        let (tx, _) = mpsc::channel();
        let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);

        handle_key(&mut app, ctrl_r, &tx, 8);

        assert_eq!(
            app.search_input.unwrap().direction,
            SearchDirection::Backward
        );
    }

    #[test]
    fn shortcut_help_shows_custom_bindings_and_preserves_reverse_search_override() {
        let mut config = Config::default();
        config
            .keys
            .insert("quit".into(), config::KeyBinding::Single("x".into()));
        config.keys.insert(
            "search_backward".into(),
            config::KeyBinding::Single("?".into()),
        );
        let mut app = App::new(config);
        let (tx, _) = mpsc::channel();
        let mut terminal = Terminal::new(TestBackend::new(64, 30)).unwrap();

        handle_key(&mut app, key('?'), &tx, 30);
        assert_eq!(
            app.search_input.as_ref().unwrap().direction,
            SearchDirection::Backward
        );
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &tx,
            30,
        );
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
            &tx,
            30,
        );
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();

        let screen = terminal.backend().to_string();
        let quit_row = screen.lines().find(|row| row.contains("Quit")).unwrap();
        assert!(quit_row.split_whitespace().any(|label| label == "x"));
        assert!(!quit_row.split_whitespace().any(|label| label == "q"));
    }

    #[test]
    fn shift_click_on_link_leaves_the_preview_unchanged() {
        let mut app = App::new(Config::default());
        app.set_content(
            None,
            "[link](notes.txt)".to_string(),
            Some(PathBuf::from("/tmp")),
        );
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        let (tx, _) = mpsc::channel();
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 1,
            modifiers: KeyModifiers::SHIFT,
        };

        handle_mouse(&mut app, click, &tx);

        assert_eq!(app.selected_link, None);
        assert!(app.status_message.is_none());

        handle_mouse(
            &mut app,
            MouseEvent {
                modifiers: KeyModifiers::NONE,
                ..click
            },
            &tx,
        );
        assert_eq!(app.selected_link, Some(0));
    }

    #[test]
    fn copy_mode_hides_line_numbers_without_changing_wraps() {
        let mut app = App::new(Config::default());
        app.set_content(None, "abcdefghijkl".to_string(), None);
        let mut terminal = Terminal::new(TestBackend::new(12, 6)).unwrap();
        let (tx, _) = mpsc::channel();
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(1, 1)].symbol(), "1");

        handle_key(&mut app, key('v'), &tx, 6);
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        let first_row: String = (0..12).map(|x| buffer[(x, 1)].symbol()).collect();
        assert_eq!(first_row, "abcdefghi   ");
        assert_eq!(buffer[(0, 2)].symbol(), "j");

        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &tx,
            6,
        );
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        assert_eq!(terminal.backend().buffer()[(1, 1)].symbol(), "1");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn decode_image_reads_valid_file_off_thread() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one-pixel.png");
        image::DynamicImage::new_rgba8(1, 1).save(&path).unwrap();

        let decoded = decode_image(path).await.unwrap();

        assert_eq!((decoded.width(), decoded.height()), (1, 1));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn decode_image_rejects_missing_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.png");
        let invalid = dir.path().join("invalid.png");
        stdfs::write(&invalid, b"not an image").unwrap();

        assert!(decode_image(missing).await.is_err());
        assert!(decode_image(invalid).await.is_err());
    }

    #[test]
    fn failed_image_completion_clears_pending_without_document_error() {
        let mut app = App::new(Config::default());
        let path = PathBuf::from("missing.png");
        app.queue_image_decode(path.clone());
        let _ = app.take_image_requests();

        let needs_redraw =
            handle_image_decoded(&mut app, path.clone(), Err("decode failed".into()));

        assert!(!needs_redraw);
        assert!(!app.pending_images.contains(&path));
        assert!(!app.image_cache.contains_key(&path));
        assert!(app.take_image_requests().is_empty());
        assert!(app.load_error.is_none());
    }

    #[test]
    fn missing_picker_completion_clears_pending_without_redraw_or_requeue() {
        let mut app = App::new(Config::default());
        let path = PathBuf::from("no-picker.png");
        app.queue_image_decode(path.clone());
        let _ = app.take_image_requests();

        let needs_redraw = handle_image_decoded(
            &mut app,
            path.clone(),
            Ok(image::DynamicImage::new_rgba8(1, 1)),
        );

        assert!(!needs_redraw);
        assert!(!app.pending_images.contains(&path));
        assert!(!app.image_cache.contains_key(&path));
        assert!(app.take_image_requests().is_empty());
        assert!(app.load_error.is_none());
    }

    #[test]
    fn installed_image_completion_requests_redraw() {
        let mut app = App::new(Config::default());
        app.picker = Some(ratatui_image::picker::Picker::halfblocks());
        let path = PathBuf::from("installed.png");
        app.queue_image_decode(path.clone());
        let _ = app.take_image_requests();

        let needs_redraw = handle_image_decoded(
            &mut app,
            path.clone(),
            Ok(image::DynamicImage::new_rgba8(1, 1)),
        );

        assert!(needs_redraw);
        assert!(!app.pending_images.contains(&path));
        assert!(app.image_cache.contains_key(&path));
        assert!(app.take_image_requests().is_empty());
        assert!(app.load_error.is_none());
    }

    #[test]
    fn request_dispatch_drains_each_deduped_path_once() {
        let mut app = App::new(Config::default());
        let first = PathBuf::from("first.png");
        let second = PathBuf::from("second.png");
        app.queue_image_decode(first.clone());
        app.queue_image_decode(first.clone());
        app.queue_image_decode(second.clone());
        let mut spawned = Vec::new();

        dispatch_image_requests_with(&mut app, |path| spawned.push(path));
        dispatch_image_requests_with(&mut app, |path| spawned.push(path));

        assert_eq!(spawned, vec![first, second]);
    }

    #[test]
    fn app_warnings_follow_config_parse_warnings_at_startup() {
        let mut cfg = Config::default();
        cfg.theme.heading_color = "not-a-color".into();
        let mut app = App::new(cfg);

        let warnings = combine_startup_warnings(&mut app, vec!["Config parse error".into()]);

        assert_eq!(
            warnings,
            [
                "Config parse error",
                "Unknown theme color 'not-a-color' for heading_color",
            ]
        );
        assert_eq!(app.status_message.as_deref(), Some("Config parse error"));
    }

    #[test]
    fn missing_cli_path_is_an_error() {
        let path = PathBuf::from("/definitely/missing/mdr-task-1.md");
        let cli = Cli {
            path: Some(path.clone()),
        };

        let err = classify_startup(&cli).unwrap_err();

        assert_eq!(
            err.to_string(),
            format!("Path does not exist: {}", path.display())
        );
    }

    #[test]
    fn existing_file_is_classified_for_async_loading() {
        let file = tempfile::NamedTempFile::new().unwrap();

        let startup = classify_startup(&Cli {
            path: Some(file.path().to_path_buf()),
        })
        .unwrap();

        assert!(matches!(startup, Startup::File(path) if path == file.path()));
    }

    #[test]
    fn existing_directory_is_classified_for_browsing() {
        let dir = tempfile::tempdir().unwrap();

        let startup = classify_startup(&Cli {
            path: Some(dir.path().to_path_buf()),
        })
        .unwrap();

        assert!(matches!(startup, Startup::Directory(path) if path == dir.path()));
    }

    #[test]
    fn current_directory_failure_is_propagated() {
        let cli = Cli { path: None };

        let err = classify_startup_with(&cli, || {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "cwd unavailable",
            ))
        })
        .unwrap_err();

        assert_eq!(err.to_string(), "IO error: cwd unavailable");
    }

    #[cfg(unix)]
    #[test]
    fn metadata_failure_is_not_reported_as_a_missing_path() {
        let root = tempfile::tempdir().unwrap();
        let locked = root.path().join("locked");
        stdfs::create_dir(&locked).unwrap();
        let file = locked.join("document.md");
        stdfs::write(&file, "content").unwrap();
        let _restore = make_unreadable(&locked);

        let err = classify_startup(&Cli { path: Some(file) }).unwrap_err();

        assert!(
            matches!(err, AppError::Io(ref error) if error.kind() == std::io::ErrorKind::PermissionDenied)
        );
    }

    #[cfg(unix)]
    #[test]
    fn explicit_unreadable_directory_walk_failure_is_propagated() {
        let root = tempfile::tempdir().unwrap();
        let locked = root.path().join("locked");
        stdfs::create_dir(&locked).unwrap();
        let _restore = make_unreadable(&locked);
        let startup = classify_startup(&Cli { path: Some(locked) }).unwrap();

        let err = prepare_startup(&mut App::new(Config::default()), startup).unwrap_err();

        assert!(
            matches!(err, AppError::Io(ref error) if error.kind() == std::io::ErrorKind::PermissionDenied)
        );
    }

    #[cfg(unix)]
    #[test]
    fn default_unreadable_directory_walk_failure_is_propagated() {
        let root = tempfile::tempdir().unwrap();
        let locked = root.path().join("locked");
        stdfs::create_dir(&locked).unwrap();
        let _restore = make_unreadable(&locked);
        let startup = classify_startup_with(&Cli { path: None }, || Ok(locked)).unwrap();

        let err = prepare_startup(&mut App::new(Config::default()), startup).unwrap_err();

        assert!(
            matches!(err, AppError::Io(ref error) if error.kind() == std::io::ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn directory_walk_failure_is_propagated() {
        let mut app = App::new(Config::default());
        let missing = PathBuf::from("/definitely/missing/mdr-directory");

        let err = prepare_startup(&mut app, Startup::Directory(missing)).unwrap_err();

        assert!(err.to_string().contains("is not a directory"));
    }

    #[test]
    fn initial_file_error_is_returned_from_message_boundary() {
        let mut app = App::new(Config::default());
        app.begin_open_load();
        let mut initial_load_pending = true;

        let err = handle_app_msg(
            &mut app,
            AppMsg::Error("initial read failed".into()),
            &mut initial_load_pending,
            None,
        )
        .unwrap_err();

        assert_eq!(err.to_string(), "initial read failed");
    }

    #[test]
    fn later_file_error_remains_transactional_status_error() {
        let mut app = App::new(Config::default());
        let path = PathBuf::from("/tmp/current.md");
        app.set_content(
            Some(path.clone()),
            "preserved".into(),
            Some(PathBuf::from("/tmp")),
        );
        app.begin_open_load();
        let mut initial_load_pending = false;

        let needs_redraw = handle_app_msg(
            &mut app,
            AppMsg::Error("later read failed".into()),
            &mut initial_load_pending,
            None,
        )
        .unwrap();

        assert!(needs_redraw);
        assert_eq!(app.state, AppState::Viewing);
        assert_eq!(app.content.as_deref(), Some("preserved"));
        assert_eq!(app.current_path(), Some(&path));
        assert_eq!(app.load_error.as_deref(), Some("later read failed"));
    }

    #[test]
    fn initial_content_marks_startup_load_complete() {
        let mut app = App::new(Config::default());
        app.begin_open_load();
        let mut initial_load_pending = true;
        let path = PathBuf::from("/tmp/initial.md");

        let needs_redraw = handle_app_msg(
            &mut app,
            AppMsg::Content {
                path: path.clone(),
                content: "loaded".into(),
            },
            &mut initial_load_pending,
            None,
        )
        .unwrap();

        assert!(needs_redraw);
        assert!(!initial_load_pending);
        assert_eq!(app.current_path(), Some(&path));
        assert_eq!(app.content.as_deref(), Some("loaded"));
    }

    #[test]
    fn count_prefix_g_jumps_to_line_in_viewing_mode() {
        let mut app = App::new(Config::default());
        let (tx, _rx) = mpsc::channel();
        let content = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        app.set_content(None, content, None);

        handle_key(&mut app, key('4'), &tx, 5);
        handle_key(&mut app, key('G'), &tx, 5);

        assert_eq!(app.scroll, 3);
        assert_eq!(app.count_buffer, "");
    }

    #[test]
    fn bare_g_still_jumps_to_bottom_in_viewing_mode() {
        let mut app = App::new(Config::default());
        let (tx, _rx) = mpsc::channel();
        let content = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        app.set_content(None, content, None);

        handle_key(&mut app, key('G'), &tx, 5);

        assert_eq!(app.scroll, 18);
    }

    #[test]
    fn one_g_jumps_to_first_line_in_viewing_mode() {
        let mut app = App::new(Config::default());
        let (tx, _rx) = mpsc::channel();
        let content = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        app.set_content(None, content, None);
        app.scroll = 10;

        handle_key(&mut app, key('1'), &tx, 5);
        handle_key(&mut app, key('G'), &tx, 5);

        assert_eq!(app.scroll, 0);
        assert_eq!(app.count_buffer, "");
    }

    #[test]
    fn count_prefix_g_jumps_to_item_in_browsing_mode() {
        let mut app = App::new(Config::default());
        let (tx, _rx) = mpsc::channel();
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=5 {
            stdfs::write(dir.path().join(format!("f{n}.md")), "x").unwrap();
        }
        app.tree = Some(fs::walk_dir(dir.path()).unwrap());
        app.state = AppState::Browsing;

        handle_key(&mut app, key('3'), &tx, 5);
        handle_key(&mut app, key('G'), &tx, 5);

        assert_eq!(app.tree_cursor, 2);
        assert_eq!(app.count_buffer, "");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn direct_file_startup_begins_transactional_async_open() {
        let file = tempfile::NamedTempFile::new().unwrap();
        stdfs::write(file.path(), "# startup").unwrap();
        let path = file.path().to_path_buf();
        let mut app = App::new(Config::default());
        let (tx, rx) = mpsc::channel();

        start_direct_file_load(&mut app, &tx, path.clone());

        assert_eq!(app.state, AppState::Loading);
        let msg = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let AppMsg::Content {
            path: loaded_path,
            content,
        } = msg
        else {
            panic!("expected startup content");
        };
        assert_eq!(loaded_path, path);
        assert_eq!(content, "# startup");

        let base_dir = loaded_path.parent().map(Path::to_path_buf);
        app.set_content(Some(loaded_path), content, base_dir);
        assert_eq!(app.state, AppState::Viewing);
        assert_eq!(app.history.len(), 1);
    }
}
