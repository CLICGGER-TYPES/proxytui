pub mod app;
pub mod event;
pub mod ui;

use anyhow::Result;
use app::App;
use ratatui::crossterm::event as term_event;
use ratatui::crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 即使循环里出错/提前返回，也保证退出 raw mode 和 alternate screen。
struct TuiGuard;

impl Drop for TuiGuard {
    fn drop(&mut self) {
        use ratatui::crossterm::cursor::MoveTo;
        use ratatui::crossterm::execute;
        use ratatui::crossterm::terminal::{Clear, ClearType};

        let mut out = std::io::stdout();
        let _ = execute!(out, DisableBracketedPaste);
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
    // 打开 bracketed paste：粘贴多行链接时会被当成一次 Paste 事件，
    // 而不是逐字符送进键盘处理（否则第二行起会被当成快捷键执行）。
    let _ = ratatui::crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    let _guard = TuiGuard;

    let result = run_loop(&mut terminal, &mut app);
    // 退出前先清掉 TUI 内容，再离开 alternate screen；
    // 终端不支持 alternate screen 时也不会把界面残留在 shell 上。
    let _ = terminal.clear();
    result
}

/// $VISUAL / $EDITOR 优先；否则探测常见编辑器，避免 Arch 这类没有 vi 的系统直接失败。
fn pick_editor() -> Option<String> {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return Some(v);
            }
        }
    }
    for cand in ["vim", "nano", "vi", "micro"] {
        if let Some(path) = std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join(cand))
                .find(|p| p.is_file())
        }) {
            return Some(path.to_string_lossy().to_string());
        }
    }
    None
}

fn run_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    // SIGTERM/SIGHUP（终端关闭、systemd stop、kill）也要走正常退出路径，
    // 否则 core 会变成孤儿继续占用端口。
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let _ = ctrlc::set_handler(move || stop.store(true, Ordering::Relaxed));
    }
    let mut last_mode = app.mode;
    loop {
        if stop.load(Ordering::Relaxed) {
            app.should_quit = true;
        }
        // 弹窗开关时整屏清一次，彻底清掉宽字符残留
        if app.mode != last_mode {
            terminal.clear()?;
            last_mode = app.mode;
        }
        terminal.draw(|frame| ui::draw(frame, app))?;

        if term_event::poll(Duration::from_millis(200))? {
            match term_event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    event::handle_key(app, key)
                }
                Event::Paste(text) => event::handle_paste(app, &text),
                _ => {}
            }
        }

        if let Some(target) = app.pending_edit.take() {
            match app.prepare_edit(target) {
                Ok(path) => {
                    ratatui::restore();
                    let Some(editor) = pick_editor() else {
                        app.set_error("未找到编辑器：请设置 $EDITOR（如 export EDITOR=nano）");
                        continue;
                    };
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
