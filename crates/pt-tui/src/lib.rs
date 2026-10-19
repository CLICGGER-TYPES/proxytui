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
    let mut last_mode = app.mode;

    loop {
        // 弹窗开关时整屏清一次，彻底清掉宽字符残留
        if app.mode != last_mode {
            terminal.clear()?;
            last_mode = app.mode;
        }
        terminal.draw(|frame| ui::draw(frame, &mut app))?;

        if term_event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = term_event::read()? {
                if key.kind == KeyEventKind::Press {
                    event::handle_key(&mut app, key);
                }
            }
        }

        if let Some(target) = app.pending_edit.take() {
            match app.prepare_edit(target) {
                Ok(path) => {
                    ratatui::restore();
                    let editor = std::env::var("VISUAL")
                        .or_else(|_| std::env::var("EDITOR"))
                        .unwrap_or_else(|_| "vi".into());
                    let status = std::process::Command::new(&editor).arg(&path).status();
                    terminal = ratatui::init();
                    match status {
                        Ok(st) if st.success() => app.finish_edit(target, &path),
                        _ => {
                            std::fs::remove_file(&path).ok();
                            app.set_error("编辑器退出异常，未保存");
                        }
                    }
                }
                Err(e) => app.set_error(format!("准备编辑失败: {e}")),
            }
        }

        app.tick();

        if app.should_quit {
            app.disconnect();
            break;
        }
    }
    ratatui::restore();
    Ok(())
}
