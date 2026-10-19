use anyhow::{Context, Result, bail};
use pt_app::{CoreSpec, Fetcher, Store, Supervisor, SystemProxy};
use pt_core::config::singbox_config;
use pt_core::link::parse_link;
use pt_core::settings::{CoreKind, Settings};
use pt_core::{Node, Protocol, Subscription};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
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
}

pub struct AutoEvent {
    pub sub_id: Uuid,
    pub result: std::result::Result<pt_app::MergeStats, String>,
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
    pub group_filter: Option<Uuid>,
    pub group_cursor: usize,
    pub subscriptions: Vec<Subscription>,

    pub mode: Mode,
    pub input_kind: InputKind,
    pub input: String,
    pub search: String,
    pub status: String,
    pub status_error: bool,
    pub latency: HashMap<Uuid, Option<u32>>,

    pub running: bool,
    pub active_node: Option<Uuid>,
    pub focus: Focus,
    pub should_quit: bool,
    pub show_logs: bool,
    pub proxy: SystemProxy,
    pub pending_delete: Option<Uuid>,
    pub traffic: Option<pt_app::traffic::Traffic>,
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
        let settings = store.settings()?;
        let nodes = store.nodes()?;
        let subscriptions = store.subscriptions()?;

        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui");
        let (auto_tx, auto_rx) = mpsc::channel();
        let mut app = Self {
            store,
            supervisor: None,
            settings,
            data_dir,
            visible: (0..nodes.len()).collect(),
            nodes,
            selected: 0,
            group_filter: None,
            group_cursor: 0,
            subscriptions,
            mode: Mode::Normal,
            input_kind: InputKind::Import,
            input: String::new(),
            search: String::new(),
            status: "就绪".into(),
            status_error: false,
            latency: HashMap::new(),
            running: false,
            active_node: None,
            focus: Focus::Nodes,
            should_quit: false,
            show_logs: true,
            proxy: SystemProxy::new(cache_dir),
            pending_delete: None,
            traffic: None,
            last_traffic_poll: Instant::now(),
            auto_tx,
            auto_rx,
            auto_inflight: HashSet::new(),
            last_auto_tick: Instant::now(),
        };
        app.rebuild_visible();
        app.init_supervisor();
        Ok(app)
    }

    fn init_supervisor(&mut self) {
        let run_dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui/run");
        Supervisor::cleanup_stale(&run_dir);
        match CoreSpec::detect(self.settings.core) {
            Ok(spec) => {
                self.status = format!(
                    "core: {} {}",
                    spec.binary.display(),
                    spec.version().unwrap_or_default()
                );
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
        self.rebuild_visible();
        Ok(())
    }

    pub fn rebuild_visible(&mut self) {
        let search = self.search.to_ascii_lowercase();
        self.visible = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| match self.group_filter {
                Some(sub) => match &n.source {
                    pt_core::NodeSource::Subscription { sub_id, .. } => *sub_id == sub,
                    _ => false,
                },
                None => true,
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
        1 + self.subscriptions.len()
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
        self.group_filter = if self.group_cursor == 0 {
            None
        } else {
            self.subscriptions
                .get(self.group_cursor - 1)
                .map(|s| s.id)
        };
        self.selected = 0;
        self.rebuild_visible();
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

    pub fn connect_selected(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            self.set_error("没有选中节点");
            return;
        };
        if node.info {
            self.set_error("这是订阅信息条目，不能连接");
            return;
        }
        if node.protocol == Protocol::ShadowsocksR && self.settings.core == CoreKind::SingBox {
            self.set_error("sing-box 不支持 SSR，请切换到 mihomo core");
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
        let Some(sub_id) = self.group_filter else {
            self.set_error("请先选中一个订阅分组");
            return;
        };
        let Some(sub) = self.subscriptions.iter().find(|s| s.id == sub_id).cloned() else {
            self.set_error("订阅不存在");
            return;
        };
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

    pub fn toggle_tun(&mut self) {
        self.settings.tun.enabled = !self.settings.tun.enabled;
        self.save_settings();
        self.set_status(format!(
            "TUN 已{}",
            if self.settings.tun.enabled { "开启" } else { "关闭" }
        ));
    }

    /// 真实代理测速：临时起一个 core 实例，通过节点请求 test_url。
    pub fn test_selected(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if node.info {
            self.set_error("订阅信息条目不参与测速");
            return;
        }
        let result = pt_app::tester::real_test(&node, &self.settings, self.settings.core);
        match result {
            Ok(ms) => {
                self.latency.insert(node.id, Some(ms));
                self.set_status(format!("{}: {} ms（真实请求）", node.name, ms));
            }
            Err(e) => {
                self.latency.insert(node.id, None);
                self.set_error(format!("{}: {e}", node.name));
            }
        }
    }

    /// 订阅自动更新：定时检查到期订阅，后台线程拉取，主线程只收结果。
    pub fn tick(&mut self) {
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

    pub fn test_all(&mut self) {
        let nodes: Vec<Node> = self
            .visible
            .iter()
            .filter_map(|i| self.nodes.get(*i))
            .filter(|n| !n.info)
            .cloned()
            .collect();
        let total = nodes.len();
        for n in nodes {
            let start = Instant::now();
            let r = std::net::TcpStream::connect_timeout(
                &format!("{}:{}", n.server, n.port)
                    .parse()
                    .unwrap_or_else(|_| "127.0.0.1:1".parse().unwrap()),
                Duration::from_secs(2),
            )
            .map(|_| start.elapsed().as_millis() as u32)
            .ok();
            self.latency.insert(n.id, r);
        }
        self.set_status(format!("已测试 {total} 个节点"));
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
