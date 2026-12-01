use crate::app::{App, Focus, GroupOp, InputKind, Mode};
use qrcode::Color as QrColor;
use qrcode::QrCode;
use ratatui::prelude::*;
use ratatui::widgets::*;

// Tokyo Night 风格配色
const BG: Color = Color::Rgb(0x16, 0x16, 0x1e);
const SURFACE2: Color = Color::Rgb(0x29, 0x2e, 0x42);
const BORDER: Color = Color::Rgb(0x2f, 0x35, 0x4a);
const TEXT: Color = Color::Rgb(0xc0, 0xca, 0xf5);
const MUTED: Color = Color::Rgb(0x56, 0x5f, 0x89);
const ACCENT: Color = Color::Rgb(0x7a, 0xa2, 0xf7);
const PURPLE: Color = Color::Rgb(0xbb, 0x9a, 0xf7);
const CYAN: Color = Color::Rgb(0x7d, 0xcf, 0xff);
const GREEN: Color = Color::Rgb(0x9e, 0xce, 0x6a);
const YELLOW: Color = Color::Rgb(0xe0, 0xaf, 0x68);
const RED: Color = Color::Rgb(0xf7, 0x76, 0x8e);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    // 先清屏，避免切换分组/缩放后旧表格残留成单列字符
    frame.render_widget(Clear, area);
    // 低于最小可用尺寸时不再硬挤：弹窗与面板互相覆盖比“提示放大”更糟。
    if area.width < 30 || area.height < 8 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "窗口太小",
                Style::default().fg(YELLOW),
            ))),
            area,
        );
        return;
    }
    if area.width < 60 || area.height < 16 {
        draw_compact(frame, app, area);
        return;
    }
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(if app.testing { 1 } else { 0 }),
        Constraint::Min(8),
        Constraint::Length(if app.show_logs { 6 } else { 0 }),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, app, chunks[0]);
    if app.testing {
        draw_progress(frame, app, chunks[1]);
    }
    draw_main(frame, app, chunks[2]);
    if app.show_logs {
        draw_logs(frame, app, chunks[3]);
    }
    draw_footer(frame, app, chunks[4]);

    match app.mode {
        Mode::Input => draw_input(frame, app),
        Mode::Help => draw_help(frame, app, area),
        Mode::Confirm => draw_confirm(frame, app, area),
        Mode::Settings => draw_settings(frame, app, area),
        Mode::Routing => draw_routing(frame, app, area),
        Mode::SubEdit => draw_sub_edit(frame, app, area),
        Mode::RuleEdit => draw_rule_edit(frame, app, area),
        Mode::Connections => draw_connections(frame, app, area),
        Mode::Share => draw_share(frame, app, area),
        Mode::ChainPick => draw_chain_pick(frame, app, area),
        Mode::PresetPick => draw_preset_pick(frame, app, area),
        Mode::ProfilePick => draw_profile_pick(frame, app, area),
        Mode::DnsProfilePick => draw_dns_profile_pick(frame, app, area),
        Mode::PickGroup => draw_pick_group(frame, app, area),
        Mode::Normal => {}
    }
}

// ---------------------------------------------------------------- header

/// 窄/矮终端的最小可用视图：状态 + 节点列表 + 关键键位，弹窗降级为单行。
fn draw_compact(frame: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(2),
        Constraint::Length(1),
    ])
    .split(area);

    let state = if app.running { "●" } else { "○" };
    let node = app
        .active_node
        .and_then(|id| app.nodes.iter().find(|n| n.id == id))
        .map(|n| n.name.clone())
        .unwrap_or_else(|| "未连接".into());
    let head = format!(
        "{state} {} {node} | {}",
        app.settings.core.binary(),
        app.status
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_display(&head, area.width as usize),
            Style::default().fg(TEXT),
        ))),
        chunks[0],
    );

    let name_w = (area.width as usize).saturating_sub(8).max(4);
    let items: Vec<ListItem> = if app.focus == Focus::Groups {
        app.groups
            .iter()
            .map(|g| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        truncate_display(&g.label, name_w),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled(format!(" {}", g.count), Style::default().fg(MUTED)),
                ]))
            })
            .collect()
    } else {
        app.visible
            .iter()
            .filter_map(|i| app.nodes.get(*i))
        .map(|n| {
            let lat = app
                .latency
                .get(&n.id)
                .and_then(|x| *x)
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_else(|| "--".into());
            ListItem::new(Line::from(vec![
                Span::styled(
                    truncate_display(&display_name(&n.name), name_w),
                    Style::default().fg(if n.info { MUTED } else { TEXT }),
                ),
                Span::raw(" "),
                Span::styled(lat, Style::default().fg(MUTED)),
            ]))
        })
        .collect()
    };
    let list = List::new(items)
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸");
    let selected = if app.focus == Focus::Groups {
        app.group_cursor
    } else {
        app.selected
    };
    let mut st = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, chunks[1], &mut st);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            if app.focus == Focus::Groups {
                "j/k Enter n r d ? q"
            } else {
                "j/k Enter i r , ? q"
            },
            Style::default().fg(MUTED),
        ))),
        chunks[2],
    );

    // 设置/路由等页面在窄屏下不静默消失：明确告知需要放大，而不是让按键“无反应”。
    let needs_wide = matches!(
        app.mode,
        Mode::Settings
            | Mode::Routing
            | Mode::Help
            | Mode::PresetPick
            | Mode::ProfilePick
            | Mode::DnsProfilePick
            | Mode::SubEdit
            | Mode::RuleEdit
            | Mode::ChainPick
            | Mode::PickGroup
            | Mode::Connections
            | Mode::Share
    );
    if needs_wide {
        let r = Rect {
            x: 0,
            y: chunks[1].y + chunks[1].height.saturating_sub(1),
            width: area.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "此页面需放大到 ≥60x16",
                Style::default().fg(YELLOW),
            ))),
            r,
        );
    }

    if app.mode == Mode::Input {
        let h = 3.min(area.height);
        let r = Rect {
            x: 0,
            y: area.height.saturating_sub(h),
            width: area.width,
            height: h,
        };
        frame.render_widget(Clear, r);
        frame.render_widget(
            Paragraph::new(Line::from(format!("> {}", app.input)))
                .block(Block::bordered().border_style(Style::default().fg(ACCENT))),
            r,
        );
    } else if app.mode == Mode::Confirm {
        let h = 3.min(area.height);
        let r = Rect {
            x: 0,
            y: area.height.saturating_sub(h),
            width: area.width,
            height: h,
        };
        frame.render_widget(Clear, r);
        frame.render_widget(
            Paragraph::new(Line::from("确认? y / n"))
                .block(Block::bordered().border_style(Style::default().fg(RED))),
            r,
        );
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let state_dot = if app.running { "●" } else { "○" };
    let state_color = if app.running { GREEN } else { MUTED };
    let active = app
        .active_node
        .and_then(|id| app.nodes.iter().find(|n| n.id == id))
        .map(|n| n.name.clone())
        .unwrap_or_else(|| "未连接".into());

    let mut spans = vec![
        Span::styled(
            " PROXYTUI ",
            Style::default()
                .fg(Color::Rgb(0x1a, 0x1b, 0x26))
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            format!("{state_dot} {}", if app.running { "运行中" } else { "已停止" }),
            Style::default().fg(state_color),
        ),
        Span::raw("  "),
        Span::styled("core ", Style::default().fg(MUTED)),
        Span::styled(
            format!(
                "{} {}",
                app.settings.core.binary(),
                app.core_version
            ),
            Style::default().fg(TEXT),
        ),
        Span::raw("  "),
        Span::styled("节点 ", Style::default().fg(MUTED)),
        Span::styled(active, Style::default().fg(ACCENT)),
    ];

    if let Some(alert) = &app.alert {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!("⚠ {alert}"),
            Style::default().fg(RED).add_modifier(Modifier::BOLD),
        ));
    }

    if let Some(t) = app.traffic {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!(
                "↑{}/s  ↓{}/s",
                fmt_bytes(app.traffic_rate.0 as u64),
                fmt_bytes(app.traffic_rate.1 as u64)
            ),
            Style::default().fg(GREEN),
        ));
        if t.connections > 0 {
            spans.push(Span::styled(
                format!("  {} conn", t.connections),
                Style::default().fg(MUTED),
            ));
        }
    }

    // 状态放最右侧
    let status = if app.status.is_empty() { "就绪" } else { &app.status };
    spans.push(Span::raw("  "));
    spans.push(Span::styled(
        status.to_string(),
        if app.status_error {
            Style::default().fg(RED)
        } else {
            Style::default().fg(MUTED)
        },
    ));

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
        area,
    );
}

fn draw_progress(frame: &mut Frame, app: &App, area: Rect) {
    let ratio = if app.test_total == 0 {
        0.0
    } else {
        app.test_done as f64 / app.test_total as f64
    };
    let gauge = LineGauge::default()
        .ratio(ratio)
        .filled_style(Style::default().fg(ACCENT))
        .unfilled_style(Style::default().fg(SURFACE2))
        .label(Span::styled(
            format!("测速 {}/{}", app.test_done, app.test_total),
            Style::default().fg(MUTED),
        ));
    frame.render_widget(gauge, area);
}

// ------------------------------------------------------------------ main

fn draw_main(frame: &mut Frame, app: &mut App, area: Rect) {
    // 窄屏降级：先藏详情，再藏分组，避免表格被压成 1 格宽
    if area.width < 64 {
        draw_nodes(frame, app, area);
        return;
    }
    if area.width < 100 {
        let cols = Layout::horizontal([Constraint::Percentage(30), Constraint::Percentage(70)])
            .spacing(1)
            .split(area);
        draw_groups(frame, app, cols[0]);
        draw_nodes(frame, app, cols[1]);
        return;
    }
    let cols = Layout::horizontal([
        Constraint::Percentage(24),
        Constraint::Percentage(46),
        Constraint::Percentage(30),
    ])
    .spacing(1)
    .split(area);
    draw_groups(frame, app, cols[0]);
    draw_nodes(frame, app, cols[1]);
    draw_detail(frame, app, cols[2]);
}

fn draw_groups(frame: &mut Frame, app: &App, area: Rect) {
    let items: Vec<Line> = app
        .groups
        .iter()
        .map(|g| {
            let active = g.filter == app.group_filter;
            let icon = match g.filter {
                crate::app::GroupFilter::All => "≡",
                crate::app::GroupFilter::Sub(_) => "◆",
                crate::app::GroupFilter::Manual(_) => "◇",
            };
            let name_style = if active {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            let memo = match g.filter {
                crate::app::GroupFilter::Manual(id) => app
                    .manual_groups
                    .iter()
                    .find(|x| x.id == id)
                    .map(|x| x.memo.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let has_traffic = matches!(g.filter, crate::app::GroupFilter::Sub(id)
                if app.subscriptions.iter().any(|s| s.id == id
                    && (s.traffic_used.is_some() || s.expires_at.is_some())));
            let label = if has_traffic {
                let budget = (area.width as usize).saturating_sub(20).max(6);
                let total_chars = g.label.chars().count();
                let mut short: String = g.label.chars().take(budget).collect();
                if total_chars > budget {
                    short.push('…');
                }
                short
            } else {
                g.label.clone()
            };
            let mut spans = vec![
                Span::styled(
                    format!("{icon} "),
                    Style::default().fg(if active { ACCENT } else { MUTED }),
                ),
                Span::styled(label, name_style),
                Span::styled(format!("  {}", g.count), Style::default().fg(MUTED)),
            ];
            if !memo.is_empty() {
                let short: String = memo.chars().take(12).collect();
                spans.push(Span::styled(
                    format!("  {}", short),
                    Style::default().fg(BORDER),
                ));
            }
            // 订阅的流量与到期（机场通过 subscription-userinfo 头返回）
            if let crate::app::GroupFilter::Sub(id) = g.filter {
                if let Some(sub) = app.subscriptions.iter().find(|s| s.id == id) {
                    match (sub.traffic_used, sub.traffic_total) {
                        (Some(used), Some(total)) if total > 0 => spans.push(Span::styled(
                            format!("  {}/{}", crate::app::fmt_bytes_short(used), crate::app::fmt_bytes_short(total)),
                            Style::default().fg(MUTED),
                        )),
                        (Some(used), _) => spans.push(Span::styled(
                            format!("  {}", crate::app::fmt_bytes_short(used)),
                            Style::default().fg(MUTED),
                        )),
                        _ => {}
                    }
                    if let Some(exp) = sub.expires_at {
                        let days = (exp - chrono::Utc::now()).num_days();
                        let (text, color) = if days < 0 {
                            (" 已过期".to_string(), RED)
                        } else if days <= 3 {
                            (format!(" {}d", days), YELLOW)
                        } else {
                            (format!(" {}d", days), MUTED)
                        };
                        spans.push(Span::styled(text, Style::default().fg(color)));
                    }
                }
            }
            Line::from(spans)
        })
        .collect();

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border_style(app.focus == Focus::Groups))
        .title(Line::from(Span::styled(
            if app.focus == Focus::Groups { "▶ 分组 " } else { "  分组 " },
            Style::default()
                .fg(if app.focus == Focus::Groups { ACCENT } else { MUTED })
                .add_modifier(Modifier::BOLD),
        )))
        .padding(Padding::horizontal(1));

    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(SURFACE2).fg(Color::White));
    let mut state = ListState::default().with_selected(Some(app.group_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_nodes(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 34 || area.height < 5 {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(border_style(app.focus == Focus::Nodes))
            .title(Line::from(Span::styled(
                " 节点 ",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(
                    "窗口太窄",
                    Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "请把终端放大到至少 34 列",
                    Style::default().fg(BORDER),
                )),
            ])
            .alignment(Alignment::Center)
            .block(block),
            area,
        );
        return;
    }

    if app.visible.is_empty() {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(border_style(app.focus == Focus::Nodes))
            .title(Line::from(vec![
                Span::styled(" 节点 ", Style::default().fg(MUTED).add_modifier(Modifier::BOLD)),
                Span::styled(format!("{}  ", app.current_group_label()), Style::default().fg(ACCENT)),
            ]))
            .padding(Padding::horizontal(1));
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(""),
                Line::from(Span::styled(
                    "这个分组还没有节点",
                    Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "先到其他分组按 m 加入，或按 i 导入",
                    Style::default().fg(BORDER),
                )),
            ])
            .alignment(Alignment::Center)
            .block(block),
            area,
        );
        return;
    }

    let name_width = (area.width as usize).saturating_sub(34).max(6);
    let rows: Vec<Row> = app
        .visible
        .iter()
        .filter_map(|i| app.nodes.get(*i))
        .map(|n| {
            let (lat, lat_style) = match app.latency.get(&n.id).and_then(|x| *x) {
                Some(ms) => {
                    let style = if ms < 150 {
                        Style::default().fg(GREEN)
                    } else if ms < 400 {
                        Style::default().fg(YELLOW)
                    } else {
                        Style::default().fg(RED)
                    };
                    (format!("{ms} ms"), style)
                }
                None => ("--".to_string(), Style::default().fg(MUTED)),
            };

            let (marker, marker_style) = if app.marked.contains(&n.id) {
                ("✓", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))
            } else if n.info {
                ("ℹ", Style::default().fg(MUTED))
            } else if app.active_node == Some(n.id) {
                ("●", Style::default().fg(GREEN))
            } else {
                (" ", Style::default())
            };

            let name_style = if n.info {
                Style::default().fg(MUTED)
            } else {
                Style::default().fg(TEXT)
            };

            let speed = app
                .speed
                .get(&n.id)
                .map(|v| format!("{v:.1}M/s"))
                .unwrap_or_else(|| "--".into());
            let row = Row::new(vec![
                Cell::from(Span::styled(marker, marker_style)),
                Cell::from(Span::styled(
                    truncate_display(&display_name(&n.name), name_width),
                    name_style,
                )),
                Cell::from(Span::styled(
                    n.protocol.scheme().to_uppercase(),
                    Style::default().fg(protocol_color(n.protocol)),
                )),
                Cell::from(Span::styled(lat, lat_style)),
                Cell::from(Span::styled(speed, Style::default().fg(CYAN))),
            ]);
            if n.info {
                row.style(Style::default().fg(MUTED))
            } else {
                row
            }
        })
        .collect();

    let header = Row::new(vec!["", "名称", "协议", "延迟", "速度"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));

    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Min(10),
            Constraint::Length(9),
            Constraint::Length(8),
            Constraint::Length(8),
        ],
    )
    .header(header)
    .column_spacing(1)
    .block(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(border_style(app.focus == Focus::Nodes))
            .title(Line::from(vec![
                Span::styled(
                    if app.focus == Focus::Nodes { "▶ 节点 " } else { "  节点 " },
                    Style::default()
                        .fg(if app.focus == Focus::Nodes { ACCENT } else { MUTED })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    {
                        let full = app.current_group_label();
                        let short: String = full.chars().take(24).collect();
                        if full.chars().count() > 24 {
                            format!("{short}… ")
                        } else {
                            format!("{short} ")
                        }
                    },
                    Style::default().fg(ACCENT),
                ),
                Span::styled(
                    if app.marked.is_empty() {
                        String::new()
                    } else {
                        format!("✓{} ", app.marked.len())
                    },
                    Style::default().fg(ACCENT),
                ),
                Span::styled(
                    if app.search.is_empty() {
                        String::new()
                    } else {
                        format!("/{} ", app.search)
                    },
                    Style::default().fg(YELLOW),
                ),
                Span::styled(
                    app.current_sub_traffic_text()
                        .map(|t| format!("{t} "))
                        .unwrap_or_default(),
                    Style::default().fg(MUTED),
                ),
                Span::styled(
                    format!(
                        "({}){} ",
                        app.visible.len(),
                        format!(" {} ", app.sort_mode.label())
                    ),
                    Style::default().fg(MUTED),
                ),
            ]))
            .padding(Padding::horizontal(1)),
    )
    .row_highlight_style(Style::default().bg(SURFACE2).add_modifier(Modifier::BOLD))
    .highlight_symbol("");

    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_detail(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER))
        .title(Line::from(Span::styled(
            " 详情 ",
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        )))
        .padding(Padding::new(1, 1, 0, 0));

    let Some(n) = app.selected_node() else {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled("没有节点", Style::default().fg(MUTED))),
                Line::from(Span::styled("按 i 导入链接或订阅", Style::default().fg(BORDER))),
            ])
            .block(block),
            area,
        );
        return;
    };

    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            display_name(&n.name),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled(n.protocol.scheme().to_uppercase(), Style::default().fg(protocol_color(n.protocol))),
            Span::styled("  ", Style::default()),
            Span::styled(n.authority(), Style::default().fg(MUTED)),
        ]),
        Line::from(Span::styled(
            "────────────────────────",
            Style::default().fg(SURFACE2),
        )),
    ];

    if n.info {
        lines.push(Line::from(Span::styled(
            "订阅信息条目 · 不可连接",
            Style::default().fg(YELLOW),
        )));
    }

    let mut kv = |k: &str, v: String| {
        lines.push(Line::from(vec![
            Span::styled(pad_label(k, 8), Style::default().fg(MUTED)),
            Span::styled(v, Style::default().fg(TEXT)),
        ]));
    };

    kv("传输", format!("{:?}", n.transport.kind).to_lowercase());
    if n.tls.enabled {
        let mut t = "TLS".to_string();
        if let Some(sni) = &n.tls.sni {
            t.push_str(&format!(" · {sni}"));
        }
        if n.tls.reality.is_some() {
            t.push_str(" · reality");
        }
        kv("安全", t);
    }
    if let Some(flow) = &n.flow {
        kv("flow", flow.clone());
    }
    match n.transport.kind {
        pt_core::TransportKind::Ws => {
            if let Some(path) = &n.transport.path {
                kv("path", path.clone());
            }
            if let Some(host) = &n.transport.host {
                kv("host", host.clone());
            }
        }
        pt_core::TransportKind::Grpc => {
            if let Some(svc) = &n.transport.service_name {
                kv("service", svc.clone());
            }
        }
        _ => {}
    }
    if let Some(fp) = &n.tls.fingerprint {
        kv("指纹", fp.clone());
    }
    if let Some(ms) = app.latency.get(&n.id).and_then(|x| *x) {
        kv("延迟", format!("{ms} ms"));
    }
    if let Some((up, down)) = app.node_traffic.get(&n.id) {
        kv(
            "本次流量",
            format!("↑{}  ↓{}", fmt_bytes(*up), fmt_bytes(*down)),
        );
    } else if app.active_node == Some(n.id) {
        if let Some(t) = app.traffic {
            kv(
                "本次流量",
                format!("↑{}  ↓{}", fmt_bytes(t.upload), fmt_bytes(t.download)),
            );
        }
    }
    if let Some((up, down)) = app.today_node.get(&n.id) {
        kv(
            "今日流量",
            format!("↑{}  ↓{}", fmt_bytes(*up), fmt_bytes(*down)),
        );
    }
    if let Some((up, down)) = app.history_node.get(&n.id) {
        kv(
            "累计流量",
            format!("↑{}  ↓{}", fmt_bytes(*up), fmt_bytes(*down)),
        );
    }
    if let Some(sub) = subscription_of(app, n) {
        kv("来源", sub);
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter 连接   t 测速   e 编辑",
        Style::default().fg(BORDER),
    )));

    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn subscription_of(app: &App, n: &pt_core::Node) -> Option<String> {
    if let pt_core::NodeSource::Subscription { sub_id, .. } = &n.source {
        app.subscriptions
            .iter()
            .find(|s| s.id == *sub_id)
            .map(|s| s.name.clone())
    } else {
        Some("本地".to_string())
    }
}

fn draw_logs(frame: &mut Frame, app: &App, area: Rect) {
    let logs = app.logs();
    let take = area.height.saturating_sub(2) as usize;
    if logs.is_empty() {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(SURFACE2))
            .title(Line::from(Span::styled(
                " 日志 ",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )))
            .padding(Padding::horizontal(1));
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "等待 core 日志…",
                Style::default().fg(BORDER),
            )))
            .block(block),
            area,
        );
        return;
    }
    let lines: Vec<Line> = logs
        .iter()
        .rev()
        .take(take)
        .rev()
        .map(|l| {
            let (color, text) = if l.contains("ERROR") || l.contains("FATAL") {
                (RED, l.clone())
            } else if l.contains("WARN") {
                (YELLOW, l.clone())
            } else if l.contains("INFO") {
                (MUTED, l.clone())
            } else {
                (BORDER, l.clone())
            };
            Line::from(Span::styled(text, Style::default().fg(color)))
        })
        .collect();

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(SURFACE2))
        .title(Line::from(Span::styled(
            " 日志 ",
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        )))
        .padding(Padding::horizontal(1));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let (hints, tab_hint): (&[(&str, &str)], &str) = match app.mode {
        Mode::Input => (&[("Enter", "确认"), ("Esc", "取消")], ""),
        Mode::Help => (&[("j/k", "滚动"), ("Esc", "关闭")], ""),
        Mode::Settings => (
            &[
                ("j/k", "选择"),
                ("Enter", "修改"),
                ("←/→", "调整"),
                ("Tab", "分类/字段"),
                ("1-7", "分类直达"),
                ("/", "搜索设置"),
                ("Esc", "返回"),
            ],
            "",
        ),
        Mode::PickGroup => (&[("j/k", "选择"), ("Enter", "确认"), ("Esc", "取消")], ""),
        Mode::Share => (&[("Esc", "关闭")], ""),
        Mode::ChainPick => (
            &[("j/k", "选择"), ("Enter", "确定"), ("x", "清除"), ("Esc", "返回")],
            "",
        ),
        Mode::Connections => (
            &[("j/k", "选择"), ("d", "关闭连接"), ("Esc", "返回")],
            "",
        ),
        Mode::RuleEdit => (
            &[
                ("j/k", "选择"),
                ("Enter", "编辑/切换"),
                ("←/→", "开关/动作"),
                ("Esc", "返回规则列表"),
            ],
            "",
        ),
        Mode::PresetPick => (
            &[("j/k", "选择"), ("Enter", "添加预设"), ("Esc", "返回")],
            "",
        ),
        Mode::ProfilePick => (
            &[
                ("j/k", "选择"),
                ("Enter", "切换"),
                ("n", "新建"),
                ("d", "删除"),
                ("Esc", "返回"),
            ],
            "",
        ),
        Mode::SubEdit => (
            &[
                ("j/k", "选择"),
                ("Enter", "编辑/切换"),
                ("←/→", "调整"),
                ("Esc", "保存返回"),
            ],
            "",
        ),
        Mode::Routing => (
            &[
                ("j/k", "选择"),
                ("p", "方案"),
                ("n", "预设"),
                ("N", "新建"),
                ("e", "编辑"),
                ("Space", "启停"),
                ("J/K", "排序"),
                ("c/b", "大陆/广告"),
                ("d", "删除"),
                ("Esc", "返回"),
            ],
            "",
        ),
        Mode::Confirm => (
            &[
                ("←/→", "选择"),
                ("Enter", "确认"),
                ("y/n", "快捷"),
                ("Esc", "取消"),
            ],
            "",
        ),
        _ if app.focus == Focus::Groups => (
            &[
                ("j/k", "移动"),
                ("Enter", "进入"),
                ("n", "新建"),
                ("r", "改名"),
                ("d", "删除"),
                ("e", "编辑订阅"),
                ("u", "更新订阅"),
                ("?" , "帮助"),
                ("q", "退出"),
            ],
            "Tab 节点",
        ),
        _ => (
            &[
                // 80 列只放得下前几项，必须把入口类键位排在前面。
                ("Enter", "连接"),
                ("i", "导入"),
                ("r", "路由"),
                (",", "设置"),
                ("?", "帮助"),
                ("q", "退出"),
                ("t/T", "测速"),
                ("/", "搜索"),
                ("Space", "标记"),
                ("A", "全选"),
                ("J/K", "排序"),
                ("u", "UDP"),
                ("p/P", "tcping"),
                ("D", "去重"),
                ("c", "连接"),
                ("S", "速度"),
                ("Q", "二维码"),
                ("e", "编辑"),
                ("m", "分组"),
                ("d", "删除"),
            ],
            "Tab 分组",
        ),
    };

    render_hints(frame, area, hints, tab_hint);
}

/// 按可用宽度裁剪提示：放不下的尾项直接丢掉，末尾补 “…” 而不是被终端硬截。
fn render_hints(
    frame: &mut Frame,
    area: Rect,
    hints: &[(&str, &str)],
    tab_hint: &str,
) {
    let budget = area.width as usize;
    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;
    let mut dropped = false;

    if !tab_hint.is_empty() {
        let chunk = format!(" {tab_hint} ");
        used += text_width(&chunk);
        spans.push(Span::styled(chunk, Style::default().fg(ACCENT)));
    }
    for (key, label) in hints {
        let key_chunk = format!(" {key} ");
        let label_chunk = format!(" {label} ");
        let w = text_width(&key_chunk) + text_width(&label_chunk);
        // 至少留 1 列给省略号
        if used + w + 1 > budget {
            dropped = true;
            break;
        }
        used += w;
        spans.push(Span::styled(
            key_chunk,
            Style::default().fg(BG).bg(SURFACE2).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(label_chunk, Style::default().fg(MUTED)));
    }
    if dropped && used + 2 <= budget {
        spans.push(Span::styled("…", Style::default().fg(BORDER)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// 终端显示宽度：CJK 与 emoji 记 2 列。
fn text_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    let c = c as u32;
    if c > 0x2e80 || (0x1F300..=0x1FAFF).contains(&c) {
        2
    } else {
        1
    }
}

// ---------------------------------------------------------------- dialogs

fn draw_input(frame: &mut Frame, app: &App) {
    let area = centered(70, 3, frame.area());
    let (title, placeholder) = match app.input_kind {
        InputKind::Import => (
            " 导入链接 / 订阅 URL ",
            "vless:// / vmess:// / ss:// / trojan:// 或 https:// 订阅",
        ),
        InputKind::Search => (" 搜索 ", "节点名称或服务器关键字"),
        InputKind::SettingSearch => (" 搜索设置项 ", "例如 端口 / DNS / 内核 / 更新"),
        InputKind::ProfileName => (" 路由方案名称 ", "例如 工作 / 游戏 / 全局"),
        InputKind::DnsProfileName => (" DNS 方案名称 ", "例如 默认 / 防污染 / 远程"),
        InputKind::GroupName => (
            match app.group_op {
                Some(GroupOp::Create) => " 新建分组 ",
                Some(GroupOp::Memo) => " 分组备注 ",
                _ => " 重命名分组 ",
            },
            "输入分组名称",
        ),
        InputKind::RuleField => (
            match app.rule_field {
                0 => " 规则名称 ",
                3 => " 域名（逗号分隔） ",
                4 => " IP / CIDR（逗号分隔） ",
                5 => " 端口（逗号分隔） ",
                6 => " 进程名 ",
                _ => " 规则字段 ",
            },
            "",
        ),
        InputKind::SubField => (
            match app.sub_field {
                0 => " 订阅名称 ",
                1 => " 订阅地址 ",
                2 => " 更多订阅地址（逗号或换行分隔） ",
                3 => " 启用 ",
                4 => " 自动更新间隔（小时，0=关闭） ",
                5 => " User-Agent ",
                6 => " 请求头 JSON（如 {\"X-Token\":\"abc\"}） ",
                7 => " 别名过滤正则 ",
                10 => " 备注 ",
                _ => " 订阅字段 ",
            },
            "",
        ),
        InputKind::SettingValue => {
            use crate::app::SettingsField::*;
            match app.settings_field {
                Some(MixedPort) => (" 设置混合端口 ", "1-65535"),
                Some(ApiPort) => (" 设置 API 端口 ", "1-65535"),
                Some(TestUrl) => (" 设置测速 URL ", "http://..."),
                Some(Concurrency) => (" 设置测速并发 ", "1-32"),
                Some(DnsBootstrap) => (" 设置 Bootstrap DNS ", "可为空，例如 223.5.5.5"),
                Some(GeoHours) => (" Geo 自动更新间隔 ", "小时，0=关闭"),
                Some(LanPort) => (" 局域网端口 ", "留空关闭"),
                Some(SniffTypes) => (" 探测类型 ", "http,tls,quic"),
                _ => (" 设置 ", ""),
            }
        }
    };

    let inner_w = area.width.saturating_sub(4).max(8) as usize;
    let line = if app.input.is_empty() {
        Line::from(Span::styled(placeholder, Style::default().fg(MUTED)))
    } else {
        let chars: Vec<char> = app.input.chars().collect();
        let cur = chars.len().saturating_sub(app.input_from_end);
        // 光标可见的横向窗口：先回退装前文，再用剩余宽度装后文。
        let mut start = cur;
        let mut used = 0usize;
        while start > 0 {
            let w = char_width(chars[start - 1]);
            if used + w + 1 > inner_w {
                break;
            }
            used += w;
            start -= 1;
        }
        let mut end = cur;
        let mut used2 = used;
        while end < chars.len() {
            let w = char_width(chars[end]);
            if used2 + w + 1 > inner_w {
                break;
            }
            used2 += w;
            end += 1;
        }
        let mut spans: Vec<Span> = Vec::new();
        if start > 0 {
            spans.push(Span::styled("…", Style::default().fg(MUTED)));
        }
        let before: String = chars[start..cur].iter().collect();
        spans.push(Span::styled(before, Style::default().fg(TEXT)));
        if cur < chars.len() {
            spans.push(Span::styled(
                chars[cur].to_string(),
                Style::default().fg(BG).bg(ACCENT),
            ));
        } else {
            spans.push(Span::styled("▏", Style::default().fg(ACCENT)));
        }
        let after: String = chars[(cur + 1).min(chars.len())..end].iter().collect();
        if !after.is_empty() {
            spans.push(Span::styled(after, Style::default().fg(TEXT)));
        }
        if end < chars.len() {
            spans.push(Span::styled("…", Style::default().fg(MUTED)));
        }
        Line::from(spans)
    };

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(line).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(title, Style::default().fg(ACCENT)))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}

fn draw_confirm(frame: &mut Frame, app: &App, area: Rect) {
    // 目标名可能很长：弹窗随终端变宽，并把说明折行，避免看不到删的是什么。
    let width = area.width.saturating_sub(6).clamp(40, 76);
    let height = area.height.saturating_sub(2).clamp(8, 12);
    let area = centered(width, height, area);

    let (title, target, note) = if !app.pending_batch.is_empty() {
        (
            " 删除节点 ",
            format!("删除选中的 {} 个节点？", app.pending_batch.len()),
            "只删除节点，不影响订阅与分组",
        )
    } else if !app.pending_dedupe.is_empty() {
        (
            " 去重 ",
            format!("删除 {} 个重复节点？", app.pending_dedupe.len()),
            "同协议/地址/端口/凭据算同一个，保留先出现的一条",
        )
    } else if app.pending_quit {
        (
            " 退出 ",
            "停止 core 并退出 proxytui？".to_string(),
            "会断开当前连接并恢复系统代理",
        )
    } else if let Some(filter) = app.pending_group_delete {
        let label = app
            .groups
            .iter()
            .find(|g| g.filter == filter)
            .map(|g| g.label.clone())
            .unwrap_or_default();
        match filter {
            crate::app::GroupFilter::Sub(_) => (
                " 删除订阅 ",
                label,
                "会同时删除该订阅下的节点",
            ),
            _ => (" 删除分组 ", label, "分组删除后，节点仍保留在“全部”中"),
        }
    } else if let Some(idx) = app.pending_rule_delete {
        let name = app
            .settings
            .routing
            .rules
            .get(idx)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        (" 删除规则 ", name, "只删除这条路由规则")
    } else {
        let name = app
            .pending_delete
            .and_then(|id| app.nodes.iter().find(|n| n.id == id))
            .map(|n| n.name.clone())
            .unwrap_or_default();
        (" 确认 ", name, "只删除这个节点")
    };

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(vec![
                Span::styled(title.trim().to_string(), Style::default().fg(MUTED)),
                Span::raw("  "),
                Span::styled(target, Style::default().fg(RED).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(Span::styled(note, Style::default().fg(BORDER))),
            Line::from(""),
            Line::from(""),
            Line::from(vec![
                Span::styled(
                    if app.confirm_choice == 0 { "▸ 确认 " } else { "  确认 " },
                    Style::default()
                        .fg(if app.confirm_choice == 0 { BG } else { MUTED })
                        .bg(if app.confirm_choice == 0 { RED } else { SURFACE2 }),
                ),
                Span::styled(
                    if app.pending_quit {
                        " 退出    "
                    } else if !app.pending_dedupe.is_empty() {
                        " 去重    "
                    } else if !app.pending_batch.is_empty() {
                        " 删除    "
                    } else {
                        " 删除    "
                    },
                    Style::default().fg(MUTED),
                ),
                Span::styled(
                    if app.confirm_choice == 1 { "▸ 取消 " } else { "  取消 " },
                    Style::default()
                        .fg(if app.confirm_choice == 1 { BG } else { MUTED })
                        .bg(if app.confirm_choice == 1 { ACCENT } else { SURFACE2 }),
                ),
                Span::styled("   ←/→ 选择  Enter 确认", Style::default().fg(BORDER)),
            ]),
        ])
        .wrap(Wrap { trim: false })
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(title, Style::default().fg(RED)))
                .border_style(Style::default().fg(RED))
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}

fn draw_routing(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered(94, area.height.saturating_sub(4).max(10), area);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(ACCENT))
        .title(Line::from(vec![
            Span::styled(
                " 路由规则 ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "({}) · {} · 方案 {} · 绕过大陆{} · 广告拦截{} ",
                    app.settings.routing.rules.len(),
                    match app.settings.mode {
                        pt_core::settings::RouteMode::Rule => "规则",
                        pt_core::settings::RouteMode::Global => "全局",
                        pt_core::settings::RouteMode::Direct => "直连",
                    },
                    app.active_routing_name(),
                    if app.settings.routing.cn_direct { "开" } else { "关" },
                    if app.settings.routing.block_ads { "开" } else { "关" }
                ),
                Style::default().fg(MUTED),
            ),
        ]))
        .padding(Padding::horizontal(1));

    if app.settings.routing.rules.is_empty() {
        frame.render_widget(Clear, area);
        fill(area, frame);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(
                    "还没有自定义规则",
                    Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "按 n 从内置预设添加（私网/大陆/广告/苹果/微软/电报/OpenAI），N 新建空白规则",
                    Style::default().fg(BORDER),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "规则从上到下匹配，可覆盖“绕过大陆”与“广告拦截”开关",
                    Style::default().fg(BORDER),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "j/k 选择  n 预设  N 新建  e 编辑  Space 启停  J/K 排序  d 删除  Esc 返回",
                    Style::default().fg(BORDER),
                )),
            ])
            .block(block),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = app
        .settings
        .routing
        .rules
        .iter()
        .map(|r| {
            let action = match r.action {
                pt_core::settings::RouteAction::Direct => ("DIRECT", GREEN),
                pt_core::settings::RouteAction::Proxy => ("PROXY", ACCENT),
                pt_core::settings::RouteAction::Block => ("BLOCK", RED),
            };
            let mut conds: Vec<String> = Vec::new();
            if !r.domains.is_empty() {
                conds.push(format!("host:{}", r.domains.join(",")));
            }
            if !r.ip_cidrs.is_empty() {
                conds.push(format!("ip:{}", r.ip_cidrs.join(",")));
            }
            if !r.ports.is_empty() {
                conds.push(format!("port:{}", r.ports.join(",")));
            }
            if let Some(p) = r.process.as_deref().filter(|p| !p.is_empty()) {
                conds.push(format!("proc:{p}"));
            }
            let cond = if conds.is_empty() {
                "无条件（不生效）".to_string()
            } else {
                conds.join("  ")
            };
            ListItem::new(Line::from(vec![
                Span::styled(
                    if r.enabled { "● " } else { "○ " },
                    Style::default().fg(if r.enabled { GREEN } else { MUTED }),
                ),
                Span::styled(
                    pad_label(&r.name, 18),
                    Style::default().fg(TEXT),
                ),
                Span::styled(format!("{:<8}", action.0), Style::default().fg(action.1)),
                Span::styled(cond, Style::default().fg(MUTED)),
            ]))
        })
        .collect();

    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.routing_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_chain_pick(frame: &mut Frame, app: &App, area: Rect) {
    let height = area.height.saturating_sub(4).clamp(8, 24);
    let area = centered(72, height, area);
    let title = if app.chain_target == 0 { " 前置节点 " } else { " 落地节点 " };

    let mut items: Vec<ListItem> = Vec::new();
    for n in app.chain_candidates() {
        let selected = app.settings.chain_prev == Some(n.id) || app.settings.chain_next == Some(n.id);
        items.push(ListItem::new(Line::from(vec![
            Span::styled(if selected { "● " } else { "  " }, Style::default().fg(ACCENT)),
            Span::styled(display_name(&n.name), Style::default().fg(TEXT)),
            Span::styled(format!("  {}", n.protocol.scheme()), Style::default().fg(MUTED)),
        ])));
    }

    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(title, Style::default().fg(ACCENT)))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        )
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.chain_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_preset_pick(frame: &mut Frame, app: &App, area: Rect) {
    let height = area.height.saturating_sub(4).clamp(10, 24);
    let area = centered(86, height, area);

    let items: Vec<ListItem> = pt_core::presets::PRESETS
        .iter()
        .map(|p| {
            let (action, color) = match p.action {
                pt_core::settings::RouteAction::Direct => ("DIRECT", GREEN),
                pt_core::settings::RouteAction::Proxy => ("PROXY", ACCENT),
                pt_core::settings::RouteAction::Block => ("BLOCK", RED),
            };
            let conds: Vec<String> = p
                .domains
                .iter()
                .chain(p.ip_cidrs.iter())
                .map(|s| s.to_string())
                .collect();
            ListItem::new(Line::from(vec![
                Span::styled(pad_label(p.name, 14), Style::default().fg(TEXT)),
                Span::styled(format!("{:<8}", action), Style::default().fg(color)),
                Span::styled(conds.join(","), Style::default().fg(MUTED)),
            ]))
        })
        .collect();

    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Line::from(vec![
                    Span::styled(
                        " 内置预设规则 ",
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("Enter 添加 · Esc 返回 ", Style::default().fg(MUTED)),
                ]))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        )
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.preset_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_profile_pick(frame: &mut Frame, app: &App, area: Rect) {
    let height = area.height.saturating_sub(4).clamp(8, 20);
    let area = centered(72, height, area);
    let items: Vec<ListItem> = app
        .settings
        .routing_profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let active = i == app.settings.active_routing;
            ListItem::new(Line::from(vec![
                Span::styled(if active { "● " } else { "  " }, Style::default().fg(ACCENT)),
                Span::styled(p.name.clone(), Style::default().fg(TEXT)),
                Span::styled(
                    format!("  {} 条规则", p.routing.rules.len()),
                    Style::default().fg(MUTED),
                ),
            ]))
        })
        .collect();
    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Line::from(vec![
                    Span::styled(
                        " 路由方案 ",
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("Enter 切换 · n 新建 · d 删除 · Esc 返回 ", Style::default().fg(MUTED)),
                ]))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        )
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.profile_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_dns_profile_pick(frame: &mut Frame, app: &App, area: Rect) {
    let height = area.height.saturating_sub(4).clamp(8, 20);
    let area = centered(72, height, area);
    let items: Vec<ListItem> = app
        .settings
        .dns_profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let active = i == app.settings.active_dns;
            ListItem::new(Line::from(vec![
                Span::styled(if active { "● " } else { "  " }, Style::default().fg(ACCENT)),
                Span::styled(p.name.clone(), Style::default().fg(TEXT)),
                Span::styled(
                    format!("  {} / {}", p.dns.direct, p.dns.remote),
                    Style::default().fg(MUTED),
                ),
            ]))
        })
        .collect();
    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Line::from(vec![
                    Span::styled(
                        " DNS 方案 ",
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("Enter 切换 · n 新建 · d 删除 · Esc 返回 ", Style::default().fg(MUTED)),
                ]))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        )
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.dns_profile_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_share(frame: &mut Frame, app: &App, area: Rect) {
    let code = match QrCode::new(app.share_link.as_bytes()) {
        Ok(c) => c,
        Err(e) => {
            frame.render_widget(
                Paragraph::new(format!("无法生成二维码: {e}"))
                    .style(Style::default().fg(RED)),
                area,
            );
            return;
        }
    };
    let colors = code.to_colors();
    let width = code.width();
    let mut lines: Vec<Line> = Vec::new();
    for y in (0..width).step_by(2) {
        let mut spans = Vec::new();
        for x in 0..width {
            let top = colors[y * width + x] == QrColor::Dark;
            let bottom = y + 1 < width && colors[(y + 1) * width + x] == QrColor::Dark;
            let ch = match (top, bottom) {
                (true, true) => "█",
                (true, false) => "▀",
                (false, true) => "▄",
                (false, false) => " ",
            };
            spans.push(Span::styled(
                ch,
                Style::default().fg(Color::Black).bg(Color::White),
            ));
        }
        lines.push(Line::from(spans));
    }
    let qr_h = lines.len() as u16;
    let want_h = qr_h + 6;
    let popup_w = ((width + 6).min(area.width as usize)) as u16;

    // 终端放不下二维码时不要溢出到日志区：退化成可读的文本分享。
    if want_h + 2 > area.height || popup_w + 2 > area.width {
        let popup = centered(
            area.width.saturating_sub(4).min(80),
            area.height.saturating_sub(2).min(12),
            area,
        );
        let mut text: Vec<Line> = vec![
            Line::from(Span::styled(
                "终端太小，无法显示二维码；复制下面的链接导入：",
                Style::default().fg(MUTED),
            )),
            Line::from(""),
        ];
        for chunk in wrap_text(&app.share_link, popup.width.saturating_sub(4) as usize) {
            text.push(Line::from(Span::styled(chunk, Style::default().fg(TEXT))));
        }
        text.push(Line::from(""));
        text.push(Line::from(Span::styled(
            "y 复制（OSC52）   Esc 关闭",
            Style::default().fg(BORDER),
        )));
        frame.render_widget(Clear, popup);
        fill(popup, frame);
        frame.render_widget(
            Paragraph::new(text).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(Span::styled(" 分享链接 ", Style::default().fg(ACCENT)))
                    .border_style(Style::default().fg(ACCENT))
                    .padding(Padding::horizontal(1)),
            ),
            popup,
        );
        return;
    }
    let height = want_h;
    let popup = centered(popup_w, height, area);
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "手机扫码导入 · y 复制链接",
        Style::default().fg(MUTED),
    )));
    lines.push(Line::from(Span::styled(
        "y 复制（OSC52）   Esc 关闭",
        Style::default().fg(BORDER),
    )));

    frame.render_widget(Clear, popup);
    fill(popup, frame);
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(Span::styled(" 分享链接 ", Style::default().fg(ACCENT)))
                    .border_style(Style::default().fg(ACCENT))
                    .padding(Padding::horizontal(1)),
            ),
        popup,
    );
}

fn draw_connections(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered(96, area.height.saturating_sub(4).max(8), area);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(
            format!(" 连接列表 ({}) ", app.connections.len()),
            Style::default().fg(ACCENT),
        ))
        .padding(Padding::horizontal(1));

    if app.connections.is_empty() {
        frame.render_widget(Clear, area);
        fill(area, frame);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled("当前没有活动连接", Style::default().fg(MUTED))),
                Line::from(""),
                Line::from(Span::styled(
                    "j/k 选择   d 关闭连接   Esc 返回",
                    Style::default().fg(BORDER),
                )),
            ])
            .block(block),
            area,
        );
        return;
    }

    let items: Vec<ListItem> = app
        .connections
        .iter()
        .map(|c| {
            let host = if c.host.is_empty() {
                "(IP)"
            } else {
                &c.host
            };
            ListItem::new(Line::from(vec![
                Span::styled(pad_label(host, 40), Style::default().fg(TEXT)),
                Span::styled(pad_label(&c.chains, 14), Style::default().fg(MUTED)),
                Span::styled(
                    format!("↑{} ↓{}", fmt_bytes(c.upload), fmt_bytes(c.download)),
                    Style::default().fg(CYAN),
                ),
            ]))
        })
        .collect();

    frame.render_widget(Clear, area);
    fill(area, frame);
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(SURFACE2))
        .highlight_symbol("▸ ");
    let mut state = ListState::default().with_selected(Some(app.conn_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}


fn draw_rule_edit(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered(82, 14, area);
    let Some(idx) = app.rule_edit_idx else { return };
    let Some(rule) = app.settings.routing.rules.get(idx) else { return };

    let action = match rule.action {
        pt_core::settings::RouteAction::Direct => ("DIRECT", GREEN),
        pt_core::settings::RouteAction::Proxy => ("PROXY", ACCENT),
        pt_core::settings::RouteAction::Block => ("BLOCK", RED),
    };
    let list = |v: &Vec<String>| {
        if v.is_empty() {
            "无".to_string()
        } else {
            v.join(",")
        }
    };
    let rows: Vec<(&str, String, Option<Color>)> = vec![
        ("名称", rule.name.clone(), None),
        ("启用", if rule.enabled { "开启".into() } else { "关闭".into() }, None),
        ("动作", action.0.to_string(), Some(action.1)),
        ("域名", list(&rule.domains), None),
        ("IP/CIDR", list(&rule.ip_cidrs), None),
        ("端口", list(&rule.ports), None),
        (
            "进程",
            rule.process.clone().unwrap_or_else(|| "无".into()),
            None,
        ),
    ];

    let mut lines = vec![Line::from("")];
    for (i, (name, value, color)) in rows.into_iter().enumerate() {
        let selected = i == app.rule_edit_cursor;
        lines.push(Line::from(vec![
            Span::styled(
                if selected { " ▸ " } else { "   " },
                Style::default().fg(if selected { ACCENT } else { BORDER }),
            ),
            Span::styled(format!(" {}", pad_label(name, 10)), Style::default().fg(MUTED)),
            Span::styled(
                value,
                Style::default()
                    .fg(color.unwrap_or(TEXT))
                    .bg(if selected { SURFACE2 } else { BG }),
            ),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        " j/k 选择   Enter 编辑/切换   ←/→ 开关/动作   Esc 返回",
        Style::default().fg(BORDER),
    )));

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(
                    format!(" 编辑规则 · {} ", rule.name),
                    Style::default().fg(ACCENT),
                ))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}

fn draw_sub_edit(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered(82, 16, area);
    let Some(sub) = app.current_sub() else {
        return;
    };

    let url = if sub.url.chars().count() > 42 {
        format!("{}…", sub.url.chars().take(41).collect::<String>())
    } else {
        sub.url.clone()
    };
    let headers = if sub.headers.is_empty() {
        "默认".to_string()
    } else {
        format!("{} 个", sub.headers.len())
    };
    let filter = if sub.filter.is_empty() {
        "无".to_string()
    } else {
        sub.filter.clone()
    };
    let core = match sub.core {
        None => "跟随全局".to_string(),
        Some(c) => c.binary().to_string(),
    };
    let sort = match sub.sort {
        pt_core::model::NodeSort::Name => "按名称",
        pt_core::model::NodeSort::Latency => "按延迟",
    };

    let more = if sub.more_urls.is_empty() {
        "无".to_string()
    } else {
        format!("{} 个", sub.more_urls.len())
    };
    let rows: Vec<(&str, String)> = vec![
        ("名称", sub.name.clone()),
        ("地址", url),
        ("更多地址", more),
        ("启用", if sub.enabled { "开启".into() } else { "关闭".into() }),
        ("自动更新", format!("{} 小时（0=关闭）", sub.auto_update_hours)),
        (
            "User-Agent",
            sub.user_agent
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "默认".into()),
        ),
        ("请求头", headers),
        ("别名过滤", filter),
        ("核心", core),
        ("排序", sort.to_string()),
        (
            "累计流量",
            app.history_sub
                .get(&sub.id)
                .map(|(u, d)| format!("↑{}  ↓{}", fmt_bytes(*u), fmt_bytes(*d)))
                .unwrap_or_else(|| "无".into()),
        ),
        (
            "本次流量",
            app.sub_traffic
                .get(&sub.id)
                .map(|(u, d)| format!("↑{}  ↓{}", fmt_bytes(*u), fmt_bytes(*d)))
                .unwrap_or_else(|| "无".into()),
        ),
        (
            "备注",
            if sub.memo.is_empty() {
                "无".into()
            } else {
                sub.memo.clone()
            },
        ),
    ];

    let mut lines = vec![Line::from("")];
    for (i, (name, value)) in rows.into_iter().enumerate() {
        let selected = i == app.sub_edit_cursor;
        let style = if selected {
            Style::default().fg(TEXT).bg(SURFACE2)
        } else {
            Style::default().fg(TEXT)
        };
        lines.push(Line::from(vec![
            Span::styled(
                if selected { " ▸ " } else { "   " },
                Style::default().fg(if selected { ACCENT } else { BORDER }),
            ),
            Span::styled(format!(" {}", pad_label(name, 12)), Style::default().fg(MUTED)),
            Span::styled(value, style),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        " j/k 选择   Enter 编辑/切换   ←/→ 调整   Esc 保存返回",
        Style::default().fg(BORDER),
    )));

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(
                    format!(" 订阅设置 · {} ", sub.name),
                    Style::default().fg(ACCENT),
                ))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}

fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    use crate::app::SettingsField::*;

    let height = area.height.saturating_sub(2).clamp(10, 22);
    let area = centered(90, height, area);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(
            format!(
                " 设置 · {} ",
                app.current_category_label()
            ),
            Style::default().fg(ACCENT),
        ))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(block, area);

    let cols = Layout::horizontal([Constraint::Percentage(24), Constraint::Percentage(76)])
        .spacing(2)
        .split(inner);

    // 左侧分类
    let cat_items: Vec<ListItem> = crate::app::SettingsCategory::ALL
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let selected = i == app.settings_category;
            let style = if selected {
                if app.settings_category_focus {
                    Style::default().fg(Color::White).bg(SURFACE2).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(ACCENT)
                }
            } else {
                Style::default().fg(TEXT)
            };
            ListItem::new(Line::from(Span::styled(format!(" {} ", c.label()), style)))
        })
        .collect();
    let cat_list = List::new(cat_items)
        .highlight_style(Style::default().bg(SURFACE2));
    let mut cat_state = ListState::default().with_selected(Some(app.settings_category));
    frame.render_stateful_widget(cat_list, cols[0], &mut cat_state);

    // 右侧当前分类的设置项
    let label = |k: &str| Span::styled(format!(" {}", pad_label(k, 12)), Style::default().fg(MUTED));
    let onoff = |b: bool| {
        Span::styled(
            if b { "开启" } else { "关闭" },
            Style::default().fg(if b { GREEN } else { MUTED }),
        )
    };
    let adj = || Span::styled("  ←/→", Style::default().fg(BORDER));
    let edit = || Span::styled("  Enter 编辑", Style::default().fg(BORDER));

    let rows: Vec<(String, Vec<Span>)> = app
        .current_fields()
        .iter()
        .map(|f| match f {
            Core => (
                "内核".into(),
                vec![
                    Span::styled(
                        format!("{} {}", app.settings.core.binary(), app.core_version),
                        Style::default().fg(ACCENT),
                    ),
                    adj(),
                ],
            ),
            Strategy => (
                "连接策略".into(),
                vec![
                    Span::styled(
                        match app.settings.connect_strategy {
                            pt_core::settings::ConnectStrategy::Manual => "手动选择",
                            pt_core::settings::ConnectStrategy::Fastest => "自动最快",
                        },
                        Style::default().fg(ACCENT),
                    ),
                    adj(),
                ],
            ),
            AutoConnect => ("启动连接".into(), vec![onoff(app.settings.auto_connect), adj()]),
            SystemProxy => (
                "系统代理".into(),
                vec![
                    Span::styled(
                        match app.settings.system_proxy_mode {
                            pt_core::settings::SystemProxyMode::Auto => "自动设置",
                            pt_core::settings::SystemProxyMode::Clear => "清除",
                            pt_core::settings::SystemProxyMode::Off => "不改变",
                        },
                        Style::default().fg(ACCENT),
                    ),
                    adj(),
                ],
            ),
            MixedPort => (
                "混合端口".into(),
                vec![
                    Span::styled(app.settings.mixed_port.to_string(), Style::default().fg(TEXT)),
                    Span::styled("  Enter/←→", Style::default().fg(BORDER)),
                ],
            ),
            ApiPort => (
                "API 端口".into(),
                vec![
                    Span::styled(app.settings.api_port.to_string(), Style::default().fg(TEXT)),
                    Span::styled("  Enter/←→", Style::default().fg(BORDER)),
                ],
            ),
            AllowLan => ("允许局域网".into(), vec![onoff(app.settings.allow_lan), adj()]),
            AuthUser => (
                "认证用户".into(),
                vec![
                    Span::styled(
                        app.settings.auth_user.clone().unwrap_or_else(|| "无".into()),
                        Style::default().fg(TEXT),
                    ),
                    edit(),
                ],
            ),
            AuthPass => (
                "认证密码".into(),
                vec![
                    Span::styled(
                        if app.settings.auth_pass.is_some() { "已设置" } else { "无" },
                        Style::default().fg(TEXT),
                    ),
                    edit(),
                ],
            ),
            BindInterface => (
                "绑定网卡".into(),
                vec![
                    Span::styled(
                        app.settings.bind_interface.clone().unwrap_or_else(|| "无".into()),
                        Style::default().fg(TEXT),
                    ),
                    edit(),
                ],
            ),
            Udp => ("UDP".into(), vec![onoff(app.settings.udp), Span::styled("  ←/→（Xray）", Style::default().fg(BORDER))]),
            LanPort => (
                "局域网端口".into(),
                vec![
                    Span::styled(
                        app.settings.lan_port.map(|p| p.to_string()).unwrap_or_else(|| "关闭".into()),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled(
                        if app.settings.allow_lan { "" } else { "  需开启“允许局域网”" },
                        Style::default().fg(RED),
                    ),
                    edit(),
                ],
            ),
            Sniff => ("流量探测".into(), vec![onoff(app.settings.sniff), adj()]),
            SniffTypes => (
                "探测类型".into(),
                vec![
                    Span::styled(app.settings.sniff_types.join(","), Style::default().fg(TEXT)),
                    edit(),
                ],
            ),
            RouteOnly => ("仅限路由".into(), vec![onoff(app.settings.route_only), Span::styled("  ←/→（Xray）", Style::default().fg(BORDER))]),
            Fragment => ("分片".into(), vec![onoff(app.settings.fragment), Span::styled("  ←/→（sing-box）", Style::default().fg(BORDER))]),
            RouteMode => (
                "路由模式".into(),
                vec![
                    Span::styled(
                        match app.settings.mode {
                            pt_core::settings::RouteMode::Rule => "规则",
                            pt_core::settings::RouteMode::Global => "全局代理",
                            pt_core::settings::RouteMode::Direct => "全部直连",
                        },
                        Style::default().fg(ACCENT),
                    ),
                    adj(),
                ],
            ),
            CnDirect => ("绕过大陆".into(), vec![onoff(app.settings.routing.cn_direct), adj()]),
            BlockAds => ("广告拦截".into(), vec![onoff(app.settings.routing.block_ads), adj()]),
            Rules => (
                "自定义规则".into(),
                vec![
                    Span::styled(
                        format!("{} 条", app.settings.routing.rules.len()),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled("  Enter 管理", Style::default().fg(BORDER)),
                ],
            ),
            DomainStrategy => (
                "域名解析".into(),
                vec![
                    Span::styled(app.settings.domain_strategy.xray(), Style::default().fg(ACCENT)),
                    Span::styled("  ←/→（Xray）", Style::default().fg(BORDER)),
                ],
            ),
            ChainPrev => (
                "前置节点".into(),
                vec![
                    Span::styled(
                        app.chain_prev().map(|n| n.name).unwrap_or_else(|| "无".into()),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled("  Enter 选择", Style::default().fg(BORDER)),
                ],
            ),
            ChainNext => (
                "落地节点".into(),
                vec![
                    Span::styled(
                        app.chain_next().map(|n| n.name).unwrap_or_else(|| "无".into()),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled("  Enter 选择", Style::default().fg(BORDER)),
                ],
            ),
            DnsProfile => (
                "DNS 方案".into(),
                vec![
                    Span::styled(app.active_dns_name(), Style::default().fg(ACCENT)),
                    Span::styled("  Enter 管理", Style::default().fg(BORDER)),
                ],
            ),
            DnsEnabled => ("DNS 启用".into(), vec![onoff(app.settings.dns.enabled), adj()]),
            DnsDirect => (
                "直连 DNS".into(),
                vec![
                    Span::styled(app.settings.dns.direct.clone(), Style::default().fg(TEXT)),
                    edit(),
                ],
            ),
            DnsRemote => (
                "远程 DNS".into(),
                vec![
                    Span::styled(app.settings.dns.remote.clone(), Style::default().fg(TEXT)),
                    edit(),
                ],
            ),
            DnsBootstrap => (
                "Bootstrap".into(),
                vec![
                    Span::styled(
                        if app.settings.dns.bootstrap.is_empty() {
                            "无".to_string()
                        } else {
                            app.settings.dns.bootstrap.clone()
                        },
                        Style::default().fg(TEXT),
                    ),
                    edit(),
                ],
            ),
            DnsBlockAaaa => (
                "阻止 AAAA".into(),
                vec![onoff(app.settings.dns.block_aaaa), adj()],
            ),
            DnsParallel => (
                "并行查询".into(),
                vec![onoff(app.settings.dns.parallel_query), Span::styled("  ←/→（Xray）", Style::default().fg(BORDER))],
            ),
            DnsServeStale => (
                "乐观缓存".into(),
                vec![onoff(app.settings.dns.serve_stale), Span::styled("  ←/→（Xray）", Style::default().fg(BORDER))],
            ),
            DnsFakeIp => (
                "Fake-IP".into(),
                vec![
                    onoff(app.settings.dns.fake_ip),
                    Span::styled("  ←/→（需 TUN + 绕过大陆）", Style::default().fg(BORDER)),
                ],
            ),
            Tun => ("TUN 开关".into(), vec![onoff(app.settings.tun.enabled), adj()]),
            TunStack => (
                "TUN 栈".into(),
                vec![
                    Span::styled(
                        match app.settings.tun.stack {
                            pt_core::settings::TunStack::Mixed => "mixed",
                            pt_core::settings::TunStack::System => "system",
                            pt_core::settings::TunStack::Gvisor => "gvisor",
                        },
                        Style::default().fg(ACCENT),
                    ),
                    adj(),
                ],
            ),
            TunAutoRoute => (
                "TUN auto_route".into(),
                vec![onoff(app.settings.tun.auto_route), adj()],
            ),
            TunStrictRoute => (
                "TUN strict_route".into(),
                vec![onoff(app.settings.tun.strict_route), adj()],
            ),
            TunAddrV4 => (
                "TUN IPv4 地址".into(),
                vec![
                    Span::styled(app.settings.tun.address_v4.clone(), Style::default().fg(TEXT)),
                    edit(),
                ],
            ),
            TunAddrV6 => (
                "TUN IPv6 地址".into(),
                vec![
                    Span::styled(app.settings.tun.address_v6.clone(), Style::default().fg(TEXT)),
                    edit(),
                ],
            ),
            UploadLimit => (
                "上传限速".into(),
                vec![
                    Span::styled(format!("{} KB/s", app.settings.up_kbps), Style::default().fg(TEXT)),
                    Span::styled("  仅 mihomo，0=不限", Style::default().fg(BORDER)),
                ],
            ),
            DownloadLimit => (
                "下载限速".into(),
                vec![
                    Span::styled(format!("{} KB/s", app.settings.down_kbps), Style::default().fg(TEXT)),
                    Span::styled("  仅 mihomo，0=不限", Style::default().fg(BORDER)),
                ],
            ),
            SubConvert => (
                "订阅转换".into(),
                vec![
                    Span::styled(
                        if app.settings.sub_convert_url.is_empty() {
                            "未启用".to_string()
                        } else {
                            app.settings.sub_convert_url.clone()
                        },
                        Style::default().fg(TEXT),
                    ),
                    edit(),
                ],
            ),
            TunMtu => (
                "TUN MTU".into(),
                vec![
                    Span::styled(app.settings.tun.mtu.to_string(), Style::default().fg(TEXT)),
                    Span::styled("  Enter/←→", Style::default().fg(BORDER)),
                ],
            ),
            TestUrl => {
                let url = if app.settings.test_url.chars().count() > 34 {
                    format!("{}…", app.settings.test_url.chars().take(33).collect::<String>())
                } else {
                    app.settings.test_url.clone()
                };
                ("测速 URL".into(), vec![Span::styled(url, Style::default().fg(TEXT)), edit()])
            }
            Concurrency => (
                "测速并发".into(),
                vec![
                    Span::styled(app.settings.test_concurrency.to_string(), Style::default().fg(TEXT)),
                    Span::styled("  Enter/←→", Style::default().fg(BORDER)),
                ],
            ),
            GeoHours => (
                "Geo 更新".into(),
                vec![
                    Span::styled(
                        format!("{} 小时（0=关闭）", app.settings.geo_update_hours),
                        Style::default().fg(TEXT),
                    ),
                    Span::styled("  Enter/←→", Style::default().fg(BORDER)),
                ],
            ),
            GeoUpdate => (
                "更新 Geo".into(),
                vec![
                    Span::styled(
                        format!("Enter 立即下载 · 上次 {}", app.geo_last_update_text()),
                        Style::default().fg(BORDER),
                    ),
                ],
            ),
            CoreUpdate => {
                let outdated: Vec<String> = app
                    .core_status
                    .iter()
                    .filter(|s| s.has_update())
                    .map(|s| {
                        format!(
                            "{} {}→{}",
                            s.kind.binary(),
                            s.current.clone().unwrap_or_else(|| "?".into()),
                            s.latest.clone().unwrap_or_default()
                        )
                    })
                    .collect();
                let (text, color) = if app.core_busy {
                    ("检查/更新中…".to_string(), ACCENT)
                } else if !outdated.is_empty() {
                    (outdated.join("  "), ACCENT)
                } else if app.core_status.is_empty() {
                    ("未检测".to_string(), BORDER)
                } else {
                    ("均为最新".to_string(), TEXT)
                };
                (
                    "核心更新".into(),
                    vec![
                        Span::styled(text, Style::default().fg(color)),
                        Span::styled("  Enter 检查/更新", Style::default().fg(BORDER)),
                    ],
                )
            }
            LogLevel => (
                "日志级别".into(),
                vec![Span::styled(app.settings.log_level.clone(), Style::default().fg(ACCENT)), adj()],
            ),
            EditConfig => (
                "完整配置".into(),
                vec![Span::styled("Enter 用 $EDITOR 打开", Style::default().fg(BORDER))],
            ),
        })
        .collect();

    let visible = cols[1].height.saturating_sub(2) as usize;
    let offset = app
        .settings_cursor
        .saturating_sub(visible.saturating_sub(1));
    let mut lines: Vec<Line> = Vec::new();
    for (i, (name, value)) in rows.iter().enumerate().skip(offset).take(visible) {
        let selected = i == app.settings_cursor && !app.settings_category_focus;
        let mut spans = vec![
            Span::styled(
                if selected { " ▸ " } else { "   " },
                Style::default().fg(if selected { ACCENT } else { BORDER }),
            ),
            label(name),
        ];
        spans.extend(value.clone());
        let line = Line::from(spans);
        lines.push(if selected {
            line.style(Style::default().bg(SURFACE2))
        } else if app.settings_category_focus {
            line.style(Style::default().fg(MUTED))
        } else {
            line
        });
    }
    frame.render_widget(Paragraph::new(lines), cols[1]);

    // 底部提示
    if inner.height > 2 {
        let hint = if app.settings_category_focus {
            " j/k 分类   Enter/→ 进入   Esc 关闭"
        } else {
            " j/k 项目   Enter 修改   ←/→ 调整   Tab 分类   Esc 关闭"
        };
        let hint_area = Rect {
            x: inner.x,
            y: inner.y + inner.height - 1,
            width: inner.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Span::styled(hint, Style::default().fg(BORDER))),
            hint_area,
        );
    }
}

fn fill(area: Rect, frame: &mut Frame) {
    frame.render_widget(
        Block::default().style(Style::default().bg(BG)),
        area,
    );
}

fn draw_pick_group(frame: &mut Frame, app: &App, area: Rect) {
    let groups: Vec<&pt_core::Group> = app
        .manual_groups
        .iter()
        .filter(|g| g.kind == pt_core::GroupKind::Manual)
        .collect();
    let height = (groups.len() as u16 + 4).min(18);
    let area = centered(44, height, area);
    let mut lines = vec![Line::from("")];
    for (i, g) in groups.iter().enumerate() {
        let selected = i == app.pick_cursor;
        lines.push(Line::from(vec![
            Span::styled(if selected { "▸ " } else { "  " }, Style::default().fg(ACCENT)),
            Span::styled(
                g.name.clone(),
                if selected {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(TEXT)
                },
            ),
        ]));
    }
    let remove_selected = app.pick_cursor >= groups.len();
    lines.push(Line::from(vec![
        Span::styled(if remove_selected { "▸ " } else { "  " }, Style::default().fg(ACCENT)),
        Span::styled(
            "移出所有手动分组",
            if remove_selected {
                Style::default().fg(YELLOW).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MUTED)
            },
        ),
    ]));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter 确认   Esc 取消",
        Style::default().fg(BORDER),
    )));

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Span::styled(" 移动到分组 ", Style::default().fg(ACCENT)))
                .border_style(Style::default().fg(ACCENT))
                .padding(Padding::horizontal(1)),
        ),
        area,
    );
}

fn draw_help(frame: &mut Frame, app: &App, area: Rect) {
    let key = |k: &'static str, d: &'static str| {
        Line::from(vec![
            Span::styled(format!(" {}", pad_label(k, 14)), Style::default().fg(ACCENT)),
            Span::styled(d, Style::default().fg(TEXT)),
        ])
    };
    let section = |t: &'static str| {
        Line::from(Span::styled(
            t,
            Style::default().fg(YELLOW).add_modifier(Modifier::BOLD),
        ))
    };
    let text = vec![
        Line::from(""),
        section("全局"),
        key("Tab", "切换 分组页 / 节点页"),
        key("i", "导入链接 / 订阅 URL / 本地文件（支持粘贴多行）"),
        key("C", "切换内核（sing-box / Xray / mihomo）"),
        key(",", "设置页（core / 策略 / TUN / 直连）"),
        key("s / R / C", "断开 / 重启 core / 切换内核"),
        key("L", "显示 / 隐藏日志"),
        key("?", "打开 / 关闭帮助"),
        key("q", "退出（停止 core）"),
        Line::from(""),
        section("分组页"),
        key("j / k / g / G", "移动"),
        key("Enter", "进入分组，切到节点页"),
        key("n / r", "新建分组 / 重命名"),
        key("d / u", "删除分组或订阅 / 更新订阅"),
        key("i", "导入链接 / 订阅"),
        Line::from(""),
        section("节点页"),
        key("j / k / g / G", "移动"),
        key("Enter", "连接选中节点"),
        key("t / T", "真实测速（选中 / 当前分组，会起内核）"),
        key("p / P", "tcping 快筛（直连 server:port，不起内核）"),
        key("r", "直接打开路由规则页"),
        key("u", "UDP 测试（经当前连接查 1.1.1.1:53）"),
        key("B", "备份数据库到数据目录"),
        key("E", "导出分享链接到数据目录"),
        key("Space", "标记/取消标记（标记后 t/T/p/P/d 作用于标记集）"),
        key("A", "全选 / 取消全选当前分组"),
        key("J / K", "原序模式下下移/上移节点（持久化）"),
        key("D", "按协议/地址/端口/凭据去重"),
        key("X", "清理本次测速失败的节点"),
        key("S", "下载测速（MB/s）"),
        key("c", "连接列表（d 关闭选中连接）"),
        key("Q", "显示节点分享二维码"),
        key("i / /", "导入 / 搜索节点"),
        key("Esc", "测速中按 Esc 取消"),
        key("e", "编辑节点配置"),
        key("m / x", "移动分组 / 移出手动分组"),
        key("d / o", "删除节点 / 按延迟排序"),
        key("/", "搜索节点"),
        Line::from(""),
        section("订阅设置（分组页 e）"),
        key("j / k", "选择字段"),
        key("Enter", "编辑文本 / 切换开关"),
        key("← / →", "调整更新间隔、核心、排序"),
        key("Esc", "保存并返回分组页"),
        Line::from(""),
        section("规则编辑（路由页 Enter/e）"),
        key("j / k", "选择字段"),
        key("Enter", "编辑文本 / 切换开关"),
        key("← / →", "切换启用、动作"),
        key("Esc", "保存并返回规则列表"),
        Line::from(""),
        section("路由页（设置页 → 自定义规则）"),
        key("j / k / g / G", "选择规则"),
        key("p", "切换路由方案（多套方案，n 新建 / d 删除）"),
        key("n", "从内置预设添加（大陆直连/广告拦截/苹果/微软/电报/OpenAI…）"),
        key("N / e", "新建空白规则 / 编辑规则（表单）"),
        key("E", "用 JSON 编辑规则"),
        key("Space", "启用 / 禁用"),
        key("J / K", "下移 / 上移规则"),
        key("d", "删除规则"),
        key("c / b", "切换 绕过大陆 / 广告拦截"),
        key("Esc", "返回设置页"),
        Line::from(""),
        section("设置页（, 打开）"),
        key("Tab", "切换 分类栏 / 字段栏"),
        key("1 - 7", "直接跳到某个分类"),
        key("Ctrl+U", "清空当前输入"),
        key("j / k", "上下选择设置项"),
        key("Enter", "切换开关 / 编辑数值"),
        key("← / →", "调整开关、端口、并发"),
        key("Esc", "关闭设置"),
        Line::from(""),
        Line::from(Span::styled(
            "j/k 滚动   Esc 关闭",
            Style::default().fg(BORDER),
        )),
    ];

    let max_h = area.height.saturating_sub(2).max(6);
    let wanted = text.len() as u16 + 2;
    let h = wanted.min(max_h);
    // 小终端下加宽，长条目靠 wrap 折行而不是被裁掉。
    let width = area.width.saturating_sub(4).min(96).max(40);
    let area = centered(width, h, area);
    let view = (h.saturating_sub(2)) as usize;
    let max_scroll = text.len().saturating_sub(view) as u16;
    let scroll = app.help_scroll.min(max_scroll);

    frame.render_widget(Clear, area);
    fill(area, frame);
    frame.render_widget(
        Paragraph::new(text)
            .scroll((scroll, 0))
            .wrap(Wrap { trim: false })
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(Span::styled(" 帮助 ", Style::default().fg(ACCENT)))
                    .border_style(Style::default().fg(ACCENT))
                    .padding(Padding::horizontal(1)),
            ),
        area,
    );
}

// ---------------------------------------------------------------- helpers

/// 按显示宽度截断并在末尾加省略号（列表列宽固定时用）。
fn truncate_display(s: &str, width: usize) -> String {
    if text_width(s) <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = char_width(ch);
        if used + w + 1 > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// 按显示宽度硬换行（用于分享链接这种无空格长串）。
fn wrap_text(s: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    let mut line = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = if (ch as u32) > 0x2e80 { 2 } else { 1 };
        if used + w > width && !line.is_empty() {
            out.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push(ch);
        used += w;
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// 把旗帜 emoji（两个 regional indicator）转成 ASCII 国家码，避免宽字符残影。
fn display_name(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i] as u32;
        if (0x1F1E6..=0x1F1FF).contains(&c) && i + 1 < chars.len() {
            let d = chars[i + 1] as u32;
            if (0x1F1E6..=0x1F1FF).contains(&d) {
                out.push(((c - 0x1F1E6) as u8 + b'A') as char);
                out.push(((d - 0x1F1E6) as u8 + b'A') as char);
                i += 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn border_style(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(BORDER)
    }
}

fn protocol_color(p: pt_core::Protocol) -> Color {
    use pt_core::Protocol::*;
    match p {
        Vless => PURPLE,
        Vmess => ACCENT,
        Trojan => RED,
        Shadowsocks | ShadowsocksR => CYAN,
        Hysteria2 => YELLOW,
        Tuic => GREEN,
        _ => MUTED,
    }
}

fn pad_label(s: &str, width: usize) -> String {
    let w: usize = s
        .chars()
        .map(|c| if (c as u32) > 0x2e80 { 2 } else { 1 })
        .sum();
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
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

fn centered(percent_x: u16, height: u16, area: Rect) -> Rect {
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
