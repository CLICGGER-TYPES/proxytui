pub mod app;
pub mod event;
pub mod ui;

use anyhow::Result;
use app::App;
use ratatui::crossterm::event as term_event;
use ratatui::crossterm::event::{Event, KeyEventKind};
use std::io::Write;
use std::time::Duration;

/// 即使循环里出错/提前返回，也保证退出 raw mode 和 alternate screen。
struct TuiGuard;

impl Drop for TuiGuard {
    fn drop(&mut self) {
        use ratatui::crossterm::cursor::MoveTo;
        use ratatui::crossterm::execute;
        use ratatui::crossterm::terminal::{Clear, ClearType};

        let mut out = std::io::stdout();
        // 先清屏再离开 alternate screen：
        // 支持 alternate screen 的终端只清临时屏；不支持的终端也能擦掉界面。
        let _ = execute!(out, Clear(ClearType::All), MoveTo(0, 0));
        let _ = ratatui::restore();
        let _ = out.flush();
    }
}

pub fn run() -> Result<()> {
    let mut app = App::new()?;
    let mut terminal = ratatui::init();
    let _guard = TuiGuard;

    let result = run_loop(&mut terminal, &mut app);
    // 退出前先清掉 TUI 内容，再离开 alternate screen；
    // 终端不支持 alternate screen 时也不会把界面残留在 shell 上。
    let _ = terminal.clear();
    result
}

fn run_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    let mut last_mode = app.mode;
    loop {
        // 弹窗开关时整屏清一次，彻底清掉宽字符残留
        if app.mode != last_mode {
            terminal.clear()?;
            last_mode = app.mode;
        }
        terminal.draw(|frame| ui::draw(frame, app))?;

        if term_event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = term_event::read()? {
                if key.kind == KeyEventKind::Press {
                    event::handle_key(app, key);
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
                    *terminal = ratatui::init();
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
    Ok(())
}
