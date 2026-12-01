use crate::app::{App, GroupOp, InputKind, Mode};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// 粘贴：多行链接一次性导入，单行填进输入框。
pub fn handle_paste(app: &mut App, text: &str) {
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = cleaned
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return;
    }
    match app.mode {
        Mode::Input => {
            if lines.len() == 1 {
                app.input.push_str(lines[0]);
                app.input_from_end = 0;
                if app.input_kind == InputKind::Search {
                    app.search = app.input.clone();
                    app.rebuild_visible();
                }
            } else if app.input_kind == InputKind::Import {
                app.mode = Mode::Normal;
                app.import_many(&lines);
            } else {
                app.input.push_str(&lines.join(" "));
                app.input_from_end = 0;
            }
        }
        // 主页直接粘贴链接列表：等同批量导入
        Mode::Normal if lines.iter().any(|l| l.contains("://")) => app.import_many(&lines),
        _ => {}
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) {
    // Ctrl+C 在任何页面都退出，交给退出清理逻辑处理
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
        app.should_quit = true;
        return;
    }

    // 输入模式优先
    if app.mode == Mode::Input {
        match key.code {
            KeyCode::Esc => {
                if app.input_kind == InputKind::SettingValue {
                    app.settings_field = None;
                    app.input.clear();
                    app.mode = Mode::Settings;
                } else if app.input_kind == InputKind::SubField {
                    app.input.clear();
                    app.mode = Mode::SubEdit;
                } else if app.input_kind == InputKind::RuleField {
                    app.input.clear();
                    app.mode = Mode::RuleEdit;
                } else if app.input_kind == InputKind::ProfileName {
                    app.input.clear();
                    app.mode = Mode::Routing;
                } else if app.input_kind == InputKind::DnsProfileName {
                    app.input.clear();
                    app.mode = Mode::Settings;
                } else if app.input_kind == InputKind::SettingSearch {
                    app.input.clear();
                    app.mode = Mode::Settings;
                } else {
                    app.mode = Mode::Normal;
                    if app.input_kind == InputKind::Search {
                        app.input.clear();
                        app.search.clear();
                        app.rebuild_visible();
                    }
                }
            }
            KeyCode::Enter => {
                let text = app.input.clone();
                let kind = app.input_kind;
                app.input.clear();
                match kind {
                    InputKind::Import => {
                        app.mode = Mode::Normal;
                        app.import(&text);
                    }
                    InputKind::Search => {
                        app.mode = Mode::Normal;
                        app.search = text;
                        app.selected = 0;
                        app.rebuild_visible();
                    }
                    InputKind::ProfileName => {
                        app.mode = Mode::Routing;
                        app.apply_profile_name(&text);
                    }
                    InputKind::DnsProfileName => {
                        app.mode = Mode::Settings;
                        app.apply_dns_profile_name(&text);
                    }
                    InputKind::SettingSearch => {
                        app.mode = Mode::Settings;
                        if !app.jump_to_setting(&text) {
                            app.set_error(format!("没有匹配的设置项: {text}"));
                        }
                    }
                    InputKind::GroupName => {
                        app.mode = Mode::Normal;
                        app.submit_group_name(&text);
                    }
                    InputKind::SettingValue => {
                        app.mode = Mode::Settings;
                        app.apply_setting_input(&text);
                    }
                    InputKind::SubField => {
                        app.mode = Mode::SubEdit;
                        app.apply_sub_input(&text);
                    }
                    InputKind::RuleField => {
                        app.mode = Mode::RuleEdit;
                        app.apply_rule_input(&text);
                    }
                }
            }
            KeyCode::Left => app.input_move(-1),
            KeyCode::Right => app.input_move(1),
            KeyCode::Home => app.input_home(),
            KeyCode::End => app.input_end(),
            KeyCode::Delete => app.input_delete(),
            KeyCode::Backspace => {
                app.input_backspace();
                if app.input_kind == InputKind::Search {
                    app.search = app.input.clone();
                    app.rebuild_visible();
                }
            }
            KeyCode::Char(c) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && c == 'u' {
                    app.input.clear();
                    app.input_from_end = 0;
                    if app.input_kind == InputKind::Search {
                        app.search.clear();
                        app.rebuild_visible();
                    }
                } else if key.modifiers.contains(KeyModifiers::CONTROL) && c == 'c' {
                    app.mode = Mode::Normal;
                    app.input.clear();
                } else {
                    app.input_insert(c);
                }
            }
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Help {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') => app.mode = Mode::Normal,
            KeyCode::Char('j') | KeyCode::Down => app.help_scroll = app.help_scroll.saturating_add(1),
            KeyCode::Char('k') | KeyCode::Up => app.help_scroll = app.help_scroll.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => app.help_scroll = 0,
            KeyCode::Char('G') | KeyCode::End => app.help_scroll = u16::MAX / 2,
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Confirm {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') => app.confirm_delete(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => app.cancel_confirm(),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => {
                app.confirm_move_choice(-1)
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => {
                app.confirm_move_choice(1)
            }
            KeyCode::Enter => app.confirm_enter(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::ChainPick {
        match key.code {
            KeyCode::Esc => app.mode = Mode::Settings,
            KeyCode::Char('j') | KeyCode::Down => app.chain_down(),
            KeyCode::Char('k') | KeyCode::Up => app.chain_up(),
            KeyCode::Enter => app.chain_select(),
            KeyCode::Char('x') | KeyCode::Backspace => app.chain_clear(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Share {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => app.mode = Mode::Normal,
            KeyCode::Char('y') | KeyCode::Char('Y') => app.copy_share_link(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Connections {
        match key.code {
            KeyCode::Esc => app.mode = Mode::Normal,
            KeyCode::Char('j') | KeyCode::Down => app.connections_down(),
            KeyCode::Char('k') | KeyCode::Up => app.connections_up(),
            KeyCode::Char('d') | KeyCode::Char('x') => app.close_selected_connection(),
            _ => {}
        }
        return;
    }


    if app.mode == Mode::RuleEdit {
        match key.code {
            KeyCode::Esc => app.close_rule_edit(),
            KeyCode::Char('j') | KeyCode::Down => app.rule_edit_down(),
            KeyCode::Char('k') | KeyCode::Up => app.rule_edit_up(),
            KeyCode::Char('g') | KeyCode::Home => app.rule_edit_top(),
            KeyCode::Char('G') | KeyCode::End => app.rule_edit_bottom(),
            KeyCode::Enter | KeyCode::Char(' ') => app.rule_edit_activate(),
            KeyCode::Left | KeyCode::Char('h') => app.rule_edit_adjust(-1),
            KeyCode::Right | KeyCode::Char('l') => app.rule_edit_adjust(1),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::SubEdit {
        match key.code {
            KeyCode::Esc => app.close_sub_edit(),
            KeyCode::Char('j') | KeyCode::Down => app.sub_edit_down(),
            KeyCode::Char('k') | KeyCode::Up => app.sub_edit_up(),
            KeyCode::Char('g') | KeyCode::Home => app.sub_edit_top(),
            KeyCode::Char('G') | KeyCode::End => app.sub_edit_bottom(),
            KeyCode::Enter | KeyCode::Char(' ') => app.sub_edit_activate(),
            KeyCode::Left | KeyCode::Char('h') => app.sub_edit_adjust(-1),
            KeyCode::Right | KeyCode::Char('l') => app.sub_edit_adjust(1),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Routing {
        match key.code {
            KeyCode::Esc => app.mode = app.routing_return,
            KeyCode::Char('j') | KeyCode::Down => app.routing_down(),
            KeyCode::Char('k') | KeyCode::Up => app.routing_up(),
            KeyCode::Char('g') | KeyCode::Home => app.routing_top(),
            KeyCode::Char('G') | KeyCode::End => app.routing_bottom(),
            KeyCode::Enter | KeyCode::Char('e') => app.routing_edit(),
            KeyCode::Char('E') => app.routing_edit_json(),
            KeyCode::Char('c') => app.toggle_cn_direct(),
            KeyCode::Char('b') => app.toggle_block_ads(),
            KeyCode::Char('p') => app.open_profile_pick(),
            KeyCode::Char('n') => app.open_preset_pick(),
            KeyCode::Char('N') => app.routing_new(),
            KeyCode::Char('d') => app.routing_delete(),
            KeyCode::Char(' ') => app.routing_toggle(),
            KeyCode::Char('J') => app.routing_move(1),
            KeyCode::Char('K') => app.routing_move(-1),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::Settings {
        match key.code {
            KeyCode::Esc => {
                // 分层返回：字段 -> 分类 -> 关闭设置
                if app.settings_category_focus {
                    app.save_settings_pos();
                    app.mode = Mode::Normal;
                } else {
                    app.settings_category_focus = true;
                }
            }
            KeyCode::Char(',') => {
                app.save_settings_pos();
                app.mode = Mode::Normal;
            }
            KeyCode::Char('/') => {
                app.mode = Mode::Input;
                app.input_kind = InputKind::SettingSearch;
                app.input.clear();
                app.input_from_end = 0;
            }
            KeyCode::Char(c @ '1'..='7') => {
                let idx = (c as u8 - b'1') as usize;
                if idx < crate::app::SettingsCategory::ALL.len() {
                    app.settings_category = idx;
                    app.settings_cursor = 0;
                    app.settings_category_focus = false;
                }
            }
            KeyCode::Tab => app.settings_toggle_focus(),
            KeyCode::Char('j') | KeyCode::Down => app.settings_down(),
            KeyCode::Char('k') | KeyCode::Up => app.settings_up(),
            KeyCode::Char('g') | KeyCode::Home => app.settings_top(),
            KeyCode::Char('G') | KeyCode::End => app.settings_bottom(),
            KeyCode::Enter => app.settings_enter(),
            KeyCode::Char(' ') => app.settings_activate(),
            KeyCode::Right | KeyCode::Char('l') => {
                if app.settings_category_focus {
                    app.settings_enter();
                } else {
                    app.settings_adjust(1);
                }
            }
            KeyCode::Left | KeyCode::Char('h') => {
                if !app.settings_category_focus {
                    app.settings_adjust(-1);
                }
            }
            _ => {}
        }
        return;
    }

    if app.mode == Mode::DnsProfilePick {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.dns_profile_cancel(),
            KeyCode::Char('j') | KeyCode::Down => app.dns_profile_move(1),
            KeyCode::Char('k') | KeyCode::Up => app.dns_profile_move(-1),
            KeyCode::Enter => app.dns_profile_apply(),
            KeyCode::Char('n') => app.dns_profile_new(),
            KeyCode::Char('d') => app.dns_profile_delete(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::ProfilePick {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.profile_cancel(),
            KeyCode::Char('j') | KeyCode::Down => app.profile_move(1),
            KeyCode::Char('k') | KeyCode::Up => app.profile_move(-1),
            KeyCode::Enter => app.profile_apply(),
            KeyCode::Char('n') => app.profile_new(),
            KeyCode::Char('d') => app.profile_delete(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::PresetPick {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => app.preset_cancel(),
            KeyCode::Char('j') | KeyCode::Down => app.preset_move(1),
            KeyCode::Char('k') | KeyCode::Up => app.preset_move(-1),
            KeyCode::Enter => app.preset_apply(),
            _ => {}
        }
        return;
    }

    if app.mode == Mode::PickGroup {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => app.move_pick_down(),
            KeyCode::Char('k') | KeyCode::Up => app.move_pick_up(),
            KeyCode::Enter => app.confirm_move(),
            KeyCode::Esc => app.cancel_move(),
            _ => {}
        }
        return;
    }

    let groups_focus = app.focus == crate::app::Focus::Groups;

    match key.code {
        KeyCode::Char('q') => {
            if app.running {
                app.pending_quit = true;
                app.begin_confirm();
            } else {
                app.should_quit = true;
            }
        }
        KeyCode::Char('?') => {
            app.help_scroll = 0;
            app.mode = Mode::Help;
        }
        KeyCode::Char(',') => app.open_settings(),
        KeyCode::Char('L') => app.show_logs = !app.show_logs,
        KeyCode::Char('i') => {
            app.mode = Mode::Input;
            app.input_kind = InputKind::Import;
            app.input.clear();
        }
        KeyCode::Char('s') => app.disconnect(),
        KeyCode::Char('C') => app.cycle_core(),
        KeyCode::Char('R') if groups_focus => app.gen_region_groups(),
        KeyCode::Char('R') => app.restart_core(),
        KeyCode::Tab => {
            app.focus = match app.focus {
                crate::app::Focus::Groups => crate::app::Focus::Nodes,
                crate::app::Focus::Nodes => crate::app::Focus::Groups,
            }
        }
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
        KeyCode::Char('g') | KeyCode::Home => {
            if groups_focus {
                app.group_cursor = 0;
            } else {
                app.move_top();
            }
        }
        KeyCode::Char('G') | KeyCode::End => {
            if groups_focus {
                app.group_cursor = app.group_count().saturating_sub(1);
            } else {
                app.move_bottom();
            }
        }
        KeyCode::Enter => {
            if groups_focus {
                app.apply_group()
            } else {
                app.activate_selected()
            }
        }
        // 分组页按键
        KeyCode::Char('n') if groups_focus => {
            app.group_op = Some(GroupOp::Create);
            app.mode = Mode::Input;
            app.input_kind = InputKind::GroupName;
            app.input.clear();
        }
        KeyCode::Char('r') if !groups_focus => app.open_routing_direct(),
        KeyCode::Char('r') if groups_focus => {
            app.group_op = Some(GroupOp::Rename);
            app.mode = Mode::Input;
            app.input_kind = InputKind::GroupName;
            app.input.clear();
        }
        KeyCode::Char('e') if groups_focus => app.edit_highlighted_group(),
        KeyCode::Char('d') if groups_focus => app.request_delete_group(),
        KeyCode::Char('u') if groups_focus => app.update_current_subscription(),
        // 节点页按键
        KeyCode::Char(' ') if !groups_focus => app.toggle_mark(),
        KeyCode::Char('A') if !groups_focus => app.mark_all(),
        KeyCode::Char('J') if !groups_focus => app.move_node(1),
        KeyCode::Char('K') if !groups_focus => app.move_node(-1),
        KeyCode::Char('u') if !groups_focus => app.udp_test_current(),
        KeyCode::Char('B') => app.backup_now(),
        KeyCode::Char('E') if !groups_focus => app.export_links(),
        KeyCode::Char('p') if !groups_focus => app.tcping_selected(),
        KeyCode::Char('P') if !groups_focus => app.tcping_all(),
        KeyCode::Char('D') if !groups_focus => app.dedupe_action(),
        KeyCode::Char('X') if !groups_focus => app.cleanup_invalid(),
        KeyCode::Char('t') if !groups_focus => app.test_selected(),
        KeyCode::Char('T') if !groups_focus => app.test_all(),
        KeyCode::Char('S') if !groups_focus => app.speed_test_selected(),
        KeyCode::Char('c') if !groups_focus => app.open_connections(),
        KeyCode::Char('Q') if !groups_focus => app.open_share(),
        KeyCode::Esc => {
            if !app.marked.is_empty() {
                app.clear_marks();
            } else if app.testing {
                app.cancel_tests();
            } else if !app.search.is_empty() {
                app.search.clear();
                app.rebuild_visible();
                app.set_status("已清除搜索");
            }
        }
        KeyCode::Char('e') if !groups_focus => app.request_edit(),
        KeyCode::Char('m') if !groups_focus => app.start_move(),
        KeyCode::Char('x') if !groups_focus => app.remove_selected_from_group(),
        KeyCode::Char('d') if !groups_focus => app.request_delete(),
        KeyCode::Char('o') if !groups_focus => app.toggle_sort(),
        KeyCode::Char('/') if !groups_focus => {
            app.mode = Mode::Input;
            app.input_kind = InputKind::Search;
            app.input.clear();
        }
        // 在错误的页面按了对应按键，给提示
        KeyCode::Char('n') | KeyCode::Char('r') | KeyCode::Char('u') => {
            app.set_error("先按 Tab 切到分组页再操作分组");
        }
        KeyCode::Char('t') | KeyCode::Char('T') | KeyCode::Char('p') | KeyCode::Char('P')
        | KeyCode::Char('D') | KeyCode::Char('e') | KeyCode::Char('m')
        | KeyCode::Char('x') | KeyCode::Char('o') | KeyCode::Char('/') => {
            app.set_error("先按 Tab 切到节点页再操作节点");
        }
        _ => {}
    }
}
