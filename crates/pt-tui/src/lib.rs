pub mod app;
pub mod event;
pub mod ui;

use anyhow::Result;
use app::App;
use ratatui::crossterm::event as term_event;
use ratatui::crossterm::event::{Event, KeyEventKind};
use std::time::Duration;

pub fn run() -> Result<()> {
    let mut app = App::new()?;
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;

        if term_event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = term_event::read()? {
                if key.kind == KeyEventKind::Press {
                    event::handle_key(app, key);
                }
            }
        }

        app.tick();

        if app.should_quit {
            app.disconnect();
            break;
        }
    }
    Ok(())
}
