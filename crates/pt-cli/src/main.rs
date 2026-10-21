use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use pt_app::{CoreSpec, Fetcher, Store};
use pt_core::settings::CoreKind;
use pt_core::Node;
use pt_core::sub::parse_subscription;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "proxytui", version, about = "轻量 TUI 代理客户端")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// 启动 TUI（默认）
    Run,
    /// 导入订阅 URL、分享链接或本地文件
    Import {
        /// URL、单条链接或文件路径
        source: String,
        /// 订阅显示名称
        #[arg(long)]
        name: Option<String>,
    },
    /// 列出已保存的节点
    List,
    /// 更新订阅（全部或指定 URL）
    Update {
        /// 只更新这个 URL 对应的订阅
        url: Option<String>,
    },
    /// 真实代理测速（临时 core 实例）
    Test {
        /// 节点名称或 ID 前缀
        node: String,
        /// 指定 core: sing-box | xray | mihomo
        #[arg(long)]
        core: Option<String>,
    },
    /// 下载测速（MB/s）
    Speed {
        node: String,
        #[arg(long)]
        core: Option<String>,
    },
    /// 备份数据库
    Backup { path: String },
    /// 从备份恢复数据库（需重启 TUI）
    Restore { path: String },
    /// 导出节点分享链接
    Export {
        /// 以 base64 输出（v2rayN 的订阅内容格式）
        #[arg(long)]
        base64: bool,
    },
    /// 更新 Xray geo 文件和 sing-box 规则集
    GeoUpdate {
        /// 仅在上游有更新时下载（不强制重下）
        #[arg(long)]
        if_needed: bool,
    },
    /// 检查内核（sing-box / Xray / mihomo）上游是否有新版本
    CoreCheck,
    /// 下载并替换内核到上游最新版（默认只更新有更新的）
    CoreUpdate {
        /// 只更新指定内核: sing-box | xray | mihomo，默认全部
        #[arg(long)]
        core: Option<String>,
        /// 强制重新下载安装，即使本地已是最新
        #[arg(long)]
        force: bool,
    },
    /// 无 TUI 常驻运行（systemd 用）
    Daemon,
    /// 打印 systemd user service 模板
    Service,
    /// 从 v2rayN 数据库导入节点和订阅（best-effort）
    ImportV2rayn {
        /// v2rayN 的 guiNDB.db 路径
        path: String,
    },
    /// 自检（目前支持 proxy）
    Selftest {
        /// proxy
        what: String,
    },

    /// 输出当前选中节点的 core 配置（调试用）
    Render {
        /// sing-box | xray | mihomo
        #[arg(long, default_value = "sing-box")]
        core: String,
        /// 节点名称或 ID 前缀，默认第一个
        #[arg(long)]
        node: Option<String>,
        /// 前置节点（名称或 ID 前缀）
        #[arg(long)]
        prev: Option<String>,
        /// 落地节点（名称或 ID 前缀）
        #[arg(long)]
        next: Option<String>,
    },
    /// 用 $EDITOR 编辑节点（JSON）
    Edit {
        /// 节点名称或 ID 前缀
        node: String,
    },
    /// 环境自检
    Doctor,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd.unwrap_or(Cmd::Run) {
        Cmd::Run => pt_tui::run(),
        Cmd::Import { source, name } => import(&source, name.as_deref()),
        Cmd::List => list(),
        Cmd::Update { url } => update(url.as_deref()),
        Cmd::Test { node, core } => test(&node, core.as_deref()),
        Cmd::Speed { node, core } => speed(&node, core.as_deref()),
        Cmd::Backup { path } => backup(&path),
        Cmd::Restore { path } => restore(&path),
        Cmd::Export { base64 } => export(base64),
        Cmd::GeoUpdate { if_needed } => geo_update(if_needed),
        Cmd::CoreCheck => core_check(),
        Cmd::CoreUpdate { core, force } => core_update(core.as_deref(), force),
        Cmd::Daemon => daemon(),
        Cmd::Service => service(),
        Cmd::ImportV2rayn { path } => import_v2rayn(&path),
        Cmd::Selftest { what } => selftest(&what),
        Cmd::Render { core, node, prev, next } => render(&core, node.as_deref(), prev.as_deref(), next.as_deref()),
        Cmd::Edit { node } => edit(&node),
        Cmd::Doctor => doctor(),
    }
}

fn data_dir() -> PathBuf {
    std::env::var_os("PROXYTUI_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|d| d.join("proxytui")))
        .unwrap_or_else(|| PathBuf::from("./proxytui-data"))
}

/// 与 TUI 一致的缓存目录规则：设了 PROXYTUI_DATA_DIR 就跟着数据目录走，
/// 否则用 XDG cache。这样测试/多实例能完全隔离。
fn cache_dir() -> PathBuf {
    if std::env::var_os("PROXYTUI_DATA_DIR").is_some() {
        data_dir().join("cache")
    } else {
        dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("proxytui")
    }
}

fn open_store() -> Result<Store> {
    Store::open(data_dir().join("proxytui.db"))
}

fn settings_with_rulesets(store: &Store) -> Result<pt_core::settings::Settings> {
    let mut settings = store.settings()?;
    let dir = cache_dir().join("rulesets");
    settings.ruleset_dir = dir.to_string_lossy().to_string();
    if settings.routing.cn_direct {
        let _ = pt_app::ruleset::ensure_cn(&dir);
    }
    Ok(settings)
}

fn import(source: &str, name: Option<&str>) -> Result<()> {
    let mut store = open_store()?;

    if source.starts_with("http://") || source.starts_with("https://") {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let convert = store
            .settings()
            .ok()
            .map(|s| s.sub_convert_url)
            .filter(|s| !s.trim().is_empty());
        let fetcher = Fetcher::new(Duration::from_secs(20))?.with_converter(convert);
        let (text, traffic) = rt.block_on(fetcher.fetch_with_traffic(
            source,
            None,
            &std::collections::BTreeMap::new(),
        ))?;
        let mut parsed = parse_subscription(&text).context("解析订阅内容失败")?;
        parsed.traffic = traffic;
        let display = name
            .map(str::to_string)
            .unwrap_or_else(|| source.to_string());
        let mut sub = pt_core::Subscription::new(display, source);
        pt_app::fetch::merge_subscription(&mut sub, &parsed);
        store.upsert_subscription(&sub)?;
        let stats = store.apply_subscription(&sub, parsed.nodes)?;
        println!(
            "订阅导入完成: +{} ~{} 保留{} -{}",
            stats.added, stats.updated, stats.preserved, stats.removed
        );
        return Ok(());
    }

    let text = if let Ok(content) = std::fs::read_to_string(source) {
        content
    } else {
        source.to_string()
    };

    let parsed = parse_subscription(&text).or_else(|_| {
        let report = pt_core::link::parse_links(&text);
        if report.nodes.is_empty() {
            bail!("无法解析输入内容");
        }
        Ok(pt_core::sub::ParsedSubscription {
            nodes: report.nodes,
            ..Default::default()
        })
    })?;

    for node in &parsed.nodes {
        store.upsert_node(node)?;
    }
    println!("已导入 {} 个节点", parsed.nodes.len());
    for w in parsed.warnings.iter().take(5) {
        eprintln!("警告: {w}");
    }
    Ok(())
}

fn list() -> Result<()> {
    let store = open_store()?;
    let nodes = store.nodes()?;
    if nodes.is_empty() {
        println!("没有节点");
        return Ok(());
    }
    for n in nodes {
        println!(
            "{:<28} {:<10} {}:{}{}",
            truncate(&n.name, 28),
            n.protocol.scheme(),
            n.server,
            n.port,
            if n.info { "  [info]" } else { "" }
        );
    }
    Ok(())
}

fn update(url: Option<&str>) -> Result<()> {
    let mut store = open_store()?;
    let settings = store.settings()?;
    let subs: Vec<_> = store
        .subscriptions()?
        .into_iter()
        .filter(|s| url.map(|u| s.url == u).unwrap_or(true))
        .collect();
    if subs.is_empty() {
        bail!("没有匹配的订阅");
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let fetcher = Fetcher::new(std::time::Duration::from_secs(
        settings.fetch_timeout_secs,
    ))?
    .with_converter(Some(settings.sub_convert_url.clone()));
    for sub in subs {
        let parsed = rt.block_on(fetcher.fetch_for_subscription(&sub))?;
        let mut updated = sub.clone();
        updated.node_count = parsed.nodes.len();
        updated.last_updated = Some(chrono::Utc::now());
        updated.last_error = None;
        store.upsert_subscription(&updated)?;
        for w in parsed.warnings.iter().take(3) {
            println!("  ! {w}");
        }
        let stats = store.apply_subscription(&updated, parsed.nodes)?;
        println!(
            "{}: +{} ~{} 保留{} -{}",
            updated.name, stats.added, stats.updated, stats.preserved, stats.removed
        );
    }
    Ok(())
}

fn ensure_custom_geosites(settings: &pt_core::settings::Settings) -> Result<()> {
    let dir = std::path::PathBuf::from(&settings.ruleset_dir);
    for rule in &settings.routing.rules {
        if !rule.enabled {
            continue;
        }
        for d in &rule.domains {
            let d = d.trim().to_ascii_lowercase();
            if let Some(name) = d.strip_prefix("geosite:") {
                if name != "cn" {
                    pt_app::ruleset::ensure_geosite(&dir, name)?;
                }
            }
        }
    }
    Ok(())
}

fn test(target: &str, core: Option<&str>) -> Result<()> {
    let store = open_store()?;
    let mut settings = settings_with_rulesets(&store)?;
    ensure_custom_geosites(&settings)?;
    if let Some(c) = core {
        settings.core = match c {
            "xray" => pt_core::settings::CoreKind::Xray,
            "mihomo" => pt_core::settings::CoreKind::Mihomo,
            _ => pt_core::settings::CoreKind::SingBox,
        };
    }
    let nodes = store.nodes()?;
    let node = nodes
        .iter()
        .find(|n| n.name == target || n.id.to_string().starts_with(target))
        .with_context(|| format!("找不到节点: {target}"))?
        .clone();
    println!(
        "测试 {} ({}) via {} ...",
        node.name,
        node.authority(),
        settings.core.binary()
    );
    match pt_app::tester::real_test(&node, &settings, settings.core) {
        Ok(ms) => println!("OK {ms} ms"),
        Err(e) => println!("FAIL {e:#}"),
    }
    Ok(())
}

fn speed(target: &str, core: Option<&str>) -> Result<()> {
    let store = open_store()?;
    let mut settings = settings_with_rulesets(&store)?;
    ensure_custom_geosites(&settings)?;
    if let Some(c) = core {
        settings.core = match c {
            "xray" => pt_core::settings::CoreKind::Xray,
            "mihomo" => pt_core::settings::CoreKind::Mihomo,
            _ => pt_core::settings::CoreKind::SingBox,
        };
    }
    let nodes = store.nodes()?;
    let node = nodes
        .iter()
        .find(|n| n.name == target || n.id.to_string().starts_with(target))
        .with_context(|| format!("找不到节点: {target}"))?
        .clone();
    println!("测速 {} via {} ...", node.name, settings.core.binary());
    match pt_app::tester::speed_test(&node, &settings, settings.core) {
        Ok(mbps) => println!("{mbps:.2} MB/s"),
        Err(e) => println!("FAIL {e:#}"),
    }
    Ok(())
}

fn backup(path: &str) -> Result<()> {
    let store = open_store()?;
    let p = std::path::PathBuf::from(path);
    store.backup_to(&p)?;
    println!("已备份到 {}", p.display());
    Ok(())
}

fn restore(path: &str) -> Result<()> {
    let src = std::path::PathBuf::from(path);
    if !src.exists() {
        bail!("备份文件不存在: {}", src.display());
    }
    let db = data_dir().join("proxytui.db");
    std::fs::create_dir_all(data_dir())?;
    std::fs::copy(&src, &db)?;
    let _ = std::fs::remove_file(data_dir().join("proxytui.db-wal"));
    let _ = std::fs::remove_file(data_dir().join("proxytui.db-shm"));
    println!("已恢复数据库，请重启 TUI");
    Ok(())
}

fn export(base64: bool) -> Result<()> {
    let store = open_store()?;
    let nodes = store.nodes()?;
    let mut missing = 0;
    let mut links: Vec<String> = Vec::new();
    for n in nodes {
        if n.info {
            continue;
        }
        if let Some(link) = n.raw_link.as_deref().filter(|s| !s.is_empty()) {
            links.push(link.to_string());
        } else {
            missing += 1;
        }
    }
    if base64 {
        use base64::Engine;
        let joined = links.join("\n");
        println!(
            "{}",
            base64::engine::general_purpose::STANDARD.encode(joined.as_bytes())
        );
    } else {
        for link in &links {
            println!("{link}");
        }
    }
    eprintln!("没有原始分享链接的节点: {missing}");
    Ok(())
}

fn daemon() -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let store = open_store()?;
    let settings = settings_with_rulesets(&store)?;
    let last = store
        .meta_get("last_node")?
        .and_then(|s| uuid::Uuid::parse_str(s.trim()).ok())
        .context("没有上次连接的节点，请先在 TUI 里连接一次")?;
    let nodes = store.nodes()?;
    let node = nodes
        .iter()
        .find(|n| n.id == last)
        .context("上次的节点已不存在")?;

    let config = match settings.core {
        pt_core::settings::CoreKind::SingBox => {
            pt_core::config::singbox_config(node, &settings)?
        }
        pt_core::settings::CoreKind::Xray => pt_core::config::xray_config(node, &settings)?,
        pt_core::settings::CoreKind::Mihomo => {
            pt_core::config::mihomo_config(node, &settings)?
        }
    };
    let run_dir = cache_dir().join("run");
    // 已有实例在跑时不能直接清理（会误杀它的 core）；只有 pid 已死才清理残留。
    if let Some(pid) = pt_app::Supervisor::adopt_pid(&run_dir, settings.core.binary()) {
        anyhow::bail!("已有 core 在运行 (pid {pid})：先退出另一个 TUI/daemon 实例");
    }
    pt_app::Supervisor::cleanup_stale(&run_dir);
    let spec = pt_app::CoreSpec::detect(settings.core)?;
    let mut sup = pt_app::Supervisor::new(spec, &run_dir);
    if settings.core == pt_core::settings::CoreKind::Xray {
        let g = pt_app::geo::geo_dir(&settings.ruleset_dir);
        if pt_app::geo::has_xray_geo(&g) {
            sup.set_envs(vec![("XRAY_LOCATION_ASSET".into(), g.to_string_lossy().to_string())]);
        }
    }
    sup.write_and_check(&config)?;
    sup.start()?;
    if !sup.wait_ready(settings.mixed_port, std::time::Duration::from_secs(8)) {
        anyhow::bail!("core 启动后端口未就绪");
    }
    println!(
        "proxytui daemon: {} on 127.0.0.1:{}",
        node.name, settings.mixed_port
    );

    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    let _ = ctrlc::set_handler(move || {
        r.store(false, Ordering::Relaxed);
    });
    while running.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !sup.is_running() {
            eprintln!("core exited, restarting...");
            std::thread::sleep(std::time::Duration::from_secs(2));
            if let Err(e) = sup.start() {
                eprintln!("restart failed: {e:#}");
            }
        }
    }
    sup.stop().ok();
    Ok(())
}

fn gs_get(key: &str) -> Result<String> {
    let (schema, name) = match key {
        "mode" | "ignore-hosts" => ("org.gnome.system.proxy", key),
        "http host" => ("org.gnome.system.proxy.http", "host"),
        "http port" => ("org.gnome.system.proxy.http", "port"),
        "https host" => ("org.gnome.system.proxy.https", "host"),
        "https port" => ("org.gnome.system.proxy.https", "port"),
        "socks host" => ("org.gnome.system.proxy.socks", "host"),
        "socks port" => ("org.gnome.system.proxy.socks", "port"),
        other => anyhow::bail!("unknown gsettings key: {other}"),
    };
    let out = std::process::Command::new("gsettings")
        .args(["get", schema, name])
        .output()?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn selftest(what: &str) -> Result<()> {
    match what {
        "proxy" => {
            if !pt_app::SystemProxy::available() {
                println!("UNAVAILABLE: gsettings / org.gnome.system.proxy not usable");
                return Ok(());
            }
            let cache = cache_dir();
            let proxy = pt_app::SystemProxy::new(cache);
            let before = gs_get("mode")?;
            println!("before mode: {before}");
            proxy.enable(
                "127.0.0.1",
                7890,
                &["localhost".to_string(), "127.0.0.1".to_string()],
            )?;
            let mode = gs_get("mode")?;
            let host = gs_get("http host")?;
            let port = gs_get("http port")?;
            let ignore = gs_get("ignore-hosts")?;
            println!("enabled: mode={mode} host={host} port={port} ignore={ignore}");
            proxy.disable()?;
            let after = gs_get("mode")?;
            println!("after mode: {after}");
            if !mode.contains("manual") || !host.contains("127.0.0.1") || port != "7890" {
                anyhow::bail!("proxy self-test failed");
            }
            if after != before {
                anyhow::bail!("proxy restore failed: {before} -> {after}");
            }
            println!("PROXY SELFTEST PASS");
        }
        other => anyhow::bail!("unknown selftest: {other}"),
    }
    Ok(())
}

fn service() -> Result<()> {
    let bin = std::env::current_exe()?;
    println!(
        "[Unit]\nDescription=proxytui\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\nExecStart={} daemon\nRestart=on-failure\nRestartSec=3\nEnvironment=RUST_LOG=info\n\n[Install]\nWantedBy=default.target",
        bin.display()
    );
    Ok(())
}

fn import_v2rayn(path: &str) -> Result<()> {
    use rusqlite::Connection;
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .with_context(|| format!("打开 v2rayN 数据库失败: {path}"))?;
    let mut store = open_store()?;

    let cols = |table: &str| -> Vec<String> {
        let mut stmt = match conn.prepare(&format!("PRAGMA table_info({table})")) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        stmt.query_map([], |r| r.get::<_, String>(1))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    };
    let get = |row: &std::collections::HashMap<String, String>, keys: &[&str]| -> String {
        for k in keys {
            if let Some(v) = row.get(*k) {
                if !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
        }
        String::new()
    };

    let mut nodes_added = 0usize;
    let profile_cols = cols("ProfileItem");
    if !profile_cols.is_empty() {
        let mut stmt = conn.prepare("SELECT * FROM ProfileItem")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let mut map = std::collections::HashMap::new();
            for (i, name) in profile_cols.iter().enumerate() {
                let v: rusqlite::types::Value = r.get(i).unwrap_or(rusqlite::types::Value::Null);
                let s = match v {
                    rusqlite::types::Value::Text(t) => t,
                    rusqlite::types::Value::Integer(n) => n.to_string(),
                    rusqlite::types::Value::Real(f) => f.to_string(),
                    _ => String::new(),
                };
                map.insert(name.clone(), s);
            }
            let ctype: i64 = get(&map, &["configType"]).parse().unwrap_or(0);
            let server = get(&map, &["address"]);
            let port: u16 = get(&map, &["port"]).parse().unwrap_or(0);
            if server.is_empty() || port == 0 {
                continue;
            }
            let name = {
                let n = get(&map, &["remarks"]);
                if n.is_empty() { format!("{server}:{port}") } else { n }
            };
            let protocol = match ctype {
                1 => pt_core::Protocol::Vmess,
                3 => pt_core::Protocol::Shadowsocks,
                4 => pt_core::Protocol::Socks,
                5 => pt_core::Protocol::Vless,
                6 => pt_core::Protocol::Trojan,
                7 => pt_core::Protocol::Hysteria2,
                8 => pt_core::Protocol::Tuic,
                10 => pt_core::Protocol::Http,
                11 => pt_core::Protocol::AnyTls,
                _ => continue,
            };
            let mut node = pt_core::Node::new(name, protocol, server, port);
            let id = get(&map, &["id"]);
            match protocol {
                pt_core::Protocol::Vmess | pt_core::Protocol::Vless => {
                    node.uuid = (!id.is_empty()).then_some(id.clone());
                }
                pt_core::Protocol::Shadowsocks => {
                    node.cipher = Some(get(&map, &["security"])).filter(|s| !s.is_empty());
                    node.password = Some(id.clone()).filter(|s| !s.is_empty());
                }
                pt_core::Protocol::Trojan
                | pt_core::Protocol::Hysteria2
                | pt_core::Protocol::Tuic
                | pt_core::Protocol::AnyTls => {
                    let pw = get(&map, &["password"]);
                    node.password = Some(if pw.is_empty() { id.clone() } else { pw })
                        .filter(|s| !s.is_empty());
                    if protocol == pt_core::Protocol::Tuic {
                        node.uuid = (!id.is_empty()).then_some(id.clone());
                    }
                }
                pt_core::Protocol::Socks | pt_core::Protocol::Http => {
                    let u = get(&map, &["username"]);
                    let p = get(&map, &["password"]);
                    node.username = (!u.is_empty()).then_some(u);
                    node.password = (!p.is_empty()).then_some(p);
                }
                _ => {}
            }
            let net = get(&map, &["network"]);
            node.transport.kind = pt_core::TransportKind::from_str_loose(&net);
            let host = get(&map, &["requestHost", "host"]);
            let path = get(&map, &["path"]);
            node.transport.host = (!host.is_empty()).then_some(host);
            node.transport.path = (!path.is_empty()).then_some(path);
            let sec = get(&map, &["streamSecurity"]);
            node.tls.enabled = sec.eq_ignore_ascii_case("tls") || sec.eq_ignore_ascii_case("reality");
            let sni = get(&map, &["sni"]);
            node.tls.sni = (!sni.is_empty()).then_some(sni);
            let alpn = get(&map, &["alpn"]);
            node.tls.alpn = alpn.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            node.tls.fingerprint = Some(get(&map, &["fingerprint"])).filter(|s| !s.is_empty());
            let fp = get(&map, &["publicKey"]);
            if !fp.is_empty() {
                node.tls.reality = Some(pt_core::Reality {
                    public_key: fp,
                    short_id: Some(get(&map, &["shortId"])).filter(|s| !s.is_empty()),
                    spider_x: None,
                });
            }
            node.flow = Some(get(&map, &["flow"])).filter(|s| !s.is_empty());
            node.alter_id = get(&map, &["alterId"]).parse().ok();
            if store.upsert_node(&node).is_ok() {
                nodes_added += 1;
            }
        }
    }

    let mut subs_added = 0usize;
    let sub_cols = cols("SubItem");
    if !sub_cols.is_empty() {
        let mut stmt = conn.prepare("SELECT * FROM SubItem")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let mut map = std::collections::HashMap::new();
            for (i, name) in sub_cols.iter().enumerate() {
                let v: rusqlite::types::Value = r.get(i).unwrap_or(rusqlite::types::Value::Null);
                let s = match v {
                    rusqlite::types::Value::Text(t) => t,
                    rusqlite::types::Value::Integer(n) => n.to_string(),
                    rusqlite::types::Value::Real(f) => f.to_string(),
                    _ => String::new(),
                };
                map.insert(name.clone(), s);
            }
            let url = get(&map, &["url"]);
            if url.is_empty() {
                continue;
            }
            let name = {
                let n = get(&map, &["remarks"]);
                if n.is_empty() { url.clone() } else { n }
            };
            let mut sub = pt_core::Subscription::new(name, url);
            sub.auto_update_hours = get(&map, &["autoUpdateInterval"]).parse().unwrap_or(24);
            sub.user_agent = Some(get(&map, &["userAgent"])).filter(|s| !s.is_empty());
            sub.filter = get(&map, &["filter"]);
            sub.memo = get(&map, &["memo"]);
            if store.upsert_subscription(&sub).is_ok() {
                subs_added += 1;
            }
        }
    }

    println!("v2rayN 导入: {nodes_added} 个节点, {subs_added} 个订阅");
    println!("订阅不会自动拉取，请在 TUI 里按 u 更新");
    Ok(())
}

fn geo_update(if_needed: bool) -> Result<()> {
    let store = open_store()?;
    let settings = settings_with_rulesets(&store)?;
    let dir = pt_app::geo::geo_dir(&settings.ruleset_dir);
    let ruleset = std::path::PathBuf::from(&settings.ruleset_dir);
    println!("更新 Geo 与规则集 → {} / {} ...", dir.display(), ruleset.display());
    let report = pt_app::assets::update_all(&dir, &ruleset, &settings, !if_needed, None);
    println!("{}", report.summary());
    if !report.ok() {
        bail!("部分数据更新失败");
    }
    Ok(())
}

fn core_kind(name: &str) -> Result<CoreKind> {
    match name {
        "sing-box" | "singbox" => Ok(CoreKind::SingBox),
        "xray" => Ok(CoreKind::Xray),
        "mihomo" => Ok(CoreKind::Mihomo),
        other => bail!("未知内核: {other}（支持 sing-box | xray | mihomo）"),
    }
}

fn core_check() -> Result<()> {
    let mut any = false;
    for kind in CoreKind::all() {
        let status = pt_app::coreupdate::check(*kind);
        let name = kind.binary();
        let line = match (&status.current, &status.latest, status.error.as_deref()) {
            (Some(cur), Some(latest), None) if status.newer => {
                any = true;
                format!("[update] {name:<10} {cur} -> {latest}")
            }
            (Some(cur), Some(_), None) => format!("[ok]     {name:<10} {cur} 已是最新"),
            (Some(cur), None, Some(err)) => format!("[warn]   {name:<10} {cur} 检查失败: {err}"),
            (None, _, Some(err)) => format!("[miss]   {name:<10} {err}"),
            _ => format!("[warn]   {name:<10} 未知状态"),
        };
        println!("{line}");
    }
    if !any {
        println!("没有可用更新");
    }
    Ok(())
}

fn core_update(only: Option<&str>, force: bool) -> Result<()> {
    let kinds: Vec<CoreKind> = match only {
        Some(name) => vec![core_kind(name)?],
        None => CoreKind::all().to_vec(),
    };
    for kind in kinds {
        match pt_app::coreupdate::update(kind, force) {
            Ok(msg) => println!("[ok]   {msg}"),
            Err(e) => println!("[fail] {}: {e:#}", kind.binary()),
        }
    }
    Ok(())
}

fn render(
    core: &str,
    target: Option<&str>,
    prev: Option<&str>,
    next: Option<&str>,
) -> Result<()> {
    let store = open_store()?;
    let mut settings = settings_with_rulesets(&store)?;
    ensure_custom_geosites(&settings)?;
    let nodes = store.nodes()?;
    let node = match target {
        Some(t) => nodes
            .iter()
            .find(|n| n.name == t || n.id.to_string().starts_with(t))
            .with_context(|| format!("找不到节点: {t}"))?,
        None => nodes.first().context("没有节点，请先 import")?,
    };
    let find = |t: Option<&str>| -> Result<Option<&pt_core::Node>> {
        match t {
            None => Ok(None),
            Some(t) => nodes
                .iter()
                .find(|n| n.name == t || n.id.to_string().starts_with(t))
                .map(Some)
                .with_context(|| format!("找不到节点: {t}")),
        }
    };
    let prev = find(prev)?;
    let next = find(next)?;
    let core_kind = match core {
        "xray" => pt_core::settings::CoreKind::Xray,
        "mihomo" => pt_core::settings::CoreKind::Mihomo,
        "sing-box" | "singbox" => pt_core::settings::CoreKind::SingBox,
        other => bail!("未知内核: {other}（支持 sing-box | xray | mihomo）"),
    };
    if !pt_core::config::core_supports(core_kind, node.protocol) {
        bail!(
            "{} 不支持 {} 协议",
            core,
            node.protocol.scheme()
        );
    }
    let config = match core {
        "xray" => {
            settings.core = pt_core::settings::CoreKind::Xray;
            pt_core::config::xray_config_chain(node, prev, next, &settings)?
        }
        "mihomo" => {
            settings.core = pt_core::settings::CoreKind::Mihomo;
            pt_core::config::mihomo_config_chain(node, prev, next, &settings)?
        }
        "sing-box" | "singbox" => {
            pt_core::config::singbox_config_chain(node, prev, next, &settings)?
        }
        other => bail!("未知内核: {other}（支持 sing-box | xray | mihomo）"),
    };
    println!("{config}");
    Ok(())
}

fn edit(target: &str) -> Result<()> {
    let store = open_store()?;
    let nodes = store.nodes()?;
    let node = nodes
        .iter()
        .find(|n| n.name == target || n.id.to_string().starts_with(target))
        .with_context(|| format!("找不到节点: {target}"))?
        .clone();

    let dir = std::env::temp_dir().join("proxytui-edit");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", node.id));
    std::fs::write(&path, serde_json::to_string_pretty(&node)?)?;

    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let status = std::process::Command::new(&editor).arg(&path).status()?;
    if !status.success() {
        bail!("编辑器退出异常，未保存");
    }

    let text = std::fs::read_to_string(&path)?;
    let mut updated: Node = serde_json::from_str(&text).context("编辑后的 JSON 无法解析")?;
    updated.id = node.id;
    updated.source = node.source.clone();
    updated.raw_link = node.raw_link.clone();
    // 保守策略：整节点视为用户已修改，订阅更新不再覆盖
    for field in [
        "name", "server", "port", "uuid", "password", "username", "cipher", "alter_id",
        "flow", "transport", "tls", "extra",
    ] {
        updated.overrides.insert(field.to_string());
    }
    store.upsert_node(&updated)?;
    std::fs::remove_file(&path).ok();
    println!("已保存: {}", updated.name);
    Ok(())
}

fn doctor() -> Result<()> {
    println!("proxytui {}", env!("CARGO_PKG_VERSION"));
    println!("数据目录: {}", data_dir().display());

    let settings = open_store().and_then(|s| s.settings()).unwrap_or_default();
    println!("默认 core: {}", settings.core.binary());

    for kind in CoreKind::all() {
        match CoreSpec::detect(*kind) {
            Ok(spec) => println!(
                "[ok]   {:<10} {}  ({})",
                kind.binary(),
                spec.version().unwrap_or_else(|| "unknown".into()),
                spec.binary.display()
            ),
            Err(_) => println!("[miss] {:<10} 未找到", kind.binary()),
        }
    }

    let port = settings.mixed_port;
    let occupied = std::net::TcpListener::bind(("127.0.0.1", port)).is_err();
    println!(
        "{} 端口 {port} {}",
        if occupied { "[warn]" } else { "[ok]  " },
        if occupied { "已被占用" } else { "可用" }
    );

    let tun = PathBuf::from("/dev/net/tun");
    println!(
        "{} /dev/net/tun {}",
        if tun.exists() { "[ok]  " } else { "[warn]" },
        if tun.exists() { "存在" } else { "不存在，TUN 不可用" }
    );
    Ok(())
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
