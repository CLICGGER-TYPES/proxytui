use anyhow::{Context, Result, bail};
use pt_app::{CoreSpec, Fetcher, Store, Supervisor, SystemProxy};
use pt_core::config::singbox_config;
use pt_core::link::parse_link;
use pt_core::settings::{CoreKind, Settings};
use pt_core::{Group, GroupKind, Node, Subscription};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Input,
    Confirm,
    Help,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Import,
    Search,
    GroupName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupOp {
    Create,
    CreateAuto,
    Rename,
}

pub struct AutoEvent {
    pub sub_id: Uuid,
    pub result: std::result::Result<pt_app::MergeStats, String>,
}

/// 分组过滤：全部订阅 / 某个订阅 / 本地节点
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupFilter {
    AllSubs,
    Sub(Uuid),
    Manual(Uuid),
    Auto(Uuid),
    Local,
}

#[derive(Debug, Clone)]
pub struct GroupEntry {
    pub label: String,
    pub filter: GroupFilter,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Node(Uuid),
    Settings,
}

pub struct TestEvent {
    pub node_id: Uuid,
    pub result: std::result::Result<u32, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Groups,
    Nodes,
}

pub struct App {
    pub store: Store,
    pub supervisor: Option<Supervisor>,
    pub settings: Settings,
    pub data_dir: PathBuf,

    pub nodes: Vec<Node>,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub groups: Vec<GroupEntry>,
    pub group_filter: GroupFilter,
    pub group_cursor: usize,
    pub subscriptions: Vec<Subscription>,
    pub manual_groups: Vec<Group>,
    pub group_op: Option<GroupOp>,
    /// 最近一次选中的手动分组，按 a 时作为加入目标
    pub target_group: Option<Uuid>,
    auto_connect_group: Option<Uuid>,

    pub mode: Mode,
    pub input_kind: InputKind,
    pub input: String,
    pub search: String,
    pub status: String,
    pub status_error: bool,
    pub core_version: String,
    pub latency: HashMap<Uuid, Option<u32>>,

    pub running: bool,
    pub active_node: Option<Uuid>,
    pub focus: Focus,
    pub should_quit: bool,
    pub show_logs: bool,
    pub proxy: SystemProxy,
    pub pending_delete: Option<Uuid>,
    pub traffic: Option<pt_app::traffic::Traffic>,
    pub testing: bool,
    pub test_done: usize,
    pub test_total: usize,
    pub test_ok: usize,
    test_rx: Option<mpsc::Receiver<TestEvent>>,
    pub pending_edit: Option<EditTarget>,
    last_traffic_poll: Instant,
    auto_tx: mpsc::Sender<AutoEvent>,
    auto_rx: mpsc::Receiver<AutoEvent>,
    auto_inflight: HashSet<Uuid>,
    last_auto_tick: Instant,
}

impl App {
    pub fn new() -> Result<Self> {
        let data_dir = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui");
        let store = Store::open(data_dir.join("proxytui.db"))?;
        let mut settings = store.settings()?;
        let nodes = store.nodes()?;
        let subscriptions = store.subscriptions()?;

        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui");
        let ruleset_dir = cache_dir.join("rulesets");
        settings.ruleset_dir = ruleset_dir.to_string_lossy().to_string();
        let mut ruleset_error = None;
        if settings.routing.cn_direct {
            if let Err(e) = pt_app::ruleset::ensure_cn(&ruleset_dir) {
                ruleset_error = Some(e.to_string());
            }
        }
        let (auto_tx, auto_rx) = mpsc::channel();
        let manual_groups = store.groups()?;
        let mut app = Self {
            store,
            supervisor: None,
            settings,
            data_dir,
            visible: (0..nodes.len()).collect(),
            nodes,
            selected: 0,
            groups: Vec::new(),
            group_filter: GroupFilter::AllSubs,
            group_cursor: 0,
            subscriptions,
            manual_groups,
            group_op: None,
            target_group: None,
            auto_connect_group: None,
            mode: Mode::Normal,
            input_kind: InputKind::Import,
            input: String::new(),
            search: String::new(),
            status: "就绪".into(),
            status_error: false,
            core_version: String::new(),
            latency: HashMap::new(),
            running: false,
            active_node: None,
            focus: Focus::Nodes,
            should_quit: false,
            show_logs: true,
            proxy: SystemProxy::new(cache_dir),
            pending_delete: None,
            traffic: None,
            testing: false,
            test_done: 0,
            test_total: 0,
            test_ok: 0,
            test_rx: None,
            pending_edit: None,
            last_traffic_poll: Instant::now(),
            auto_tx,
            auto_rx,
            auto_inflight: HashSet::new(),
            last_auto_tick: Instant::now(),
        };
        app.rebuild_groups();
        app.rebuild_visible();
        app.init_supervisor();
        if let Some(e) = ruleset_error {
            app.set_error(format!("CN 规则集下载失败，已跳过国内直连: {e}"));
        }
        Ok(app)
    }

    fn init_supervisor(&mut self) {
        let run_dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui/run");
        Supervisor::cleanup_stale(&run_dir);
        match CoreSpec::detect(self.settings.core) {
            Ok(spec) => {
                self.core_version = short_version(&spec.version().unwrap_or_default());
                self.status = "就绪".into();
                self.supervisor = Some(Supervisor::new(spec, run_dir));
            }
            Err(e) => {
                self.set_error(format!("{e}"));
            }
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_error = false;
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_error = true;
    }

    pub fn reload(&mut self) -> Result<()> {
        self.nodes = self.store.nodes()?;
        self.subscriptions = self.store.subscriptions()?;
        self.manual_groups = self.store.groups()?;
        self.rebuild_groups();
        self.sync_group_cursor();
        self.rebuild_visible();
        Ok(())
    }

    fn sync_group_cursor(&mut self) {
        if let Some(pos) = self.groups.iter().position(|g| g.filter == self.group_filter) {
            self.group_cursor = pos;
        } else if self.group_cursor >= self.groups.len() {
            self.group_cursor = 0;
        }
    }

    /// 重建左侧分组列表：全部订阅 + 每个订阅 + 本地节点。
    pub fn rebuild_groups(&mut self) {
        let mut groups = Vec::new();
        let all_subs = self
            .nodes
            .iter()
            .filter(|n| matches!(n.source, pt_core::NodeSource::Subscription { .. }))
            .count();
        groups.push(GroupEntry {
            label: "全部订阅".into(),
            filter: GroupFilter::AllSubs,
            count: all_subs,
        });
        for sub in &self.subscriptions {
            let count = self
                .nodes
                .iter()
                .filter(|n| {
                    matches!(&n.source, pt_core::NodeSource::Subscription { sub_id, .. } if *sub_id == sub.id)
                })
                .count();
            groups.push(GroupEntry {
                label: sub.name.clone(),
                filter: GroupFilter::Sub(sub.id),
                count,
            });
        }
        for group in &self.manual_groups {
            let count = self
                .nodes
                .iter()
                .filter(|n| group.node_ids.contains(&n.id))
                .count();
            match group.kind {
                GroupKind::Auto => groups.push(GroupEntry {
                    label: format!("⚡ {}", group.name),
                    filter: GroupFilter::Auto(group.id),
                    count,
                }),
                _ => groups.push(GroupEntry {
                    label: group.name.clone(),
                    filter: GroupFilter::Manual(group.id),
                    count,
                }),
            }
        }
        let local = self
            .nodes
            .iter()
            .filter(|n| matches!(n.source, pt_core::NodeSource::Local))
            .count();
        if local > 0 {
            groups.push(GroupEntry {
                label: "本地节点".into(),
                filter: GroupFilter::Local,
                count: local,
            });
        }
        self.groups = groups;
        if self.group_cursor >= self.groups.len() {
            self.group_cursor = 0;
        }
    }

    pub fn current_group_label(&self) -> String {
        self.groups
            .get(self.group_cursor)
            .map(|g| g.label.clone())
            .unwrap_or_else(|| "全部订阅".into())
    }

    pub fn rebuild_visible(&mut self) {
        let search = self.search.to_ascii_lowercase();
        self.visible = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| match self.group_filter {
                GroupFilter::AllSubs => {
                    matches!(n.source, pt_core::NodeSource::Subscription { .. })
                }
                GroupFilter::Sub(sub) => matches!(
                    &n.source,
                    pt_core::NodeSource::Subscription { sub_id, .. } if *sub_id == sub
                ),
                GroupFilter::Manual(id) | GroupFilter::Auto(id) => self
                    .manual_groups
                    .iter()
                    .find(|g| g.id == id)
                    .map(|g| g.node_ids.contains(&n.id))
                    .unwrap_or(false),
                GroupFilter::Local => matches!(n.source, pt_core::NodeSource::Local),
            })
            .filter(|(_, n)| {
                search.is_empty()
                    || n.name.to_ascii_lowercase().contains(&search)
                    || n.server.to_ascii_lowercase().contains(&search)
            })
            .map(|(i, _)| i)
            .collect();
        if self.selected >= self.visible.len() {
            self.selected = self.visible.len().saturating_sub(1);
        }
    }

    pub fn selected_node(&self) -> Option<&Node> {
        self.visible
            .get(self.selected)
            .and_then(|i| self.nodes.get(*i))
    }

    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    pub fn move_group_down(&mut self) {
        if self.group_cursor + 1 < self.group_count() {
            self.group_cursor += 1;
        }
    }

    pub fn move_group_up(&mut self) {
        self.group_cursor = self.group_cursor.saturating_sub(1);
    }

    pub fn apply_group(&mut self) {
        if let Some(g) = self.groups.get(self.group_cursor) {
            self.group_filter = g.filter;
            if let GroupFilter::Manual(id) = g.filter {
                self.target_group = Some(id);
            }
            self.selected = 0;
            self.rebuild_visible();
        }
    }

    pub fn move_down(&mut self) {
        if !self.visible.is_empty() && self.selected + 1 < self.visible.len() {
            self.selected += 1;
        }
    }

    pub fn move_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn move_top(&mut self) {
        self.selected = 0;
    }

    pub fn move_bottom(&mut self) {
        self.selected = self.visible.len().saturating_sub(1);
    }

    // ------------------------------------------------------------ actions

    pub fn activate_selected(&mut self) {
        if let GroupFilter::Auto(id) = self.group_filter {
            self.connect_auto(id);
        } else {
            self.connect_selected();
        }
    }

    fn connect_auto(&mut self, id: Uuid) {
        let Some(group) = self.manual_groups.iter().find(|g| g.id == id) else {
            self.set_error("策略组不存在");
            return;
        };
        let members: Vec<Node> = self
            .nodes
            .iter()
            .filter(|n| group.node_ids.contains(&n.id) && !n.info)
            .cloned()
            .collect();
        if members.is_empty() {
            self.set_error("策略组没有节点，先按 a 加入");
            return;
        }
        let best = members
            .iter()
            .filter_map(|n| {
                self.latency
                    .get(&n.id)
                    .and_then(|x| *x)
                    .map(|ms| (n.clone(), ms))
            })
            .min_by_key(|(_, ms)| *ms);
        if let Some((node, ms)) = best {
            self.auto_connect_group = None;
            self.set_status(format!("自动选择 {} ({} ms)", node.name, ms));
            if let Err(e) = self.connect(&node) {
                self.set_error(format!("连接失败: {e}"));
            }
        } else {
            self.auto_connect_group = Some(id);
            self.start_tests(members);
            self.set_status("策略组测速中，完成后自动连接…");
        }
    }

    pub fn connect_selected(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            self.set_error("没有选中节点");
            return;
        };
        if node.info {
            self.set_error("这是订阅信息条目，不能连接");
            return;
        }
        if !pt_core::config::core_supports(self.settings.core, node.protocol) {
            self.set_error(format!(
                "{} 不支持 {}，请按 C 切换内核",
                self.settings.core.binary(),
                node.protocol.scheme()
            ));
            return;
        }

        if let Err(e) = self.connect(&node) {
            self.set_error(format!("连接失败: {e}"));
        }
    }

    fn connect(&mut self, node: &Node) -> Result<()> {
        let Some(sup) = self.supervisor.as_mut() else {
            bail!("core 未就绪");
        };

        let config = match self.settings.core {
            CoreKind::SingBox => singbox_config(node, &self.settings)?,
            CoreKind::Xray => pt_core::config::xray_config(node, &self.settings)?,
            CoreKind::Mihomo => pt_core::config::mihomo_config(node, &self.settings)?,
        };

        sup.write_and_check(&config)?;
        sup.start()?;
        if !sup.wait_ready(self.settings.mixed_port, Duration::from_secs(5)) {
            let tail = sup.logs().join("\n");
            sup.stop().ok();
            bail!("core 启动后端口未就绪\n{}", tail.chars().take(800).collect::<String>());
        }
        self.running = true;
        self.active_node = Some(node.id);
        if let Err(e) = self.proxy.enable("127.0.0.1", self.settings.mixed_port) {
            self.set_error(format!("已连接，但设置系统代理失败: {e}"));
        }
        self.set_status(format!(
            "已连接: {}  ({}:{})",
            node.name, "127.0.0.1", self.settings.mixed_port
        ));
        Ok(())
    }

    pub fn disconnect(&mut self) {
        if let Some(sup) = self.supervisor.as_mut() {
            sup.stop().ok();
        }
        self.proxy.disable().ok();
        self.traffic = None;
        self.running = false;
        self.active_node = None;
        self.set_status("已断开");
    }

    pub fn import(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if text.starts_with("http://") || text.starts_with("https://") {
            self.import_subscription(text);
        } else {
            self.import_links(text);
        }
    }

    fn import_links(&mut self, text: &str) {
        match parse_link(text) {
            Ok(nodes) => {
                let count = nodes.len();
                for n in nodes {
                    if let Err(e) = self.store.upsert_node(&n) {
                        self.set_error(format!("保存节点失败: {e}"));
                        return;
                    }
                }
                let _ = self.reload();
                self.set_status(format!("已导入 {count} 个节点"));
            }
            Err(e) => {
                // 可能是多行
                let report = pt_core::link::parse_links(text);
                if report.nodes.is_empty() {
                    self.set_error(format!("导入失败: {e}"));
                } else {
                    for n in &report.nodes {
                        let _ = self.store.upsert_node(n);
                    }
                    let _ = self.reload();
                    self.set_status(format!(
                        "已导入 {} 个节点，{} 行失败",
                        report.nodes.len(),
                        report.errors.len()
                    ));
                }
            }
        }
    }

    fn import_subscription(&mut self, url: &str) {
        let name = url
            .split("//")
            .nth(1)
            .and_then(|s| s.split('/').next())
            .unwrap_or("subscription")
            .to_string();
        let sub = Subscription::new(name, url);
        if let Err(e) = self.store.upsert_subscription(&sub) {
            self.set_error(format!("保存订阅失败: {e}"));
            return;
        }
        match self.refresh_subscription(&sub) {
            Ok(stats) => {
                let _ = self.reload();
                self.set_status(format!(
                    "订阅已更新: +{} ~{} 保留{} -{}",
                    stats.added, stats.updated, stats.preserved, stats.removed
                ));
            }
            Err(e) => self.set_error(format!("订阅更新失败: {e}")),
        }
    }

    pub fn refresh_subscription(
        &mut self,
        sub: &Subscription,
    ) -> Result<pt_app::MergeStats> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let fetcher = Fetcher::new(Duration::from_secs(self.settings.fetch_timeout_secs))?;
        let parsed = rt
            .block_on(fetcher.fetch_and_parse(&sub.url, sub.user_agent.as_deref()))
            .context("拉取订阅失败")?;
        let mut updated = sub.clone();
        updated.node_count = parsed.nodes.len();
        updated.last_updated = Some(chrono::Utc::now());
        updated.last_error = None;
        self.store.upsert_subscription(&updated)?;
        let stats = self.store.apply_subscription(&updated, parsed.nodes)?;
        Ok(stats)
    }

    pub fn update_current_subscription(&mut self) {
        let targets: Vec<Subscription> = match self.group_filter {
            GroupFilter::Sub(id) => self
                .subscriptions
                .iter()
                .filter(|s| s.id == id)
                .cloned()
                .collect(),
            GroupFilter::AllSubs => self.subscriptions.clone(),
            GroupFilter::Manual(_) | GroupFilter::Auto(_) | GroupFilter::Local => {
                self.set_error("当前分组没有订阅可更新");
                return;
            }
        };
        if targets.is_empty() {
            self.set_error("没有可更新的订阅");
            return;
        }
        for sub in targets {
            match self.refresh_subscription(&sub) {
                Ok(stats) => {
                    let _ = self.reload();
                    self.set_status(format!(
                        "订阅已更新: +{} ~{} 保留{} -{}",
                        stats.added, stats.updated, stats.preserved, stats.removed
                    ));
                }
                Err(e) => {
                    self.set_error(format!("订阅更新失败: {e}"));
                    return;
                }
            }
        }
    }

    pub fn submit_group_name(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.set_error("分组名称不能为空");
            return;
        }
        let op = self.group_op.take();
        match op {
            Some(GroupOp::Create) | Some(GroupOp::CreateAuto) => {
                let auto = matches!(op, Some(GroupOp::CreateAuto));
                let node_ids = if auto {
                    self.visible
                        .iter()
                        .filter_map(|i| self.nodes.get(*i))
                        .filter(|n| !n.info)
                        .map(|n| n.id)
                        .collect()
                } else {
                    Vec::new()
                };
                let group = Group {
                    id: Uuid::new_v4(),
                    name: name.to_string(),
                    kind: if auto { GroupKind::Auto } else { GroupKind::Manual },
                    node_ids,
                    auto: auto.then(|| pt_core::AutoGroup {
                        test_url: self.settings.test_url.clone(),
                        interval_secs: 0,
                        tolerance_ms: 0,
                    }),
                };
                match self.store.upsert_group(&group) {
                    Ok(_) => {
                        self.group_filter = if auto {
                            GroupFilter::Auto(group.id)
                        } else {
                            GroupFilter::Manual(group.id)
                        };
                        self.target_group = Some(group.id);
                        let _ = self.reload();
                        self.group_cursor = self
                            .groups
                            .iter()
                            .position(|g| g.filter == self.group_filter)
                            .unwrap_or(self.group_cursor);
                        self.set_status(format!("已新建分组: {name}"));
                    }
                    Err(e) => self.set_error(format!("新建分组失败: {e}")),
                }
            }
            Some(GroupOp::Rename) => match self.group_filter {
                GroupFilter::Sub(id) => {
                    if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == id) {
                        sub.name = name.to_string();
                        match self.store.upsert_subscription(sub) {
                            Ok(_) => {
                                let _ = self.reload();
                                self.set_status(format!("订阅已重命名为: {name}"));
                            }
                            Err(e) => self.set_error(format!("重命名失败: {e}")),
                        }
                    }
                }
                GroupFilter::Manual(id) => {
                    if let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == id) {
                        group.name = name.to_string();
                        match self.store.upsert_group(group) {
                            Ok(_) => {
                                let _ = self.reload();
                                self.set_status(format!("分组已重命名为: {name}"));
                            }
                            Err(e) => self.set_error(format!("重命名失败: {e}")),
                        }
                    }
                }
                _ => self.set_error("这个分组不能重命名"),
            },
            None => {}
        }
    }

    pub fn add_selected_to_group(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if self.manual_groups.is_empty() {
            self.set_error("还没有手动分组，先按 n 新建");
            return;
        }
        let target = self
            .target_group
            .filter(|id| self.manual_groups.iter().any(|g| g.id == *id))
            .unwrap_or_else(|| self.manual_groups[0].id);
        let already = self
            .manual_groups
            .iter()
            .find(|g| g.id == target)
            .map(|g| (g.node_ids.contains(&node.id), g.name.clone()));
        if let Some((true, name)) = already {
            self.set_status(format!("节点已在分组 {name} 中"));
            return;
        }
        if let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == target) {
            let group_name = group.name.clone();
            group.node_ids.push(node.id);
            match self.store.upsert_group(group) {
                Ok(_) => {
                    let _ = self.reload();
                    self.set_status(format!("已加入 {}: {}", group_name, node.name));
                }
                Err(e) => self.set_error(format!("加入分组失败: {e}")),
            }
        }
    }

    pub fn remove_selected_from_group(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        let GroupFilter::Manual(id) = self.group_filter else {
            self.set_error("只有手动分组可以移除节点");
            return;
        };
        if let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == id) {
            group.node_ids.retain(|n| *n != node.id);
            match self.store.upsert_group(group) {
                Ok(_) => {
                    let _ = self.reload();
                    self.set_status(format!("已从分组移除: {}", node.name));
                }
                Err(e) => self.set_error(format!("移除失败: {e}")),
            }
        }
    }

    pub fn request_delete(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        self.pending_delete = Some(node.id);
        self.mode = Mode::Confirm;
    }

    pub fn confirm_delete(&mut self) {
        self.mode = Mode::Normal;
        let Some(id) = self.pending_delete.take() else {
            return;
        };
        let name = self
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.name.clone())
            .unwrap_or_default();
        if let Err(e) = self.store.delete_node(id) {
            self.set_error(format!("删除失败: {e}"));
            return;
        }
        let _ = self.reload();
        self.set_status(format!("已删除: {name}"));
    }

    pub fn cancel_confirm(&mut self) {
        self.pending_delete = None;
        self.mode = Mode::Normal;
    }

    pub fn cycle_core(&mut self) {
        // 切换内核前先停掉旧实例，避免端口冲突与残留进程
        if self.running {
            self.disconnect();
        }
        let all = CoreKind::all();
        let idx = all.iter().position(|c| *c == self.settings.core).unwrap_or(0);
        self.settings.core = all[(idx + 1) % all.len()];
        self.save_settings();
        self.init_supervisor();
    }

    pub fn toggle_cn_direct(&mut self) {
        self.settings.routing.cn_direct = !self.settings.routing.cn_direct;
        if self.settings.routing.cn_direct {
            let dir = PathBuf::from(&self.settings.ruleset_dir);
            if let Err(e) = pt_app::ruleset::ensure_cn(&dir) {
                self.settings.routing.cn_direct = false;
                self.set_error(format!("CN 规则集不可用: {e}"));
                return;
            }
        }
        self.save_settings();
        self.set_status(format!(
            "国内直连已{}",
            if self.settings.routing.cn_direct {
                "开启"
            } else {
                "关闭"
            }
        ));
    }

    pub fn toggle_tun(&mut self) {
        self.settings.tun.enabled = !self.settings.tun.enabled;
        self.save_settings();
        self.set_status(format!(
            "TUN 已{}",
            if self.settings.tun.enabled { "开启" } else { "关闭" }
        ));
    }

    /// 单个节点真实测速（后台执行，不阻塞界面）。
    pub fn test_selected(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if node.info {
            self.set_error("订阅信息条目不参与测速");
            return;
        }
        self.start_tests(vec![node]);
    }

    /// 对当前分组的所有节点做真实测速。
    pub fn test_all(&mut self) {
        let nodes: Vec<Node> = self
            .visible
            .iter()
            .filter_map(|i| self.nodes.get(*i))
            .filter(|n| !n.info)
            .cloned()
            .collect();
        self.start_tests(nodes);
    }

    fn start_tests(&mut self, nodes: Vec<Node>) {
        let nodes: Vec<Node> = nodes.into_iter().filter(|n| !n.info).collect();
        if nodes.is_empty() {
            self.set_error("没有可测速的节点");
            return;
        }
        let total = nodes.len();
        let concurrency = self.settings.test_concurrency.clamp(1, 16).min(total);
        let settings = self.settings.clone();
        let core = self.settings.core;
        let (tx, rx) = mpsc::channel();
        self.test_rx = Some(rx);
        self.testing = true;
        self.test_done = 0;
        self.test_total = total;
        self.test_ok = 0;

        let queue = Arc::new(Mutex::new(nodes.into_iter()));
        for _ in 0..concurrency {
            let queue = queue.clone();
            let tx = tx.clone();
            let settings = settings.clone();
            std::thread::spawn(move || {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.next());
                    let Some(node) = next else { break };
                    let result = pt_app::tester::real_test(&node, &settings, core);
                    let _ = tx.send(TestEvent {
                        node_id: node.id,
                        result: result.map_err(|e| format!("{e:#}")),
                    });
                }
            });
        }
        self.set_status(format!("测速中 0/{total}"));
    }

    /// 订阅自动更新：定时检查到期订阅，后台线程拉取，主线程只收结果。
    pub fn tick(&mut self) {
        let test_events: Vec<TestEvent> = match &self.test_rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        if !test_events.is_empty() {
            for ev in test_events {
                self.test_done += 1;
                match ev.result {
                    Ok(ms) => {
                        self.test_ok += 1;
                        self.latency.insert(ev.node_id, Some(ms));
                    }
                    Err(_) => {
                        self.latency.insert(ev.node_id, None);
                    }
                }
            }
            if self.test_done >= self.test_total {
                self.test_rx = None;
                self.testing = false;
                self.set_status(format!(
                    "测速完成: {}/{} 可用",
                    self.test_ok, self.test_total
                ));
                if let Some(gid) = self.auto_connect_group.take() {
                    self.connect_auto(gid);
                }
            } else {
                self.set_status(format!("测速中 {}/{}", self.test_done, self.test_total));
            }
        }

        while let Ok(ev) = self.auto_rx.try_recv() {
            self.auto_inflight.remove(&ev.sub_id);
            match ev.result {
                Ok(stats) => {
                    let _ = self.reload();
                    self.set_status(format!(
                        "自动更新订阅: +{} ~{} 保留{} -{}",
                        stats.added, stats.updated, stats.preserved, stats.removed
                    ));
                }
                Err(e) => {
                    if let Some(sub) = self.subscriptions.iter_mut().find(|s| s.id == ev.sub_id) {
                        sub.last_error = Some(e.clone());
                        let _ = self.store.upsert_subscription(sub);
                    }
                    self.set_error(format!("自动更新失败: {e}"));
                }
            }
        }

        if self.last_traffic_poll.elapsed() >= Duration::from_secs(1) {
            self.last_traffic_poll = Instant::now();
            self.traffic = if self.running
                && matches!(self.settings.core, CoreKind::SingBox | CoreKind::Mihomo)
            {
                pt_app::traffic::snapshot(self.settings.api_port)
            } else {
                None
            };
        }

        if self.last_auto_tick.elapsed() < Duration::from_secs(20) {
            return;
        }
        self.last_auto_tick = Instant::now();

        let now = chrono::Utc::now();
        let due: Vec<Subscription> = self
            .subscriptions
            .iter()
            .filter(|s| {
                s.enabled
                    && s.auto_update_hours > 0
                    && !self.auto_inflight.contains(&s.id)
                    && s.last_updated
                        .map(|t| (now - t).num_hours() >= s.auto_update_hours as i64)
                        .unwrap_or(true)
            })
            .cloned()
            .collect();

        for sub in due {
            self.auto_inflight.insert(sub.id);
            let tx = self.auto_tx.clone();
            let data_dir = self.data_dir.clone();
            let timeout = Duration::from_secs(self.settings.fetch_timeout_secs);
            std::thread::spawn(move || {
                let result = update_subscription_worker(&data_dir, &sub, timeout);
                let _ = tx.send(AutoEvent {
                    sub_id: sub.id,
                    result,
                });
            });
        }
    }


    pub fn logs(&self) -> Vec<String> {
        self.supervisor
            .as_ref()
            .map(|s| s.logs())
            .unwrap_or_default()
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.store.save_settings(&self.settings) {
            self.set_error(format!("保存设置失败: {e}"));
        }
    }
}

impl App {
    pub fn request_edit(&mut self) {
        if self.mode == Mode::Settings {
            self.pending_edit = Some(EditTarget::Settings);
            return;
        }
        match self.selected_node() {
            Some(n) => self.pending_edit = Some(EditTarget::Node(n.id)),
            None => self.set_error("没有选中节点"),
        }
    }

    pub fn prepare_edit(&self, target: EditTarget) -> Result<PathBuf> {
        let dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui/edit");
        std::fs::create_dir_all(&dir)?;
        let (path, text) = match target {
            EditTarget::Node(id) => {
                let node = self
                    .nodes
                    .iter()
                    .find(|n| n.id == id)
                    .context("节点不存在")?;
                (
                    dir.join(format!("node-{id}.json")),
                    serde_json::to_string_pretty(node)?,
                )
            }
            EditTarget::Settings => (
                dir.join("settings.json"),
                serde_json::to_string_pretty(&self.settings)?,
            ),
        };
        std::fs::write(&path, text)?;
        Ok(path)
    }

    pub fn finish_edit(&mut self, target: EditTarget, path: &PathBuf) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.set_error(format!("读取编辑结果失败: {e}"));
                return;
            }
        };
        std::fs::remove_file(path).ok();

        match target {
            EditTarget::Node(id) => {
                let Some(old) = self.nodes.iter().find(|n| n.id == id).cloned() else {
                    self.set_error("节点已不存在");
                    return;
                };
                let mut updated: Node = match serde_json::from_str(&text) {
                    Ok(n) => n,
                    Err(e) => {
                        self.set_error(format!("JSON 解析失败: {e}"));
                        return;
                    }
                };
                updated.id = old.id;
                updated.source = old.source.clone();
                updated.raw_link = old.raw_link.clone();
                for field in [
                    "name", "server", "port", "uuid", "password", "username", "cipher",
                    "alter_id", "flow", "transport", "tls", "extra",
                ] {
                    updated.overrides.insert(field.to_string());
                }
                match self.store.upsert_node(&updated) {
                    Ok(_) => {
                        let _ = self.reload();
                        self.set_status(format!("已保存: {}", updated.name));
                    }
                    Err(e) => self.set_error(format!("保存失败: {e}")),
                }
            }
            EditTarget::Settings => match serde_json::from_str::<Settings>(&text) {
                Ok(s) => {
                    self.settings = s;
                    self.save_settings();
                    self.init_supervisor();
                    self.set_status("设置已保存");
                }
                Err(e) => self.set_error(format!("设置 JSON 解析失败: {e}")),
            },
        }
    }
}

fn short_version(raw: &str) -> String {
    raw.split_whitespace()
        .find(|t| {
            let t = t.trim_start_matches('v');
            t.contains('.') && t.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
        })
        .unwrap_or("")
        .to_string()
}

fn update_subscription_worker(
    data_dir: &PathBuf,
    sub: &Subscription,
    timeout: Duration,
) -> std::result::Result<pt_app::MergeStats, String> {
    let mut store =
        Store::open(data_dir.join("proxytui.db")).map_err(|e| format!("打开数据库失败: {e}"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let fetcher = Fetcher::new(timeout).map_err(|e| e.to_string())?;
    let parsed = rt
        .block_on(fetcher.fetch_and_parse(&sub.url, sub.user_agent.as_deref()))
        .map_err(|e| e.to_string())?;
    let mut updated = sub.clone();
    updated.node_count = parsed.nodes.len();
    updated.last_updated = Some(chrono::Utc::now());
    updated.last_error = None;
    store
        .upsert_subscription(&updated)
        .map_err(|e| e.to_string())?;
    store
        .apply_subscription(&updated, parsed.nodes)
        .map_err(|e| e.to_string())
}

impl Default for App {
    fn default() -> Self {
        Self::new().expect("初始化 App 失败")
    }
}
