mod app;
mod clipboard;
mod config;
mod kitty;
mod llm;
mod markdown;
mod media;
mod model;
mod storage;
mod theme;
mod tools;
mod ui;
mod update;

use anyhow::Result;
use app::App;
use config::Config;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    EventStream, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use kitty::KittyRenderer;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io::{self, Stdout};
use std::time::Duration;
use storage::Storage;
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-V" | "--version" | "version" => {
                println!(
                    "tchat {} ({})",
                    update::CURRENT_VERSION,
                    update::current_target_triple()
                );
                return Ok(());
            }
            "-h" | "--help" | "help" => {
                println!(
                    "tChat v{} — Terminal AI chat with Kitty Graphics & Tool Calling\n\n\
                     USAGE:\n  \
                       tchat                Launch interactive TUI\n  \
                       tchat update         Download and install the latest release from GitHub\n  \
                       tchat check-update   Check if a newer GitHub release is available\n  \
                       tchat --version      Show version info\n\n\
                     Repository: https://github.com/{}",
                    update::CURRENT_VERSION,
                    update::GITHUB_REPO
                );
                return Ok(());
            }
            "update" | "--update" => {
                println!(
                    "Checking GitHub Releases (https://github.com/{})…",
                    update::GITHUB_REPO
                );
                let msg = update::perform_self_update().await?;
                println!("{msg}");
                return Ok(());
            }
            "check-update" | "--check-update" => {
                match update::check_for_update().await? {
                    Some(rel) => {
                        println!(
                            "Update available: v{} -> {} ({})",
                            update::CURRENT_VERSION,
                            rel.tag_name,
                            rel.html_url
                        );
                        println!("Run `tchat update` to upgrade.");
                    }
                    None => {
                        println!("tChat is up to date (v{}).", update::CURRENT_VERSION);
                    }
                }
                return Ok(());
            }
            other => {
                anyhow::bail!("Unknown argument `{other}`. Run `tchat --help` for usage.");
            }
        }
    }

    let (config, config_path) = Config::load()?;
    let storage = Storage::new()?;
    let (async_tx, mut async_rx) = mpsc::unbounded_channel();

    install_panic_hook();
    let mut terminal = setup_terminal()?;

    // Detect terminal Light/Dark background via OSC 11 (after raw mode, before EventStream)
    let detected_theme = theme::detect_terminal_theme();

    let mut app = App::new(config, config_path, storage, async_tx, detected_theme);
    let mut kitty = KittyRenderer::new();

    let res = run_event_loop(&mut terminal, &mut app, &mut kitty, &mut async_rx).await;

    let _ = kitty.clear_all(terminal.backend_mut());
    restore_terminal(&mut terminal)?;
    res
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    kitty: &mut KittyRenderer,
    async_rx: &mut mpsc::UnboundedReceiver<llm::AsyncEvent>,
) -> Result<()> {
    let mut events = EventStream::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(100));

    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;
        kitty.sync_placements(
            terminal.backend_mut(),
            &app.desired_kitty_placements,
            &app.loaded_images,
        )?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(ev)) => app.handle_terminal_event(ev),
                    Some(Err(_)) | None => break,
                }
            }
            maybe_async = async_rx.recv() => {
                if let Some(ev) = maybe_async {
                    app.handle_async_event(ev);
                    while let Ok(next_ev) = async_rx.try_recv() {
                        app.handle_async_event(next_ev);
                    }
                }
            }
            _ = ticker.tick() => {
                app.on_tick();
            }
        }
    }

    Ok(())
}

fn setup_terminal() -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    // Enable Kitty Keyboard Protocol so Shift+Enter is distinguishable from Enter on Kitty/Ghostty/Retty
    let _ = execute!(
        stdout,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    Ok(terminal)
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    let _ = execute!(terminal.backend_mut(), PopKeyboardEnhancementFlags);
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    )?;
    terminal.show_cursor()?;
    Ok(())
}

fn install_panic_hook() {
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            PopKeyboardEnhancementFlags,
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste
        );
        original_hook(panic_info);
    }));
}
