use anyhow::{Context, Result, bail};
use pt_app::{CoreSpec, Fetcher, Store, Supervisor, SystemProxy};
use pt_core::link::parse_link;
use pt_core::settings::{ConnectStrategy, CoreKind, Settings};
use pt_core::model::NodeSort;
use pt_core::{Group, GroupKind, Node, Subscription};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Manual,
    Name,
    LatencyAsc,
    LatencyDesc,
    SpeedDesc,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "原序",
            Self::Name => "名称",
            Self::LatencyAsc => "延迟↑",
            Self::LatencyDesc => "延迟↓",
            Self::SpeedDesc => "速度↓",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Manual => Self::Name,
            Self::Name => Self::LatencyAsc,
            Self::LatencyAsc => Self::LatencyDesc,
            Self::LatencyDesc => Self::SpeedDesc,
            Self::SpeedDesc => Self::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Input,
    Confirm,
    Help,
    Settings,
    PickGroup,
    Routing,
    SubEdit,
    RuleEdit,
    Connections,
    Share,
    ChainPick,
    PresetPick,
    ProfilePick,
    DnsProfilePick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Import,
    Search,
    SettingSearch,
    ProfileName,
    DnsProfileName,
    GroupName,
    SettingValue,
    SubField,
    RuleField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsField {
    Core,
    Strategy,
    AutoConnect,
    Tun,
    TunStack,
    TunMtu,
    TunAutoRoute,
    TunStrictRoute,
    TunAddrV4,
    TunAddrV6,
    MixedPort,
    ApiPort,
    AllowLan,
    AuthUser,
    AuthPass,
    LogLevel,
    BindInterface,
    Udp,
    UploadLimit,
    DownloadLimit,
    LanPort,
    Sniff,
    SniffTypes,
    RouteOnly,
    RouteMode,
    CnDirect,
    BlockAds,
    Rules,
    DomainStrategy,
    TestUrl,
    Concurrency,
    SystemProxy,
    ChainPrev,
    ChainNext,
    DnsProfile,
    DnsEnabled,
    DnsDirect,
    DnsRemote,
    DnsBootstrap,
    DnsBlockAaaa,
    DnsParallel,
    DnsServeStale,
    DnsFakeIp,
    Fragment,
    GeoHours,
    GeoUpdate,
    CoreUpdate,
    SubConvert,
    EditConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Basic,
    Network,
    Route,
    Dns,
    Tun,
    Test,
    Advanced,
}

impl SettingsCategory {
    pub const ALL: [SettingsCategory; 7] = [
        Self::Basic,
        Self::Network,
        Self::Route,
        Self::Dns,
        Self::Tun,
        Self::Test,
        Self::Advanced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Basic => "基础",
            Self::Network => "网络",
            Self::Route => "路由",
            Self::Dns => "DNS",
            Self::Tun => "TUN",
            Self::Test => "测速",
            Self::Advanced => "高级",
        }
    }

    pub fn fields(self) -> &'static [SettingsField] {
        use SettingsField::*;
        match self {
            Self::Basic => &[Core, Strategy, AutoConnect, SystemProxy, ChainPrev, ChainNext],
            Self::Network => &[
                MixedPort,
                ApiPort,
                AllowLan,
                AuthUser,
                AuthPass,
                BindInterface,
                Udp,
    UploadLimit,
    DownloadLimit,
                LanPort,
                Sniff,
                SniffTypes,
                RouteOnly,
            ],
            Self::Route => &[RouteMode, CnDirect, BlockAds, Rules, DomainStrategy],
            Self::Dns => &[
                DnsProfile,
                DnsEnabled,
                DnsDirect,
                DnsRemote,
                DnsBootstrap,
                DnsBlockAaaa,
                DnsParallel,
                DnsServeStale,
                DnsFakeIp,
            ],
            Self::Tun => &[
                Tun,
                TunStack,
                TunMtu,
                TunAutoRoute,
                TunStrictRoute,
                TunAddrV4,
                TunAddrV6,
            ],
            Self::Test => &[TestUrl, Concurrency],
            Self::Advanced => &[
                LogLevel,
                Fragment,
                GeoHours,
                GeoUpdate,
                CoreUpdate,
                SubConvert,
                EditConfig,
            ],
        }
    }
}



#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupOp {
    Create,
    Rename,
    Memo,
}

pub struct AutoEvent {
    pub sub_id: Uuid,
    pub result: std::result::Result<pt_app::MergeStats, String>,
}

/// 内核版本检测/更新的后台结果。
pub enum CoreEvent {
    Checked(Vec<pt_app::CoreStatus>),
    Updated(Vec<(CoreKind, std::result::Result<String, String>)>),
}

/// 分组过滤：全部订阅 / 某个订阅 / 本地节点
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupFilter {
    All,
    Sub(Uuid),
    Manual(Uuid),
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
    Rule(usize),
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
    pub cache_dir: PathBuf,

    pub nodes: Vec<Node>,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub groups: Vec<GroupEntry>,
    pub group_filter: GroupFilter,
    pub group_cursor: usize,
    pub subscriptions: Vec<Subscription>,
    pub manual_groups: Vec<Group>,
    pub group_op: Option<GroupOp>,
    /// 移动节点时的分组选择光标（最后一项为“移出分组”）
    pub pick_cursor: usize,
    pub pending_move_node: Option<Uuid>,
    pending_fastest: bool,
    pub sort_mode: SortMode,
    pub help_scroll: u16,
    pub settings_cursor: usize,
    pub settings_category: usize,
    pub settings_category_focus: bool,
    pub settings_field: Option<SettingsField>,
    pub routing_cursor: usize,
    /// 从哪个模式进入路由页，Esc 时返回原处（节点页 r 直达 / 设置页进入）
    pub routing_return: Mode,
    pending_auto_connect: Option<Uuid>,
    /// 确认框当前选中项：0=确认，1=取消
    pub confirm_choice: usize,
    pub pending_rule_delete: Option<usize>,
    pub pending_quit: bool,
    /// 待确认删除的重复节点（按指纹去重时收集）
    pub pending_dedupe: Vec<Uuid>,
    /// 多选标记的节点
    pub marked: HashSet<Uuid>,
    /// 待确认的批量删除
    pub pending_batch: Vec<Uuid>,
    /// 输入光标距串尾的字符数（0 = 末尾），用于 ←/→/Home/End
    pub input_from_end: usize,
    pub sub_edit_id: Option<Uuid>,
    pub sub_edit_cursor: usize,
    pub sub_field: usize,
    pub rule_edit_idx: Option<usize>,
    pub rule_edit_cursor: usize,
    pub rule_field: usize,
    pub connections: Vec<pt_app::ConnInfo>,
    pub conn_cursor: usize,
    last_conn_refresh: Instant,

    pub mode: Mode,
    pub input_kind: InputKind,
    pub input: String,
    pub search: String,
    pub status: String,
    pub status_error: bool,
    /// 会话级告警（如数据库被重建），不会被状态栏刷新冲掉
    pub alert: Option<String>,
    pub core_version: String,
    pub latency: HashMap<Uuid, Option<u32>>,
    pub speed: HashMap<Uuid, f64>,
    speed_rx: Option<mpsc::Receiver<(Uuid, std::result::Result<f64, String>)>>,
    test_cancel: Arc<std::sync::atomic::AtomicBool>,

    pub running: bool,
    pub active_node: Option<Uuid>,
    pub focus: Focus,
    pub should_quit: bool,
    pub show_logs: bool,
    pub proxy: SystemProxy,
    pub pending_delete: Option<Uuid>,
    pub pending_group_delete: Option<GroupFilter>,
    pub traffic: Option<pt_app::traffic::Traffic>,
    pub traffic_rate: (f64, f64),
    pub node_traffic: HashMap<Uuid, (u64, u64)>,
    pub sub_traffic: HashMap<Uuid, (u64, u64)>,
    pub history_node: HashMap<Uuid, (u64, u64)>,
    /// 今日流量（按 UTC 日期统计，与 traffic_stats.day 一致）
    pub today_node: HashMap<Uuid, (u64, u64)>,
    pub history_sub: HashMap<Uuid, (u64, u64)>,
    pub share_link: String,
    pub chain_target: usize,
    pub chain_cursor: usize,
    pub preset_cursor: usize,
    pub profile_cursor: usize,
    pub dns_profile_cursor: usize,
    geo_dir: PathBuf,
    geo_rx: Option<mpsc::Receiver<std::result::Result<String, String>>>,
    geo_inflight: bool,
    last_geo_check: Instant,
    last_traffic_sample: Option<(Instant, u64, u64)>,
    last_core_check: Instant,
    /// 预填输入框时的“首次输入替换全部”状态
    pub input_replace: bool,
    pub testing: bool,
    pub test_done: usize,
    pub test_total: usize,
    pub test_ok: usize,
    test_rx: Option<mpsc::Receiver<TestEvent>>,
    tcping_rx: Option<mpsc::Receiver<(Uuid, Option<u32>)>>,
    tcping_total: usize,
    tcping_ok: usize,
    tcping_done: usize,
    /// 单节点 tcping 时记录 (名字, 结果)，用于给出可读结果
    tcping_single: Option<(String, Option<u32>)>,
    tcping_started: Instant,
    pub pending_edit: Option<EditTarget>,
    last_traffic_poll: Instant,
    auto_tx: mpsc::Sender<AutoEvent>,
    auto_rx: mpsc::Receiver<AutoEvent>,
    auto_inflight: HashSet<Uuid>,
    last_auto_tick: Instant,
    pub core_status: Vec<pt_app::CoreStatus>,
    core_rx: Option<mpsc::Receiver<CoreEvent>>,
    pub core_busy: bool,
}

impl App {
    pub fn new() -> Result<Self> {
        // PROXYTUI_DATA_DIR 同时隔离数据与运行目录，避免多实例互抢 config/端口。
        let data_dir = std::env::var_os("PROXYTUI_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("proxytui")
            });
        let db_path = data_dir.join("proxytui.db");
        let db_was_empty = db_path.metadata().map(|m| m.len() == 0).unwrap_or(false);
        let store = Store::open(&db_path)?;
        let history_node = store.traffic_node_totals().unwrap_or_default();
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let today_node = store.traffic_by_day(&today).unwrap_or_default();
        let history_sub = store.traffic_sub_totals().unwrap_or_default();
        let mut settings = store.settings()?;
        let nodes = store.nodes()?;
        let subscriptions = store.subscriptions()?;

        let cache_dir = if std::env::var_os("PROXYTUI_DATA_DIR").is_some() {
            data_dir.join("cache")
        } else {
            dirs::cache_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("proxytui")
        };
        let ruleset_dir = cache_dir.join("rulesets");
        let geo_dir = cache_dir.join("geo");
        settings.ruleset_dir = ruleset_dir.to_string_lossy().to_string();
        // 规则集全部后台预取：弱网时不能阻塞首帧（原先 ensure_cn 同步下载会黑屏）。
        {
            let dir = ruleset_dir.clone();
            std::thread::spawn(move || {
                let _ = pt_app::ruleset::ensure_cn(&dir);
                let _ = pt_app::ruleset::ensure_ads(&dir);
            });
        }
        let run_dir = cache_dir.join("run");
        let last_node = store
            .meta_get("last_node")
            .ok()
            .flatten()
            .and_then(|s| Uuid::parse_str(s.trim()).ok());
        let last_group = store.meta_get("last_group").ok().flatten();
        let adopted = if last_node.is_some() {
            Supervisor::adopt_pid(&run_dir, settings.core.binary())
        } else {
            None
        };
        if adopted.is_none() {
            Supervisor::cleanup_stale(&run_dir);
        }
        let (auto_tx, auto_rx) = mpsc::channel();
        let manual_groups = store.groups()?;
        let mut pending_auto: Option<Uuid> = None;
        let mut app = Self {
            store,
            supervisor: None,
            settings,
            data_dir,
            cache_dir: cache_dir.clone(),
            visible: (0..nodes.len()).collect(),
            nodes,
            selected: 0,
            groups: Vec::new(),
            group_filter: GroupFilter::All,
            group_cursor: 0,
            subscriptions,
            manual_groups,
            group_op: None,
            pick_cursor: 0,
            pending_move_node: None,
            pending_fastest: false,
            sort_mode: SortMode::Manual,
            help_scroll: 0,
            settings_cursor: 0,
            settings_category: 0,
            settings_category_focus: true,
            settings_field: None,
            routing_cursor: 0,
            routing_return: Mode::Settings,
            pending_auto_connect: None,
            confirm_choice: 0,
            pending_rule_delete: None,
            pending_quit: false,
            pending_dedupe: Vec::new(),
            marked: HashSet::new(),
            pending_batch: Vec::new(),
            input_from_end: 0,
            sub_edit_id: None,
            sub_edit_cursor: 0,
            sub_field: 0,
            rule_edit_idx: None,
            rule_edit_cursor: 0,
            rule_field: 0,
            connections: Vec::new(),
            conn_cursor: 0,
            last_conn_refresh: Instant::now(),
            mode: Mode::Normal,
            input_kind: InputKind::Import,
            input: String::new(),
            search: String::new(),
            status: "就绪".into(),
            status_error: false,
            alert: None,
            core_version: String::new(),
            latency: HashMap::new(),
            speed: HashMap::new(),
            speed_rx: None,
            test_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            running: false,
            active_node: None,
            focus: Focus::Nodes,
            should_quit: false,
            show_logs: true,
            proxy: SystemProxy::new(cache_dir),
            pending_delete: None,
            pending_group_delete: None,
            traffic: None,
            traffic_rate: (0.0, 0.0),
            node_traffic: HashMap::new(),
            sub_traffic: HashMap::new(),
            history_node: HashMap::new(),
            today_node: HashMap::new(),
            history_sub: HashMap::new(),
            share_link: String::new(),
            chain_target: 0,
            chain_cursor: 0,
            preset_cursor: 0,
            profile_cursor: 0,
            dns_profile_cursor: 0,
            geo_dir: geo_dir.clone(),
            geo_rx: None,
            geo_inflight: false,
            last_geo_check: Instant::now(),
            last_traffic_sample: None,
            last_core_check: Instant::now(),
            input_replace: false,
            testing: false,
            test_done: 0,
            test_total: 0,
            test_ok: 0,
            test_rx: None,
            tcping_rx: None,
            tcping_total: 0,
            tcping_ok: 0,
            tcping_done: 0,
            tcping_single: None,
            tcping_started: Instant::now(),
            pending_edit: None,
            last_traffic_poll: Instant::now(),
            auto_tx,
            auto_rx,
            auto_inflight: HashSet::new(),
            last_auto_tick: Instant::now(),
            core_status: Vec::new(),
            core_rx: None,
            core_busy: false,
        };
        app.ensure_routing_profiles();
        app.ensure_dns_profiles();
        app.history_node = history_node;
        app.today_node = today_node;
        app.history_sub = history_sub;
        // 启动时恢复手工排序（J/K 调整过的顺序）
        app.apply_saved_order();
        app.rebuild_groups();
        app.restore_group(last_group.as_deref());
        app.rebuild_visible();
        app.init_supervisor();
        app.maybe_update_geo(false);
        app.spawn_core_check();

        if let Some(pid) = adopted {
            if let Some(sup) = app.supervisor.as_mut() {
                sup.adopt(pid);
            }
            app.running = true;
            app.active_node = last_node;
            app.select_node_by_id(last_node);
            app.set_status(format!("已接管运行中的 core (pid {pid})"));
        } else {
            app.select_node_by_id(last_node);
            if app.settings.auto_connect && last_node.is_some() {
                // 推迟到第一次 tick：先让界面出来，再进行可能阻塞的连接/下载。
                pending_auto = last_node;
            }
        }

        if db_was_empty {
            app.alert = Some("数据库为空已重建，原数据不可恢复".into());
        }
        // 首启最常见的中断：端口被别的代理占着。自动临时换一个空闲端口，
        // 但只在本次会话生效，避免悄悄改用户配置。
        if std::net::TcpListener::bind(("127.0.0.1", app.settings.mixed_port)).is_err() {
            let old = app.settings.mixed_port;
            let avoid = [app.settings.api_port, app.settings.lan_port.unwrap_or(0)];
            if let Some(new) = pick_free_port(old, &avoid) {
                app.settings.mixed_port = new;
                app.save_settings();
                app.alert = Some(format!(
                    "混合端口 {old} 被占用，已改用 {new} 并保存（下次启动沿用）"
                ));
            } else {
                app.alert = Some(format!("端口 {old} 被占用且找不到空闲端口"));
            }
        }
        if std::net::TcpListener::bind(("127.0.0.1", app.settings.api_port)).is_err() {
            let avoid = [app.settings.mixed_port, app.settings.lan_port.unwrap_or(0)];
            if let Some(new) = pick_free_port(app.settings.api_port, &avoid) {
                app.settings.api_port = new;
                app.save_settings();
            }
        }
        app.pending_auto_connect = pending_auto;
        app.ensure_selectable();
        Ok(app)
    }

    fn init_supervisor(&mut self) {
        let run_dir = self.cache_dir.join("run");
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
        self.apply_saved_order();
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

    fn restore_group(&mut self, raw: Option<&str>) {
        let Some(raw) = raw else { return };
        let filter = if raw == "all" {
            Some(GroupFilter::All)
        } else if let Some(id) = raw.strip_prefix("sub:") {
            Uuid::parse_str(id).ok().map(GroupFilter::Sub)
        } else if let Some(id) = raw.strip_prefix("manual:") {
            Uuid::parse_str(id).ok().map(GroupFilter::Manual)
        } else {
            None
        };
        let valid = match filter {
            Some(GroupFilter::All) => true,
            Some(GroupFilter::Sub(id)) => self.subscriptions.iter().any(|s| s.id == id),
            Some(GroupFilter::Manual(id)) => self.manual_groups.iter().any(|g| g.id == id),
            None => false,
        };
        if valid {
            self.group_filter = filter.unwrap();
            self.sync_group_cursor();
        }
    }

    fn save_group(&mut self) {
        let value = match self.group_filter {
            GroupFilter::All => "all".to_string(),
            GroupFilter::Sub(id) => format!("sub:{id}"),
            GroupFilter::Manual(id) => format!("manual:{id}"),
        };
        let _ = self.store.meta_set("last_group", &value);
    }

    pub fn select_node_by_id(&mut self, id: Option<Uuid>) {
        let Some(id) = id else { return };
        if let Some(pos) = self
            .visible
            .iter()
            .position(|i| self.nodes.get(*i).map(|n| n.id) == Some(id))
        {
            self.selected = pos;
        }
    }

    /// 当前选中项是订阅信息条目时，跳到最近的真实节点。
    pub fn ensure_selectable(&mut self) {
        let is_info = self.selected_node().map(|n| n.info).unwrap_or(false);
        if !is_info {
            return;
        }
        if let Some(pos) = self
            .visible
            .iter()
            .enumerate()
            .skip(self.selected)
            .find(|(_, i)| self.nodes.get(**i).map(|n| !n.info).unwrap_or(false))
            .map(|(p, _)| p)
        {
            self.selected = pos;
            return;
        }
        if let Some(pos) = self
            .visible
            .iter()
            .enumerate()
            .take(self.selected)
            .rev()
            .find(|(_, i)| self.nodes.get(**i).map(|n| !n.info).unwrap_or(false))
            .map(|(p, _)| p)
        {
            self.selected = pos;
        }
    }

    /// 重建左侧分组列表：全部 + 每个订阅 + 手动分组。
    pub fn rebuild_groups(&mut self) {
        let mut groups = Vec::new();
        groups.push(GroupEntry {
            label: "全部".into(),
            filter: GroupFilter::All,
            count: self.nodes.len(),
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
            if group.kind != GroupKind::Manual {
                continue;
            }
            let count = self
                .nodes
                .iter()
                .filter(|n| group.node_ids.contains(&n.id))
                .count();
            groups.push(GroupEntry {
                label: group.name.clone(),
                filter: GroupFilter::Manual(group.id),
                count,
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
            .unwrap_or_else(|| "全部".into())
    }

    pub fn rebuild_visible(&mut self) {
        let search = self.search.to_ascii_lowercase();
        self.visible = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| match self.group_filter {
                GroupFilter::All => true,
                GroupFilter::Sub(sub) => matches!(
                    &n.source,
                    pt_core::NodeSource::Subscription { sub_id, .. } if *sub_id == sub
                ),
                GroupFilter::Manual(id) => self
                    .manual_groups
                    .iter()
                    .find(|g| g.id == id)
                    .map(|g| g.node_ids.contains(&n.id))
                    .unwrap_or(false),
            })
            .filter(|(_, n)| {
                search.is_empty()
                    || n.name.to_ascii_lowercase().contains(&search)
                    || n.server.to_ascii_lowercase().contains(&search)
            })
            .map(|(i, _)| i)
            .collect();
        let mode = self.sort_mode;
        self.visible.sort_by(|a, b| {
            let na = &self.nodes[*a];
            let nb = &self.nodes[*b];
            // 信息占位条目永远沉底
            if na.info != nb.info {
                return if na.info { Ordering::Greater } else { Ordering::Less };
            }
            match mode {
                SortMode::Manual => Ordering::Equal,
                SortMode::Name => na.name.cmp(&nb.name),
                SortMode::LatencyAsc | SortMode::LatencyDesc => {
                    let la = self.latency.get(&na.id).and_then(|x| *x);
                    let lb = self.latency.get(&nb.id).and_then(|x| *x);
                    match (la, lb) {
                        (Some(x), Some(y)) => {
                            if mode == SortMode::LatencyDesc {
                                y.cmp(&x)
                            } else {
                                x.cmp(&y)
                            }
                        }
                        // 没测出延迟的永远沉底，升降序都不该把它顶上来
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => na.name.cmp(&nb.name),
                    }
                }
                SortMode::SpeedDesc => {
                    let sa = self.speed.get(&na.id).copied();
                    let sb = self.speed.get(&nb.id).copied();
                    match (sa, sb) {
                        (Some(x), Some(y)) => y
                            .partial_cmp(&x)
                            .unwrap_or(Ordering::Equal)
                            .then_with(|| na.name.cmp(&nb.name)),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => na.name.cmp(&nb.name),
                    }
                }
            }
        });
        if let GroupFilter::Sub(id) = self.group_filter {
            let by_latency = self
                .subscriptions
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.sort == NodeSort::Latency)
                .unwrap_or(false);
            if by_latency {
                self.visible.sort_by(|a, b| {
                    let na = &self.nodes[*a];
                    let nb = &self.nodes[*b];
                    let la = self.latency.get(&na.id).and_then(|x| *x);
                    let lb = self.latency.get(&nb.id).and_then(|x| *x);
                    match (la, lb) {
                        (Some(x), Some(y)) => x.cmp(&y),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => na.name.cmp(&nb.name),
                    }
                });
            }
        }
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
            let label = g.label.clone();
            self.group_filter = g.filter;
            self.selected = 0;
            self.rebuild_visible();
            self.ensure_selectable();
            self.save_group();
            self.focus = Focus::Nodes;
            self.set_status(format!("分组: {label}"));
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
        if self.settings.connect_strategy == ConnectStrategy::Fastest {
            let members: Vec<Node> = self
                .visible
                .iter()
                .filter_map(|i| self.nodes.get(*i))
                .filter(|n| !n.info)
                .cloned()
                .collect();
            if !members.is_empty() {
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
                    self.pending_fastest = false;
                    self.set_status(format!("自动选择 {} ({} ms)", node.name, ms));
                    if let Err(e) = self.connect(&node) {
                        self.set_error(format!("连接失败: {e}"));
                    }
                    return;
                }
                self.pending_fastest = true;
                self.start_tests(members);
                self.set_status("自动选择：测速中…");
                return;
            }
        }
        self.connect_selected();
    }

    /// 连接/测速前补齐当前配置引用到的所有 rule-set（geosite + geoip）。
    fn ensure_rule_sets(&self) -> Result<()> {
        let dir = PathBuf::from(&self.settings.ruleset_dir);
        let wanted = pt_app::assets::required_sets(&self.settings);
        let mut failures: Vec<String> = Vec::new();
        for (kind, name) in wanted {
            if let Err(e) = pt_app::ruleset::ensure_srs(&dir, &kind, &name, false) {
                failures.push(format!("{kind}-{name}: {e:#}"));
            }
        }
        if matches!(self.settings.core, CoreKind::Xray) {
            let needs_geo = self.settings.routing.cn_direct
                || self.settings.routing.block_ads
                || self.settings.routing.rules.iter().filter(|r| r.enabled).any(|r| {
                    r.domains.iter().any(|d| d.trim().starts_with("geosite:"))
                        || r.ip_cidrs.iter().any(|i| i.trim().starts_with("geoip:"))
                });
            if needs_geo {
                if let Err(e) = pt_app::geo::ensure_xray_geo(&self.geo_dir, false) {
                    failures.push(format!("geo: {e:#}"));
                }
            }
        }
        if !failures.is_empty() {
            bail!("规则集/GEO 下载失败: {}", failures.join("; "));
        }
        Ok(())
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
            self.running = false;
            self.active_node = None;
            self.set_error(format!("连接失败: {e}"));
        }
    }

    pub fn core_for_node(&self, node: &Node) -> CoreKind {
        if let pt_core::NodeSource::Subscription { sub_id, .. } = &node.source {
            if let Some(sub) = self.subscriptions.iter().find(|s| s.id == *sub_id) {
                if let Some(core) = sub.core {
                    return core;
                }
            }
        }
        self.settings.core
    }

    fn connect(&mut self, node: &Node) -> Result<()> {
        // 订阅指定了核心时，先切到该核心再启动
        let target_core = self.core_for_node(node);
        if target_core != self.settings.core {
            if self.running {
                self.disconnect();
            }
            self.settings.core = target_core;
            self.save_settings();
            self.init_supervisor();
        }

        // 规则集下载失败不该阻断连接：缺失的规则由配置侧跳过，只在状态栏告警。
        let ruleset_warning = self.ensure_rule_sets().err().map(|e| format!("{e:#}"));
        let prev = self.chain_prev();
        let next = self.chain_next();
        let Some(sup) = self.supervisor.as_mut() else {
            bail!("core 未就绪");
        };
        let config = match self.settings.core {
            CoreKind::SingBox => pt_core::config::singbox_config_chain(
                node,
                prev.as_ref(),
                next.as_ref(),
                &self.settings,
            )?,
            CoreKind::Xray => pt_core::config::xray_config_chain(
                node,
                prev.as_ref(),
                next.as_ref(),
                &self.settings,
            )?,
            CoreKind::Mihomo => pt_core::config::mihomo_config_chain(
                node,
                prev.as_ref(),
                next.as_ref(),
                &self.settings,
            )?,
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
        let _ = self.store.meta_set("last_node", &node.id.to_string());
        let proxy_result = match self.settings.system_proxy_mode {
            pt_core::settings::SystemProxyMode::Auto => self.proxy.enable(
                "127.0.0.1",
                self.settings.mixed_port,
                &self.settings.system_proxy_bypass,
            ),
            pt_core::settings::SystemProxyMode::Clear => self.proxy.clear(),
            pt_core::settings::SystemProxyMode::Off => Ok(()),
        };
        if let Err(e) = proxy_result {
            self.set_error(format!("已连接，但系统代理处理失败: {e}"));
        }
        self.set_status(format!(
            "已连接: {}  ({}:{})",
            node.name, "127.0.0.1", self.settings.mixed_port
        ));
        // core 起来后代理可用：若之前 Geo 还没下成功，这次走代理补下。
        if let Some(warning) = ruleset_warning {
            self.set_error(format!("已连接，但部分规则集下载失败: {warning}"));
        }
        // core 起来后代理可用：若之前 Geo 还没下成功，这次走代理补下。
        if !pt_app::geo::has_xray_geo(&self.geo_dir) {
            self.maybe_update_geo(false);
        }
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

    /// 粘贴多行导入：链接批量入库，订阅逐条拉取，最后给一条汇总状态。
    /// 光标所在的字节位置（input_from_end 为距串尾字符数）。
    pub fn input_index(&self) -> usize {
        let mut idx = self.input.len();
        for _ in 0..self.input_from_end {
            match self.input[..idx].char_indices().next_back() {
                Some((i, _)) => idx = i,
                None => break,
            }
        }
        idx
    }

    pub fn input_insert(&mut self, c: char) {
        if self.input_replace {
            self.input.clear();
            self.input_from_end = 0;
            self.input_replace = false;
        }
        let idx = self.input_index();
        self.input.insert(idx, c);
        if self.input_kind == InputKind::Search {
            self.search = self.input.clone();
            self.rebuild_visible();
        }
    }

    pub fn input_backspace(&mut self) {
        self.input_replace = false;
        let idx = self.input_index();
        if let Some((prev, _)) = self.input[..idx].char_indices().next_back() {
            self.input.replace_range(prev..idx, "");
            if self.input_kind == InputKind::Search {
                self.search = self.input.clone();
                self.rebuild_visible();
            }
        }
    }

    pub fn input_delete(&mut self) {
        self.input_replace = false;
        let idx = self.input_index();
        if let Some((_, ch)) = self.input[idx..].char_indices().next() {
            self.input.replace_range(idx..idx + ch.len_utf8(), "");
        }
    }

    /// delta：-1 左移，+1 右移
    pub fn input_move(&mut self, delta: isize) {
        self.input_replace = false;
        let chars = self.input.chars().count();
        let cur = chars.saturating_sub(self.input_from_end);
        let next = (cur as isize + delta).clamp(0, chars as isize) as usize;
        self.input_from_end = chars - next;
    }

    pub fn input_home(&mut self) {
        self.input_from_end = self.input.chars().count();
    }

    pub fn input_end(&mut self) {
        self.input_from_end = 0;
    }

    pub fn import_many(&mut self, lines: &[&str]) {
        let mut nodes = 0usize;
        let mut subs = 0usize;
        let mut errors = 0usize;
        for line in lines {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with("http://") || line.starts_with("https://") {
                self.import_subscription(line);
                subs += 1;
            } else {
                match parse_link(line) {
                    Ok(list) => {
                        for n in list {
                            if self.store.upsert_node(&n).is_ok() {
                                nodes += 1;
                            } else {
                                errors += 1;
                            }
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
        }
        let _ = self.reload();
        let sub_part = if subs > 0 {
            format!("，{subs} 个订阅")
        } else {
            String::new()
        };
        self.set_status(format!(
            "粘贴导入: {nodes} 个节点{sub_part}{}",
            if errors > 0 {
                format!("，{errors} 行失败")
            } else {
                String::new()
            }
        ));
    }

    /// 导入后把节点加入当前手动分组（在分组内导入时不再落回“全部”）。
    fn add_imported_to_current_group(&mut self, ids: &[Uuid]) {
        if ids.is_empty() {
            return;
        }
        let GroupFilter::Manual(gid) = self.group_filter else {
            return;
        };
        let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == gid) else {
            return;
        };
        for id in ids {
            if !group.node_ids.contains(id) {
                group.node_ids.push(*id);
            }
        }
        let _ = self.store.upsert_group(group);
        let _ = self.reload();
    }

    fn import_links(&mut self, text: &str) {
        match parse_link(text) {
            Ok(nodes) => {
                let count = nodes.len();
                let mut ids = Vec::with_capacity(count);
                for n in nodes {
                    let id = n.id;
                    if let Err(e) = self.store.upsert_node(&n) {
                        self.set_error(format!("保存节点失败: {e}"));
                        return;
                    }
                    ids.push(id);
                }
                let _ = self.reload();
                self.add_imported_to_current_group(&ids);
                self.set_status(format!("已导入 {count} 个节点"));
            }
            Err(e) => {
                // 可能是多行
                let report = pt_core::link::parse_links(text);
                if report.nodes.is_empty() {
                    self.set_error(format!("导入失败: {e}"));
                } else {
                    let mut ids = Vec::with_capacity(report.nodes.len());
                    for n in &report.nodes {
                        let _ = self.store.upsert_node(n);
                        ids.push(n.id);
                    }
                    let _ = self.reload();
                    self.add_imported_to_current_group(&ids);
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
                let ids: Vec<Uuid> = self
                    .nodes
                    .iter()
                    .filter(|n| {
                        matches!(
                            &n.source,
                            pt_core::NodeSource::Subscription { sub_id, .. } if *sub_id == sub.id
                        )
                    })
                    .map(|n| n.id)
                    .collect();
                self.add_imported_to_current_group(&ids);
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
        let fetcher = Fetcher::new(Duration::from_secs(self.settings.fetch_timeout_secs))?
            .with_converter(Some(self.settings.sub_convert_url.clone()));
        let parsed = rt
            .block_on(fetcher.fetch_for_subscription(sub))
            .context("拉取订阅失败")?;
        let mut updated = sub.clone();
        pt_app::fetch::merge_subscription(&mut updated, &parsed);
        self.store.upsert_subscription(&updated)?;
        let stats = self.store.apply_subscription(&updated, parsed.nodes)?;
        Ok(stats)
    }

    pub fn update_current_subscription(&mut self) {
        let targets: Vec<Subscription> = match self.highlighted_filter() {
            GroupFilter::Sub(id) => self
                .subscriptions
                .iter()
                .filter(|s| s.id == id)
                .cloned()
                .collect(),
            GroupFilter::All => self.subscriptions.clone(),
            GroupFilter::Manual(_) => {
                self.set_error("当前分组没有订阅可更新");
                return;
            }
        };
        if targets.is_empty() {
            self.set_error("没有可更新的订阅");
            return;
        }
        // 手动更新也走后台线程：拉取/解析/入库不阻塞 TUI。
        let mut started = 0usize;
        for sub in targets {
            if self.auto_inflight.contains(&sub.id) {
                continue;
            }
            self.auto_inflight.insert(sub.id);
            started += 1;
            let tx = self.auto_tx.clone();
            let data_dir = self.data_dir.clone();
            let timeout = Duration::from_secs(self.settings.fetch_timeout_secs);
            let convert = if self.settings.sub_convert_url.trim().is_empty() {
                None
            } else {
                Some(self.settings.sub_convert_url.clone())
            };
            std::thread::spawn(move || {
                let result = update_subscription_worker(&data_dir, &sub, timeout, convert);
                let _ = tx.send(AutoEvent {
                    sub_id: sub.id,
                    result,
                });
            });
        }
        if started == 0 {
            self.set_status("订阅正在更新中…");
        } else {
            self.set_status(format!("正在更新 {started} 个订阅…"));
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
            Some(GroupOp::Create) => {
                let group = Group {
                    id: Uuid::new_v4(),
                    name: name.to_string(),
                    kind: GroupKind::Manual,
                    node_ids: Vec::new(),
                    auto: None,
                    memo: String::new(),
                };
                match self.store.upsert_group(&group) {
                    Ok(_) => {
                        self.group_filter = GroupFilter::Manual(group.id);
                        let _ = self.reload();
                        self.group_cursor = self
                            .groups
                            .iter()
                            .position(|g| g.filter == self.group_filter)
                            .unwrap_or(self.group_cursor);
                        self.save_group();
                        self.set_status(format!("已新建分组: {name}"));
                    }
                    Err(e) => self.set_error(format!("新建分组失败: {e}")),
                }
            }
            Some(GroupOp::Memo) => {
                if let GroupFilter::Manual(id) = self.highlighted_filter() {
                    if let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == id) {
                        group.memo = name.to_string();
                        match self.store.upsert_group(group) {
                            Ok(_) => {
                                let _ = self.reload();
                                self.set_status("分组备注已保存");
                            }
                            Err(e) => self.set_error(format!("保存备注失败: {e}")),
                        }
                    }
                }
            }
            Some(GroupOp::Rename) => match self.highlighted_filter() {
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

    /// 按节点名里的地区关键词自动生成/更新手动分组（v2rayN 的地区分组）。
    pub fn gen_region_groups(&mut self) {
        const REGIONS: &[(&str, &[&str])] = &[
            ("香港", &["香港", "hk", "hong kong", "hongkong"]),
            ("台湾", &["台湾", "tw", "taiwan"]),
            ("日本", &["日本", "jp", "japan", "tokyo", "osaka"]),
            ("新加坡", &["新加坡", "sg", "singapore"]),
            ("美国", &["美国", "us", "usa", "united states", "los angeles", "seattle"]),
            ("韩国", &["韩国", "kr", "korea", "seoul"]),
            ("英国", &["英国", "uk", "united kingdom", "london"]),
            ("德国", &["德国", "de", "germany", "frankfurt"]),
            ("法国", &["法国", "fr", "france", "paris"]),
            ("荷兰", &["荷兰", "nl", "netherlands", "amsterdam"]),
            ("俄罗斯", &["俄罗斯", "ru", "russia", "moscow"]),
            ("加拿大", &["加拿大", "ca", "canada", "toronto"]),
            ("澳大利亚", &["澳大利亚", "au", "australia", "sydney"]),
            ("印度", &["印度", "in", "india", "mumbai"]),
        ];

        fn hit(name: &str, key: &str) -> bool {
            if key.is_ascii() && key.len() <= 2 {
                // 短代码按词边界匹配，避免 "us" 命中 "plus"
                name.split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|w| w == key)
            } else {
                name.contains(key)
            }
        }

        let mut buckets: Vec<(&str, Vec<Uuid>)> = Vec::new();
        for node in &self.nodes {
            if node.info {
                continue;
            }
            let lname = node.name.to_lowercase();
            if let Some((region, _)) = REGIONS
                .iter()
                .find(|(_, keys)| keys.iter().any(|k| hit(&lname, k)))
            {
                match buckets.iter_mut().find(|(r, _)| r == region) {
                    Some((_, ids)) => ids.push(node.id),
                    None => buckets.push((region, vec![node.id])),
                }
            }
        }
        if buckets.is_empty() {
            self.set_error("没有节点名匹配到地区关键词");
            return;
        }

        let mut created = 0usize;
        let mut updated = 0usize;
        for (region, ids) in buckets {
            if let Some(g) = self
                .manual_groups
                .iter_mut()
                .find(|g| g.kind == GroupKind::Manual && g.name == region)
            {
                for id in ids {
                    if !g.node_ids.contains(&id) {
                        g.node_ids.push(id);
                    }
                }
                let _ = self.store.upsert_group(g);
                updated += 1;
            } else {
                let g = Group {
                    id: Uuid::new_v4(),
                    name: region.to_string(),
                    kind: GroupKind::Manual,
                    node_ids: ids,
                    auto: None,
                    memo: String::new(),
                };
                let _ = self.store.upsert_group(&g);
                created += 1;
            }
        }
        let _ = self.reload();
        self.set_status(format!("地区分组: 新建 {created} 个，更新 {updated} 个"));
    }

    pub fn start_move(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if node.info {
            self.set_error("订阅信息条目不能移动");
            return;
        }
        if self.manual_groups.iter().filter(|g| g.kind == GroupKind::Manual).count() == 0 {
            self.set_error("还没有手动分组，先按 n 新建");
            return;
        }
        self.pending_move_node = Some(node.id);
        self.pick_cursor = 0;
        self.mode = Mode::PickGroup;
    }

    pub fn move_pick_down(&mut self) {
        let max = self
            .manual_groups
            .iter()
            .filter(|g| g.kind == GroupKind::Manual)
            .count();
        if self.pick_cursor < max {
            self.pick_cursor += 1;
        }
    }

    pub fn move_pick_up(&mut self) {
        self.pick_cursor = self.pick_cursor.saturating_sub(1);
    }

    pub fn confirm_move(&mut self) {
        self.mode = Mode::Normal;
        let Some(node_id) = self.pending_move_node.take() else {
            return;
        };
        let candidates: Vec<Uuid> = self
            .manual_groups
            .iter()
            .filter(|g| g.kind == GroupKind::Manual)
            .map(|g| g.id)
            .collect();
        let target = candidates.get(self.pick_cursor).copied();
        for group in self.manual_groups.iter_mut() {
            group.node_ids.retain(|id| *id != node_id);
        }
        if let Some(target_id) = target {
            if let Some(group) = self.manual_groups.iter_mut().find(|g| g.id == target_id) {
                group.node_ids.push(node_id);
            }
        }
        for group in &self.manual_groups {
            let _ = self.store.upsert_group(group);
        }
        let _ = self.reload();
        let name = self
            .nodes
            .iter()
            .find(|n| n.id == node_id)
            .map(|n| n.name.clone())
            .unwrap_or_default();
        self.set_status(match target {
            Some(_) => format!("已移动 {name}"),
            None => format!("已移出手动分组: {name}"),
        });
    }

    pub fn cancel_move(&mut self) {
        self.pending_move_node = None;
        self.mode = Mode::Normal;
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

    pub fn request_delete_group(&mut self) {
        match self.highlighted_filter() {
            GroupFilter::All => self.set_error("“全部”分组不能删除"),
            GroupFilter::Sub(id) | GroupFilter::Manual(id) => {
                let filter = self.highlighted_filter();
                self.pending_group_delete = Some(filter);
                self.pending_delete = None;
                let _ = id;
                self.open_confirm();
            }
        }
    }

    fn apply_saved_order(&mut self) {
        let Ok(Some(text)) = self.store.meta_get("node_order") else {
            return;
        };
        let Ok(ids) = serde_json::from_str::<Vec<String>>(&text) else {
            return;
        };
        let pos: std::collections::HashMap<String, usize> =
            ids.into_iter().enumerate().map(|(i, s)| (s, i)).collect();
        self.nodes.sort_by_key(|n| {
            pos.get(&n.id.to_string())
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    fn save_node_order(&self) {
        let ids: Vec<String> = self.nodes.iter().map(|n| n.id.to_string()).collect();
        if let Ok(text) = serde_json::to_string(&ids) {
            let _ = self.store.meta_set("node_order", &text);
        }
    }

    pub fn marked_nodes(&self) -> Vec<Node> {
        self.nodes
            .iter()
            .filter(|n| self.marked.contains(&n.id) && !n.info)
            .cloned()
            .collect()
    }

    /// 空格：标记/取消标记当前节点，并把光标下移一格。
    pub fn toggle_mark(&mut self) {
        if let Some(id) = self.selected_node().map(|n| n.id) {
            if !self.marked.remove(&id) {
                if let Some(n) = self.nodes.iter().find(|n| n.id == id) {
                    if !n.info {
                        self.marked.insert(id);
                    }
                }
            }
        }
        self.move_down();
    }

    /// A：全选/取消全选当前分组可见节点。
    pub fn mark_all(&mut self) {
        let visible: Vec<Uuid> = self
            .visible
            .iter()
            .filter_map(|i| self.nodes.get(*i))
            .filter(|n| !n.info)
            .map(|n| n.id)
            .collect();
        if visible.iter().all(|id| self.marked.contains(id)) && !visible.is_empty() {
            self.marked.clear();
            self.set_status("已取消全选");
        } else {
            let n = visible.len();
            self.marked.extend(visible);
            self.set_status(format!("已选中 {n} 个节点"));
        }
    }

    pub fn clear_marks(&mut self) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.set_status("已取消选择");
        }
    }

    /// J/K：在“原序”模式下调整节点顺序并持久化。
    pub fn move_node(&mut self, delta: isize) {
        if self.sort_mode != SortMode::Manual {
            self.set_error("先按 o 切回“原序”再调整顺序");
            return;
        }
        let Some(id) = self.selected_node().map(|n| n.id) else {
            return;
        };
        let Some(idx) = self.nodes.iter().position(|n| n.id == id) else {
            return;
        };
        let target = idx as isize + delta;
        if target < 0 || target as usize >= self.nodes.len() {
            return;
        }
        self.nodes.swap(idx, target as usize);
        self.save_node_order();
        self.rebuild_visible();
        self.select_node_by_id(Some(id));
    }

    pub fn request_delete(&mut self) {
        let marked = self.marked_nodes();
        if !marked.is_empty() {
            self.pending_batch = marked.into_iter().map(|n| n.id).collect();
            self.pending_delete = None;
            self.open_confirm();
            return;
        }
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        self.pending_delete = Some(node.id);
        self.open_confirm();
    }

    /// 打开确认框并重置选中项（每次都从“确认”开始）。
    pub fn begin_confirm(&mut self) {
        self.confirm_choice = 0;
        self.mode = Mode::Confirm;
    }

    fn open_confirm(&mut self) {
        self.begin_confirm();
    }

    pub fn confirm_move_choice(&mut self, delta: isize) {
        self.confirm_choice = ((self.confirm_choice as isize + delta).rem_euclid(2)) as usize;
    }

    pub fn confirm_enter(&mut self) {
        if self.confirm_choice == 0 {
            self.confirm_delete();
        } else {
            self.cancel_confirm();
        }
    }

    pub fn confirm_delete(&mut self) {
        if !self.pending_batch.is_empty() {
            let ids = std::mem::take(&mut self.pending_batch);
            let n = ids.len();
            // 删到正在使用的节点时先断开，避免 core 还在为已删除的节点转发
            if self
                .active_node
                .map(|a| ids.contains(&a))
                .unwrap_or(false)
            {
                self.disconnect();
            }
            for id in ids {
                let _ = self.store.delete_node(id);
                self.marked.remove(&id);
            }
            let _ = self.reload();
            self.mode = Mode::Normal;
            self.set_status(format!("已删除 {n} 个节点"));
            return;
        }
        if !self.pending_dedupe.is_empty() {
            let ids = std::mem::take(&mut self.pending_dedupe);
            let mut removed = 0usize;
            for id in ids {
                if self.store.delete_node(id).is_ok() {
                    removed += 1;
                }
            }
            let _ = self.reload();
            self.mode = Mode::Normal;
            self.set_status(format!("已删除 {removed} 个重复节点"));
            return;
        }
        if self.pending_quit {
            self.pending_quit = false;
            self.mode = Mode::Normal;
            self.should_quit = true;
            return;
        }
        let from_routing = self.pending_rule_delete.is_some();
        self.mode = if from_routing { Mode::Routing } else { Mode::Normal };
        if let Some(idx) = self.pending_rule_delete.take() {
            if idx < self.settings.routing.rules.len() {
                let name = self.settings.routing.rules.remove(idx).name;
                if self.routing_cursor >= self.settings.routing.rules.len() {
                    self.routing_cursor = self.settings.routing.rules.len().saturating_sub(1);
                }
                self.save_settings();
                self.set_status(format!("规则已删除: {name}"));
            }
            self.mode = Mode::Routing;
            return;
        }
        if let Some(filter) = self.pending_group_delete.take() {
            match filter {
                GroupFilter::Sub(id) => {
                    if let Err(e) = self.store.delete_subscription(id) {
                        self.set_error(format!("删除订阅失败: {e}"));
                        return;
                    }
                    if self.group_filter == GroupFilter::Sub(id) {
                        self.group_filter = GroupFilter::All;
                    }
                    let _ = self.reload();
                    self.set_status("订阅及其节点已删除");
                }
                GroupFilter::Manual(id) => {
                    if let Err(e) = self.store.delete_group(id) {
                        self.set_error(format!("删除分组失败: {e}"));
                        return;
                    }
                    if self.group_filter == GroupFilter::Manual(id) {
                        self.group_filter = GroupFilter::All;
                    }
                    let _ = self.reload();
                    self.set_status("分组已删除，节点保留在全部中");
                }
                GroupFilter::All => {}
            }
            return;
        }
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
        self.pending_quit = false;
        self.pending_dedupe.clear();
        self.pending_batch.clear();
        let from_routing = self.pending_rule_delete.is_some();
        self.pending_delete = None;
        self.pending_group_delete = None;
        self.pending_rule_delete = None;
        self.mode = if from_routing { Mode::Routing } else { Mode::Normal };
    }

    fn geo_last_update(&self) -> u64 {
        self.store
            .meta_get("geo_last_update")
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    }

    /// 当前分组是订阅时的流量摘要（用于节点面板标题）。
    pub fn current_sub_traffic_text(&self) -> Option<String> {
        let GroupFilter::Sub(id) = self.group_filter else {
            return None;
        };
        let sub = self.subscriptions.iter().find(|s| s.id == id)?;
        let mut parts: Vec<String> = Vec::new();
        match (sub.traffic_used, sub.traffic_total) {
            (Some(used), Some(total)) if total > 0 => {
                parts.push(format!("{}/{}", fmt_bytes_short(used), fmt_bytes_short(total)));
            }
            (Some(used), _) => parts.push(fmt_bytes_short(used)),
            _ => {}
        }
        if let Some(exp) = sub.expires_at {
            let days = (exp - chrono::Utc::now()).num_days();
            parts.push(if days < 0 {
                "已过期".to_string()
            } else {
                format!("{days}d")
            });
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// 上次 Geo/规则集更新时间（本地时区，显示用）。
    pub fn geo_last_update_text(&self) -> String {
        let ts = self.geo_last_update();
        if ts == 0 {
            return "从未更新".into();
        }
        chrono::DateTime::from_timestamp(ts as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "未知".into())
    }

    fn apply_geo_env(&mut self) {
        if !pt_app::geo::has_xray_geo(&self.geo_dir) {
            return;
        }
        if let Some(sup) = self.supervisor.as_mut() {
            sup.set_envs(vec![(
                "XRAY_LOCATION_ASSET".into(),
                self.geo_dir.to_string_lossy().to_string(),
            )]);
        }
    }

    pub fn maybe_update_geo(&mut self, force: bool) {
        if self.geo_inflight {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let due_interval = self.settings.geo_update_hours > 0
            && now.saturating_sub(self.geo_last_update())
                >= self.settings.geo_update_hours as u64 * 3600;
        let missing = !pt_app::geo::has_xray_geo(&self.geo_dir);
        if !force && !due_interval && !missing {
            self.apply_geo_env();
            return;
        }

        // 到期时也会进入更新；是否真的重下由资源层判断（上游发布没变就跳过）。
        // 只有手动“更新 Geo”才强制重下。
        let dir = self.geo_dir.clone();
        let ruleset_dir = PathBuf::from(&self.settings.ruleset_dir);
        let settings = self.settings.clone();
        // 与 v2rayN 一致：已连接时走本地代理下载，避免直连 GitHub 超时。
        let proxy = self
            .running
            .then(|| format!("http://127.0.0.1:{}", self.settings.mixed_port));
        let data_dir = self.data_dir.clone();
        let (tx, rx) = mpsc::channel();
        self.geo_rx = Some(rx);
        self.geo_inflight = true;
        self.set_status("正在更新 Geo 与规则集…");
        std::thread::spawn(move || {
            let report =
                pt_app::assets::update_all(&dir, &ruleset_dir, &settings, force, proxy.as_deref());
            if report.geo_ok {
                if let Ok(store) = Store::open(data_dir.join("proxytui.db")) {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let _ = store.meta_set("geo_last_update", &now.to_string());
                }
            }
            let result = if report.ok() {
                Ok(report.summary())
            } else {
                Err(report.summary())
            };
            let _ = tx.send(result);
        });
    }

    /// 已检测到更新就安装，否则重新检查。
    pub fn core_update_action(&mut self) {
        if self.core_busy {
            self.set_status("内核更新进行中…");
            return;
        }
        if self
            .core_status
            .iter()
            .any(|s| s.has_update() || s.path.is_none())
        {
            self.spawn_core_update();
        } else {
            self.spawn_core_check();
        }
    }

    pub fn spawn_core_check(&mut self) {
        if self.core_busy {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.core_rx = Some(rx);
        self.core_busy = true;
        self.set_status("正在检查内核更新…");
        std::thread::spawn(move || {
            let _ = tx.send(CoreEvent::Checked(pt_app::coreupdate::check_all()));
        });
    }

    fn spawn_core_update(&mut self) {
        if self.core_busy {
            return;
        }
        let proxy = self
            .running
            .then(|| format!("http://127.0.0.1:{}", self.settings.mixed_port));
        let (tx, rx) = mpsc::channel();
        self.core_rx = Some(rx);
        self.core_busy = true;
        self.set_status("正在下载内核更新…");
        std::thread::spawn(move || {
            let results = pt_app::coreupdate::update_outdated(proxy.as_deref())
                .into_iter()
                .map(|(kind, result)| (kind, result.map_err(|e| format!("{e:#}"))))
                .collect();
            let _ = tx.send(CoreEvent::Updated(results));
        });
    }

    fn chain_node(&self, id: Option<Uuid>) -> Option<Node> {
        id.and_then(|id| self.nodes.iter().find(|n| n.id == id && !n.info).cloned())
    }

    pub fn chain_prev(&self) -> Option<Node> {
        self.chain_node(self.settings.chain_prev)
    }

    pub fn chain_next(&self) -> Option<Node> {
        self.chain_node(self.settings.chain_next)
    }

    pub fn open_chain_pick(&mut self, target: usize) {
        self.chain_target = target;
        self.chain_cursor = 0;
        self.mode = Mode::ChainPick;
    }

    pub fn chain_candidates(&self) -> Vec<&Node> {
        self.nodes.iter().filter(|n| !n.info).collect()
    }

    pub fn chain_down(&mut self) {
        if self.chain_cursor + 1 < self.chain_candidates().len() {
            self.chain_cursor += 1;
        }
    }

    pub fn chain_up(&mut self) {
        self.chain_cursor = self.chain_cursor.saturating_sub(1);
    }

    pub fn chain_select(&mut self) {
        let candidates = self.chain_candidates();
        let Some(node) = candidates.get(self.chain_cursor).map(|n| (*n).clone()) else {
            return;
        };
        if self.chain_target == 0 {
            self.settings.chain_prev = Some(node.id);
        } else {
            self.settings.chain_next = Some(node.id);
        }
        self.save_settings();
        self.mode = Mode::Settings;
        self.set_status(format!(
            "{}节点: {}",
            if self.chain_target == 0 { "前置" } else { "落地" },
            node.name
        ));
    }

    pub fn chain_clear(&mut self) {
        if self.chain_target == 0 {
            self.settings.chain_prev = None;
        } else {
            self.settings.chain_next = None;
        }
        self.save_settings();
        self.mode = Mode::Settings;
        self.set_status("链式节点已清除");
    }

    pub fn open_settings(&mut self) {
        // 恢复上次停留的分类/条目
        if let Ok(Some(pos)) = self.store.meta_get("settings_pos") {
            if let Some((cat, cur)) = pos.split_once(':') {
                if let (Ok(cat), Ok(cur)) = (cat.parse::<usize>(), cur.parse::<usize>()) {
                    if cat < SettingsCategory::ALL.len() {
                        self.settings_category = cat;
                        self.settings_cursor = cur;
                    }
                }
            }
        }
        self.settings_category = self.settings_category.min(SettingsCategory::ALL.len() - 1);
        self.settings_cursor = self
            .settings_cursor
            .min(self.current_fields().len().saturating_sub(1));
        self.settings_category_focus = true;
        self.mode = Mode::Settings;
    }

    pub fn save_settings_pos(&self) {
        let _ = self.store.meta_set(
            "settings_pos",
            &format!("{}:{}", self.settings_category, self.settings_cursor),
        );
    }

    fn current_category(&self) -> SettingsCategory {
        *SettingsCategory::ALL
            .get(self.settings_category)
            .unwrap_or(&SettingsCategory::Basic)
    }

    pub fn current_fields(&self) -> &'static [SettingsField] {
        self.current_category().fields()
    }

    pub fn current_category_label(&self) -> String {
        self.current_category().label().to_string()
    }

    pub fn settings_down(&mut self) {
        if self.settings_category_focus {
            if self.settings_category + 1 < SettingsCategory::ALL.len() {
                self.settings_category += 1;
                self.settings_cursor = 0;
            }
        } else if self.settings_cursor + 1 < self.current_fields().len() {
            self.settings_cursor += 1;
        }
    }

    pub fn settings_up(&mut self) {
        if self.settings_category_focus {
            self.settings_category = self.settings_category.saturating_sub(1);
            self.settings_cursor = 0;
        } else {
            self.settings_cursor = self.settings_cursor.saturating_sub(1);
        }
    }

    /// 设置项的中文名（搜索与帮助用）。
    pub fn setting_label(field: SettingsField) -> &'static str {
        use SettingsField::*;
        match field {
            Core => "内核",
            Strategy => "连接策略",
            AutoConnect => "启动连接",
            SystemProxy => "系统代理",
            ChainPrev => "前置节点",
            ChainNext => "落地节点",
            MixedPort => "混合端口",
            ApiPort => "API 端口",
            AllowLan => "允许局域网",
            AuthUser => "认证用户",
            AuthPass => "认证密码",
            BindInterface => "绑定网卡",
            Udp => "UDP",
            LanPort => "局域网端口",
            Sniff => "流量探测",
            SniffTypes => "探测类型",
            RouteOnly => "仅限路由",
            LogLevel => "日志级别",
            Fragment => "分片",
            GeoHours => "Geo 更新",
            GeoUpdate => "更新 Geo",
            CoreUpdate => "核心更新",
            SubConvert => "订阅转换",
            EditConfig => "完整配置",
            Tun => "TUN",
            TunStack => "TUN 栈",
            TunMtu => "TUN MTU",
            TunAutoRoute => "TUN auto_route",
            TunStrictRoute => "TUN strict_route",
            TunAddrV4 => "TUN IPv4 地址",
            TunAddrV6 => "TUN IPv6 地址",
            UploadLimit => "上传限速",
            DownloadLimit => "下载限速",
            RouteMode => "路由模式",
            CnDirect => "绕过大陆",
            BlockAds => "广告拦截",
            Rules => "自定义规则",
            DomainStrategy => "域名解析",
            TestUrl => "测速 URL",
            Concurrency => "测速并发",
            DnsProfile => "DNS 方案",
            DnsEnabled => "DNS 启用",
            DnsDirect => "直连 DNS",
            DnsRemote => "远程 DNS",
            DnsBootstrap => "Bootstrap DNS",
            DnsBlockAaaa => "阻止 AAAA",
            DnsParallel => "并行查询",
            DnsServeStale => "乐观缓存",
            DnsFakeIp => "Fake-IP",
        }
    }

    /// 在设置里按名字搜索并跳到第一个匹配项。
    pub fn jump_to_setting(&mut self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return false;
        }
        for (ci, cat) in SettingsCategory::ALL.iter().enumerate() {
            for (fi, field) in cat.fields().iter().enumerate() {
                let label = Self::setting_label(*field);
                if label.to_lowercase().contains(&q) {
                    self.settings_category = ci;
                    self.settings_cursor = fi;
                    self.settings_category_focus = false;
                    self.mode = Mode::Settings;
                    self.set_status(format!("已跳到 {}/{}", cat.label(), label));
                    return true;
                }
            }
        }
        false
    }

    pub fn settings_top(&mut self) {
        if self.settings_category_focus {
            self.settings_category = 0;
        }
        self.settings_cursor = 0;
    }

    pub fn settings_bottom(&mut self) {
        if self.settings_category_focus {
            self.settings_category = SettingsCategory::ALL.len() - 1;
        }
        self.settings_cursor = self.current_fields().len().saturating_sub(1);
    }

    pub fn settings_enter(&mut self) {
        if self.settings_category_focus {
            self.settings_category_focus = false;
            self.settings_cursor = 0;
        } else {
            self.settings_activate();
        }
    }

    pub fn settings_toggle_focus(&mut self) {
        self.settings_category_focus = !self.settings_category_focus;
        if !self.settings_category_focus {
            self.settings_cursor = 0;
        }
    }

    fn settings_field(&self) -> SettingsField {
        self.current_fields()
            .get(self.settings_cursor)
            .copied()
            .unwrap_or(SettingsField::Core)
    }

    /// 备份数据库到数据目录（等价于 v2rayN 的“备份”菜单）。
    pub fn backup_now(&mut self) {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = self.data_dir.join(format!("backup-{stamp}.db"));
        match self.store.backup_to(&path) {
            Ok(()) => self.set_status(format!("已备份到 {}", path.display())),
            Err(e) => self.set_error(format!("备份失败: {e:#}")),
        }
    }

    /// 导出分享链接到数据目录（TUI 无 stdout，写文件后提示路径）。
    pub fn export_links(&mut self) {
        let links: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| !n.info)
            .filter_map(|n| n.raw_link.clone().filter(|s| !s.is_empty()))
            .collect();
        if links.is_empty() {
            self.set_error("没有可导出的分享链接");
            return;
        }
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = self.data_dir.join(format!("export-{stamp}.txt"));
        let body = links.join("\n") + "\n";
        match std::fs::write(&path, body) {
            Ok(()) => self.set_status(format!("已导出 {} 条链接到 {}", links.len(), path.display())),
            Err(e) => self.set_error(format!("导出失败: {e:#}")),
        }
    }

    /// UDP 测试：经当前连接的本地 SOCKS5 端口做 UDP ASSOCIATE + DNS 查询。
    pub fn udp_test_current(&mut self) {
        if !self.running {
            self.set_error("先连接节点再做 UDP 测试");
            return;
        }
        match pt_app::tester::udp_test(self.settings.mixed_port, Duration::from_secs(4)) {
            Ok(ms) => self.set_status(format!("UDP 可用: {ms} ms（经当前节点查 1.1.1.1:53）")),
            Err(e) => self.set_error(format!("UDP 不可用: {e:#}")),
        }
    }

    /// 通过 OSC52 把分享链接写进终端剪贴板（支持该转义的终端/SSH 客户端）。
    pub fn copy_share_link(&mut self) {
        use base64::Engine;
        use std::io::Write;
        let encoded = base64::engine::general_purpose::STANDARD.encode(self.share_link.as_bytes());
        let mut out = std::io::stdout();
        let _ = out.write_all(format!("\x1b]52;c;{encoded}\x07").as_bytes());
        let _ = out.flush();
        self.set_status("分享链接已复制（OSC52）");
    }

    /// 清理本次测速失败的节点（v2rayN 的“删除无效结果”）。
    pub fn cleanup_invalid(&mut self) {
        let ids: Vec<Uuid> = self
            .latency
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(id, _)| *id)
            .collect();
        if ids.is_empty() {
            self.set_status("没有测速失败的节点");
            return;
        }
        self.pending_batch = ids;
        self.pending_delete = None;
        self.open_confirm();
    }

    pub fn open_share(&mut self) {
        let Some(node) = self.selected_node() else {
            return;
        };
        let Some(link) = node.raw_link.clone().filter(|s| !s.is_empty()) else {
            self.set_error("这个节点没有原始分享链接");
            return;
        };
        self.share_link = link;
        self.mode = Mode::Share;
    }

    pub fn open_connections(&mut self) {
        if !matches!(self.settings.core, CoreKind::SingBox | CoreKind::Mihomo) {
            self.set_error("连接列表仅支持 sing-box / mihomo");
            return;
        }
        if !self.running {
            self.set_error("先连接一个节点");
            return;
        }
        self.refresh_connections();
        self.conn_cursor = 0;
        self.mode = Mode::Connections;
    }

    pub fn refresh_connections(&mut self) {
        self.connections =
            pt_app::traffic::connections(self.settings.api_port).unwrap_or_default();
        if self.conn_cursor >= self.connections.len() {
            self.conn_cursor = self.connections.len().saturating_sub(1);
        }
        self.last_conn_refresh = Instant::now();
    }

    pub fn connections_down(&mut self) {
        if self.conn_cursor + 1 < self.connections.len() {
            self.conn_cursor += 1;
        }
    }

    pub fn connections_up(&mut self) {
        self.conn_cursor = self.conn_cursor.saturating_sub(1);
    }

    pub fn close_selected_connection(&mut self) {
        let Some(c) = self.connections.get(self.conn_cursor).cloned() else {
            return;
        };
        if pt_app::traffic::close_connection(self.settings.api_port, &c.id) {
            self.set_status(format!("已关闭连接: {}", c.host));
            self.refresh_connections();
        } else {
            self.set_error("关闭连接失败");
        }
    }

    pub fn cycle_tun_stack(&mut self) {
        self.settings.tun.stack = match self.settings.tun.stack {
            pt_core::settings::TunStack::Mixed => pt_core::settings::TunStack::System,
            pt_core::settings::TunStack::System => pt_core::settings::TunStack::Gvisor,
            pt_core::settings::TunStack::Gvisor => pt_core::settings::TunStack::Mixed,
        };
        self.save_settings();
    }

    pub fn toggle_allow_lan(&mut self) {
        self.settings.allow_lan = !self.settings.allow_lan;
        self.save_settings();
    }

    pub fn toggle_udp(&mut self) {
        self.settings.udp = !self.settings.udp;
        self.save_settings();
    }

    pub fn cycle_log_level(&mut self) {
        self.settings.log_level = match self.settings.log_level.as_str() {
            "debug" => "info".into(),
            "info" => "warn".into(),
            "warn" => "error".into(),
            _ => "debug".into(),
        };
        self.save_settings();
    }

    /// Enter / Space：切换开关，或进入数值编辑。
    pub fn settings_activate(&mut self) {
        match self.settings_field() {
            SettingsField::Core => self.cycle_core(),
            SettingsField::Strategy => self.toggle_strategy(),
            SettingsField::AutoConnect => self.toggle_auto_connect(),
            SettingsField::Tun => self.toggle_tun(),
            SettingsField::TunStack => self.cycle_tun_stack(),
            SettingsField::TunMtu => self.begin_setting_input(SettingsField::TunMtu),
            SettingsField::TunAutoRoute => {
                self.settings.tun.auto_route = !self.settings.tun.auto_route;
                self.save_settings();
            }
            SettingsField::TunStrictRoute => {
                self.settings.tun.strict_route = !self.settings.tun.strict_route;
                self.save_settings();
            }
            SettingsField::TunAddrV4 => self.begin_setting_input(SettingsField::TunAddrV4),
            SettingsField::TunAddrV6 => self.begin_setting_input(SettingsField::TunAddrV6),
            SettingsField::UploadLimit => self.begin_setting_input(SettingsField::UploadLimit),
            SettingsField::DownloadLimit => self.begin_setting_input(SettingsField::DownloadLimit),
            SettingsField::SubConvert => self.begin_setting_input(SettingsField::SubConvert),
            SettingsField::AllowLan => self.toggle_allow_lan(),
            SettingsField::AuthUser => self.begin_setting_input(SettingsField::AuthUser),
            SettingsField::AuthPass => self.begin_setting_input(SettingsField::AuthPass),
            SettingsField::BindInterface => self.begin_setting_input(SettingsField::BindInterface),
            SettingsField::LogLevel => self.cycle_log_level(),
            SettingsField::Udp => self.toggle_udp(),
            SettingsField::LanPort => self.begin_setting_input(SettingsField::LanPort),
            SettingsField::Sniff => {
                self.settings.sniff = !self.settings.sniff;
                self.save_settings();
            }
            SettingsField::SniffTypes => self.begin_setting_input(SettingsField::SniffTypes),
            SettingsField::RouteOnly => {
                self.settings.route_only = !self.settings.route_only;
                self.save_settings();
            }
            SettingsField::Fragment => {
                self.settings.fragment = !self.settings.fragment;
                self.save_settings();
            }
            SettingsField::DnsProfile => self.open_dns_profile_pick(),
            SettingsField::DnsEnabled => {
                self.settings.dns.enabled = !self.settings.dns.enabled;
                self.save_settings();
            }
            SettingsField::DnsDirect => self.begin_setting_input(SettingsField::DnsDirect),
            SettingsField::DnsRemote => self.begin_setting_input(SettingsField::DnsRemote),
            SettingsField::DnsBootstrap => self.begin_setting_input(SettingsField::DnsBootstrap),
            SettingsField::DnsBlockAaaa => {
                self.settings.dns.block_aaaa = !self.settings.dns.block_aaaa;
                self.save_settings();
            }
            SettingsField::DnsParallel => {
                self.settings.dns.parallel_query = !self.settings.dns.parallel_query;
                self.save_settings();
            }
            SettingsField::DnsServeStale => {
                self.settings.dns.serve_stale = !self.settings.dns.serve_stale;
                self.save_settings();
            }
            SettingsField::DnsFakeIp => {
                self.settings.dns.fake_ip = !self.settings.dns.fake_ip;
                self.save_settings();
            }
            SettingsField::GeoHours => self.begin_setting_input(SettingsField::GeoHours),
            SettingsField::GeoUpdate => self.maybe_update_geo(true),
            SettingsField::CoreUpdate => self.core_update_action(),
            SettingsField::CnDirect => self.toggle_cn_direct(),
            SettingsField::RouteMode => self.cycle_route_mode(),
            SettingsField::BlockAds => self.toggle_block_ads(),
            SettingsField::DomainStrategy => self.cycle_domain_strategy(),
            SettingsField::Rules => self.open_routing(),
            SettingsField::MixedPort => self.begin_setting_input(SettingsField::MixedPort),
            SettingsField::ApiPort => self.begin_setting_input(SettingsField::ApiPort),
            SettingsField::TestUrl => self.begin_setting_input(SettingsField::TestUrl),
            SettingsField::Concurrency => self.begin_setting_input(SettingsField::Concurrency),
            SettingsField::SystemProxy => self.cycle_system_proxy(),
            SettingsField::ChainPrev => self.open_chain_pick(0),
            SettingsField::ChainNext => self.open_chain_pick(1),
            SettingsField::EditConfig => self.request_edit(),
        }
    }

    /// ←/→ 或 h/l：调整当前项。
    pub fn settings_adjust(&mut self, delta: i32) {
        match self.settings_field() {
            SettingsField::Core => self.cycle_core(),
            SettingsField::Strategy => self.toggle_strategy(),
            SettingsField::AutoConnect => self.toggle_auto_connect(),
            SettingsField::Tun => self.toggle_tun(),
            SettingsField::TunStack => self.cycle_tun_stack(),
            SettingsField::TunMtu => self.begin_setting_input(SettingsField::TunMtu),
            SettingsField::TunAutoRoute => {
                self.settings.tun.auto_route = !self.settings.tun.auto_route;
                self.save_settings();
            }
            SettingsField::TunStrictRoute => {
                self.settings.tun.strict_route = !self.settings.tun.strict_route;
                self.save_settings();
            }
            SettingsField::TunAddrV4 => self.begin_setting_input(SettingsField::TunAddrV4),
            SettingsField::TunAddrV6 => self.begin_setting_input(SettingsField::TunAddrV6),
            SettingsField::UploadLimit => self.begin_setting_input(SettingsField::UploadLimit),
            SettingsField::DownloadLimit => self.begin_setting_input(SettingsField::DownloadLimit),
            SettingsField::SubConvert => self.begin_setting_input(SettingsField::SubConvert),
            SettingsField::AllowLan => self.toggle_allow_lan(),
            SettingsField::AuthUser | SettingsField::AuthPass | SettingsField::BindInterface => {}
            SettingsField::LogLevel => self.cycle_log_level(),
            SettingsField::Udp => self.toggle_udp(),
            SettingsField::LanPort => self.begin_setting_input(SettingsField::LanPort),
            SettingsField::Sniff => {
                self.settings.sniff = !self.settings.sniff;
                self.save_settings();
            }
            SettingsField::SniffTypes => self.begin_setting_input(SettingsField::SniffTypes),
            SettingsField::RouteOnly => {
                self.settings.route_only = !self.settings.route_only;
                self.save_settings();
            }
            SettingsField::Fragment => {
                self.settings.fragment = !self.settings.fragment;
                self.save_settings();
            }
            SettingsField::DnsProfile => self.open_dns_profile_pick(),
            SettingsField::DnsEnabled => {
                self.settings.dns.enabled = !self.settings.dns.enabled;
                self.save_settings();
            }
            SettingsField::DnsDirect => self.begin_setting_input(SettingsField::DnsDirect),
            SettingsField::DnsRemote => self.begin_setting_input(SettingsField::DnsRemote),
            SettingsField::DnsBootstrap => self.begin_setting_input(SettingsField::DnsBootstrap),
            SettingsField::DnsBlockAaaa => {
                self.settings.dns.block_aaaa = !self.settings.dns.block_aaaa;
                self.save_settings();
            }
            SettingsField::DnsParallel => {
                self.settings.dns.parallel_query = !self.settings.dns.parallel_query;
                self.save_settings();
            }
            SettingsField::DnsServeStale => {
                self.settings.dns.serve_stale = !self.settings.dns.serve_stale;
                self.save_settings();
            }
            SettingsField::DnsFakeIp => {
                self.settings.dns.fake_ip = !self.settings.dns.fake_ip;
                self.save_settings();
            }
            SettingsField::GeoHours => self.begin_setting_input(SettingsField::GeoHours),
            SettingsField::GeoUpdate => self.maybe_update_geo(true),
            SettingsField::CoreUpdate => {}
            SettingsField::CnDirect => self.toggle_cn_direct(),
            SettingsField::RouteMode => self.cycle_route_mode(),
            SettingsField::BlockAds => self.toggle_block_ads(),
            SettingsField::DomainStrategy => self.cycle_domain_strategy(),
            SettingsField::Rules => {}
            SettingsField::MixedPort => {
                let v = self.settings.mixed_port as i32 + delta;
                self.settings.mixed_port = v.clamp(1, 65535) as u16;
                self.save_settings();
            }
            SettingsField::ApiPort => {
                let v = self.settings.api_port as i32 + delta;
                self.settings.api_port = v.clamp(1, 65535) as u16;
                self.save_settings();
            }
            SettingsField::Concurrency => {
                let v = self.settings.test_concurrency as i32 + delta;
                self.settings.test_concurrency = v.clamp(1, 32) as usize;
                self.save_settings();
            }
            SettingsField::SystemProxy => self.cycle_system_proxy(),
            SettingsField::ChainPrev | SettingsField::ChainNext => {}
            SettingsField::TestUrl | SettingsField::EditConfig => {}
        }
    }

    fn begin_setting_input(&mut self, field: SettingsField) {
        self.settings_field = Some(field);
        self.input = match field {
            SettingsField::MixedPort => self.settings.mixed_port.to_string(),
            SettingsField::ApiPort => self.settings.api_port.to_string(),
            SettingsField::TestUrl => self.settings.test_url.clone(),
            SettingsField::Concurrency => self.settings.test_concurrency.to_string(),
            SettingsField::TunMtu => self.settings.tun.mtu.to_string(),
            SettingsField::AuthUser => self.settings.auth_user.clone().unwrap_or_default(),
            SettingsField::AuthPass => self.settings.auth_pass.clone().unwrap_or_default(),
            SettingsField::BindInterface => {
                self.settings.bind_interface.clone().unwrap_or_default()
            }
            SettingsField::DnsDirect => self.settings.dns.direct.clone(),
            SettingsField::DnsRemote => self.settings.dns.remote.clone(),
            SettingsField::DnsBootstrap => self.settings.dns.bootstrap.clone(),
            SettingsField::TunAddrV4 => self.settings.tun.address_v4.clone(),
            SettingsField::TunAddrV6 => self.settings.tun.address_v6.clone(),
            SettingsField::UploadLimit => self.settings.up_kbps.to_string(),
            SettingsField::DownloadLimit => self.settings.down_kbps.to_string(),
            SettingsField::SubConvert => self.settings.sub_convert_url.clone(),
            SettingsField::GeoHours => self.settings.geo_update_hours.to_string(),
            SettingsField::LanPort => self
                .settings
                .lan_port
                .map(|p| p.to_string())
                .unwrap_or_default(),
            SettingsField::SniffTypes => self.settings.sniff_types.join(","),
            _ => String::new(),
        };
        self.input_kind = InputKind::SettingValue;
        self.input_replace = true;
        self.mode = Mode::Input;
    }

    pub fn apply_setting_input(&mut self, text: &str) {
        let Some(field) = self.settings_field.take() else {
            return;
        };
        let text = text.trim();
        match field {
            SettingsField::MixedPort => match text.parse::<u16>() {
                Ok(p) if p > 0 => {
                    self.settings.mixed_port = p;
                    self.save_settings();
                    self.set_status(format!("混合端口已设为 {p}"));
                }
                _ => self.set_error("端口必须是 1-65535 的数字"),
            },
            SettingsField::ApiPort => match text.parse::<u16>() {
                Ok(p) if p > 0 => {
                    self.settings.api_port = p;
                    self.save_settings();
                    self.set_status(format!("API 端口已设为 {p}"));
                }
                _ => self.set_error("端口必须是 1-65535 的数字"),
            },
            SettingsField::Concurrency => match text.parse::<usize>() {
                Ok(n) if (1..=32).contains(&n) => {
                    self.settings.test_concurrency = n;
                    self.save_settings();
                    self.set_status(format!("测速并发已设为 {n}"));
                }
                _ => self.set_error("并发必须是 1-32 的数字"),
            },
            SettingsField::TunMtu => match text.parse::<u16>() {
                Ok(v) if (1280..=9000).contains(&v) => {
                    self.settings.tun.mtu = v;
                    self.save_settings();
                    self.set_status(format!("TUN MTU 已设为 {v}"));
                }
                _ => self.set_error("MTU 必须是 1280-9000 的数字"),
            },
            SettingsField::AuthUser => {
                self.settings.auth_user = Some(text.to_string()).filter(|s| !s.is_empty());
                self.save_settings();
                self.set_status("认证用户已更新");
            }
            SettingsField::AuthPass => {
                self.settings.auth_pass = Some(text.to_string()).filter(|s| !s.is_empty());
                self.save_settings();
                self.set_status("认证密码已更新");
            }
            SettingsField::BindInterface => {
                self.settings.bind_interface =
                    Some(text.to_string()).filter(|s| !s.is_empty());
                self.save_settings();
                self.set_status("绑定网卡已更新");
            }
            SettingsField::DnsDirect => {
                if text.is_empty() {
                    self.set_error("直连 DNS 不能为空");
                } else {
                    self.settings.dns.direct = text.to_string();
                    self.save_settings();
                    self.set_status("直连 DNS 已更新");
                }
            }
            SettingsField::DnsRemote => {
                if text.is_empty() {
                    self.set_error("远程 DNS 不能为空");
                } else {
                    self.settings.dns.remote = text.to_string();
                    self.save_settings();
                    self.set_status("远程 DNS 已更新");
                }
            }
            SettingsField::DnsBootstrap => {
                self.settings.dns.bootstrap = text.to_string();
                self.save_settings();
                self.set_status("Bootstrap DNS 已更新");
            }
            SettingsField::LanPort => {
                if text.is_empty() {
                    self.settings.lan_port = None;
                    self.save_settings();
                    self.set_status("局域网端口已关闭");
                } else {
                    match text.parse::<u16>() {
                        Ok(p) if p == self.settings.mixed_port => {
                            self.set_error(format!("局域网端口不能和混合端口相同（{p}）"));
                        }
                        Ok(p) if p == self.settings.api_port => {
                            self.set_error(format!("局域网端口不能和 API 端口相同（{p}）"));
                        }
                        Ok(p) if p > 0 => {
                            self.settings.lan_port = Some(p);
                            self.save_settings();
                            self.set_status(format!("局域网端口已设为 {p}"));
                        }
                        _ => self.set_error("局域网端口必须是 1-65535"),
                    }
                }
            }
            SettingsField::TunAddrV4 => match text.parse::<std::net::Ipv4Addr>() {
                Ok(_) if text.contains('/') => {
                    self.settings.tun.address_v4 = text.to_string();
                    self.save_settings();
                    self.set_status("TUN IPv4 地址已更新");
                }
                _ => self.set_error("格式应为 172.19.0.1/30"),
            },
            SettingsField::TunAddrV6 => {
                if text.contains('/') {
                    self.settings.tun.address_v6 = text.to_string();
                    self.save_settings();
                    self.set_status("TUN IPv6 地址已更新");
                } else {
                    self.set_error("格式应为 fdfe:dcba:9876::1/126");
                }
            }
            SettingsField::UploadLimit | SettingsField::DownloadLimit => {
                match text.parse::<u32>() {
                    Ok(v) => {
                        if matches!(field, SettingsField::UploadLimit) {
                            self.settings.up_kbps = v;
                        } else {
                            self.settings.down_kbps = v;
                        }
                        self.save_settings();
                        self.set_status(format!("限速已设为 {v} KB/s（仅 mihomo 生效）"));
                    }
                    _ => self.set_error("限速必须是数字（KB/s，0=不限）"),
                }
            }
            SettingsField::SubConvert => {
                self.settings.sub_convert_url = text.to_string();
                self.save_settings();
                self.set_status(if text.is_empty() {
                    "已关闭订阅转换"
                } else {
                    "订阅转换地址已保存"
                });
            }
            SettingsField::SniffTypes => {
                let types: Vec<String> = text
                    .split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| ["http", "tls", "quic"].contains(&s.as_str()))
                    .collect();
                if types.is_empty() {
                    self.set_error("探测类型只支持 http/tls/quic");
                } else {
                    self.settings.sniff_types = types;
                    self.save_settings();
                    self.set_status("探测类型已更新");
                }
            }
            SettingsField::GeoHours => match text.trim().parse::<u32>() {
                Ok(h) => {
                    self.settings.geo_update_hours = h.min(24 * 30);
                    self.save_settings();
                    self.set_status(format!("Geo 自动更新间隔: {} 小时", self.settings.geo_update_hours));
                }
                Err(_) => self.set_error("Geo 更新间隔必须是小时数"),
            },
            SettingsField::TestUrl => {
                if text.is_empty() {
                    self.set_error("测速 URL 不能为空");
                } else {
                    self.settings.test_url = text.to_string();
                    self.save_settings();
                    self.set_status("测速 URL 已更新");
                }
            }
            _ => {}
        }
        // 校验失败：回到输入框并保留原文，避免让用户重打一遍。
        if self.status_error && self.mode == Mode::Settings {
            self.settings_field = Some(field);
            self.input = text.to_string();
            self.input_from_end = 0;
            self.input_kind = InputKind::SettingValue;
            self.mode = Mode::Input;
        }
    }

    pub fn cycle_route_mode(&mut self) {
        self.settings.mode = match self.settings.mode {
            pt_core::settings::RouteMode::Rule => pt_core::settings::RouteMode::Global,
            pt_core::settings::RouteMode::Global => pt_core::settings::RouteMode::Direct,
            pt_core::settings::RouteMode::Direct => pt_core::settings::RouteMode::Rule,
        };
        self.save_settings();
        self.set_status(format!(
            "路由模式: {}",
            match self.settings.mode {
                pt_core::settings::RouteMode::Rule => "规则",
                pt_core::settings::RouteMode::Global => "全局代理",
                pt_core::settings::RouteMode::Direct => "全部直连",
            }
        ));
    }

    pub fn cycle_system_proxy(&mut self) {
        self.settings.system_proxy_mode = match self.settings.system_proxy_mode {
            pt_core::settings::SystemProxyMode::Auto => pt_core::settings::SystemProxyMode::Clear,
            pt_core::settings::SystemProxyMode::Clear => pt_core::settings::SystemProxyMode::Off,
            pt_core::settings::SystemProxyMode::Off => pt_core::settings::SystemProxyMode::Auto,
        };
        self.save_settings();
        self.set_status(format!(
            "系统代理: {}",
            match self.settings.system_proxy_mode {
                pt_core::settings::SystemProxyMode::Auto => "自动设置",
                pt_core::settings::SystemProxyMode::Clear => "清除",
                pt_core::settings::SystemProxyMode::Off => "不改变",
            }
        ));
    }

    pub fn cycle_domain_strategy(&mut self) {
        self.settings.domain_strategy = match self.settings.domain_strategy {
            pt_core::settings::DomainStrategy::AsIs => pt_core::settings::DomainStrategy::IpIfNonMatch,
            pt_core::settings::DomainStrategy::IpIfNonMatch => pt_core::settings::DomainStrategy::IpOnDemand,
            pt_core::settings::DomainStrategy::IpOnDemand => pt_core::settings::DomainStrategy::AsIs,
        };
        self.save_settings();
        self.set_status(format!(
            "域名解析策略（Xray）: {}",
            self.settings.domain_strategy.xray()
        ));
    }

    pub fn toggle_block_ads(&mut self) {
        let enable = !self.settings.routing.block_ads;
        if enable {
            let dir = PathBuf::from(&self.settings.ruleset_dir);
            if let Err(e) = pt_app::ruleset::ensure_ads(&dir) {
                self.set_error(format!("广告规则集下载失败: {e}"));
                return;
            }
        }
        self.settings.routing.block_ads = enable;
        self.save_settings();
        self.set_status(format!(
            "广告拦截已{}",
            if enable { "开启" } else { "关闭" }
        ));
    }

    pub fn open_routing(&mut self) {
        if self.routing_cursor >= self.settings.routing.rules.len() {
            self.routing_cursor = self.settings.routing.rules.len().saturating_sub(1);
        }
        // 从设置页进入时 Esc 回设置页；从节点页 r 进入时回节点页。
        self.routing_return = Mode::Settings;
        self.mode = Mode::Routing;
    }

    pub fn routing_down(&mut self) {
        if self.routing_cursor + 1 < self.settings.routing.rules.len() {
            self.routing_cursor += 1;
        }
    }

    pub fn routing_up(&mut self) {
        self.routing_cursor = self.routing_cursor.saturating_sub(1);
    }

    pub fn routing_top(&mut self) {
        self.routing_cursor = 0;
    }

    pub fn routing_bottom(&mut self) {
        self.routing_cursor = self.settings.routing.rules.len().saturating_sub(1);
    }

    pub fn routing_toggle(&mut self) {
        if let Some(rule) = self.settings.routing.rules.get_mut(self.routing_cursor) {
            rule.enabled = !rule.enabled;
            let name = rule.name.clone();
            let enabled = rule.enabled;
            self.save_settings();
            self.set_status(format!(
                "{}: {}",
                name,
                if enabled { "已启用" } else { "已禁用" }
            ));
        }
    }

    /// 保证至少有一个路由方案，并把当前 routing 视为激活方案。
    fn ensure_routing_profiles(&mut self) {
        if self.settings.routing_profiles.is_empty() {
            self.settings.routing_profiles.push(pt_core::settings::RoutingProfile {
                name: "默认".into(),
                routing: self.settings.routing.clone(),
            });
            self.settings.active_routing = 0;
            self.store.save_settings(&self.settings).ok();
        } else {
            let idx = self
                .settings
                .active_routing
                .min(self.settings.routing_profiles.len() - 1);
            self.settings.active_routing = idx;
            self.settings.routing = self.settings.routing_profiles[idx].routing.clone();
        }
    }

    fn ensure_dns_profiles(&mut self) {
        if self.settings.dns_profiles.is_empty() {
            self.settings.dns_profiles.push(pt_core::settings::DnsProfile {
                name: "默认".into(),
                dns: self.settings.dns.clone(),
            });
            self.settings.active_dns = 0;
            self.store.save_settings(&self.settings).ok();
        } else {
            let idx = self
                .settings
                .active_dns
                .min(self.settings.dns_profiles.len() - 1);
            self.settings.active_dns = idx;
            self.settings.dns = self.settings.dns_profiles[idx].dns.clone();
        }
    }

    pub fn active_dns_name(&self) -> String {
        self.settings
            .dns_profiles
            .get(self.settings.active_dns)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "默认".into())
    }

    pub fn open_dns_profile_pick(&mut self) {
        self.dns_profile_cursor = self.settings.active_dns;
        self.mode = Mode::DnsProfilePick;
    }

    pub fn dns_profile_move(&mut self, delta: isize) {
        let len = self.settings.dns_profiles.len();
        if len == 0 {
            return;
        }
        let next = self.dns_profile_cursor as isize + delta;
        self.dns_profile_cursor = next.clamp(0, len as isize - 1) as usize;
    }

    pub fn dns_profile_cancel(&mut self) {
        self.mode = Mode::Settings;
    }

    pub fn dns_profile_apply(&mut self) {
        let idx = self.dns_profile_cursor;
        if idx >= self.settings.dns_profiles.len() {
            self.mode = Mode::Settings;
            return;
        }
        let active = self.settings.active_dns;
        if let Some(slot) = self.settings.dns_profiles.get_mut(active) {
            slot.dns = self.settings.dns.clone();
        }
        self.settings.active_dns = idx;
        self.settings.dns = self.settings.dns_profiles[idx].dns.clone();
        self.save_settings();
        self.mode = Mode::Settings;
        self.set_status(format!(
            "已切换到 DNS 方案: {}",
            self.settings.dns_profiles[idx].name
        ));
    }

    pub fn dns_profile_new(&mut self) {
        let active = self.settings.active_dns;
        if let Some(slot) = self.settings.dns_profiles.get_mut(active) {
            slot.dns = self.settings.dns.clone();
        }
        let default = format!("方案 {}", self.settings.dns_profiles.len() + 1);
        self.settings.dns_profiles.push(pt_core::settings::DnsProfile {
            name: default.clone(),
            dns: self.settings.dns.clone(),
        });
        self.settings.active_dns = self.settings.dns_profiles.len() - 1;
        self.save_settings();
        self.mode = Mode::Input;
        self.input_kind = InputKind::DnsProfileName;
        self.input = default;
        self.input_from_end = 0;
        self.input_replace = true;
    }

    pub fn apply_dns_profile_name(&mut self, text: &str) {
        let name = text.trim();
        if name.is_empty() {
            self.set_error("DNS 方案名不能为空");
            self.mode = Mode::Settings;
            return;
        }
        if let Some(slot) = self
            .settings
            .dns_profiles
            .get_mut(self.settings.active_dns)
        {
            slot.name = name.to_string();
        }
        self.save_settings();
        self.mode = Mode::Settings;
        self.set_status(format!("DNS 方案已重命名为: {name}"));
    }

    pub fn dns_profile_delete(&mut self) {
        if self.settings.dns_profiles.len() <= 1 {
            self.set_error("至少保留一个 DNS 方案");
            return;
        }
        let idx = self.settings.active_dns;
        let removed = self.settings.dns_profiles.remove(idx);
        let next = idx.min(self.settings.dns_profiles.len() - 1);
        self.settings.active_dns = next;
        self.settings.dns = self.settings.dns_profiles[next].dns.clone();
        self.dns_profile_cursor = next;
        self.save_settings();
        self.set_status(format!("已删除 DNS 方案: {}", removed.name));
    }

    pub fn active_routing_name(&self) -> String {
        self.settings
            .routing_profiles
            .get(self.settings.active_routing)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "默认".into())
    }

    pub fn open_profile_pick(&mut self) {
        self.profile_cursor = self.settings.active_routing;
        self.mode = Mode::ProfilePick;
    }

    pub fn profile_move(&mut self, delta: isize) {
        let len = self.settings.routing_profiles.len();
        if len == 0 {
            return;
        }
        let next = self.profile_cursor as isize + delta;
        self.profile_cursor = next.clamp(0, len as isize - 1) as usize;
    }

    pub fn profile_cancel(&mut self) {
        self.mode = Mode::Routing;
    }

    /// 切换方案：先把当前 routing 写回旧方案，再加载新方案。
    pub fn profile_apply(&mut self) {
        let idx = self.profile_cursor;
        if idx >= self.settings.routing_profiles.len() {
            self.mode = Mode::Routing;
            return;
        }
        let active = self.settings.active_routing;
        if let Some(slot) = self.settings.routing_profiles.get_mut(active) {
            slot.routing = self.settings.routing.clone();
        }
        self.settings.active_routing = idx;
        self.settings.routing = self.settings.routing_profiles[idx].routing.clone();
        self.save_settings();
        self.mode = Mode::Routing;
        self.set_status(format!(
            "已切换到路由方案: {}",
            self.settings.routing_profiles[idx].name
        ));
    }

    /// 新建方案（复制当前设置），随后跳出输入框改名。
    pub fn profile_new(&mut self) {
        let active = self.settings.active_routing;
        if let Some(slot) = self.settings.routing_profiles.get_mut(active) {
            slot.routing = self.settings.routing.clone();
        }
        let default = format!("方案 {}", self.settings.routing_profiles.len() + 1);
        self.settings.routing_profiles.push(pt_core::settings::RoutingProfile {
            name: default.clone(),
            routing: self.settings.routing.clone(),
        });
        self.settings.active_routing = self.settings.routing_profiles.len() - 1;
        self.save_settings();
        self.mode = Mode::Input;
        self.input_kind = InputKind::ProfileName;
        self.input = default;
        self.input_from_end = 0;
        self.input_replace = true;
    }

    pub fn apply_profile_name(&mut self, text: &str) {
        let name = text.trim();
        if name.is_empty() {
            self.set_error("方案名不能为空");
            self.mode = Mode::Routing;
            return;
        }
        if let Some(slot) = self
            .settings
            .routing_profiles
            .get_mut(self.settings.active_routing)
        {
            slot.name = name.to_string();
        }
        self.save_settings();
        self.mode = Mode::Routing;
        self.set_status(format!("路由方案已重命名为: {name}"));
    }

    /// 删除当前方案（至少保留一个）。
    pub fn profile_delete(&mut self) {
        if self.settings.routing_profiles.len() <= 1 {
            self.set_error("至少保留一个路由方案");
            return;
        }
        let idx = self.settings.active_routing;
        let removed = self.settings.routing_profiles.remove(idx);
        let next = idx.min(self.settings.routing_profiles.len() - 1);
        self.settings.active_routing = next;
        self.settings.routing = self.settings.routing_profiles[next].routing.clone();
        self.profile_cursor = next;
        self.save_settings();
        self.set_status(format!("已删除方案: {}", removed.name));
    }

    /// 节点页 r：直接进入路由规则页，不用再钻设置层级。
    pub fn open_routing_direct(&mut self) {
        self.routing_cursor = 0;
        self.routing_return = Mode::Normal;
        self.mode = Mode::Routing;
    }

    /// 打开内置预设列表（路由页 n）。
    pub fn open_preset_pick(&mut self) {
        self.preset_cursor = 0;
        self.mode = Mode::PresetPick;
    }

    pub fn preset_move(&mut self, delta: isize) {
        let len = pt_core::presets::PRESETS.len();
        if len == 0 {
            return;
        }
        let next = self.preset_cursor as isize + delta;
        self.preset_cursor = next.clamp(0, len as isize - 1) as usize;
    }

    pub fn preset_apply(&mut self) {
        let Some(preset) = pt_core::presets::PRESETS.get(self.preset_cursor) else {
            self.mode = Mode::Routing;
            return;
        };
        let rule = preset.to_rule();
        let name = rule.name.clone();
        if self
            .settings
            .routing
            .rules
            .iter()
            .any(|r| r.name == rule.name)
        {
            self.mode = Mode::Routing;
            self.set_error(format!("已有同名规则“{name}”，未重复添加"));
            return;
        }
        self.settings.routing.rules.push(rule);
        self.routing_cursor = self.settings.routing.rules.len() - 1;
        self.save_settings();
        self.mode = Mode::Routing;
        self.set_status(format!("已添加预设规则: {name}"));
    }

    pub fn preset_cancel(&mut self) {
        self.mode = Mode::Routing;
    }

    pub fn routing_new(&mut self) {
        let idx = self.settings.routing.rules.len();
        self.settings.routing.rules.push(pt_core::settings::RouteRule {
            name: format!("规则 {}", idx + 1),
            enabled: true,
            action: pt_core::settings::RouteAction::Direct,
            domains: vec![],
            ip_cidrs: vec![],
            ports: vec![],
            process: None,
        });
        self.routing_cursor = idx;
        self.save_settings();
        self.open_rule_edit(idx);
    }

    pub fn routing_edit(&mut self) {
        if self.routing_cursor < self.settings.routing.rules.len() {
            self.open_rule_edit(self.routing_cursor);
        }
    }

    pub fn routing_edit_json(&mut self) {
        if self.routing_cursor < self.settings.routing.rules.len() {
            self.pending_edit = Some(EditTarget::Rule(self.routing_cursor));
        }
    }

    pub fn open_rule_edit(&mut self, idx: usize) {
        self.rule_edit_idx = Some(idx);
        self.rule_edit_cursor = 0;
        self.mode = Mode::RuleEdit;
    }

    fn current_rule(&self) -> Option<pt_core::settings::RouteRule> {
        self.rule_edit_idx
            .and_then(|i| self.settings.routing.rules.get(i).cloned())
    }

    fn save_rule(&mut self, idx: usize, rule: pt_core::settings::RouteRule) {
        if let Some(slot) = self.settings.routing.rules.get_mut(idx) {
            *slot = rule;
            self.save_settings();
            self.set_status("规则已保存");
        }
    }

    pub fn rule_edit_down(&mut self) {
        if self.rule_edit_cursor + 1 < 7 {
            self.rule_edit_cursor += 1;
        }
    }

    pub fn rule_edit_up(&mut self) {
        self.rule_edit_cursor = self.rule_edit_cursor.saturating_sub(1);
    }

    pub fn rule_edit_top(&mut self) {
        self.rule_edit_cursor = 0;
    }

    pub fn rule_edit_bottom(&mut self) {
        self.rule_edit_cursor = 6;
    }

    pub fn rule_edit_adjust(&mut self, delta: i32) {
        let Some(idx) = self.rule_edit_idx else { return };
        let Some(mut rule) = self.current_rule() else { return };
        match self.rule_edit_cursor {
            1 => rule.enabled = !rule.enabled,
            2 => {
                rule.action = match (rule.action, delta > 0) {
                    (pt_core::settings::RouteAction::Direct, true) => pt_core::settings::RouteAction::Proxy,
                    (pt_core::settings::RouteAction::Proxy, true) => pt_core::settings::RouteAction::Block,
                    (pt_core::settings::RouteAction::Block, true) => pt_core::settings::RouteAction::Direct,
                    (pt_core::settings::RouteAction::Direct, false) => pt_core::settings::RouteAction::Block,
                    (pt_core::settings::RouteAction::Proxy, false) => pt_core::settings::RouteAction::Direct,
                    (pt_core::settings::RouteAction::Block, false) => pt_core::settings::RouteAction::Proxy,
                };
            }
            _ => return,
        }
        self.save_rule(idx, rule);
    }

    pub fn rule_edit_activate(&mut self) {
        let Some(rule) = self.current_rule() else { return };
        match self.rule_edit_cursor {
            0 => self.begin_rule_input(rule.name),
            1 | 2 => self.rule_edit_adjust(1),
            3 => self.begin_rule_input(rule.domains.join(",")),
            4 => self.begin_rule_input(rule.ip_cidrs.join(",")),
            5 => self.begin_rule_input(rule.ports.join(",")),
            6 => self.begin_rule_input(rule.process.unwrap_or_default()),
            _ => {}
        }
    }

    fn begin_rule_input(&mut self, value: String) {
        self.rule_field = self.rule_edit_cursor;
        self.input = value;
        self.input_kind = InputKind::RuleField;
        self.mode = Mode::Input;
    }

    pub fn apply_rule_input(&mut self, text: &str) {
        let Some(idx) = self.rule_edit_idx else { return };
        let Some(mut rule) = self.current_rule() else { return };
        let split = |s: &str| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        };
        match self.rule_field {
            0 => {
                if text.trim().is_empty() {
                    self.set_error("规则名称不能为空");
                    return;
                }
                rule.name = text.trim().to_string();
            }
            3 => rule.domains = split(text),
            4 => rule.ip_cidrs = split(text),
            5 => rule.ports = split(text),
            6 => {
                rule.process = Some(text.trim().to_string()).filter(|s| !s.is_empty());
            }
            _ => {}
        }
        self.save_rule(idx, rule);
    }

    pub fn close_rule_edit(&mut self) {
        self.rule_edit_idx = None;
        self.mode = Mode::Routing;
    }

    pub fn routing_delete(&mut self) {
        if self.routing_cursor < self.settings.routing.rules.len() {
            self.pending_rule_delete = Some(self.routing_cursor);
            self.open_confirm();
        }
    }

    pub fn routing_move(&mut self, delta: i32) {
        let len = self.settings.routing.rules.len();
        if len < 2 {
            return;
        }
        let target = self.routing_cursor as i32 + delta;
        if target < 0 || target >= len as i32 {
            return;
        }
        self.settings
            .routing
            .rules
            .swap(self.routing_cursor, target as usize);
        self.routing_cursor = target as usize;
        self.save_settings();
    }

    pub fn highlighted_filter(&self) -> GroupFilter {
        self.groups
            .get(self.group_cursor)
            .map(|g| g.filter)
            .unwrap_or(self.group_filter)
    }

    pub fn edit_highlighted_group(&mut self) {
        match self.highlighted_filter() {
            GroupFilter::Sub(_) => self.open_sub_edit(),
            GroupFilter::Manual(id) => {
                let memo = self
                    .manual_groups
                    .iter()
                    .find(|g| g.id == id)
                    .map(|g| g.memo.clone())
                    .unwrap_or_default();
                self.group_op = Some(GroupOp::Memo);
                self.input_kind = InputKind::GroupName;
                self.input = memo;
                self.mode = Mode::Input;
            }
            GroupFilter::All => self.set_error("“全部”分组没有备注"),
        }
    }

    pub fn open_sub_edit(&mut self) {
        let GroupFilter::Sub(id) = self.highlighted_filter() else {
            self.set_error("请选中一个订阅分组");
            return;
        };
        self.sub_edit_id = Some(id);
        self.sub_edit_cursor = 0;
        self.mode = Mode::SubEdit;
    }

    pub fn current_sub(&self) -> Option<Subscription> {
        self.sub_edit_id
            .and_then(|id| self.subscriptions.iter().find(|s| s.id == id).cloned())
    }

    fn save_sub(&mut self, sub: Subscription) {
        match self.store.upsert_subscription(&sub) {
            Ok(_) => {
                if let Some(slot) = self.subscriptions.iter_mut().find(|s| s.id == sub.id) {
                    *slot = sub;
                }
                self.rebuild_groups();
                self.set_status("订阅设置已保存");
            }
            Err(e) => self.set_error(format!("保存订阅失败: {e}")),
        }
    }

    pub fn sub_edit_down(&mut self) {
        if self.sub_edit_cursor + 1 < 11 {
            self.sub_edit_cursor += 1;
        }
    }

    pub fn sub_edit_up(&mut self) {
        self.sub_edit_cursor = self.sub_edit_cursor.saturating_sub(1);
    }

    pub fn sub_edit_top(&mut self) {
        self.sub_edit_cursor = 0;
    }

    pub fn sub_edit_bottom(&mut self) {
        self.sub_edit_cursor = 10;
    }

    pub fn sub_edit_adjust(&mut self, delta: i32) {
        let Some(mut sub) = self.current_sub() else { return };
        match self.sub_edit_cursor {
            3 => sub.enabled = !sub.enabled,
            4 => {
                let v = sub.auto_update_hours as i32 + delta;
                sub.auto_update_hours = v.clamp(0, 24 * 30) as u32;
            }
            8 => {
                sub.core = match sub.core {
                    None => Some(CoreKind::SingBox),
                    Some(CoreKind::SingBox) => Some(CoreKind::Xray),
                    Some(CoreKind::Xray) => Some(CoreKind::Mihomo),
                    Some(CoreKind::Mihomo) => None,
                };
            }
            9 => {
                sub.sort = match sub.sort {
                    NodeSort::Name => NodeSort::Latency,
                    NodeSort::Latency => NodeSort::Name,
                };
            }
            _ => return,
        }
        self.save_sub(sub);
    }

    pub fn sub_edit_activate(&mut self) {
        let Some(sub) = self.current_sub() else { return };
        match self.sub_edit_cursor {
            0 => self.begin_sub_input(&sub.name),
            1 => self.begin_sub_input(&sub.url),
            2 => self.begin_sub_input(&sub.more_urls.join("\n")),
            3 | 4 | 8 | 9 => self.sub_edit_adjust(1),
            5 => self.begin_sub_input(sub.user_agent.as_deref().unwrap_or("")),
            6 => self.begin_sub_input(&serde_json::to_string(&sub.headers).unwrap_or_default()),
            7 => self.begin_sub_input(&sub.filter),
            10 => self.begin_sub_input(&sub.memo),
            _ => {}
        }
    }

    fn begin_sub_input(&mut self, value: &str) {
        self.sub_field = self.sub_edit_cursor;
        self.input = value.to_string();
        self.input_kind = InputKind::SubField;
        self.mode = Mode::Input;
    }

    pub fn apply_sub_input(&mut self, text: &str) {
        let Some(mut sub) = self.current_sub() else { return };
        match self.sub_field {
            0 => {
                if text.trim().is_empty() {
                    self.set_error("订阅名称不能为空");
                    return;
                }
                sub.name = text.trim().to_string();
            }
            1 => {
                if !text.starts_with("http://") && !text.starts_with("https://") {
                    self.set_error("订阅地址必须是 http(s)");
                    return;
                }
                sub.url = text.trim().to_string();
            }
            2 => {
                let urls: Vec<String> = text
                    .split([',', '\n'])
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if urls.iter().any(|u| !u.starts_with("http://") && !u.starts_with("https://")) {
                    self.set_error("额外地址必须是 http(s) URL");
                    return;
                }
                sub.more_urls = urls;
            }
            4 => match text.trim().parse::<u32>() {
                Ok(h) => sub.auto_update_hours = h.min(24 * 30),
                Err(_) => {
                    self.set_error("更新间隔必须是小时数");
                    return;
                }
            },
            5 => {
                sub.user_agent = if text.trim().is_empty() {
                    None
                } else {
                    Some(text.trim().to_string())
                }
            }
            6 => match serde_json::from_str::<std::collections::BTreeMap<String, String>>(text) {
                Ok(h) => sub.headers = h,
                Err(e) => {
                    self.set_error(format!("请求头 JSON 无效: {e}"));
                    return;
                }
            },
            7 => {
                if !text.trim().is_empty() && regex::Regex::new(text).is_err() {
                    self.set_error("别名过滤正则无效");
                    return;
                }
                sub.filter = text.trim().to_string();
            }
            10 => sub.memo = text.to_string(),
            _ => {}
        }
        self.save_sub(sub);
    }

    pub fn close_sub_edit(&mut self) {
        let edited = self.sub_edit_id;
        self.mode = Mode::Normal;
        self.focus = Focus::Groups;
        self.sub_edit_id = None;
        if let Some(id) = edited {
            self.group_filter = GroupFilter::Sub(id);
        }
        let _ = self.reload();
        self.sync_group_cursor();
    }

    pub fn apply_rule_edit(&mut self, idx: usize, text: &str) {
        let mut rule: pt_core::settings::RouteRule = match serde_json::from_str(text) {
            Ok(r) => r,
            Err(e) => {
                self.set_error(format!("规则 JSON 解析失败: {e}"));
                return;
            }
        };
        if rule.name.trim().is_empty() {
            rule.name = format!("规则 {}", idx + 1);
        }
        if let Some(slot) = self.settings.routing.rules.get_mut(idx) {
            *slot = rule.clone();
            self.save_settings();
            if rule.domains.is_empty()
                && rule.ip_cidrs.is_empty()
                && rule.ports.is_empty()
                && rule.process.as_deref().unwrap_or("").is_empty()
            {
                self.set_status(format!("{} 已保存，但没有条件，不会生效", rule.name));
            } else {
                self.set_status(format!("规则已保存: {}", rule.name));
            }
        }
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

    pub fn restart_core(&mut self) {
        let id = self
            .active_node
            .or_else(|| self.selected_node().map(|n| n.id));
        let Some(node) = id.and_then(|id| self.nodes.iter().find(|n| n.id == id).cloned()) else {
            self.set_error("没有可重启的节点");
            return;
        };
        match self.connect(&node) {
            Ok(_) => self.set_status(format!("core 已重启: {}", node.name)),
            Err(e) => {
                self.running = false;
                self.active_node = None;
                self.set_error(format!("重启失败: {e}"));
            }
        }
    }

    pub fn toggle_auto_connect(&mut self) {
        self.settings.auto_connect = !self.settings.auto_connect;
        self.save_settings();
        self.set_status(format!(
            "启动自动连接已{}",
            if self.settings.auto_connect { "开启" } else { "关闭" }
        ));
    }

    pub fn toggle_sort(&mut self) {
        self.sort_mode = self.sort_mode.next();
        let id = self.selected_node().map(|n| n.id);
        self.rebuild_visible();
        self.select_node_by_id(id);
        self.set_status(format!(
            "排序: {}",
            self.sort_mode.label()
        ));
    }

    pub fn toggle_strategy(&mut self) {
        self.settings.connect_strategy = match self.settings.connect_strategy {
            ConnectStrategy::Manual => ConnectStrategy::Fastest,
            ConnectStrategy::Fastest => ConnectStrategy::Manual,
        };
        self.save_settings();
        self.set_status(format!(
            "连接策略: {}",
            match self.settings.connect_strategy {
                ConnectStrategy::Manual => "手动选择",
                ConnectStrategy::Fastest => "自动最快",
            }
        ));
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

    pub fn cancel_tests(&mut self) {
        if !self.testing {
            return;
        }
        self.test_cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.test_rx = None;
        self.testing = false;
        self.pending_fastest = false;
        self.set_status("测速已取消");
    }

    pub fn speed_test_selected(&mut self) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if node.info {
            self.set_error("订阅信息条目不能测速");
            return;
        }
        let settings = self.test_settings();
        let core = self.core_for_node(&node);
        let (tx, rx) = mpsc::channel();
        self.speed_rx = Some(rx);
        self.set_status(format!("下载测速: {}…", node.name));
        std::thread::spawn(move || {
            let result = pt_app::tester::speed_test(&node, &settings, core)
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send((node.id, result));
        });
    }

    /// 单个节点真实测速（后台执行，不阻塞界面）。
    /// 单节点 tcping：不启内核，直接连 server:port。
    pub fn tcping_selected(&mut self) {
        let marked = self.marked_nodes();
        if !marked.is_empty() {
            self.start_tcping(marked);
            return;
        }
        let Some(node) = self.selected_node().cloned() else {
            self.set_error("没有选中节点");
            return;
        };
        if node.info {
            self.set_error("这是订阅信息条目，不能测速");
            return;
        }
        self.start_tcping(vec![node]);
    }

    /// 当前分组 tcping：后台并行探测，不启内核，UI 不冻结。
    pub fn tcping_all(&mut self) {
        let marked = self.marked_nodes();
        if !marked.is_empty() {
            self.start_tcping(marked);
            return;
        }
        let targets: Vec<Node> = self
            .visible
            .iter()
            .filter_map(|i| self.nodes.get(*i))
            .filter(|n| !n.info)
            .cloned()
            .collect();
        if targets.is_empty() {
            self.set_error("没有可测速的节点");
            return;
        }
        self.start_tcping(targets);
    }

    fn start_tcping(&mut self, targets: Vec<Node>) {
        if self.tcping_rx.is_some() {
            self.set_status("tcping 进行中…");
            return;
        }
        let total = targets.len();
        let (tx, rx) = mpsc::channel();
        self.tcping_rx = Some(rx);
        self.tcping_total = total;
        self.tcping_ok = 0;
        self.tcping_done = 0;
        self.tcping_single = if total == 1 {
            Some((targets[0].name.clone(), None))
        } else {
            None
        };
        self.tcping_started = Instant::now();
        self.set_status(format!("tcping 中… 0/{total}"));
        std::thread::spawn(move || {
            let timeout = Duration::from_millis(1000);
            let threads = 32usize;
            let deadline = Instant::now() + Duration::from_secs(20);
            for chunk in targets.chunks(threads.max(1)) {
                if Instant::now() > deadline {
                    break;
                }
                std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(chunk.len());
                    for n in chunk {
                        handles.push(scope.spawn(move || (n.id, pt_app::tester::tcping(n, timeout))));
                    }
                    for h in handles {
                        if let Ok(r) = h.join() {
                            let _ = tx.send(r);
                        }
                    }
                });
            }
        });
    }

    /// 按指纹去重（同协议/地址/端口/凭据视为同一节点），保留先出现的一条。
    pub fn dedupe_action(&mut self) {
        let mut seen: HashSet<String> = HashSet::new();
        let mut dup: Vec<Uuid> = Vec::new();
        for n in &self.nodes {
            if n.info {
                continue;
            }
            if !seen.insert(n.fingerprint()) {
                dup.push(n.id);
            }
        }
        if dup.is_empty() {
            self.set_status("没有重复节点");
            return;
        }
        self.pending_dedupe = dup;
        self.pending_quit = false;
        self.pending_delete = None;
        self.pending_group_delete = None;
        self.pending_rule_delete = None;
        self.open_confirm();
    }

    pub fn test_selected(&mut self) {
        let marked = self.marked_nodes();
        if !marked.is_empty() {
            self.start_tests(marked);
            return;
        }
        // 光标落在订阅信息条目上时，自动跳到最近的真实节点
        self.ensure_selectable();
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        if node.info {
            self.set_error("当前分组没有可测速的真实节点");
            return;
        }
        self.start_tests(vec![node]);
    }

    /// 对当前分组的所有节点做真实测速。
    pub fn test_all(&mut self) {
        let marked = self.marked_nodes();
        if !marked.is_empty() {
            self.start_tests(marked);
            return;
        }
        let nodes: Vec<Node> = self
            .visible
            .iter()
            .filter_map(|i| self.nodes.get(*i))
            .filter(|n| !n.info)
            .cloned()
            .collect();
        self.start_tests(nodes);
    }

    /// 测速/下载测速用的配置：只保留出站与入站，去掉分流规则和 rule-set 依赖。
    fn test_settings(&self) -> Settings {
        let mut s = self.settings.clone();
        s.routing.cn_direct = false;
        s.routing.block_ads = false;
        s.routing.rules.clear();
        s.ruleset_dir.clear();
        s.dns.fake_ip = false;
        s
    }

    fn start_tests(&mut self, nodes: Vec<Node>) {
        let nodes: Vec<Node> = nodes.into_iter().filter(|n| !n.info).collect();
        if nodes.is_empty() {
            self.set_error("没有可测速的节点");
            return;
        }
        let total = nodes.len();
        let concurrency = self.settings.test_concurrency.clamp(1, 16).min(total);
        // 测速只需要代理出站：清掉分流规则，避免为规则集在按键线程里同步下载。
        let settings = self.test_settings();
        let default_core = self.settings.core;
        let sub_cores: HashMap<Uuid, CoreKind> = self
            .subscriptions
            .iter()
            .filter_map(|s| s.core.map(|c| (s.id, c)))
            .collect();
        let (tx, rx) = mpsc::channel();
        self.test_rx = Some(rx);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.test_cancel = cancel.clone();
        self.testing = true;
        self.test_done = 0;
        self.test_total = total;
        self.test_ok = 0;

        let queue = Arc::new(Mutex::new(nodes.into_iter()));
        for _ in 0..concurrency {
            let queue = queue.clone();
            let tx = tx.clone();
            let settings = settings.clone();
            let sub_cores = sub_cores.clone();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                loop {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let next = queue.lock().ok().and_then(|mut q| q.next());
                    let Some(node) = next else { break };
                    let core = match &node.source {
                        pt_core::NodeSource::Subscription { sub_id, .. } => {
                            sub_cores.get(sub_id).copied().unwrap_or(default_core)
                        }
                        _ => default_core,
                    };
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
        if let Some(id) = self.pending_auto_connect.take() {
            if !self.running {
                if let Some(node) = self.nodes.iter().find(|n| n.id == id).cloned() {
                    self.set_status("正在恢复上次节点…");
                    if let Err(e) = self.connect(&node) {
                        self.set_error(format!("恢复上次节点失败: {e}"));
                    }
                }
            }
        }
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
                let sub_latency = matches!(
                    self.group_filter,
                    GroupFilter::Sub(id)
                        if self.subscriptions.iter().any(|s| s.id == id && s.sort == NodeSort::Latency)
                );
                if self.sort_mode != SortMode::Name || sub_latency {
                    let id = self.selected_node().map(|n| n.id);
                    self.rebuild_visible();
                    self.select_node_by_id(id);
                }
                if self.pending_fastest {
                    self.pending_fastest = false;
                    self.activate_selected();
                }
            } else {
                self.set_status(format!("测速中 {}/{}", self.test_done, self.test_total));
            }
        }

        let speed_events: Vec<(Uuid, std::result::Result<f64, String>)> = match &self.speed_rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        if !speed_events.is_empty() {
            self.speed_rx = None;
            for (id, result) in speed_events {
                match result {
                    Ok(mbps) => {
                        self.speed.insert(id, mbps);
                        self.set_status(format!("下载速度: {mbps:.2} MB/s"));
                    }
                    Err(e) => self.set_error(format!("下载测速失败: {e}")),
                }
            }
        }

        if self.mode == Mode::Connections
            && self.last_conn_refresh.elapsed() >= Duration::from_secs(1)
        {
            self.refresh_connections();
        }

        if let Some(rx) = self.geo_rx.take() {
            match rx.try_recv() {
                Ok(Ok(msg)) => {
                    self.geo_inflight = false;
                    self.apply_geo_env();
                    // srs/geo 在 core 启动时读入内存，更新后不重启等于没生效。
                    let restarted = self.running;
                    if restarted {
                        self.restart_core();
                    }
                    if !self.status_error {
                        self.set_status(if restarted {
                            format!("{msg}（已重启 core 生效）")
                        } else {
                            msg
                        });
                    }
                }
                Ok(Err(e)) => {
                    self.geo_inflight = false;
                    self.set_error(e);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.geo_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.geo_inflight = false;
                }
            }
        }
        if let Some(rx) = self.core_rx.take() {
            match rx.try_recv() {
                Ok(CoreEvent::Checked(status)) => {
                    self.core_busy = false;
                    let outdated: Vec<String> = status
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
                    let first_error = status
                        .iter()
                        .find(|s| s.error.is_some() && s.path.is_some())
                        .and_then(|s| s.error.clone());
                    self.core_status = status;
                    if !outdated.is_empty() {
                        self.set_status(format!(
                            "内核有更新: {}（设置→高级 Enter 更新）",
                            outdated.join("、")
                        ));
                    } else if let Some(err) = first_error {
                        self.set_error(format!("内核检查失败: {err}"));
                    } else {
                        self.set_status("内核均为最新");
                    }
                }
                Ok(CoreEvent::Updated(results)) => {
                    self.core_busy = false;
                    let ok: Vec<String> = results
                        .iter()
                        .filter_map(|(_, r)| r.as_ref().ok().cloned())
                        .collect();
                    let fail: Vec<String> = results
                        .iter()
                        .filter_map(|(k, r)| {
                            r.as_ref().err().map(|e| format!("{}: {e}", k.binary()))
                        })
                        .collect();
                    if fail.is_empty() {
                        let was_running = self.running;
                        // init_supervisor 会替换 Supervisor，旧对象的 Drop 会停掉正在跑的 core，
                        // 所以这里必须显式重启，否则 UI 显示已连接但实际没有监听。
                        self.init_supervisor();
                        if was_running {
                            self.running = false;
                            self.restart_core();
                        }
                        if !self.status_error {
                            self.set_status(format!(
                                "内核已更新: {}{}",
                                ok.join("; "),
                                if was_running { "（已重启 core）" } else { "" }
                            ));
                        }
                    } else {
                        self.set_error(format!("内核更新失败: {}", fail.join("; ")));
                    }
                    self.spawn_core_check();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.core_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.core_busy = false;
                }
            }
        }
        if self.last_geo_check.elapsed() >= Duration::from_secs(60) {
            self.last_geo_check = Instant::now();
            if self.settings.geo_update_hours > 0 {
                self.maybe_update_geo(false);
            }
        }

        while let Ok(ev) = self.auto_rx.try_recv() {
            self.auto_inflight.remove(&ev.sub_id);
            match ev.result {
                Ok(stats) => {
                    let _ = self.reload();
                    self.set_status(format!(
                        "订阅更新完成: +{} ~{} 保留{} -{}",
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

        // core 存活看护：子进程退出/接管进程消失时立刻把状态改回“已停止”，
        // 否则界面会一直显示“运行中/已连接”，用户以为还在走代理。
        if self.running && self.last_core_check.elapsed() >= Duration::from_secs(2) {
            self.last_core_check = Instant::now();
            let alive = self
                .supervisor
                .as_mut()
                .map(|s| s.is_alive())
                .unwrap_or(false);
            if !alive {
                self.running = false;
                self.active_node = None;
                self.traffic = None;
                let _ = self.proxy.clear();
                self.set_error("core 已退出，代理已断开（按 R 重启）");
            }
        }

        if let Some(rx) = self.tcping_rx.take() {
            let mut done = false;
            loop {
                match rx.try_recv() {
                    Ok((id, ms)) => {
                        self.tcping_done += 1;
                        if ms.is_some() {
                            self.tcping_ok += 1;
                        }
                        if let Some((_, slot)) = self.tcping_single.as_mut() {
                            *slot = ms;
                        }
                        self.latency.insert(id, ms);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = true;
                        break;
                    }
                }
            }
            let elapsed = self.tcping_started.elapsed();
            if done || elapsed > Duration::from_secs(22) {
                let total = self.tcping_total;
                let ok = self.tcping_ok;
                if done {
                    match self.tcping_single.take() {
                        Some((name, Some(ms))) => {
                            self.set_status(format!("tcping {name}: {ms} ms"))
                        }
                        Some((name, None)) => {
                            self.set_error(format!("tcping {name}: 端口不可达"))
                        }
                        None => self.set_status(format!("tcping 完成: {ok}/{total} 可达")),
                    }
                } else {
                    self.set_error(format!("tcping 超时（{ok}/{total}），可能有节点 DNS 无响应"));
                }
                self.tcping_rx = None;
            } else {
                self.set_status(format!(
                    "tcping 中… {}/{}（{} 可达）",
                    self.tcping_done, self.tcping_total, self.tcping_ok
                ));
                self.tcping_rx = Some(rx);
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
            if let Some(t) = self.traffic {
                if let (Some(node), Some((_, up, down))) =
                    (self.active_node, self.last_traffic_sample)
                {
                    let du = t.upload.saturating_sub(up);
                    let dd = t.download.saturating_sub(down);
                    let gained = self.node_traffic.entry(node).or_insert((0, 0));
                    gained.0 += du;
                    gained.1 += dd;
                    let sub_id = self.nodes.iter().find(|n| n.id == node).and_then(|n| {
                        if let pt_core::NodeSource::Subscription { sub_id, .. } = &n.source {
                            Some(*sub_id)
                        } else {
                            None
                        }
                    });
                    if let Some(sid) = sub_id {
                        let sub = self.sub_traffic.entry(sid).or_insert((0, 0));
                        sub.0 += du;
                        sub.1 += dd;
                    }
                    if du > 0 || dd > 0 {
                        let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
                        let _ = self.store.add_traffic(&day, node, sub_id, du, dd);
                        let hn = self.history_node.entry(node).or_insert((0, 0));
                        hn.0 += du;
                        hn.1 += dd;
                        let td = self.today_node.entry(node).or_insert((0, 0));
                        td.0 += du;
                        td.1 += dd;
                        if let Some(sid) = sub_id {
                            let hs = self.history_sub.entry(sid).or_insert((0, 0));
                            hs.0 += du;
                            hs.1 += dd;
                        }
                    }
                }
                if let Some((at, up, down)) = self.last_traffic_sample {
                    let dt = at.elapsed().as_secs_f64().max(0.1);
                    self.traffic_rate = (
                        (t.upload.saturating_sub(up)) as f64 / dt,
                        (t.download.saturating_sub(down)) as f64 / dt,
                    );
                }
                self.last_traffic_sample = Some((Instant::now(), t.upload, t.download));
            } else {
                self.traffic_rate = (0.0, 0.0);
                self.last_traffic_sample = None;
            }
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
            let convert = if self.settings.sub_convert_url.trim().is_empty() {
                None
            } else {
                Some(self.settings.sub_convert_url.clone())
            };
            std::thread::spawn(move || {
                let result = update_subscription_worker(
                    &data_dir,
                    &sub,
                    timeout,
                    convert.clone(),
                );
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
            EditTarget::Rule(idx) => {
                let rule = self
                    .settings
                    .routing
                    .rules
                    .get(idx)
                    .context("规则不存在")?;
                (
                    dir.join(format!("rule-{idx}.json")),
                    serde_json::to_string_pretty(rule)?,
                )
            }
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
            EditTarget::Rule(idx) => self.apply_rule_edit(idx, &text),
        }
    }
}

/// 简短容量显示（状态栏/分组行用）：1.2G / 512M
pub fn fmt_bytes_short(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "K", "M", "G"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n}B")
    } else if v >= 10.0 {
        format!("{v:.0}{}", UNITS[i])
    } else {
        format!("{v:.1}{}", UNITS[i])
    }
}

/// 从 preferred 附近找一个可绑定的端口，跳过 avoid 里的端口（API/LAN 不能撞车）。
pub fn pick_free_port(preferred: u16, avoid: &[u16]) -> Option<u16> {
    let usable = |p: u16| {
        !avoid.contains(&p)
            && std::net::TcpListener::bind(("127.0.0.1", p)).is_ok()
    };
    (preferred.saturating_add(1)..=preferred.saturating_add(50))
        .find(|p| usable(*p))
        .or_else(|| (20000..25000u16).find(|p| usable(*p)))
}

#[cfg(test)]
mod port_tests {
    use super::pick_free_port;

    #[test]
    fn skips_avoided_ports() {
        let a = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy = a.local_addr().unwrap().port();
        let p = pick_free_port(busy.saturating_sub(1), &[busy]).unwrap();
        assert_ne!(p, busy);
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
    convert_url: Option<String>,
) -> std::result::Result<pt_app::MergeStats, String> {
    let mut store =
        Store::open(data_dir.join("proxytui.db")).map_err(|e| format!("打开数据库失败: {e}"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let fetcher = Fetcher::new(timeout)
        .map_err(|e| e.to_string())?
        .with_converter(convert_url.clone());
    let parsed = rt
        .block_on(fetcher.fetch_for_subscription(sub))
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
