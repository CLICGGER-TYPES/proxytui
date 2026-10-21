use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CoreKind {
    #[default]
    SingBox,
    Xray,
    Mihomo,
}

impl CoreKind {
    pub fn binary(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Xray => "xray",
            Self::Mihomo => "mihomo",
        }
    }

    pub fn all() -> &'static [CoreKind] {
        &[Self::SingBox, Self::Xray, Self::Mihomo]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConnectStrategy {
    /// 手动选择节点
    #[default]
    Manual,
    /// 连接时对当前分组全部测速，连最快
    Fastest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SystemProxyMode {
    #[default]
    Auto,
    Clear,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DomainStrategy {
    #[default]
    AsIs,
    IpIfNonMatch,
    IpOnDemand,
}

impl DomainStrategy {
    pub fn xray(&self) -> &'static str {
        match self {
            Self::AsIs => "AsIs",
            Self::IpIfNonMatch => "IPIfNonMatch",
            Self::IpOnDemand => "IPOnDemand",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RouteMode {
    #[default]
    Rule,
    Global,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TunStack {
    #[default]
    Mixed,
    System,
    Gvisor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TunSettings {
    pub enabled: bool,
    pub stack: TunStack,
    pub mtu: u16,
    pub auto_route: bool,
    pub strict_route: bool,
    pub address_v4: String,
    pub address_v6: String,
}

impl Default for TunSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            stack: TunStack::Mixed,
            mtu: 9000,
            auto_route: true,
            strict_route: true,
            address_v4: "172.19.0.1/30".into(),
            address_v6: "fdfe:dcba:9876::1/126".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RouteAction {
    #[default]
    Proxy,
    Direct,
    Block,
}

impl RouteAction {
    pub fn outbound(self) -> &'static str {
        match self {
            Self::Proxy => "proxy",
            Self::Direct => "direct",
            Self::Block => "block",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteRule {
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub action: RouteAction,
    /// 例：example.com、*.google.com、keyword:ads、geosite:cn
    #[serde(default)]
    pub domains: Vec<String>,
    /// 例：10.0.0.0/8、geoip:cn
    #[serde(default)]
    pub ip_cidrs: Vec<String>,
    /// 例：80,443,1000-2000
    #[serde(default)]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RoutingSettings {
    /// 预置：国内域名/IP 直连
    pub cn_direct: bool,
    /// 预置：广告域名拦截
    #[serde(default)]
    pub block_ads: bool,
    /// 未命中规则时的动作
    pub final_action: RouteAction,
    #[serde(default)]
    pub rules: Vec<RouteRule>,
}

impl Default for RoutingSettings {
    fn default() -> Self {
        Self {
            cn_direct: true,
            block_ads: false,
            final_action: RouteAction::Proxy,
            rules: default_route_rules(),
        }
    }
}

/// 首次启动就存在的默认规则：广告拦截。
/// 私网直连由各内核配置内置（ip_is_private / geoip:private），不在这里重复。
pub fn default_route_rules() -> Vec<RouteRule> {
    vec![RouteRule {
        name: "广告拦截".into(),
        enabled: true,
        action: RouteAction::Block,
        domains: vec!["geosite:category-ads-all".into()],
        ip_cidrs: Vec::new(),
        ports: Vec::new(),
        process: None,
    }]
}

/// 一套命名路由方案；`Settings::routing` 始终是当前方案的内容。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RoutingProfile {
    pub name: String,
    pub routing: RoutingSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DnsProfile {
    pub name: String,
    pub dns: DnsSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DnsSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 远端 DoH，走代理
    pub remote: String,
    /// 直连 DNS
    pub direct: String,
    /// Bootstrap DNS（可为空）
    #[serde(default)]
    pub bootstrap: String,
    /// 阻止 AAAA 查询
    #[serde(default)]
    pub block_aaaa: bool,
    /// 并行查询（Xray）
    #[serde(default)]
    pub parallel_query: bool,
    /// 乐观缓存（Xray）
    #[serde(default)]
    pub serve_stale: bool,
    /// 是否启用 fake-ip
    pub fake_ip: bool,
    pub fake_ip_range: String,
}

impl Default for DnsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            bootstrap: String::new(),
            block_aaaa: false,
            parallel_query: false,
            serve_stale: false,
            remote: "https://1.1.1.1/dns-query".into(),
            direct: "223.5.5.5".into(),
            fake_ip: false,
            fake_ip_range: "198.18.0.0/15".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub core: CoreKind,
    pub mode: RouteMode,
    /// 混合入站端口（SOCKS + HTTP）
    pub mixed_port: u16,
    /// core 控制 API 端口（sing-box clash_api / mihomo external-controller）
    #[serde(default = "default_api_port")]
    pub api_port: u16,
    pub allow_lan: bool,
    pub tun: TunSettings,
    pub dns: DnsSettings,
    #[serde(default)]
    pub routing: RoutingSettings,
    /// 路由方案列表；`routing` 是当前激活方案
    #[serde(default)]
    pub routing_profiles: Vec<RoutingProfile>,
    /// DNS 方案列表；`dns` 是当前激活方案
    #[serde(default)]
    pub dns_profiles: Vec<DnsProfile>,
    #[serde(default)]
    pub active_dns: usize,
    #[serde(default)]
    pub active_routing: usize,
    #[serde(default)]
    pub connect_strategy: ConnectStrategy,
    /// TUI 启动时自动恢复上次节点
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    /// 链式代理：前置节点
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_prev: Option<uuid::Uuid>,
    /// 链式代理：落地节点
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_next: Option<uuid::Uuid>,
    /// sing-box 本地 rule-set 目录（运行时注入）
    #[serde(default)]
    pub ruleset_dir: String,
    #[serde(default = "default_true")]
    pub udp: bool,
    /// 上传限速 KB/s（仅 mihomo 生效，0=不限）
    #[serde(default)]
    pub up_kbps: u32,
    /// 下载限速 KB/s（仅 mihomo 生效，0=不限）
    #[serde(default)]
    pub down_kbps: u32,
    /// 订阅转换服务地址（可选，留空表示不转换）
    #[serde(default)]
    pub sub_convert_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_pass: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_interface: Option<String>,
    #[serde(default)]
    pub domain_strategy: DomainStrategy,
    #[serde(default)]
    pub system_proxy_mode: SystemProxyMode,
    #[serde(default = "default_bypass")]
    pub system_proxy_bypass: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_port: Option<u16>,
    #[serde(default)]
    pub sniff: bool,
    #[serde(default = "default_sniff_types")]
    pub sniff_types: Vec<String>,
    #[serde(default)]
    pub route_only: bool,
    #[serde(default)]
    pub fragment: bool,
    #[serde(default)]
    pub geo_update_hours: u32,
    #[serde(default)]
    pub autostart: bool,
    pub log_level: String,
    #[serde(default = "default_speed_url")]
    pub speed_url: String,
    pub test_url: String,
    /// 测速并发
    pub test_concurrency: usize,
    /// 订阅拉取超时（秒）
    pub fetch_timeout_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            core: CoreKind::SingBox,
            mode: RouteMode::Rule,
            mixed_port: 7890,
            api_port: 9090,
            allow_lan: false,
            tun: TunSettings::default(),
            dns: DnsSettings::default(),
            routing: RoutingSettings::default(),
            routing_profiles: Vec::new(),
            active_routing: 0,
            dns_profiles: Vec::new(),
            active_dns: 0,
            connect_strategy: ConnectStrategy::Manual,
            auto_connect: true,
            chain_prev: None,
            chain_next: None,
            ruleset_dir: String::new(),
            udp: true,
            up_kbps: 0,
            down_kbps: 0,
            sub_convert_url: String::new(),
            auth_user: None,
            auth_pass: None,
            bind_interface: None,
            domain_strategy: DomainStrategy::AsIs,
            system_proxy_mode: SystemProxyMode::Auto,
            system_proxy_bypass: default_bypass(),
            lan_port: Some(2080),
            sniff: false,
            sniff_types: default_sniff_types(),
            route_only: false,
            fragment: false,
            geo_update_hours: 0,
            autostart: false,
            log_level: "info".into(),
            speed_url: "http://speed.cloudflare.com/__down?bytes=10485760".into(),
            test_url: "http://cp.cloudflare.com/generate_204".into(),
            test_concurrency: 8,
            fetch_timeout_secs: 20,
        }
    }
}

fn default_sniff_types() -> Vec<String> {
    vec!["http".into(), "tls".into(), "quic".into()]
}

fn default_speed_url() -> String {
    "http://speed.cloudflare.com/__down?bytes=10485760".into()
}

fn default_true() -> bool {
    true
}

fn default_bypass() -> Vec<String> {
    vec![
        "localhost".into(),
        "127.0.0.1".into(),
        "::1".into(),
        "10.0.0.0/8".into(),
        "172.16.0.0/12".into(),
        "192.168.0.0/16".into(),
    ]
}

fn default_api_port() -> u16 {
    9090
}

impl Settings {
    /// 主混合端口的监听地址。
    /// 开了局域网且配置了专用 LAN 口时，主端口仍只监听本机（v2rayN 的 NewPort4LAN 语义）。
    pub fn listen_addr(&self) -> &'static str {
        if self.allow_lan && self.lan_port.is_none() {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        }
    }

    /// 实际生效的局域网端口：未开启“允许局域网”时不建 LAN 入站。
    pub fn lan_bind_port(&self) -> Option<u16> {
        if self.allow_lan {
            self.lan_port
        } else {
            None
        }
    }
}


#[cfg(test)]
mod compat_tests {
    use super::*;

    /// 旧版/不完整的 settings JSON 必须能加载：缺字段用 Default 补齐。
    #[test]
    fn partial_settings_json_falls_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"tun":{"enabled":true},"mixed_port":7890}"#)
            .expect("缺字段的 settings 应该能反序列化");
        assert!(s.tun.enabled);
        assert_eq!(s.tun.stack, TunStack::Mixed, "缺 stack 应回落到默认");
        assert_eq!(s.tun.mtu, 9000, "缺 mtu 应回落到默认");
        assert_eq!(s.mixed_port, 7890);

        let empty: Settings = serde_json::from_str("{}").expect("空 JSON 也应该能加载");
        assert_eq!(empty.mixed_port, 7890);
        assert_eq!(empty.dns.remote, "https://1.1.1.1/dns-query");

        let rule: RouteRule = serde_json::from_str(r#"{"domains":["geosite:cn"]}"#).unwrap();
        assert_eq!(rule.action, RouteAction::Proxy);
        assert!(rule.enabled);
    }
}
