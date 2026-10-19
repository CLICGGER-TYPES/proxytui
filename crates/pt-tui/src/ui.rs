use crate::app::{App, Focus, InputKind, Mode};
use pt_core::NodeSource;
use ratatui::prelude::*;
use ratatui::widgets::*;

const ACCENT: Color = Color::Rgb(0x7a, 0xa2, 0xf7);
const SEL_BG: Color = Color::Rgb(0x2d, 0x35, 0x4a);
const DIM: Color = Color::Rgb(0x7f, 0x84, 0x8c);
const OK: Color = Color::Rgb(0x9e, 0xce, 0x6a);
const ERR: Color = Color::Rgb(0xf7, 0x76, 0x8e);
const WARN: Color = Color::Rgb(0xe0, 0xaf, 0x68);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(8),
        Constraint::Length(if app.show_logs { 8 } else { 0 }),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, app, chunks[0]);
    draw_main(frame, app, chunks[1]);
    if app.show_logs {
        draw_logs(frame, app, chunks[2]);
    }
    draw_footer(frame, app, chunks[3]);

    match app.mode {
        Mode::Input => draw_input(frame, app),
        Mode::Help => draw_help(frame, area),
        Mode::Confirm => draw_confirm(frame, app, area),
        Mode::Settings => draw_settings(frame, app, area),
        Mode::Normal => {}
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let state = if app.running {
        Span::styled("● 运行中", Style::default().fg(OK).add_modifier(Modifier::BOLD))
    } else {
        Span::styled("○ 已停止", Style::default().fg(DIM))
    };
    let active = app
        .active_node
        .and_then(|id| app.nodes.iter().find(|n| n.id == id))
        .map(|n| n.name.clone())
        .unwrap_or_else(|| "-".into());
    let mut spans = vec![
        state,
        Span::raw("  "),
        Span::styled(active, Style::default().fg(ACCENT)),
        Span::raw("  "),
        Span::styled(
            format!("{}:{}", "127.0.0.1", app.settings.mixed_port),
            Style::default().fg(DIM),
        ),
    ];
    if let Some(t) = app.traffic {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!(
                "↑{} ↓{} · {} 连接",
                fmt_bytes(t.upload),
                fmt_bytes(t.download),
                t.connections
            ),
            Style::default().fg(OK),
        ));
    }
    spans.push(Span::raw("  "));
    spans.push(Span::styled(
        &app.status,
        if app.status_error {
            Style::default().fg(ERR)
        } else {
            Style::default().fg(DIM)
        },
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_main(frame: &mut Frame, app: &mut App, area: Rect) {
    let cols = Layout::horizontal([
        Constraint::Percentage(22),
        Constraint::Percentage(43),
        Constraint::Percentage(35),
    ])
    .split(area);
    draw_groups(frame, app, cols[0]);
    draw_nodes(frame, app, cols[1]);
    draw_detail(frame, app, cols[2]);
}

fn draw_groups(frame: &mut Frame, app: &App, area: Rect) {
    let mut items = vec![Line::from(format!("全部节点 ({})", app.nodes.len()))];
    for sub in &app.subscriptions {
        let mark = if app.group_filter == Some(sub.id) { "● " } else { "  " };
        items.push(Line::from(format!("{mark}{} ({})", sub.name, sub.node_count)));
    }
    let local = app
        .nodes
        .iter()
        .filter(|n| matches!(n.source, NodeSource::Local))
        .count();
    items.push(Line::from(format!("本地节点 ({local})")));

    let blocked = Block::bordered()
        .title(" 分组 ")
        .border_style(border_style(app.focus == Focus::Groups));
    let list = List::new(items)
        .block(blocked)
        .highlight_style(Style::default().bg(SEL_BG).add_modifier(Modifier::BOLD));
    let mut state = ListState::default().with_selected(Some(app.group_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_nodes(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows: Vec<Row> = app
        .visible
        .iter()
        .filter_map(|i| app.nodes.get(*i))
        .map(|n| {
            let lat = app
                .latency
                .get(&n.id)
                .and_then(|x| *x)
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_else(|| "-".into());
            let marker = if n.info {
                "ℹ"
            } else if app.active_node == Some(n.id) {
                "●"
            } else {
                " "
            };
            let row = Row::new(vec![
                Cell::from(marker),
                Cell::from(n.name.clone()),
                Cell::from(n.protocol.scheme()),
                Cell::from(lat),
            ]);
            if n.info {
                row.style(Style::default().fg(DIM))
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(8),
            Constraint::Length(7),
        ],
    )
    .header(
        Row::new(vec!["", "名称", "协议", "延迟"])
            .style(Style::default().fg(DIM).add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::bordered()
            .title(format!(" 节点 [{}] ", app.visible.len()))
            .border_style(border_style(app.focus == Focus::Nodes)),
    )
    .row_highlight_style(Style::default().bg(SEL_BG).add_modifier(Modifier::BOLD))
    .highlight_symbol("› ");

    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_detail(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(" 详情 ")
        .border_style(Style::default().fg(DIM));
    let Some(n) = app.selected_node() else {
        frame.render_widget(
            Paragraph::new("没有节点\n按 i 导入链接或订阅").block(block).style(Style::default().fg(DIM)),
            area,
        );
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled("名称 ", Style::default().fg(DIM)),
            Span::styled(&n.name, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled("协议 ", Style::default().fg(DIM)),
            Span::raw(n.protocol.scheme().to_string()),
        ]),
        Line::from(vec![
            Span::styled("地址 ", Style::default().fg(DIM)),
            Span::raw(n.authority()),
        ]),
    ];
    if n.transport.kind != pt_core::TransportKind::Tcp {
        lines.push(Line::from(vec![
            Span::styled("传输 ", Style::default().fg(DIM)),
            Span::raw(format!("{:?}", n.transport.kind).to_lowercase()),
        ]));
    }
    if n.tls.enabled {
        let mut tls = "TLS".to_string();
        if let Some(sni) = &n.tls.sni {
            tls.push_str(&format!(" sni={sni}"));
        }
        if n.tls.reality.is_some() {
            tls.push_str(" reality");
        }
        lines.push(Line::from(vec![
            Span::styled("安全 ", Style::default().fg(DIM)),
            Span::styled(tls, Style::default().fg(WARN)),
        ]));
    }
    if n.info {
        lines.push(Line::from(Span::styled(
            "订阅信息条目，不可连接",
            Style::default().fg(WARN),
        )));
    }
    if let Some(flow) = &n.flow {
        lines.push(Line::from(vec![
            Span::styled("flow ", Style::default().fg(DIM)),
            Span::raw(flow.clone()),
        ]));
    }
    if let Some(lat) = app.latency.get(&n.id).and_then(|x| *x) {
        lines.push(Line::from(vec![
            Span::styled("延迟 ", Style::default().fg(DIM)),
            Span::styled(format!("{lat} ms"), Style::default().fg(OK)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter 连接  t 测速  d 删除",
        Style::default().fg(DIM),
    )));

    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_logs(frame: &mut Frame, app: &App, area: Rect) {
    let logs = app.logs();
    let take = area.height.saturating_sub(2) as usize;
    let lines: Vec<Line> = logs
        .iter()
        .rev()
        .take(take)
        .rev()
        .map(|l| {
            let style = if l.contains("[err]") || l.contains("ERROR") {
                Style::default().fg(ERR)
            } else if l.contains("WARN") {
                Style::default().fg(WARN)
            } else {
                Style::default().fg(DIM)
            };
            Line::from(Span::styled(l.clone(), style))
        })
        .collect();
    let block = Block::bordered()
        .title(" 日志 (L 隐藏) ")
        .border_style(Style::default().fg(DIM));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let hint = match app.mode {
        Mode::Input => "Enter 确认  Esc 取消",
        Mode::Help => "任意键关闭帮助",
        _ => "j/k 移动  Enter 连接  i 导入  t 测速  u 更新订阅  d 删除  , 设置  / 搜索  ? 帮助  q 退出",
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(DIM)))),
        area,
    );
}

fn draw_input(frame: &mut Frame, app: &App) {
    let area = centered_rect(70, 3, frame.area());
    let title = match app.input_kind {
        InputKind::Import => " 导入链接 / 订阅 URL ",
        InputKind::Search => " 搜索 ",
    };
    let value = if app.input.is_empty() {
        Span::styled("粘贴 vless:// / vmess:// / ss:// / trojan:// 或 https:// 订阅", Style::default().fg(DIM))
    } else {
        Span::raw(app.input.clone())
    };
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Line::from(value))
            .block(Block::bordered().title(title).border_style(Style::default().fg(ACCENT))),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let area = centered_rect(60, 18, area);
    let text = vec![
        Line::from(Span::styled("快捷键", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from("j / k / ↑ ↓   移动"),
        Line::from("gg / G        顶部 / 底部"),
        Line::from("Enter         连接选中节点"),
        Line::from("s             断开"),
        Line::from("i             导入链接或订阅"),
        Line::from("/             搜索"),
        Line::from("t             测试选中节点"),
        Line::from("T             测试当前列表"),
        Line::from("u             更新当前订阅"),
        Line::from("d             删除选中节点"),
        Line::from("Tab           切换焦点"),
        Line::from("L             显示/隐藏日志"),
        Line::from("q             退出"),
    ];
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::bordered()
                .title(" 帮助 ")
                .border_style(Style::default().fg(ACCENT)),
        ),
        area,
    );
}

fn draw_confirm(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered_rect(50, 7, area);
    let name = app
        .pending_delete
        .and_then(|id| app.nodes.iter().find(|n| n.id == id))
        .map(|n| n.name.clone())
        .unwrap_or_default();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(vec![
                Span::raw("确认删除 "),
                Span::styled(name, Style::default().fg(ERR).add_modifier(Modifier::BOLD)),
                Span::raw(" ?"),
            ]),
            Line::from(""),
            Line::from(Span::styled("y 删除    n / Esc 取消", Style::default().fg(DIM))),
        ])
        .block(
            Block::bordered()
                .title(" 确认 ")
                .border_style(Style::default().fg(ERR)),
        ),
        area,
    );
}

fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered_rect(50, 9, area);
    let text = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("core   ", Style::default().fg(DIM)),
            Span::styled(app.settings.core.binary(), Style::default().fg(ACCENT)),
            Span::styled("   (c 切换)", Style::default().fg(DIM)),
        ]),
        Line::from(vec![
            Span::styled("TUN    ", Style::default().fg(DIM)),
            Span::styled(
                if app.settings.tun.enabled { "开启" } else { "关闭" },
                Style::default().fg(if app.settings.tun.enabled { OK } else { DIM }),
            ),
            Span::styled("   (t 切换)", Style::default().fg(DIM)),
        ]),
        Line::from(vec![
            Span::styled("端口   ", Style::default().fg(DIM)),
            Span::raw(app.settings.mixed_port.to_string()),
        ]),
        Line::from(""),
        Line::from(Span::styled("Esc 关闭", Style::default().fg(DIM))),
    ];
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::bordered()
                .title(" 设置 ")
                .border_style(Style::default().fg(ACCENT)),
        ),
        area,
    );
}

fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n}{}", UNITS[i])
    } else {
        format!("{v:.1}{}", UNITS[i])
    }
}

fn border_style(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(DIM)
    }
}

fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let vertical = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(height),
        Constraint::Fill(1),
    ])
    .split(area);
    let horizontal = Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(vertical[1]);
    horizontal[1]
}
