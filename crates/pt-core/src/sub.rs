use crate::link::{parse_links, ParseReport};
use crate::util::b64_decode;
use crate::{
    Error, Node, Protocol, Reality, Result, Tls, Transport, TransportKind,
};
use serde_yaml::Value as Yaml;
use serde_json::Value as Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubFormat {
    PlainLinks,
    Base64Links,
    ClashYaml,
    SingBoxJson,
    Sip008,
}

#[derive(Debug, Default)]
pub struct ParsedSubscription {
    pub nodes: Vec<Node>,
    pub format: Option<SubFormat>,
    pub warnings: Vec<String>,
    /// 机场通过 `subscription-userinfo` 头返回的流量/到期信息
    pub traffic: SubTraffic,
}

#[derive(Debug, Default, Clone)]
pub struct SubTraffic {
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expire: Option<i64>,
}

impl SubTraffic {
    pub fn is_empty(&self) -> bool {
        self.upload.is_none()
            && self.download.is_none()
            && self.total.is_none()
            && self.expire.is_none()
    }
}

/// 订阅内容自动嗅探。顺序：sing-box JSON → Clash YAML → Base64 列表 → 纯文本。
pub fn parse_subscription(content: &str) -> Result<ParsedSubscription> {
    let text = content.trim();
    if text.is_empty() {
        return Err(Error::InvalidLink("订阅内容为空".into()));
    }

    if text.starts_with('{') {
        if text.contains("\"servers\"") && text.contains("\"server_port\"") {
            if let Ok(mut sub) = parse_sip008(text) {
                sub.format = Some(SubFormat::Sip008);
                mark_info_nodes(&mut sub);
                if !sub.nodes.is_empty() {
                    return Ok(sub);
                }
            }
        }
        if let Ok(mut sub) = parse_singbox_json(text) {
            sub.format = Some(SubFormat::SingBoxJson);
            mark_info_nodes(&mut sub);
            if !sub.nodes.is_empty() {
                return Ok(sub);
            }
        }
    }

    if text.contains("proxies:") || text.contains("proxy-groups:") {
        if let Ok(mut sub) = parse_clash_yaml(text) {
            sub.format = Some(SubFormat::ClashYaml);
            mark_info_nodes(&mut sub);
            if !sub.nodes.is_empty() {
                return Ok(sub);
            }
        }
    }

    if let Some(decoded) = b64_decode(text) {
        if let Ok(s) = String::from_utf8(decoded) {
            if s.contains("://") {
                let report = parse_links(&s);
                let mut sub = ParsedSubscription {
                    format: Some(SubFormat::Base64Links),
                    ..Default::default()
                };
                collect(&mut sub, report);
                mark_info_nodes(&mut sub);
                return Ok(sub);
            }
        }
    }

    if text.contains("://") {
        let report = parse_links(text);
        let mut sub = ParsedSubscription {
            format: Some(SubFormat::PlainLinks),
            ..Default::default()
        };
        collect(&mut sub, report);
        mark_info_nodes(&mut sub);
        return Ok(sub);
    }

    Err(Error::InvalidLink(
        "无法识别订阅格式（非 JSON / YAML / Base64 / 链接列表）".into(),
    ))
}

/// 机场常在订阅里塞“剩余流量 / 套餐到期”等占位节点。
/// 保留它们供人查看，但标记为 info，连接与测速时跳过。
pub fn is_info_node(n: &Node) -> bool {
    const KEYS: &[&str] = &[
        "剩余流量",
        "套餐到期",
        "距离下次重置",
        "导航页",
        "到期时间",
        "过期时间",
        "流量重置",
        "重置剩余",
        "官网",
        "客服",
        "邀请注册",
    ];
    KEYS.iter().any(|k| n.name.contains(k))
}

fn mark_info_nodes(sub: &mut ParsedSubscription) {
    let mut marked = 0;
    for node in &mut sub.nodes {
        if is_info_node(node) {
            node.info = true;
            marked += 1;
        }
    }
    if marked > 0 {
        sub.warnings
            .push(format!("已标记 {marked} 个订阅信息条目"));
    }
}

fn collect(sub: &mut ParsedSubscription, report: ParseReport) {
    sub.nodes.extend(report.nodes);
    for (line, err) in report.errors {
        sub.warnings.push(format!("第 {line} 行: {err}"));
    }
}

// ---------------------------------------------------------------- Clash

fn parse_clash_yaml(text: &str) -> Result<ParsedSubscription> {
    let doc: Yaml = serde_yaml::from_str(text)?;
    let proxies = doc
        .get("proxies")
        .and_then(|v| v.as_sequence())
        .ok_or_else(|| Error::InvalidLink("Clash 配置缺少 proxies".into()))?;

    let mut sub = ParsedSubscription::default();
    for (idx, item) in proxies.iter().enumerate() {
        match node_from_clash(item) {
            Ok(node) => sub.nodes.push(node),
            Err(e) => sub.warnings.push(format!("proxies[{idx}]: {e}")),
        }
    }
    Ok(sub)
}

fn ystr(m: &serde_yaml::Mapping, key: &str) -> Option<String> {
    m.get(key).and_then(|v| match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    })
}

fn ybool(m: &serde_yaml::Mapping, key: &str) -> bool {
    m.get(key)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn ymap<'a>(m: &'a serde_yaml::Mapping, key: &str) -> Option<&'a serde_yaml::Mapping> {
    m.get(key).and_then(|v| v.as_mapping())
}

fn node_from_clash(v: &Yaml) -> Result<Node> {
    let m = v
        .as_mapping()
        .ok_or_else(|| Error::InvalidLink("proxies 项不是对象".into()))?;
    let kind = ystr(m, "type")
        .ok_or(Error::MissingField("type"))?
        .to_ascii_lowercase();
    let protocol = match kind.as_str() {
        "vmess" => Protocol::Vmess,
        "vless" => Protocol::Vless,
        "trojan" => Protocol::Trojan,
        "ss" => Protocol::Shadowsocks,
        "ssr" => Protocol::ShadowsocksR,
        "hysteria2" | "hy2" => Protocol::Hysteria2,
        "tuic" => Protocol::Tuic,
        "anytls" => Protocol::AnyTls,
        other => return Err(Error::UnsupportedProtocol(other.to_string())),
    };
    let server = ystr(m, "server").ok_or(Error::MissingField("server"))?;
    let port = ystr(m, "port")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or(Error::MissingField("port"))?;
    let name = ystr(m, "name").unwrap_or_else(|| format!("{server}:{port}"));

    let mut node = Node::new(name, protocol, server, port);
    node.uuid = ystr(m, "uuid");
    node.password = ystr(m, "password");
    node.username = ystr(m, "username");
    node.cipher = ystr(m, "cipher");
    node.alter_id = ystr(m, "alterId").and_then(|s| s.parse().ok());
    node.flow = ystr(m, "flow");

    let network = ystr(m, "network").unwrap_or_else(|| "tcp".into());
    let mut transport = Transport {
        kind: TransportKind::from_str_loose(&network),
        ..Default::default()
    };
    if let Some(ws) = ymap(m, "ws-opts") {
        transport.path = ystr(ws, "path");
        if let Some(headers) = ymap(ws, "headers") {
            if let Some(host) = ystr(headers, "Host").or_else(|| ystr(headers, "host")) {
                transport.host = Some(host.clone());
                transport.headers.insert("Host".into(), host);
            }
        }
    }
    if let Some(grpc) = ymap(m, "grpc-opts") {
        transport.service_name = ystr(grpc, "grpc-service-name");
    }
    node.transport = transport;

    let mut tls = Tls {
        enabled: ybool(m, "tls") || ybool(m, "reality"),
        sni: ystr(m, "servername").or_else(|| ystr(m, "sni")),
        alpn: ystr(m, "alpn")
            .map(|s| s.split(',').map(|x| x.trim().to_string()).collect())
            .unwrap_or_default(),
        fingerprint: ystr(m, "client-fingerprint"),
        allow_insecure: ybool(m, "skip-cert-verify"),
        reality: None,
    };
    if let Some(r) = ymap(m, "reality-opts") {
        tls.reality = Some(Reality {
            public_key: ystr(r, "public-key").unwrap_or_default(),
            short_id: ystr(r, "short-id"),
            spider_x: None,
        });
        tls.enabled = true;
    }
    node.tls = tls;

    if protocol == Protocol::Hysteria2 {
        node.extra.insert(
            "obfs".into(),
            Json::String(ystr(m, "obfs").unwrap_or_default()),
        );
        node.extra.insert(
            "obfs_password".into(),
            Json::String(ystr(m, "obfs-password").unwrap_or_default()),
        );
    }
    if protocol == Protocol::Shadowsocks {
        node.extra
            .insert("udp".into(), Json::Bool(ystr(m, "udp").map(|s| s != "false").unwrap_or(true)));
    }
    Ok(node)
}

// ---------------------------------------------------------------- SIP008

fn parse_sip008(text: &str) -> Result<ParsedSubscription> {
    let doc: Json = serde_json::from_str(text)?;
    let servers = doc
        .get("servers")
        .and_then(|v| v.as_array())
        .ok_or_else(|| Error::InvalidLink("SIP008 缺少 servers".into()))?;
    let mut sub = ParsedSubscription::default();
    for (idx, item) in servers.iter().enumerate() {
        let server = item.get("server").and_then(|v| v.as_str());
        let port = item.get("server_port").and_then(|v| v.as_u64());
        let method = item.get("method").and_then(|v| v.as_str());
        let password = item.get("password").and_then(|v| v.as_str());
        let (Some(server), Some(port), Some(method), Some(password)) =
            (server, port, method, password)
        else {
            sub.warnings.push(format!("servers[{idx}] 字段不完整"));
            continue;
        };
        let name = item
            .get("remarks")
            .and_then(|v| v.as_str())
            .unwrap_or(server)
            .to_string();
        let mut node = Node::new(name, Protocol::Shadowsocks, server, port as u16);
        node.cipher = Some(method.to_string());
        node.password = Some(password.to_string());
        sub.nodes.push(node);
    }
    Ok(sub)
}

// ---------------------------------------------------------------- sing-box

fn parse_singbox_json(text: &str) -> Result<ParsedSubscription> {
    let doc: Json = serde_json::from_str(text)?;
    let outbounds = doc
        .get("outbounds")
        .and_then(|v| v.as_array())
        .ok_or_else(|| Error::InvalidLink("sing-box 配置缺少 outbounds".into()))?;

    let mut sub = ParsedSubscription::default();
    for (idx, item) in outbounds.iter().enumerate() {
        let ty = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if !matches!(
            ty,
            "vmess" | "vless" | "trojan" | "shadowsocks" | "hysteria2" | "tuic" | "anytls"
                | "shadowtls" | "socks" | "http" | "ssh"
        ) {
            continue;
        }
        match node_from_singbox(item) {
            Ok(node) => sub.nodes.push(node),
            Err(e) => sub.warnings.push(format!("outbounds[{idx}]: {e}")),
        }
    }
    Ok(sub)
}

fn jstr(v: &Json, key: &str) -> Option<String> {
    v.get(key).and_then(|x| match x {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn node_from_singbox(v: &Json) -> Result<Node> {
    let ty = jstr(v, "type").ok_or(Error::MissingField("type"))?;
    let protocol = match ty.as_str() {
        "vmess" => Protocol::Vmess,
        "vless" => Protocol::Vless,
        "trojan" => Protocol::Trojan,
        "shadowsocks" => Protocol::Shadowsocks,
        "hysteria2" => Protocol::Hysteria2,
        "tuic" => Protocol::Tuic,
        "anytls" => Protocol::AnyTls,
        "shadowtls" => Protocol::ShadowTls,
        "socks" => Protocol::Socks,
        "http" => Protocol::Http,
        "ssh" => Protocol::Ssh,
        other => return Err(Error::UnsupportedProtocol(other.into())),
    };
    let server = jstr(v, "server").ok_or(Error::MissingField("server"))?;
    let port = v
        .get("server_port")
        .and_then(|x| x.as_u64())
        .ok_or(Error::MissingField("server_port"))? as u16;
    let name = jstr(v, "tag").unwrap_or_else(|| format!("{server}:{port}"));

    let mut node = Node::new(name, protocol, server, port);
    node.uuid = jstr(v, "uuid");
    node.password = jstr(v, "password");
    node.username = jstr(v, "username");
    node.cipher = jstr(v, "method");
    node.alter_id = v.get("alter_id").and_then(|x| x.as_u64()).map(|x| x as u16);
    node.flow = jstr(v, "flow");

    if let Some(t) = v.get("tls") {
        let mut tls = Tls {
            enabled: t.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false),
            sni: jstr(t, "server_name"),
            alpn: t
                .get("alpn")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            fingerprint: t
                .get("utls")
                .and_then(|u| jstr(u, "fingerprint")),
            allow_insecure: t
                .get("insecure")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            reality: None,
        };
        if let Some(r) = t.get("reality") {
            if r.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false) {
                tls.reality = Some(Reality {
                    public_key: jstr(r, "public_key").unwrap_or_default(),
                    short_id: jstr(r, "short_id"),
                    spider_x: None,
                });
                tls.enabled = true;
            }
        }
        node.tls = tls;
    }

    if let Some(tr) = v.get("transport") {
        let kind = jstr(tr, "type").unwrap_or_else(|| "tcp".into());
        let mut transport = Transport {
            kind: TransportKind::from_str_loose(&kind),
            path: jstr(tr, "path"),
            service_name: jstr(tr, "service_name"),
            ..Default::default()
        };
        if let Some(headers) = tr.get("headers").and_then(|x| x.as_object()) {
            for (k, val) in headers {
                if let Some(s) = val.as_str() {
                    transport.headers.insert(k.clone(), s.to_string());
                    if k.eq_ignore_ascii_case("host") {
                        transport.host = Some(s.to_string());
                    }
                }
            }
        }
        node.transport = transport;
    }

    Ok(node)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_base64_list() {
        let inner = "ss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8388#a";
        let content = crate::util::b64_encode(inner);
        let sub = parse_subscription(&content).unwrap();
        assert_eq!(sub.format, Some(SubFormat::Base64Links));
        assert_eq!(sub.nodes.len(), 1);
    }

    #[test]
    fn detect_plain() {
        let sub = parse_subscription("ss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8388#a\n").unwrap();
        assert_eq!(sub.format, Some(SubFormat::PlainLinks));
    }

    #[test]
    fn clash_yaml_minimal() {
        let yaml = r#"
proxies:
  - name: "HK 01"
    type: vless
    server: hk.example.com
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    network: ws
    tls: true
    servername: hk.example.com
    ws-opts:
      path: /ws
      headers:
        Host: cdn.example.com
"#;
        let sub = parse_subscription(yaml).unwrap();
        assert_eq!(sub.format, Some(SubFormat::ClashYaml));
        let n = &sub.nodes[0];
        assert_eq!(n.name, "HK 01");
        assert_eq!(n.transport.kind, TransportKind::Ws);
        assert_eq!(n.transport.path.as_deref(), Some("/ws"));
        assert_eq!(n.transport.headers.get("Host").map(String::as_str), Some("cdn.example.com"));
        assert!(n.tls.enabled);
    }

    #[test]
    fn marks_info_placeholder_nodes() {
        let content = "ss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8388#剩余流量：100 GB\nss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8389#real-node";
        let sub = parse_subscription(content).unwrap();
        assert_eq!(sub.nodes.len(), 2);
        assert!(sub.nodes[0].info);
        assert!(!sub.nodes[1].info);
        assert!(sub.warnings.iter().any(|w| w.contains("信息条目")));
    }

    #[test]
    fn sip008_json() {
        let json = r#"{"version":1,"servers":[{"server":"1.2.3.4","server_port":8388,"password":"pw","method":"aes-256-gcm","remarks":"SS-A"}]}"#;
        let sub = parse_subscription(json).unwrap();
        assert_eq!(sub.format, Some(SubFormat::Sip008));
        assert_eq!(sub.nodes.len(), 1);
        assert_eq!(sub.nodes[0].name, "SS-A");
        assert_eq!(sub.nodes[0].cipher.as_deref(), Some("aes-256-gcm"));
    }

    #[test]
    fn singbox_json_minimal() {
        let json = r#"{"outbounds":[
          {"type":"vless","tag":"us","server":"us.example.com","server_port":443,
           "uuid":"11111111-2222-3333-4444-555555555555",
           "tls":{"enabled":true,"server_name":"us.example.com","utls":{"enabled":true,"fingerprint":"chrome"}},
           "transport":{"type":"grpc","service_name":"gun"}},
          {"type":"direct","tag":"direct"}
        ]}"#;
        let sub = parse_subscription(json).unwrap();
        assert_eq!(sub.format, Some(SubFormat::SingBoxJson));
        assert_eq!(sub.nodes.len(), 1);
        assert_eq!(sub.nodes[0].transport.service_name.as_deref(), Some("gun"));
        assert_eq!(sub.nodes[0].tls.fingerprint.as_deref(), Some("chrome"));
    }
}
