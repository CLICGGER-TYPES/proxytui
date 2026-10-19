use crate::app::{App, InputKind, Mode};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub fn handle_key(app: &mut App, key: KeyEvent) {
    // 输入模式优先
    if app.mode == Mode::Input {
        match key.code {
            KeyCode::Esc => {
                app.mode = Mode::Normal;
                if app.input_kind == InputKind::Search {
                    app.input.clear();
                    app.search.clear();
                    app.rebuild_visible();
                }
            }
            KeyCode::Enter => {
                let text = app.input.clone();
                let kind = app.input_kind;
                app.mode = Mode::Normal;
                app.input.clear();
                match kind {
                    InputKind::Import => app.import(&text),
                    InputKind::Search => {
                        app.search = text;
                        app.selected = 0;
                        app.rebuild_visible();
                    }
                }
            }
            KeyCode::Backspace => {
                app.input.pop();
                if app.input_kind == InputKind::Search {
                    app.search = app.input.clone();
                    app.rebuild_visible();
                }
            }
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && c == 'c' {
                    app.mode = Mode::Normal;
                    app.input.clear();
                } else {
                    app.input.push(c);
                    if app.input_kind == InputKind::Search {
                        app.search = app.input.clone();
                        app.rebuild_visible();
                    }
                }
            }
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Help {
        app.mode = Mode::Normal;
        return;
    }

    if app.mode == Mode::Confirm {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => app.confirm_delete(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => app.cancel_confirm(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Settings {
        match key.code {
            KeyCode::Esc | KeyCode::Char(',') => app.mode = Mode::Normal,
            KeyCode::Char('c') => app.cycle_core(),
            KeyCode::Char('t') => app.toggle_tun(),
            _ => {}
        }
        return;
    }

    let groups_focus = app.focus == crate::app::Focus::Groups;

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('j') | KeyCode::Down => {
            if groups_focus {
                app.move_group_down()
            } else {
                app.move_down()
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            if groups_focus {
                app.move_group_up()
            } else {
                app.move_up()
            }
        }
        KeyCode::Char('g') | KeyCode::Home => app.move_top(),
        KeyCode::Char('G') | KeyCode::End => app.move_bottom(),
        KeyCode::Char('t') => app.test_selected(),
        KeyCode::Char('T') => app.test_all(),
        KeyCode::Char('u') => app.update_current_subscription(),
        KeyCode::Char('d') => app.request_delete(),
        KeyCode::Char('L') => app.show_logs = !app.show_logs,
        KeyCode::Char('?') => app.mode = Mode::Help,
        KeyCode::Char(',') => app.mode = Mode::Settings,
        KeyCode::Char('i') => {
            app.mode = Mode::Input;
            app.input_kind = InputKind::Import;
            app.input.clear();
        }
        KeyCode::Char('/') => {
            app.mode = Mode::Input;
            app.input_kind = InputKind::Search;
            app.input.clear();
        }
        KeyCode::Enter => {
            if groups_focus {
                app.apply_group()
            } else {
                app.connect_selected()
            }
        }
        KeyCode::Char('s') => app.disconnect(),
        KeyCode::Tab => {
            app.focus = match app.focus {
                crate::app::Focus::Groups => crate::app::Focus::Nodes,
                crate::app::Focus::Nodes => crate::app::Focus::Groups,
            }
        }
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.should_quit = true;
        }
        _ => {}
    }
}
