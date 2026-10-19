use crate::settings::CoreKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Vmess,
    Vless,
    Trojan,
    Shadowsocks,
    ShadowsocksR,
    Hysteria2,
    Tuic,
    AnyTls,
    ShadowTls,
    Socks,
    Http,
    Ssh,
    WireGuard,
}

impl Protocol {
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Vmess => "vmess",
            Self::Vless => "vless",
            Self::Trojan => "trojan",
            Self::Shadowsocks => "ss",
            Self::ShadowsocksR => "ssr",
            Self::Hysteria2 => "hysteria2",
            Self::Tuic => "tuic",
            Self::AnyTls => "anytls",
            Self::ShadowTls => "shadowtls",
            Self::Socks => "socks",
            Self::Http => "http",
            Self::Ssh => "ssh",
            Self::WireGuard => "wireguard",
        }
    }

    pub fn from_scheme(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "vmess" => Some(Self::Vmess),
            "vless" => Some(Self::Vless),
            "trojan" => Some(Self::Trojan),
            "ss" => Some(Self::Shadowsocks),
            "ssr" => Some(Self::ShadowsocksR),
            "hysteria2" | "hy2" => Some(Self::Hysteria2),
            "tuic" => Some(Self::Tuic),
            "anytls" => Some(Self::AnyTls),
            "shadowtls" => Some(Self::ShadowTls),
            "socks" | "socks5" | "socks5h" | "socks4" | "socks4a" => Some(Self::Socks),
            "http" | "https" => Some(Self::Http),
            "ssh" => Some(Self::Ssh),
            "wireguard" | "wg" => Some(Self::WireGuard),
            _ => None,
        }
    }

    /// 该协议是否必须依赖 TLS 类传输
    pub fn typically_tls(self) -> bool {
        matches!(
            self,
            Self::Trojan | Self::Hysteria2 | Self::Tuic | Self::AnyTls | Self::ShadowTls
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportKind {
    #[default]
    Tcp,
    Ws,
    Grpc,
    Http,
    HttpUpgrade,
    Quic,
    Kcp,
}

impl TransportKind {
    pub fn from_str_loose(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "ws" | "websocket" => Self::Ws,
            "grpc" => Self::Grpc,
            "http" | "h2" | "h2c" => Self::Http,
            "httpupgrade" => Self::HttpUpgrade,
            "quic" => Self::Quic,
            "kcp" | "mkcp" => Self::Kcp,
            _ => Self::Tcp,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transport {
    #[serde(default)]
    pub kind: TransportKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reality {
    pub public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spider_x: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tls {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sni: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpn: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub allow_insecure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reality: Option<Reality>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeSource {
    #[default]
    Local,
    Subscription {
        sub_id: Uuid,
        /// 订阅原始链接的哈希，用于更新时识别同一节点
        hash: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: Uuid,
    pub name: String,
    pub protocol: Protocol,
    pub server: String,
    pub port: u16,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cipher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alter_id: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,

    #[serde(default)]
    pub transport: Transport,
    #[serde(default)]
    pub tls: Tls,

    /// 协议特有且未建模的字段，保留原值避免信息丢失
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_link: Option<String>,

    #[serde(default)]
    pub source: NodeSource,

    /// 用户手动改过的字段名，订阅更新时跳过
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub overrides: BTreeSet<String>,

    #[serde(default = "default_true")]
    pub enabled: bool,

    /// 订阅里的信息占位条目（剩余流量、套餐到期、导航页等），保留展示但不可连接
    #[serde(default)]
    pub info: bool,
}

fn default_true() -> bool {
    true
}

impl Node {
    pub fn new(name: impl Into<String>, protocol: Protocol, server: impl Into<String>, port: u16) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            protocol,
            server: server.into(),
            port,
            uuid: None,
            password: None,
            username: None,
            cipher: None,
            alter_id: None,
            flow: None,
            transport: Transport::default(),
            tls: Tls::default(),
            extra: BTreeMap::new(),
            raw_link: None,
            source: NodeSource::Local,
            overrides: BTreeSet::new(),
            enabled: true,
            info: false,
        }
    }

    pub fn authority(&self) -> String {
        if self.server.contains(':') {
            format!("[{}]:{}", self.server, self.port)
        } else {
            format!("{}:{}", self.server, self.port)
        }
    }

    /// 用于订阅更新匹配的稳定指纹
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(self.protocol.scheme().as_bytes());
        h.update(b"|");
        h.update(self.server.to_ascii_lowercase().as_bytes());
        h.update(b"|");
        h.update(self.port.to_be_bytes());
        h.update(b"|");
        h.update(self.uuid.as_deref().unwrap_or("").as_bytes());
        h.update(b"|");
        h.update(self.password.as_deref().unwrap_or("").as_bytes());
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Manual,
    Subscription,
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub kind: GroupKind,
    #[serde(default)]
    pub node_ids: Vec<Uuid>,
    /// Auto 组：按延迟自动选优的参数
    #[serde(default)]
    pub auto: Option<AutoGroup>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoGroup {
    pub test_url: String,
    pub interval_secs: u64,
    pub tolerance_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NodeSort {
    #[default]
    Name,
    Latency,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscription {
    pub id: Uuid,
    pub name: String,
    pub url: String,
    /// 额外订阅地址，拉取时合并
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_urls: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 自动更新间隔（小时），0 表示关闭
    #[serde(default)]
    pub auto_update_hours: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_updated: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default)]
    pub node_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// 自定义 HTTP 请求头
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// 节点别名过滤（正则）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// 该订阅使用的核心；None 表示跟随全局
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<CoreKind>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memo: String,
    #[serde(default)]
    pub sort: NodeSort,
}

impl Subscription {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            url: url.into(),
            more_urls: Vec::new(),
            enabled: true,
            auto_update_hours: 24,
            last_updated: None,
            last_error: None,
            node_count: 0,
            traffic_used: None,
            traffic_total: None,
            expires_at: None,
            user_agent: None,
            headers: BTreeMap::new(),
            filter: String::new(),
            core: None,
            memo: String::new(),
            sort: NodeSort::Name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_changes_with_port() {
        let a = Node::new("a", Protocol::Vless, "example.com", 443);
        let mut b = a.clone();
        b.port = 8443;
        assert_ne!(a.fingerprint(), b.fingerprint());
    }
}
