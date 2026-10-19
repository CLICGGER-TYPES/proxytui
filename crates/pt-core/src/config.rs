use crate::settings::{CoreKind, RouteMode, Settings};
use crate::{Error, Node, Protocol, Result, Tls, Transport, TransportKind};
use serde_json::{Map, Value, json};

/// 生成 sing-box 完整配置。
pub fn singbox_config(node: &Node, s: &Settings) -> Result<String> {
    let outbound = singbox_outbound(node)?;

    let mut inbounds = vec![json!({
        "type": "mixed",
        "tag": "mixed-in",
        "listen": s.listen_addr(),
        "listen_port": s.mixed_port,
    })];

    if s.tun.enabled {
        inbounds.push(json!({
            "type": "tun",
            "tag": "tun-in",
            "address": [s.tun.address_v4, s.tun.address_v6],
            "mtu": s.tun.mtu,
            "auto_route": s.tun.auto_route,
            "strict_route": s.tun.strict_route,
            "stack": match s.tun.stack {
                crate::settings::TunStack::Mixed => "mixed",
                crate::settings::TunStack::System => "system",
                crate::settings::TunStack::Gvisor => "gvisor",
            },
        }));
    }

    let final_out = match s.mode {
        RouteMode::Direct => "direct",
        _ => "proxy",
    };

    let config = json!({
        "log": {
            "level": s.log_level,
            "timestamp": true,
        },
        "inbounds": inbounds,
        "outbounds": [
            outbound,
            { "type": "direct", "tag": "direct" },
        ],
        "route": {
            "rules": [
                { "ip_is_private": true, "outbound": "direct" },
            ],
            "final": final_out,
            "auto_detect_interface": true,
        },
        "experimental": {
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", s.api_port),
                "secret": "",
            },
        },
    });

    serde_json::to_string_pretty(&config).map_err(Error::Json)
}

/// 单个节点 → sing-box outbound 对象，tag 固定为 proxy。
pub fn singbox_outbound(node: &Node) -> Result<Value> {
    let mut m = Map::new();
    m.insert("tag".into(), json!("proxy"));
    m.insert("server".into(), json!(node.server));
    m.insert("server_port".into(), json!(node.port));

    let ty = match node.protocol {
        Protocol::Vmess => "vmess",
        Protocol::Vless => "vless",
        Protocol::Trojan => "trojan",
        Protocol::Shadowsocks => "shadowsocks",
        Protocol::Hysteria2 => "hysteria2",
        Protocol::Tuic => "tuic",
        Protocol::AnyTls => "anytls",
        Protocol::ShadowTls => "shadowtls",
        Protocol::Socks => "socks",
        Protocol::Http => "http",
        Protocol::Ssh => "ssh",
        Protocol::ShadowsocksR => {
            return Err(Error::UnsupportedProtocol("sing-box 不支持 SSR".into()));
        }
        Protocol::WireGuard => {
            return Err(Error::UnsupportedProtocol("WireGuard 暂未实现".into()));
        }
    };
    m.insert("type".into(), json!(ty));

    match node.protocol {
        Protocol::Vmess => {
            m.insert("uuid".into(), json!(require(node.uuid.as_deref(), "uuid")?));
            let aid = node.alter_id.unwrap_or(0);
            if aid > 0 {
                m.insert("alter_id".into(), json!(aid));
            }
            m.insert(
                "security".into(),
                json!(node.cipher.as_deref().unwrap_or("auto")),
            );
        }
        Protocol::Vless => {
            m.insert("uuid".into(), json!(require(node.uuid.as_deref(), "uuid")?));
            if let Some(flow) = &node.flow {
                m.insert("flow".into(), json!(flow));
            }
        }
        Protocol::Trojan | Protocol::AnyTls | Protocol::ShadowTls => {
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
        }
        Protocol::Shadowsocks => {
            m.insert(
                "method".into(),
                json!(require(node.cipher.as_deref(), "cipher")?),
            );
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
        }
        Protocol::Hysteria2 => {
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
            if let Some(obfs) = node.extra.get("obfs").and_then(|v| v.as_str()) {
                if !obfs.is_empty() {
                    let mut obfs_obj = Map::new();
                    obfs_obj.insert("type".into(), json!(obfs));
                    if let Some(pw) = node.extra.get("obfs_password").and_then(|v| v.as_str()) {
                        if !pw.is_empty() {
                            obfs_obj.insert("password".into(), json!(pw));
                        }
                    }
                    m.insert("obfs".into(), Value::Object(obfs_obj));
                }
            }
        }
        Protocol::Tuic => {
            if let Some(uuid) = &node.uuid {
                m.insert("uuid".into(), json!(uuid));
            }
            if let Some(pw) = &node.password {
                m.insert("password".into(), json!(pw));
            }
            if let Some(cc) = node.extra.get("congestion_control").and_then(|v| v.as_str()) {
                m.insert("congestion_control".into(), json!(cc));
            }
            if let Some(mode) = node.extra.get("udp_relay_mode").and_then(|v| v.as_str()) {
                m.insert("udp_relay_mode".into(), json!(mode));
            }
        }
        Protocol::Socks | Protocol::Http => {
            if let Some(u) = &node.username {
                m.insert("username".into(), json!(u));
            }
            if let Some(p) = &node.password {
                m.insert("password".into(), json!(p));
            }
        }
        Protocol::Ssh => {
            if let Some(u) = &node.username {
                m.insert("user".into(), json!(u));
            }
            if let Some(p) = &node.password {
                m.insert("password".into(), json!(p));
            }
        }
        _ => {}
    }

    if let Some(tls) = tls_value(&node.tls) {
        m.insert("tls".into(), tls);
    }
    if let Some(tr) = transport_value(&node.transport)? {
        m.insert("transport".into(), tr);
    }

    Ok(Value::Object(m))
}

fn require<'a>(v: Option<&'a str>, field: &'static str) -> Result<&'a str> {
    v.filter(|s| !s.is_empty()).ok_or(Error::MissingField(field))
}

fn tls_value(t: &Tls) -> Option<Value> {
    if !t.enabled {
        return None;
    }
    let mut m = Map::new();
    m.insert("enabled".into(), json!(true));
    if let Some(sni) = t.sni.as_deref().filter(|s| !s.is_empty()) {
        m.insert("server_name".into(), json!(sni));
    }
    if !t.alpn.is_empty() {
        m.insert("alpn".into(), json!(t.alpn));
    }
    let mut fp = t.fingerprint.as_deref().filter(|s| !s.is_empty());
    if fp.is_none() && t.reality.is_some() {
        // sing-box 要求 reality 客户端必须启用 uTLS
        fp = Some("chrome");
    }
    if let Some(fp) = fp {
        m.insert(
            "utls".into(),
            json!({ "enabled": true, "fingerprint": fp }),
        );
    }
    if t.allow_insecure {
        m.insert("insecure".into(), json!(true));
    }
    if let Some(r) = &t.reality {
        let mut rm = Map::new();
        rm.insert("enabled".into(), json!(true));
        rm.insert("public_key".into(), json!(r.public_key));
        if let Some(sid) = r.short_id.as_deref().filter(|s| !s.is_empty()) {
            rm.insert("short_id".into(), json!(sid));
        }
        m.insert("reality".into(), Value::Object(rm));
    }
    Some(Value::Object(m))
}

fn transport_value(t: &Transport) -> Result<Option<Value>> {
    let mut m = Map::new();
    match t.kind {
        TransportKind::Tcp => return Ok(None),
        TransportKind::Ws => {
            m.insert("type".into(), json!("ws"));
            if let Some(path) = t.path.as_deref().filter(|s| !s.is_empty()) {
                m.insert("path".into(), json!(path));
            }
            let host = t
                .host
                .clone()
                .or_else(|| t.headers.get("Host").cloned())
                .or_else(|| t.headers.get("host").cloned());
            if let Some(host) = host.filter(|s| !s.is_empty()) {
                m.insert("headers".into(), json!({ "Host": host }));
            }
        }
        TransportKind::Grpc => {
            m.insert("type".into(), json!("grpc"));
            if let Some(sn) = t.service_name.as_deref().filter(|s| !s.is_empty()) {
                m.insert("service_name".into(), json!(sn));
            }
        }
        TransportKind::Http => {
            m.insert("type".into(), json!("http"));
            if let Some(path) = t.path.as_deref().filter(|s| !s.is_empty()) {
                m.insert("path".into(), json!(path));
            }
            if let Some(host) = t.host.as_deref().filter(|s| !s.is_empty()) {
                m.insert("host".into(), json!([host]));
            }
        }
        TransportKind::HttpUpgrade => {
            m.insert("type".into(), json!("httpupgrade"));
            if let Some(path) = t.path.as_deref().filter(|s| !s.is_empty()) {
                m.insert("path".into(), json!(path));
            }
            if let Some(host) = t.host.as_deref().filter(|s| !s.is_empty()) {
                m.insert("host".into(), json!(host));
            }
        }
        TransportKind::Quic => {
            m.insert("type".into(), json!("quic"));
        }
        TransportKind::Kcp => {
            return Err(Error::UnsupportedProtocol("sing-box 不支持 mKCP".into()));
        }
    }
    Ok(Some(Value::Object(m)))
}

/// 该 core 是否支持指定协议
pub fn core_supports(core: CoreKind, protocol: Protocol) -> bool {
    match core {
        CoreKind::SingBox => !matches!(protocol, Protocol::ShadowsocksR),
        CoreKind::Xray => matches!(
            protocol,
            Protocol::Vmess
                | Protocol::Vless
                | Protocol::Trojan
                | Protocol::Shadowsocks
                | Protocol::Socks
                | Protocol::Http
        ),
        CoreKind::Mihomo => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn vless_node() -> Node {
        let link = "vless://11111111-2222-3333-4444-555555555555@ex.com:443?security=reality&sni=a.com&pbk=PK&sid=ab&type=grpc&serviceName=gun&flow=xtls-rprx-vision#n";
        crate::link::parse_link(link).unwrap().remove(0)
    }

    #[test]
    fn generates_valid_singbox_json() {
        let s = Settings::default();
        let text = singbox_config(&vless_node(), &s).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["inbounds"][0]["type"], "mixed");
        assert_eq!(v["outbounds"][0]["type"], "vless");
        assert_eq!(v["outbounds"][0]["tls"]["reality"]["public_key"], "PK");
        assert_eq!(v["outbounds"][0]["transport"]["service_name"], "gun");
        assert_eq!(v["route"]["final"], "proxy");
    }

    #[test]
    fn tun_adds_inbound() {
        let mut s = Settings::default();
        s.tun.enabled = true;
        let text = singbox_config(&vless_node(), &s).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["inbounds"][1]["type"], "tun");
    }

    #[test]
    fn direct_mode_final() {
        let mut s = Settings::default();
        s.mode = RouteMode::Direct;
        let text = singbox_config(&vless_node(), &s).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["route"]["final"], "direct");
    }

    #[test]
    fn hysteria2_obfs() {
        let n = crate::link::parse_link(
            "hysteria2://pw@h.com:443?sni=h.com&obfs=salamander&obfs-password=x",
        )
        .unwrap()
        .remove(0);
        let v = singbox_outbound(&n).unwrap();
        assert_eq!(v["obfs"]["type"], "salamander");
        assert_eq!(v["obfs"]["password"], "x");
    }

    #[test]
    fn rejects_ssr() {
        let n = crate::link::parse_link(
            "ssr://MTI3LjAuMC4xOjEyMzQ6b3JpZ2luOmFlcy0yNTYtY2ZiOnBsYWluOmNHRnpjdz09Lz9yZW1hcmtzPVUxTlM",
        );
        if let Ok(nodes) = n {
            assert!(singbox_outbound(&nodes[0]).is_err());
        }
    }
}

// ================================================================ Xray

/// 生成 Xray 完整配置。混合端口拆成 socks(mixed_port) + http(mixed_port+1)。
pub fn xray_config(node: &Node, s: &Settings) -> Result<String> {
    let outbound = xray_outbound(node)?;
    let http_port = s.mixed_port.saturating_add(1);

    let mut inbounds = vec![
        json!({
            "tag": "socks-in",
            "listen": s.listen_addr(),
            "port": s.mixed_port,
            "protocol": "socks",
            "settings": { "udp": true, "auth": "noauth" }
        }),
        json!({
            "tag": "http-in",
            "listen": s.listen_addr(),
            "port": http_port,
            "protocol": "http",
            "settings": {}
        }),
    ];
    if s.tun.enabled {
        inbounds.push(json!({
            "tag": "tun-in",
            "protocol": "tun",
            "settings": {
                "name": "xray-tun",
                "mtu": s.tun.mtu,
                "address": [s.tun.address_v4, s.tun.address_v6]
            }
        }));
    }

    let rules = match s.mode {
        RouteMode::Direct => vec![json!({
            "type": "field", "network": "tcp,udp", "outboundTag": "direct"
        })],
        RouteMode::Global => vec![],
        RouteMode::Rule => vec![json!({
            "type": "field", "ip": ["geoip:private"], "outboundTag": "direct"
        })],
    };

    let config = json!({
        "log": { "loglevel": s.log_level },
        "inbounds": inbounds,
        "outbounds": [
            outbound,
            { "tag": "direct", "protocol": "freedom" },
            { "tag": "block", "protocol": "blackhole" }
        ],
        "routing": {
            "domainStrategy": "AsIs",
            "rules": rules,
        }
    });

    serde_json::to_string_pretty(&config).map_err(Error::Json)
}

pub fn xray_outbound(node: &Node) -> Result<Value> {
    let mut m = Map::new();
    m.insert("tag".into(), json!("proxy"));
    let stream = xray_stream(node)?;

    match node.protocol {
        Protocol::Vmess => {
            m.insert("protocol".into(), json!("vmess"));
            m.insert(
                "settings".into(),
                json!({ "vnext": [{
                    "address": node.server,
                    "port": node.port,
                    "users": [{
                        "id": require(node.uuid.as_deref(), "uuid")?,
                        "alterId": node.alter_id.unwrap_or(0),
                        "security": node.cipher.as_deref().unwrap_or("auto"),
                    }]
                }]}),
            );
        }
        Protocol::Vless => {
            m.insert("protocol".into(), json!("vless"));
            let mut user = Map::new();
            user.insert("id".into(), json!(require(node.uuid.as_deref(), "uuid")?));
            user.insert("encryption".into(), json!("none"));
            if let Some(flow) = &node.flow {
                user.insert("flow".into(), json!(flow));
            }
            m.insert(
                "settings".into(),
                json!({ "vnext": [{
                    "address": node.server,
                    "port": node.port,
                    "users": [Value::Object(user)]
                }]}),
            );
        }
        Protocol::Trojan => {
            m.insert("protocol".into(), json!("trojan"));
            m.insert(
                "settings".into(),
                json!({ "servers": [{
                    "address": node.server,
                    "port": node.port,
                    "password": require(node.password.as_deref(), "password")?
                }]}),
            );
        }
        Protocol::Shadowsocks => {
            m.insert("protocol".into(), json!("shadowsocks"));
            m.insert(
                "settings".into(),
                json!({ "servers": [{
                    "address": node.server,
                    "port": node.port,
                    "method": require(node.cipher.as_deref(), "cipher")?,
                    "password": require(node.password.as_deref(), "password")?
                }]}),
            );
        }
        Protocol::Socks => {
            m.insert("protocol".into(), json!("socks"));
            m.insert(
                "settings".into(),
                json!({ "servers": [{
                    "address": node.server,
                    "port": node.port,
                    "users": node.username.as_ref().map(|u| json!([{
                        "user": u, "pass": node.password.clone().unwrap_or_default()
                    }])).unwrap_or(Value::Null)
                }]}),
            );
        }
        Protocol::Http => {
            m.insert("protocol".into(), json!("http"));
            m.insert(
                "settings".into(),
                json!({ "servers": [{
                    "address": node.server,
                    "port": node.port,
                    "users": node.username.as_ref().map(|u| json!([{
                        "user": u, "pass": node.password.clone().unwrap_or_default()
                    }])).unwrap_or(Value::Null)
                }]}),
            );
        }
        other => {
            return Err(Error::UnsupportedProtocol(format!(
                "Xray 不支持 {}",
                other.scheme()
            )));
        }
    }

    if let Some(stream) = stream {
        m.insert("streamSettings".into(), stream);
    }
    Ok(Value::Object(m))
}

fn xray_stream(node: &Node) -> Result<Option<Value>> {
    let mut m = Map::new();

    let net = match node.transport.kind {
        TransportKind::Tcp => "tcp",
        TransportKind::Ws => "ws",
        TransportKind::Grpc => "grpc",
        TransportKind::Http | TransportKind::HttpUpgrade => "httpupgrade",
        TransportKind::Kcp => "kcp",
        TransportKind::Quic => "quic",
    };
    m.insert("network".into(), json!(net));

    if node.tls.enabled {
        if let Some(r) = &node.tls.reality {
            m.insert("security".into(), json!("reality"));
            let mut rm = Map::new();
            rm.insert(
                "serverName".into(),
                json!(node.tls.sni.as_deref().unwrap_or(&node.server)),
            );
            rm.insert("publicKey".into(), json!(r.public_key));
            if let Some(sid) = &r.short_id {
                rm.insert("shortId".into(), json!(sid));
            }
            rm.insert(
                "fingerprint".into(),
                json!(node.tls.fingerprint.as_deref().unwrap_or("chrome")),
            );
            if let Some(spx) = &r.spider_x {
                rm.insert("spiderX".into(), json!(spx));
            }
            m.insert("realitySettings".into(), Value::Object(rm));
        } else {
            m.insert("security".into(), json!("tls"));
            let mut tm = Map::new();
            if let Some(sni) = &node.tls.sni {
                tm.insert("serverName".into(), json!(sni));
            }
            tm.insert("allowInsecure".into(), json!(node.tls.allow_insecure));
            if !node.tls.alpn.is_empty() {
                tm.insert("alpn".into(), json!(node.tls.alpn));
            }
            if let Some(fp) = &node.tls.fingerprint {
                tm.insert("fingerprint".into(), json!(fp));
            }
            m.insert("tlsSettings".into(), Value::Object(tm));
        }
    } else {
        m.insert("security".into(), json!("none"));
    }

    match node.transport.kind {
        TransportKind::Ws => {
            let mut ws = Map::new();
            ws.insert("path".into(), json!(node.transport.path.as_deref().unwrap_or("/")));
            if let Some(host) = &node.transport.host {
                ws.insert("headers".into(), json!({ "Host": host }));
            }
            m.insert("wsSettings".into(), Value::Object(ws));
        }
        TransportKind::Grpc => {
            let mut g = Map::new();
            if let Some(sn) = &node.transport.service_name {
                g.insert("serviceName".into(), json!(sn));
            }
            m.insert("grpcSettings".into(), Value::Object(g));
        }
        TransportKind::Http | TransportKind::HttpUpgrade => {
            let mut h = Map::new();
            if let Some(path) = &node.transport.path {
                h.insert("path".into(), json!(path));
            }
            if let Some(host) = &node.transport.host {
                h.insert("host".into(), json!([host]));
            }
            m.insert("httpupgradeSettings".into(), Value::Object(h));
        }
        _ => {}
    }

    Ok(Some(Value::Object(m)))
}

// ================================================================ mihomo

/// 生成 mihomo (Clash Meta) 配置。输出 YAML。
pub fn mihomo_config(node: &Node, s: &Settings) -> Result<String> {
    let proxy = mihomo_proxy(node)?;

    let mut root = Map::new();
    root.insert("mixed-port".into(), json!(s.mixed_port));
    root.insert("allow-lan".into(), json!(s.allow_lan));
    root.insert(
        "mode".into(),
        json!(match s.mode {
            RouteMode::Direct => "direct",
            RouteMode::Global => "global",
            RouteMode::Rule => "rule",
        }),
    );
    root.insert("log-level".into(), json!(s.log_level));
    root.insert("ipv6".into(), json!(true));
    root.insert(
        "external-controller".into(),
        json!(format!("127.0.0.1:{}", s.api_port)),
    );
    root.insert("secret".into(), json!(""));
    root.insert("proxies".into(), json!([proxy]));
    root.insert(
        "proxy-groups".into(),
        json!([{
            "name": "PROXY",
            "type": "select",
            "proxies": ["proxy", "DIRECT"]
        }]),
    );
    root.insert(
        "rules".into(),
        json!([
            "GEOIP,PRIVATE,DIRECT",
            "MATCH,PROXY"
        ]),
    );

    if s.tun.enabled {
        root.insert(
            "tun".into(),
            json!({
                "enable": true,
                "stack": match s.tun.stack {
                    crate::settings::TunStack::Mixed => "mixed",
                    crate::settings::TunStack::System => "system",
                    crate::settings::TunStack::Gvisor => "gvisor",
                },
                "auto-route": s.tun.auto_route,
                "strict-route": s.tun.strict_route,
                "mtu": s.tun.mtu,
            }),
        );
    }

    serde_yaml::to_string(&Value::Object(root)).map_err(Error::Yaml)
}

fn mihomo_proxy(node: &Node) -> Result<Value> {
    let mut m = Map::new();
    m.insert("name".into(), json!("proxy"));
    m.insert("server".into(), json!(node.server));
    m.insert("port".into(), json!(node.port));

    let ty = match node.protocol {
        Protocol::Vmess => "vmess",
        Protocol::Vless => "vless",
        Protocol::Trojan => "trojan",
        Protocol::Shadowsocks => "ss",
        Protocol::ShadowsocksR => "ssr",
        Protocol::Hysteria2 => "hysteria2",
        Protocol::Tuic => "tuic",
        Protocol::AnyTls => "anytls",
        Protocol::Socks => "socks5",
        Protocol::Http => "http",
        Protocol::ShadowTls => "shadowtls",
        Protocol::Ssh => "ssh",
        Protocol::WireGuard => "wireguard",
    };
    m.insert("type".into(), json!(ty));

    match node.protocol {
        Protocol::Vmess | Protocol::Vless => {
            m.insert("uuid".into(), json!(require(node.uuid.as_deref(), "uuid")?));
            if node.protocol == Protocol::Vmess {
                m.insert("alterId".into(), json!(node.alter_id.unwrap_or(0)));
                m.insert("cipher".into(), json!(node.cipher.as_deref().unwrap_or("auto")));
            } else if let Some(flow) = &node.flow {
                m.insert("flow".into(), json!(flow));
            }
        }
        Protocol::Trojan | Protocol::Hysteria2 | Protocol::AnyTls | Protocol::ShadowTls => {
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
        }
        Protocol::Shadowsocks | Protocol::ShadowsocksR => {
            m.insert(
                "cipher".into(),
                json!(require(node.cipher.as_deref(), "cipher")?),
            );
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
        }
        Protocol::Tuic => {
            if let Some(u) = &node.uuid {
                m.insert("uuid".into(), json!(u));
            }
            if let Some(p) = &node.password {
                m.insert("password".into(), json!(p));
            }
            if let Some(cc) = node.extra.get("congestion_control").and_then(|v| v.as_str()) {
                m.insert("congestion-controller".into(), json!(cc));
            }
        }
        Protocol::Socks | Protocol::Http | Protocol::Ssh => {
            if let Some(u) = &node.username {
                m.insert("username".into(), json!(u));
            }
            if let Some(p) = &node.password {
                m.insert("password".into(), json!(p));
            }
        }
        Protocol::WireGuard => {
            return Err(Error::UnsupportedProtocol("WireGuard 暂未实现".into()));
        }
    }

    if node.protocol == Protocol::Hysteria2 {
        if let Some(obfs) = node.extra.get("obfs").and_then(|v| v.as_str()) {
            if !obfs.is_empty() {
                m.insert("obfs".into(), json!(obfs));
                if let Some(pw) = node.extra.get("obfs_password").and_then(|v| v.as_str()) {
                    m.insert("obfs-password".into(), json!(pw));
                }
            }
        }
    }

    if node.tls.enabled {
        m.insert("tls".into(), json!(true));
        if let Some(sni) = &node.tls.sni {
            // hysteria2 / tuic / anytls 用 sni，其余协议用 servername
            let key = match node.protocol {
                Protocol::Hysteria2 | Protocol::Tuic | Protocol::AnyTls => "sni",
                _ => "servername",
            };
            m.insert(key.into(), json!(sni));
        }
        if node.tls.allow_insecure {
            m.insert("skip-cert-verify".into(), json!(true));
        }
        if !node.tls.alpn.is_empty() {
            m.insert("alpn".into(), json!(node.tls.alpn));
        }
        if let Some(fp) = &node.tls.fingerprint {
            m.insert("client-fingerprint".into(), json!(fp));
        }
        if let Some(r) = &node.tls.reality {
            m.insert(
                "reality-opts".into(),
                json!({
                    "public-key": r.public_key,
                    "short-id": r.short_id.clone().unwrap_or_default()
                }),
            );
        }
    }

    match node.transport.kind {
        TransportKind::Ws => {
            m.insert("network".into(), json!("ws"));
            let mut ws = Map::new();
            ws.insert(
                "path".into(),
                json!(node.transport.path.as_deref().unwrap_or("/")),
            );
            if let Some(host) = node
                .transport
                .host
                .clone()
                .or_else(|| node.transport.headers.get("Host").cloned())
            {
                ws.insert("headers".into(), json!({ "Host": host }));
            }
            m.insert("ws-opts".into(), Value::Object(ws));
        }
        TransportKind::Grpc => {
            m.insert("network".into(), json!("grpc"));
            m.insert(
                "grpc-opts".into(),
                json!({ "grpc-service-name": node.transport.service_name.clone().unwrap_or_default() }),
            );
        }
        TransportKind::Http | TransportKind::HttpUpgrade => {
            m.insert("network".into(), json!("http"));
            let mut h = Map::new();
            if let Some(path) = &node.transport.path {
                h.insert("path".into(), json!([path]));
            }
            if let Some(host) = &node.transport.host {
                h.insert("headers".into(), json!({ "Host": [host] }));
            }
            m.insert("http-opts".into(), Value::Object(h));
        }
        _ => {}
    }

    Ok(Value::Object(m))
}

#[cfg(test)]
mod xray_tests {
    use super::*;

    fn node() -> Node {
        crate::link::parse_link(
            "vless://11111111-2222-3333-4444-555555555555@ex.com:443?security=reality&sni=a.com&pbk=PK&sid=ab&type=grpc&serviceName=gun&flow=xtls-rprx-vision#n",
        )
        .unwrap()
        .remove(0)
    }

    #[test]
    fn xray_config_shape() {
        let s = Settings::default();
        let text = xray_config(&node(), &s).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["outbounds"][0]["protocol"], "vless");
        assert_eq!(v["outbounds"][0]["streamSettings"]["security"], "reality");
        assert_eq!(v["outbounds"][0]["streamSettings"]["grpcSettings"]["serviceName"], "gun");
    }

    #[test]
    fn mihomo_config_shape() {
        let s = Settings::default();
        let text = mihomo_config(&node(), &s).unwrap();
        assert!(text.contains("mixed-port: 7890"));
        assert!(text.contains("type: vless"));
        assert!(text.contains("public-key"));
    }
}
