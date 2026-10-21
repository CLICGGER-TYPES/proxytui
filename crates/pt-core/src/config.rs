use crate::settings::{CoreKind, RouteAction, RouteMode, Settings};
use crate::{Error, Node, Protocol, Result, Tls, Transport, TransportKind};
use serde_json::{Map, Value, json};

/// 生成 sing-box 完整配置。
pub fn singbox_config(node: &Node, s: &Settings) -> Result<String> {
    singbox_config_chain(node, None, None, s)
}

pub fn singbox_config_chain(
    node: &Node,
    prev: Option<&Node>,
    next: Option<&Node>,
    s: &Settings,
) -> Result<String> {
    if node.protocol == Protocol::WireGuard {
        if prev.filter(|p| p.id != node.id).is_some() || next.filter(|n| n.id != node.id).is_some() {
            return Err(Error::UnsupportedProtocol(
                "WireGuard 暂不支持链式代理".into(),
            ));
        }
        return singbox_wireguard_config(node, s);
    }

    let mut outbound = singbox_outbound(node)?;
    if let Some(iface) = s.bind_interface.as_deref().filter(|x| !x.is_empty()) {
        outbound["bind_interface"] = json!(iface);
    }
    if s.fragment && outbound.get("tls").is_some() {
        outbound["tls"]["fragment"] = json!(true);
    }

    // 链式代理：app -> prev -> selected -> next -> target
    let mut outbounds: Vec<Value> = Vec::new();
    if let Some(next) = next.filter(|n| n.id != node.id) {
        let mut n = singbox_outbound(next)?;
        n["tag"] = json!("proxy");
        n["detour"] = json!("chain-node");
        outbounds.push(n);
        outbound["tag"] = json!("chain-node");
    } else {
        outbound["tag"] = json!("proxy");
    }
    if let Some(prev) = prev.filter(|n| n.id != node.id) {
        outbound["detour"] = json!("prev");
        let mut p = singbox_outbound(prev)?;
        p["tag"] = json!("prev");
        outbounds.push(p);
    }
    outbounds.push(outbound);
    outbounds.push(json!({ "type": "direct", "tag": "direct" }));
    outbounds.push(json!({ "type": "block", "tag": "block" }));

    let inbounds = singbox_inbounds(s);

    let final_out = match s.mode {
        RouteMode::Direct => "direct",
        RouteMode::Global => "proxy",
        RouteMode::Rule => s.routing.final_action.outbound(),
    };
    let (rules, rule_sets) = singbox_route(s);

    let mut config = json!({
        "log": {
            "level": s.log_level,
            "timestamp": true,
        },
        "inbounds": inbounds,
        "outbounds": outbounds,
        "route": {
            "rules": rules,
            "final": final_out,
            "auto_detect_interface": s.bind_interface.is_none(),
        },
        "experimental": {
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", s.api_port),
                "secret": "",
            },
        },
    });
    if !rule_sets.is_empty() {
        config["route"]["rule_set"] = Value::Array(rule_sets);
    }
    if s.dns.enabled {
        config["dns"] = singbox_dns(s);
        // sing-box 1.12+ 要求显式指定默认域名解析器
        config["route"]["default_domain_resolver"] = json!("local");
    }

    serde_json::to_string_pretty(&config).map_err(Error::Json)
}

fn singbox_inbounds(s: &Settings) -> Vec<Value> {
    let mut mixed = json!({
        "type": "mixed",
        "tag": "mixed-in",
        "listen": s.listen_addr(),
        "listen_port": s.mixed_port,
    });
    if let (Some(user), Some(pass)) = (
        s.auth_user.as_deref().filter(|x| !x.is_empty()),
        s.auth_pass.as_deref().filter(|x| !x.is_empty()),
    ) {
        mixed["users"] = json!([{ "username": user, "password": pass }]);
    }
    let mut inbounds = vec![mixed];

    if let Some(lan_port) = s.lan_bind_port() {
        let mut lan = json!({
            "type": "mixed",
            "tag": "lan-in",
            "listen": "0.0.0.0",
            "listen_port": lan_port,
        });
        if let (Some(user), Some(pass)) = (
            s.auth_user.as_deref().filter(|x| !x.is_empty()),
            s.auth_pass.as_deref().filter(|x| !x.is_empty()),
        ) {
            lan["users"] = json!([{ "username": user, "password": pass }]);
        }
        inbounds.push(lan);
    }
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

    inbounds
}

/// WireGuard 在 sing-box 1.11+ 是 endpoint 而不是 outbound。
fn singbox_wg_endpoint(node: &Node) -> Result<Value> {
    let extra = &node.extra;
    let private_key = extra
        .get("wg_private_key")
        .and_then(|v| v.as_str())
        .or(node.password.as_deref())
        .filter(|s| !s.is_empty())
        .ok_or(Error::MissingField("private key"))?
        .to_string();
    let public_key = extra
        .get("wg_public_key")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or(Error::MissingField("publickey"))?
        .to_string();

    let mut peer = json!({
        "address": node.server,
        "port": node.port,
        "public_key": public_key,
        "allowed_ips": ["0.0.0.0/0", "::/0"],
    });
    if let Some(psk) = extra.get("wg_preshared_key").and_then(|v| v.as_str()) {
        if !psk.is_empty() {
            peer["pre_shared_key"] = json!(psk);
        }
    }
    if let Some(reserved) = extra.get("wg_reserved").and_then(|v| v.as_str()) {
        let nums: Vec<u8> = reserved
            .split(',')
            .filter_map(|s| s.trim().parse::<u8>().ok())
            .collect();
        if nums.len() == 3 {
            peer["reserved"] = json!(nums);
        }
    }

    let address = extra
        .get("wg_address")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::MissingField("address"))?;
    let addrs: Vec<String> = address
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut endpoint = json!({
        "type": "wireguard",
        "tag": "proxy",
        "address": addrs,
        "private_key": private_key,
        "peers": [peer],
    });
    if let Some(mtu) = extra.get("wg_mtu").and_then(|v| v.as_u64()) {
        endpoint["mtu"] = json!(mtu);
    }
    Ok(endpoint)
}

fn singbox_wireguard_config(node: &Node, s: &Settings) -> Result<String> {
    let endpoint = singbox_wg_endpoint(node)?;
    let final_out = match s.mode {
        RouteMode::Direct => "direct",
        RouteMode::Global => "proxy",
        RouteMode::Rule => s.routing.final_action.outbound(),
    };
    let (rules, rule_sets) = singbox_route(s);

    let mut config = json!({
        "log": { "level": s.log_level, "timestamp": true },
        "inbounds": singbox_inbounds(s),
        "endpoints": [endpoint],
        "outbounds": [
            { "type": "direct", "tag": "direct" },
            { "type": "block", "tag": "block" }
        ],
        "route": {
            "rules": rules,
            "final": final_out,
            "auto_detect_interface": s.bind_interface.is_none(),
        },
        "experimental": {
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", s.api_port),
                "secret": "",
            },
        },
    });
    if !rule_sets.is_empty() {
        config["route"]["rule_set"] = Value::Array(rule_sets);
    }
    if s.dns.enabled {
        config["dns"] = singbox_dns(s);
        config["route"]["default_domain_resolver"] = json!("local");
    }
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
            return Err(Error::UnsupportedProtocol(
                "WireGuard 只能作为主节点（sing-box endpoint），不支持链式".into(),
            ));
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
        // mihomo 1.19 实测不支持 shadowtls
        CoreKind::Mihomo => !matches!(protocol, Protocol::ShadowTls),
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
        let has_tun = v["inbounds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "tun");
        assert!(has_tun, "TUN 入站缺失: {}", v["inbounds"]);
    }

    #[test]
    fn wireguard_singbox_endpoint_and_mihomo_proxy() {
        let node = crate::link::parse_link(
            "wireguard://yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=@162.159.192.1:2408?publickey=bmXOC%2BF1FxEMF9dyiK2H5%2F1SUtzH0JuVo51h2wPfgyo%3D&address=172.16.0.2%2F32&mtu=1280&reserved=0,0,0#WG",
        )
        .unwrap()
        .remove(0);
        let s = Settings::default();

        let sb: Value = serde_json::from_str(&singbox_config(&node, &s).unwrap()).unwrap();
        let ep = &sb["endpoints"][0];
        assert_eq!(ep["type"], "wireguard");
        assert_eq!(ep["tag"], "proxy");
        assert_eq!(ep["peers"][0]["address"], "162.159.192.1");
        assert_eq!(ep["peers"][0]["reserved"], json!([0, 0, 0]));
        assert_eq!(sb["route"]["final"], "proxy");

        let mh = mihomo_config(&node, &s).unwrap();
        assert!(mh.contains("type: wireguard"), "{mh}");
        assert!(mh.contains("private-key:"));
        assert!(mh.contains("public-key:"));
        assert!(mh.contains("ip: 172.16.0.2"));
        assert!(mh.contains("reserved:"));
    }

    #[test]
    fn default_lan_port_is_2080() {
        // 默认 lan_port=2080，但 allow_lan 关闭时不应建 LAN 入站（v2rayN 语义）。
        let mut s = Settings::default();
        assert_eq!(s.lan_port, Some(2080));
        let v: Value = serde_json::from_str(&singbox_config(&vless_node(), &s).unwrap()).unwrap();
        assert!(
            !v["inbounds"].as_array().unwrap().iter().any(|i| i["tag"] == "lan-in"),
            "allow_lan=false 时不应有 lan-in"
        );

        // 打开允许局域网后：专用 2080 监听 0.0.0.0，主端口仍只在本机。
        s.allow_lan = true;
        let v: Value = serde_json::from_str(&singbox_config(&vless_node(), &s).unwrap()).unwrap();
        let inbounds = v["inbounds"].as_array().unwrap();
        let lan = inbounds.iter().find(|i| i["tag"] == "lan-in").expect("缺少 lan-in");
        assert_eq!(lan["listen"], "0.0.0.0");
        assert_eq!(lan["listen_port"], 2080);
        let mixed = inbounds.iter().find(|i| i["tag"] == "mixed-in").expect("缺少 mixed-in");
        assert_eq!(mixed["listen"], "127.0.0.1");

        let x: Value = serde_json::from_str(&xray_config(&vless_node(), &s).unwrap()).unwrap();
        let xin = x["inbounds"].as_array().unwrap();
        let lan = xin.iter().find(|i| i["tag"] == "lan-socks").expect("Xray 缺少 lan-socks");
        assert_eq!(lan["port"], 2080);
        assert_eq!(lan["listen"], "0.0.0.0");

        let m: Value = serde_yaml::from_str(&mihomo_config(&vless_node(), &s).unwrap()).unwrap();
        let lan = m["listeners"]
            .as_array()
            .expect("mihomo 缺少 listeners")
            .iter()
            .find(|i| i["name"] == "lan-mixed")
            .expect("mihomo 缺少 lan-mixed");
        assert_eq!(lan["port"], 2080);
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
    xray_config_chain(node, None, None, s)
}

pub fn xray_config_chain(
    node: &Node,
    prev: Option<&Node>,
    next: Option<&Node>,
    s: &Settings,
) -> Result<String> {
    // Xray 的 geosite/geoip 规则必须有数据文件，否则内核会拒绝启动。
    // 与其生成一份跑不起来的配置，不如明确告诉用户先更新 geo。
    if !s.ruleset_dir.is_empty() {
        let geo_dir = std::path::Path::new(&s.ruleset_dir)
            .parent()
            .map(|p| p.join("geo"))
            .unwrap_or_else(|| std::path::PathBuf::from("geo"));
        let has_geosite = geo_dir.join("geosite.dat").is_file();
        let has_geoip = geo_dir.join("geoip.dat").is_file();
        let enabled = s.routing.rules.iter().filter(|r| r.enabled);
        let needs_geosite = s.routing.block_ads
            || s.routing.cn_direct
            || enabled
                .clone()
                .any(|r| r.domains.iter().any(|d| d.trim().starts_with("geosite:")));
        let needs_geoip = s.routing.cn_direct
            || enabled.into_iter().any(|r| r.ip_cidrs.iter().any(|i| i.trim().starts_with("geoip:")));
        if (needs_geosite && !has_geosite) || (needs_geoip && !has_geoip) {
            return Err(Error::Other(
                "Xray 需要 geosite.dat/geoip.dat：请先运行 `proxytui geo-update` 或在 TUI 里更新 Geo"
                    .into(),
            ));
        }
    }

    let mut outbound = xray_outbound(node)?;
    let http_port = s.mixed_port.saturating_add(1);

    let mut inbounds = vec![
        json!({
            "tag": "socks-in",
            "listen": s.listen_addr(),
            "port": s.mixed_port,
            "sniffing": {
                "enabled": s.sniff,
                "destOverride": s.sniff_types,
                "routeOnly": s.route_only
            },
            "protocol": "socks",
            "settings": {
                "udp": s.udp,
                "auth": if s.auth_user.is_some() { "password" } else { "noauth" },
                "accounts": s.auth_user.as_ref().map(|u| vec![json!({
                    "user": u,
                    "pass": s.auth_pass.clone().unwrap_or_default()
                })]).unwrap_or_default()
            }
        }),
        json!({
            "tag": "http-in",
            "listen": s.listen_addr(),
            "port": http_port,
            "sniffing": {
                "enabled": s.sniff,
                "destOverride": s.sniff_types,
                "routeOnly": s.route_only
            },
            "protocol": "http",
            "settings": {
                "accounts": s.auth_user.as_ref().map(|u| vec![json!({
                    "user": u,
                    "pass": s.auth_pass.clone().unwrap_or_default()
                })]).unwrap_or_default()
            }
        }),
    ];
    if let Some(lan_port) = s.lan_bind_port() {
        inbounds.push(json!({
            "tag": "lan-socks",
            "listen": "0.0.0.0",
            "port": lan_port,
            "protocol": "socks",
            "settings": {
                "udp": s.udp,
                "auth": if s.auth_user.is_some() { "password" } else { "noauth" },
                "accounts": s.auth_user.as_ref().map(|u| vec![json!({
                    "user": u,
                    "pass": s.auth_pass.clone().unwrap_or_default()
                })]).unwrap_or_default()
            }
        }));
    }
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

    let mut outbounds: Vec<Value> = Vec::new();
    if let Some(next) = next.filter(|n| n.id != node.id) {
        let mut n = xray_outbound(next)?;
        n["tag"] = json!("proxy");
        n["proxySettings"] = json!({ "tag": "chain-node" });
        outbounds.push(n);
        outbound["tag"] = json!("chain-node");
    } else {
        outbound["tag"] = json!("proxy");
    }
    if let Some(prev) = prev.filter(|n| n.id != node.id) {
        outbound["proxySettings"] = json!({ "tag": "prev" });
        let mut p = xray_outbound(prev)?;
        p["tag"] = json!("prev");
        outbounds.push(p);
    }
    outbounds.push(outbound);
    outbounds.push(json!({ "tag": "direct", "protocol": "freedom" }));
    outbounds.push(json!({ "tag": "block", "protocol": "blackhole" }));

    let rules = xray_rules(s);

    let mut config = json!({
        "log": { "loglevel": if s.log_level == "warn" { "warning" } else { &s.log_level } },
        "inbounds": inbounds,
        "outbounds": outbounds,
        "routing": {
            "domainStrategy": if s.mode == RouteMode::Rule { s.domain_strategy.xray() } else { "AsIs" },
            "rules": rules,
        }
    });
    if let Some(iface) = s.bind_interface.as_deref().filter(|x| !x.is_empty()) {
        if let Some(stream) = config["outbounds"][0].get_mut("streamSettings") {
            stream["sockopt"] = json!({ "interface": iface });
        } else {
            config["outbounds"][0]["streamSettings"] = json!({ "sockopt": { "interface": iface } });
        }
    }
    if s.dns.enabled {
        config["dns"] = xray_dns(s);
    }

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
    mihomo_config_chain(node, None, None, s)
}

pub fn mihomo_config_chain(
    node: &Node,
    prev: Option<&Node>,
    next: Option<&Node>,
    s: &Settings,
) -> Result<String> {
    let mut proxy = mihomo_proxy(node)?;
    let mut proxies_list: Vec<Value> = Vec::new();
    if let Some(next) = next.filter(|n| n.id != node.id) {
        let mut n = mihomo_proxy(next)?;
        n["name"] = json!("proxy");
        n["dialer-proxy"] = json!("chain-node");
        proxies_list.push(n);
        proxy["name"] = json!("chain-node");
    } else {
        proxy["name"] = json!("proxy");
    }
    if let Some(prev) = prev.filter(|n| n.id != node.id) {
        proxy["dialer-proxy"] = json!("prev");
        let mut p = mihomo_proxy(prev)?;
        p["name"] = json!("prev");
        proxies_list.push(p);
    }
    proxies_list.push(proxy);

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
    root.insert("log-level".into(), json!(if s.log_level == "warn" { "warning" } else { &s.log_level }));
    root.insert("ipv6".into(), json!(true));
    // 限速只有 mihomo 有全局开关；sing-box / Xray 没有等价项。
    if s.up_kbps > 0 {
        root.insert("up".into(), json!(s.up_kbps));
    }
    if s.down_kbps > 0 {
        root.insert("down".into(), json!(s.down_kbps));
    }
    if let (Some(user), Some(pass)) = (
        s.auth_user.as_deref().filter(|x| !x.is_empty()),
        s.auth_pass.as_deref().filter(|x| !x.is_empty()),
    ) {
        root.insert("authentication".into(), json!([format!("{user}:{pass}")]));
    }
    if let Some(iface) = s.bind_interface.as_deref().filter(|x| !x.is_empty()) {
        root.insert("interface-name".into(), json!(iface));
    }
    if let Some(lan_port) = s.lan_bind_port() {
        let mut listener = json!({
            "name": "lan-mixed",
            "type": "mixed",
            "port": lan_port,
            "listen": "0.0.0.0",
        });
        if let (Some(user), Some(pass)) = (
            s.auth_user.as_deref().filter(|x| !x.is_empty()),
            s.auth_pass.as_deref().filter(|x| !x.is_empty()),
        ) {
            listener["users"] = json!([{ "username": user, "password": pass }]);
        }
        root.insert("listeners".into(), json!([listener]));
    }
    root.insert(
        "external-controller".into(),
        json!(format!("127.0.0.1:{}", s.api_port)),
    );
    root.insert("secret".into(), json!(""));
    root.insert("proxies".into(), Value::Array(proxies_list));
    root.insert(
        "proxy-groups".into(),
        json!([{
            "name": "PROXY",
            "type": "select",
            "proxies": ["proxy", "DIRECT"]
        }]),
    );
    if s.sniff {
        let mut sniff = Map::new();
        if s.sniff_types.iter().any(|t| t == "http") {
            sniff.insert(
                "HTTP".into(),
                json!({ "ports": ["80", "8080-8880"], "override-destination": true }),
            );
        }
        if s.sniff_types.iter().any(|t| t == "tls") {
            sniff.insert("TLS".into(), json!({ "ports": ["443", "8443"] }));
        }
        if s.sniff_types.iter().any(|t| t == "quic") {
            sniff.insert("QUIC".into(), json!({ "ports": ["443", "8443"] }));
        }
        root.insert(
            "sniffer".into(),
            json!({ "enable": true, "sniff": Value::Object(sniff) }),
        );
    }
    root.insert("rules".into(), Value::Array(mihomo_rules(s)));
    // DNS 设置对 mihomo 同样生效：直连 DNS 走 nameserver，远程 DoH 作为 fallback。
    // fake-ip 只在显式开启时启用，避免默认改变解析行为。
    if s.dns.enabled {
        let mut dns = Map::new();
        dns.insert("enable".into(), json!(true));
        dns.insert("ipv6".into(), json!(true));
        if !s.dns.direct.is_empty() {
            dns.insert("nameserver".into(), json!([s.dns.direct]));
            dns.insert("proxy-server-nameserver".into(), json!([s.dns.direct]));
        }
        if !s.dns.remote.is_empty() {
            dns.insert("fallback".into(), json!([s.dns.remote]));
            dns.insert("fallback-filter".into(), json!({ "geoip": true }));
        }
        // fake-ip 只有在 TUN 开启时才有意义（否则返回的地址没人接管）
        if s.dns.fake_ip && s.tun.enabled {
            dns.insert("enhanced-mode".into(), json!("fake-ip"));
            dns.insert("fake-ip-range".into(), json!(s.dns.fake_ip_range));
        }
        root.insert("dns".into(), Value::Object(dns));
    }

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
        Protocol::Shadowsocks => {
            m.insert(
                "cipher".into(),
                json!(require(node.cipher.as_deref(), "cipher")?),
            );
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
        }
        Protocol::ShadowsocksR => {
            m.insert(
                "cipher".into(),
                json!(require(node.cipher.as_deref(), "cipher")?),
            );
            m.insert(
                "password".into(),
                json!(require(node.password.as_deref(), "password")?),
            );
            // mihomo 的 ssr 必须显式给出 obfs/protocol，否则直接拒收
            let obfs = node
                .extra
                .get("ssr_obfs")
                .and_then(|v| v.as_str())
                .unwrap_or("plain");
            let protocol = node
                .extra
                .get("ssr_protocol")
                .and_then(|v| v.as_str())
                .unwrap_or("origin");
            m.insert("obfs".into(), json!(obfs));
            m.insert("protocol".into(), json!(protocol));
            if let Some(p) = node.extra.get("ssr_obfs-param").and_then(|v| v.as_str()) {
                if !p.is_empty() {
                    m.insert("obfs-param".into(), json!(p));
                }
            }
            if let Some(p) = node
                .extra
                .get("ssr_protocol-param")
                .and_then(|v| v.as_str())
            {
                if !p.is_empty() {
                    m.insert("protocol-param".into(), json!(p));
                }
            }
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
            let extra = &node.extra;
            let private_key = extra
                .get("wg_private_key")
                .and_then(|v| v.as_str())
                .or(node.password.as_deref())
                .filter(|s| !s.is_empty())
                .ok_or(Error::MissingField("private key"))?;
            let public_key = extra
                .get("wg_public_key")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or(Error::MissingField("publickey"))?;
            let address = extra
                .get("wg_address")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or(Error::MissingField("address"))?;
            let ip = address
                .split(',')
                .next()
                .unwrap_or("")
                .trim()
                .trim_end_matches("/32")
                .trim_end_matches("/128")
                .to_string();
            m.insert("private-key".into(), json!(private_key));
            m.insert("public-key".into(), json!(public_key));
            m.insert("ip".into(), json!(ip));
            m.insert("udp".into(), json!(true));
            if let Some(psk) = extra.get("wg_preshared_key").and_then(|v| v.as_str()) {
                if !psk.is_empty() {
                    m.insert("pre-shared-key".into(), json!(psk));
                }
            }
            if let Some(mtu) = extra.get("wg_mtu").and_then(|v| v.as_u64()) {
                m.insert("mtu".into(), json!(mtu));
            }
            if let Some(reserved) = extra.get("wg_reserved").and_then(|v| v.as_str()) {
                let nums: Vec<u8> = reserved
                    .split(',')
                    .filter_map(|s| s.trim().parse::<u8>().ok())
                    .collect();
                if nums.len() == 3 {
                    m.insert("reserved".into(), json!(nums));
                }
            }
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

// ================================================================ routing helpers

fn rule_outbound(action: RouteAction) -> &'static str {
    action.outbound()
}

fn is_rule_mode(s: &Settings) -> bool {
    s.mode == RouteMode::Rule
}

fn split_suffix(d: &str) -> String {
    d.trim_start_matches("*.").trim_start_matches('.').to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DomainEntry {
    Geosite(String),
    Keyword(String),
    Regex(String),
    Full(String),
    Suffix(String),
}

/// 统一解析域名规则：geosite:/keyword:/regexp:/full:/domain:/通配/普通域名。
fn parse_domain_entry(raw: &str) -> Option<DomainEntry> {
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() {
        return None;
    }
    if let Some(v) = d.strip_prefix("geosite:") {
        return Some(DomainEntry::Geosite(v.to_string()));
    }
    if let Some(v) = d.strip_prefix("keyword:") {
        return Some(DomainEntry::Keyword(v.to_string()));
    }
    if let Some(v) = d
        .strip_prefix("regexp:")
        .or_else(|| d.strip_prefix("regex:"))
    {
        return Some(DomainEntry::Regex(v.to_string()));
    }
    if let Some(v) = d.strip_prefix("full:") {
        return Some(DomainEntry::Full(v.to_string()));
    }
    if let Some(v) = d.strip_prefix("domain:") {
        return Some(DomainEntry::Suffix(split_suffix(v)));
    }
    Some(DomainEntry::Suffix(split_suffix(&d)))
}

/// rule-set 标签在 sing-box 里必须唯一：自定义规则与内置开关可能引用同一个集合。
fn push_set_once(sets: &mut Vec<Value>, set: Value, tag: &str) {
    let exists = sets
        .iter()
        .any(|x| x.get("tag").and_then(|t| t.as_str()) == Some(tag));
    if !exists {
        sets.push(set);
    }
}

fn singbox_route(s: &Settings) -> (Vec<Value>, Vec<Value>) {
    let mut rules = Vec::new();
    if s.sniff {
        rules.push(json!({ "action": "sniff" }));
    }
    rules.push(json!({ "ip_is_private": true, "outbound": "direct" }));
    let mut sets: Vec<Value> = Vec::new();
    let dir = std::path::Path::new(&s.ruleset_dir);
    let cn_sets = s.routing.cn_direct
        && dir.join("geosite-cn.srs").exists()
        && dir.join("geoip-cn.srs").exists();

    if !is_rule_mode(s) {
        return (rules, sets);
    }

    for r in &s.routing.rules {
        if !r.enabled {
            continue;
        }
        let mut m = Map::new();
        let mut suffixes = Vec::new();
        let mut keywords = Vec::new();
        let mut regexes = Vec::new();
        let mut exact = Vec::new();
        let mut cidrs = Vec::new();
        let mut set_tags: Vec<String> = Vec::new();

        for d in &r.domains {
            match parse_domain_entry(d) {
                Some(DomainEntry::Geosite(name)) => {
                    let tag = format!("geosite-{name}");
                    let path = dir.join(format!("{tag}.srs"));
                    if path.exists() {
                        if !sets.iter().any(|x| x.get("tag").and_then(|t| t.as_str()) == Some(&tag)) {
                            sets.push(json!({
                                "type": "local", "tag": tag, "format": "binary",
                                "path": path.to_string_lossy()
                            }));
                        }
                        set_tags.push(tag);
                    }
                }
                Some(DomainEntry::Keyword(k)) => keywords.push(k),
                Some(DomainEntry::Regex(re)) => regexes.push(re),
                Some(DomainEntry::Full(f)) => exact.push(f),
                Some(DomainEntry::Suffix(suffix)) => suffixes.push(suffix),
                None => {}
            }
        }

        for ip in &r.ip_cidrs {
            let ip = ip.trim();
            if let Some(name) = ip.strip_prefix("geoip:") {
                let tag = format!("geoip-{name}");
                let path = dir.join(format!("{tag}.srs"));
                if path.exists() {
                    if !sets.iter().any(|x| x.get("tag").and_then(|t| t.as_str()) == Some(&tag)) {
                        sets.push(json!({
                            "type": "local", "tag": tag, "format": "binary",
                            "path": path.to_string_lossy()
                        }));
                    }
                    set_tags.push(tag);
                }
            } else if !ip.is_empty() {
                cidrs.push(ip.to_string());
            }
        }

        suffixes.sort();
        suffixes.dedup();
        keywords.sort();
        keywords.dedup();
        regexes.sort();
        regexes.dedup();
        exact.sort();
        exact.dedup();
        if !suffixes.is_empty() {
            m.insert("domain_suffix".into(), json!(suffixes));
        }
        if !keywords.is_empty() {
            m.insert("domain_keyword".into(), json!(keywords));
        }
        if !regexes.is_empty() {
            m.insert("domain_regex".into(), json!(regexes));
        }
        if !exact.is_empty() {
            m.insert("domain".into(), json!(exact));
        }
        if !cidrs.is_empty() {
            m.insert("ip_cidr".into(), json!(cidrs));
        }
        if !set_tags.is_empty() {
            m.insert("rule_set".into(), json!(set_tags));
        }

        let mut ports: Vec<u16> = Vec::new();
        let mut ranges: Vec<String> = Vec::new();
        for p in &r.ports {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            if let Some((a, b)) = p.split_once('-') {
                ranges.push(format!("{}:{}", a.trim(), b.trim()));
            } else if let Ok(n) = p.parse::<u16>() {
                ports.push(n);
            }
        }
        if !ports.is_empty() {
            m.insert("port".into(), json!(ports));
        }
        if !ranges.is_empty() {
            m.insert("port_range".into(), json!(ranges));
        }
        if let Some(proc_name) = r.process.as_deref().filter(|x| !x.is_empty()) {
            m.insert("process_name".into(), json!([proc_name]));
        }

        if m.is_empty() {
            continue;
        }
        m.insert("outbound".into(), json!(rule_outbound(r.action)));
        rules.push(Value::Object(m));
    }

    // 广告拦截在自定义规则之后、“绕过大陆”之前
    let ads_path = dir.join("geosite-category-ads-all.srs");
    if s.routing.block_ads && ads_path.exists() {
        push_set_once(
            &mut sets,
            json!({
                "type": "local", "tag": "geosite-category-ads-all", "format": "binary",
                "path": ads_path.to_string_lossy()
            }),
            "geosite-category-ads-all",
        );
        rules.push(json!({ "rule_set": ["geosite-category-ads-all"], "outbound": "block" }));
    }

    // 自定义规则优先于“绕过大陆”，允许用户覆盖国内域名/IP 的处理
    if cn_sets {
        push_set_once(
            &mut sets,
            json!({
                "type": "local", "tag": "geosite-cn", "format": "binary",
                "path": dir.join("geosite-cn.srs").to_string_lossy()
            }),
            "geosite-cn",
        );
        push_set_once(
            &mut sets,
            json!({
                "type": "local", "tag": "geoip-cn", "format": "binary",
                "path": dir.join("geoip-cn.srs").to_string_lossy()
            }),
            "geoip-cn",
        );
        rules.push(json!({ "rule_set": ["geosite-cn", "geoip-cn"], "outbound": "direct" }));
    }

    (rules, sets)
}

fn singbox_dns(s: &Settings) -> Value {
    let mut servers = Vec::new();
    if !s.dns.bootstrap.is_empty() {
        servers.push(json!({
            "type": "udp", "tag": "bootstrap", "server": s.dns.bootstrap
        }));
    }
    if !s.dns.direct.is_empty() {
        servers.push(dns_server_json(&s.dns.direct, "local", None));
    }
    if !s.dns.remote.is_empty() {
        servers.push(dns_server_json(&s.dns.remote, "remote", Some("proxy")));
    }
    let dir = std::path::Path::new(&s.ruleset_dir);
    let fakeip_ok = s.dns.fake_ip
        && s.tun.enabled
        && s.routing.cn_direct
        && dir.join("geosite-cn.srs").exists();
    if fakeip_ok {
        servers.push(json!({
            "type": "fakeip",
            "tag": "fakeip",
            "inet4_range": s.dns.fake_ip_range,
            "inet6_range": "fc00::/18"
        }));
    }

    let mut rules: Vec<Value> = Vec::new();
    if fakeip_ok {
        rules.push(json!({ "rule_set": ["geosite-cn"], "server": "local" }));
        rules.push(json!({
            "invert": true,
            "rule_set": ["geosite-cn"],
            "server": "fakeip"
        }));
    }
    if s.dns.block_aaaa {
        rules.push(json!({ "query_type": ["AAAA"], "action": "reject" }));
    }

    let mut dns = json!({
        "servers": servers,
        "final": "remote",
        "strategy": "prefer_ipv4",
    });
    if !rules.is_empty() {
        dns["rules"] = Value::Array(rules);
    }
    dns
}

fn dns_server_json(addr: &str, tag: &str, detour: Option<&str>) -> Value {
    let mut v = if let Some(rest) = addr.strip_prefix("https://") {
        let (host, path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{p}")),
            None => (rest, "/dns-query".to_string()),
        };
        json!({ "type": "https", "tag": tag, "server": host, "path": path })
    } else if let Some(rest) = addr.strip_prefix("tls://") {
        json!({ "type": "tls", "tag": tag, "server": rest })
    } else {
        let host = addr.strip_prefix("udp://").unwrap_or(addr);
        json!({ "type": "udp", "tag": tag, "server": host })
    };
    if let Some(detour) = detour {
        v["detour"] = json!(detour);
    }
    v
}

/// geo 文件是否就绪（ruleset_dir 的同级 geo 目录）。
fn geo_file_exists(s: &Settings, name: &str) -> bool {
    std::path::Path::new(&s.ruleset_dir)
        .parent()
        .map(|p| p.join("geo").join(name))
        .map(|p| p.is_file())
        .unwrap_or(false)
}

fn xray_rules(s: &Settings) -> Vec<Value> {
    if s.mode == RouteMode::Direct {
        return vec![json!({
            "type": "field", "network": "tcp,udp", "outboundTag": "direct"
        })];
    }
    if s.mode == RouteMode::Global {
        return vec![];
    }

    // 不依赖 geo 文件：私网直连用显式 CIDR（否则干净环境下 Xray 直接启动失败）
    let mut rules = vec![json!({
        "type": "field",
        "ip": [
            "127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16",
            "::1/128", "fc00::/7", "fe80::/10"
        ],
        "outboundTag": "direct"
    })];
    for r in &s.routing.rules {
        if !r.enabled {
            continue;
        }
        let mut m = Map::new();
        m.insert("type".into(), json!("field"));

        let mut domains: Vec<String> = r
            .domains
            .iter()
            .filter_map(|d| match parse_domain_entry(d)? {
                DomainEntry::Geosite(name) => Some(format!("geosite:{name}")),
                DomainEntry::Keyword(k) => Some(format!("keyword:{k}")),
                DomainEntry::Regex(re) => Some(format!("regexp:{re}")),
                DomainEntry::Full(f) => Some(format!("full:{f}")),
                DomainEntry::Suffix(suffix) => Some(format!("domain:{suffix}")),
            })
            .collect();
        domains.sort();
        domains.dedup();
        if !domains.is_empty() {
            m.insert("domain".into(), json!(domains));
        }
        if !r.ip_cidrs.is_empty() {
            m.insert("ip".into(), json!(r.ip_cidrs));
        }
        if !r.ports.is_empty() {
            m.insert("port".into(), json!(r.ports.join(",")));
        }
        if let Some(proc_name) = r.process.as_deref().filter(|x| !x.is_empty()) {
            m.insert("process".into(), json!([proc_name]));
        }
        if m.len() == 1 {
            continue;
        }
        m.insert("outboundTag".into(), json!(rule_outbound(r.action)));
        rules.push(Value::Object(m));
    }

    // 内置 geo 规则只在 geo 文件就绪时下发，避免干净环境启动失败
    let has_geosite = geo_file_exists(s, "geosite.dat");
    let has_geoip = geo_file_exists(s, "geoip.dat");
    if s.routing.block_ads && has_geosite {
        rules.push(json!({
            "type": "field",
            "domain": ["geosite:category-ads-all"],
            "outboundTag": "block"
        }));
    }
    if s.routing.cn_direct && has_geosite {
        rules.push(json!({
            "type": "field", "domain": ["geosite:cn"], "outboundTag": "direct"
        }));
    }
    if s.routing.cn_direct && has_geoip {
        rules.push(json!({
            "type": "field", "ip": ["geoip:cn"], "outboundTag": "direct"
        }));
    }
    rules
}

fn xray_dns(s: &Settings) -> Value {
    let mut servers = Vec::new();
    if !s.dns.bootstrap.is_empty() {
        servers.push(json!(s.dns.bootstrap));
    }
    if !s.dns.direct.is_empty() {
        servers.push(json!({
            "address": s.dns.direct,
            "domains": ["geosite:cn"],
            "expectIPs": ["geoip:cn"]
        }));
    }
    if !s.dns.remote.is_empty() {
        servers.push(json!(s.dns.remote));
    }
    let mut dns = json!({
        "servers": servers,
        "queryStrategy": if s.dns.block_aaaa { "UseIPv4" } else { "UseIP" }
    });
    if s.dns.parallel_query {
        dns["parallelQuery"] = json!(true);
    }
    if s.dns.serve_stale {
        dns["serveStale"] = json!(true);
        dns["serveStaleTTL"] = json!(3600);
    }
    dns
}

fn mihomo_action(action: RouteAction) -> &'static str {
    match action {
        RouteAction::Proxy => "PROXY",
        RouteAction::Direct => "DIRECT",
        RouteAction::Block => "REJECT",
    }
}

fn mihomo_rules(s: &Settings) -> Vec<Value> {
    if s.mode == RouteMode::Direct {
        return vec![json!("MATCH,DIRECT")];
    }
    if s.mode == RouteMode::Global {
        return vec![json!("MATCH,PROXY")];
    }

    let mut rules: Vec<Value> = vec![json!("GEOIP,PRIVATE,DIRECT")];
    for r in &s.routing.rules {
        if !r.enabled {
            continue;
        }
        let action = mihomo_action(r.action);
        // mihomo 的逻辑规则不支持 GEOSITE/GEOIP 作为子规则（实测 1.19.32 报错），
        // 所以可组合的条件走 AND，geo 条件仍单独成条。
        let mut atoms: Vec<String> = Vec::new();
        let mut geos: Vec<String> = Vec::new();

        for d in &r.domains {
            match parse_domain_entry(d) {
                Some(DomainEntry::Geosite(name)) => geos.push(format!("GEOSITE,{name}")),
                Some(DomainEntry::Keyword(k)) => atoms.push(format!("DOMAIN-KEYWORD,{k}")),
                Some(DomainEntry::Regex(re)) => atoms.push(format!("DOMAIN-REGEX,{re}")),
                Some(DomainEntry::Full(f)) => atoms.push(format!("DOMAIN,{f}")),
                Some(DomainEntry::Suffix(suffix)) => atoms.push(format!("DOMAIN-SUFFIX,{suffix}")),
                None => {}
            }
        }
        for ip in &r.ip_cidrs {
            let ip = ip.trim();
            if ip.is_empty() {
                continue;
            }
            if let Some(name) = ip.strip_prefix("geoip:") {
                geos.push(format!("GEOIP,{}", name.to_uppercase()));
            } else {
                atoms.push(format!("IP-CIDR,{ip},no-resolve"));
            }
        }
        for p in &r.ports {
            let p = p.trim();
            if !p.is_empty() {
                atoms.push(format!("DST-PORT,{p}"));
            }
        }
        if let Some(proc_name) = r.process.as_deref().filter(|x| !x.is_empty()) {
            atoms.push(format!("PROCESS-NAME,{proc_name}"));
        }

        // 与 sing-box 对齐：同一规则里的多个条件取交集（AND），而不是逐条 OR。
        match atoms.len() {
            0 => {}
            1 => rules.push(json!(format!("{},{}", atoms[0], action))),
            _ => {
                let inner = atoms
                    .iter()
                    .map(|a| format!("({a})"))
                    .collect::<Vec<_>>()
                    .join(",");
                rules.push(json!(format!("AND,({inner}),{action}")));
            }
        }
        for g in geos {
            rules.push(json!(format!("{g},{action}")));
        }
    }

    // 广告拦截在自定义规则之后、“绕过大陆”之前
    if s.routing.block_ads {
        rules.push(json!("GEOSITE,category-ads-all,REJECT"));
    }

    // 自定义规则优先，最后才是绕过大陆
    if s.routing.cn_direct {
        rules.push(json!("GEOSITE,cn,DIRECT"));
        rules.push(json!("GEOIP,CN,DIRECT"));
    }
    rules.push(json!(format!("MATCH,{}", mihomo_action(s.routing.final_action))));
    rules
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn custom_rule_maps_to_all_cores() {
        let mut s = Settings::default();
        s.routing.cn_direct = false;
        s.routing.rules.push(crate::settings::RouteRule {
            name: "ads".into(),
            enabled: true,
            action: RouteAction::Block,
            domains: vec!["keyword:ads".into(), "*.doubleclick.net".into()],
            ip_cidrs: vec!["10.0.0.0/8".into()],
            ports: vec!["443".into()],
            process: None,
        });
        let node = crate::link::parse_link(
            "trojan://pw@example.com:443?sni=example.com#n",
        )
        .unwrap()
        .remove(0);

        let sb: Value = serde_json::from_str(&singbox_config(&node, &s).unwrap()).unwrap();
        let sb_rules = sb["route"]["rules"].as_array().unwrap();
        assert!(sb_rules.iter().any(|r| r["domain_keyword"] == json!(["ads"])));
        assert!(sb_rules.iter().any(|r| r["outbound"] == "block"));

        let xr: Value = serde_json::from_str(&xray_config(&node, &s).unwrap()).unwrap();
        let xr_rules = xr["routing"]["rules"].as_array().unwrap();
        assert!(xr_rules.iter().any(|r| r["outboundTag"] == "block"));

        let mh = mihomo_config(&node, &s).unwrap();
        // 多条件现在合成一条 AND（与 sing-box 的交集语义一致）
        assert!(mh.contains("AND,("), "应生成 AND 规则:\n{mh}");
        assert!(mh.contains("(DOMAIN-KEYWORD,ads)"));
        assert!(mh.contains("(DOMAIN-SUFFIX,doubleclick.net)"));
        assert!(mh.contains("(DST-PORT,443)"));
    }

    /// mihomo：同一规则里的多个可组合条件要走 AND，和 sing-box 取交集语义一致。
    #[test]
    fn mihomo_multi_condition_uses_and() {
        let mut s = Settings::default();
        s.routing.cn_direct = false;
        s.routing.block_ads = false;
        s.routing.rules.clear();
        s.routing.rules.push(crate::settings::RouteRule {
            name: "mix".into(),
            enabled: true,
            action: RouteAction::Block,
            domains: vec!["domain:a.com".into()],
            ip_cidrs: vec!["10.0.0.0/8".into()],
            ports: vec!["443".into()],
            process: None,
        });
        let node = crate::link::parse_link("trojan://pw@example.com:443#n")
            .unwrap()
            .remove(0);
        let m = mihomo_config(&node, &s).unwrap();
        assert!(
            m.contains("AND,((DOMAIN-SUFFIX,a.com),(IP-CIDR,10.0.0.0/8,no-resolve),(DST-PORT,443)),REJECT"),
            "缺少 AND 规则:\n{m}"
        );
    }

    /// GEOSITE/GEOIP 不能作为 mihomo 逻辑子规则（1.19.32 实测报错），保持单独成条。
    #[test]
    fn mihomo_geosite_stays_atomic() {
        let mut s = Settings::default();
        s.routing.cn_direct = false;
        s.routing.block_ads = false;
        s.routing.rules.clear();
        s.routing.rules.push(crate::settings::RouteRule {
            name: "geo-mix".into(),
            enabled: true,
            action: RouteAction::Direct,
            domains: vec!["geosite:cn".into()],
            ip_cidrs: vec![],
            ports: vec!["443".into()],
            process: None,
        });
        let node = crate::link::parse_link("trojan://pw@example.com:443#n")
            .unwrap()
            .remove(0);
        let m = mihomo_config(&node, &s).unwrap();
        assert!(m.contains("GEOSITE,cn,DIRECT"), "缺少 geosite 规则:\n{m}");
        assert!(m.contains("DST-PORT,443,DIRECT"), "缺少端口规则:\n{m}");
        assert!(!m.contains("AND,(("), "geosite 不应进 AND:\n{m}");
    }

    /// 自定义规则和内置开关引用同一个 geosite 时，rule-set 标签不能重复。
    #[test]
    fn rule_set_tags_are_unique() {
        let dir = std::path::PathBuf::from("target/test-rulesets");
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "geosite-cn.srs",
            "geoip-cn.srs",
            "geosite-category-ads-all.srs",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let mut s = Settings::default();
        s.ruleset_dir = dir.to_string_lossy().to_string();
        s.routing.cn_direct = true;
        s.routing.block_ads = true;
        s.routing.rules.push(crate::settings::RouteRule {
            name: "大陆直连预设".into(),
            enabled: true,
            action: RouteAction::Direct,
            domains: vec!["geosite:cn".into()],
            ip_cidrs: vec!["geoip:cn".into()],
            ports: vec![],
            process: None,
        });
        let node = crate::link::parse_link("trojan://pw@example.com:443#n")
            .unwrap()
            .remove(0);
        let sb: Value = serde_json::from_str(&singbox_config(&node, &s).unwrap()).unwrap();
        let tags: Vec<&str> = sb["route"]["rule_set"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["tag"].as_str())
            .collect();
        let unique: std::collections::HashSet<&&str> = tags.iter().collect();
        assert_eq!(tags.len(), unique.len(), "rule-set tag 重复: {tags:?}");
    }
}

#[cfg(test)]
mod domain_rule_tests {
    use super::*;

    #[test]
    fn domain_formats_map_to_all_cores() {
        let mut s = Settings::default();
        s.routing.cn_direct = false;
        s.routing.rules.clear();
        s.routing.rules.push(crate::settings::RouteRule {
            name: "formats".into(),
            enabled: true,
            action: RouteAction::Block,
            domains: vec![
                "domain:A.com".into(),
                "*.B.com".into(),
                "full:c.com".into(),
                "keyword:ads".into(),
                "regexp:^x.*".into(),
            ],
            ip_cidrs: vec![],
            ports: vec![],
            process: None,
        });
        let node = crate::link::parse_link(
            "trojan://pw@example.com:443?sni=example.com#n",
        )
        .unwrap()
        .remove(0);

        let sb: Value = serde_json::from_str(&singbox_config(&node, &s).unwrap()).unwrap();
        let rule = &sb["route"]["rules"][1];
        assert_eq!(rule["domain_suffix"], json!(["a.com", "b.com"]));
        assert_eq!(rule["domain"], json!(["c.com"]));
        assert_eq!(rule["domain_keyword"], json!(["ads"]));
        assert_eq!(rule["domain_regex"], json!(["^x.*"]));

        let xr: Value = serde_json::from_str(&xray_config(&node, &s).unwrap()).unwrap();
        let domains = xr["routing"]["rules"][1]["domain"].as_array().unwrap();
        let names: Vec<&str> = domains.iter().filter_map(|v| v.as_str()).collect();
        assert!(names.contains(&"domain:a.com"));
        assert!(names.contains(&"domain:b.com"));
        assert!(names.contains(&"full:c.com"));
        assert!(names.contains(&"keyword:ads"));
        assert!(names.contains(&"regexp:^x.*"));

        let mh = mihomo_config(&node, &s).unwrap();
        // 同一规则的多个域名条件合成一条 AND
        assert!(mh.contains("(DOMAIN-SUFFIX,a.com)"), "{mh}");
        assert!(mh.contains("(DOMAIN-SUFFIX,b.com)"));
        assert!(mh.contains("(DOMAIN,c.com)"));
        assert!(mh.contains("(DOMAIN-KEYWORD,ads)"));
        assert!(mh.contains("(DOMAIN-REGEX,^x.*)"));
        assert!(mh.contains(",REJECT"));
    }
}
