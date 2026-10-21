use crate::util::{b64_decode, parse_u16, pct_decode, truthy};
use crate::{
    Error, Node, Protocol, Reality, Result, Tls, Transport, TransportKind,
};
use std::collections::BTreeMap;
use serde_json::Value;
use url::Url;

/// 一次解析多条链接；失败的行单独报告，不影响其他行。
#[derive(Debug, Default)]
pub struct ParseReport {
    pub nodes: Vec<Node>,
    pub errors: Vec<(usize, String)>,
}

pub fn parse_links(input: &str) -> ParseReport {
    let mut report = ParseReport::default();
    for (idx, raw) in input.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        match parse_link(line) {
            Ok(mut nodes) => report.nodes.append(&mut nodes),
            Err(e) => report.errors.push((idx + 1, e.to_string())),
        }
    }
    report
}

/// 解析单条分享链接（一条链接只产出一个节点）。
pub fn parse_link(input: &str) -> Result<Vec<Node>> {
    let line = input.trim();
    if line.is_empty() {
        return Err(Error::InvalidLink("空链接".into()));
    }
    let scheme_end = line
        .find("://")
        .ok_or_else(|| Error::InvalidLink(line.chars().take(60).collect()))?;
    let scheme = line[..scheme_end].to_ascii_lowercase();
    let body = &line[scheme_end + 3..];

    let node = match scheme.as_str() {
        "vmess" => parse_vmess(body)?,
        "vless" => parse_vless(line)?,
        "trojan" => parse_trojan(line)?,
        "ss" => parse_ss(line)?,
        "ssr" => parse_ssr(line)?,
        "hysteria2" | "hy2" => parse_hysteria2(line)?,
        "tuic" => parse_tuic(line)?,
        "anytls" => parse_anytls(line)?,
        "shadowtls" => parse_shadowtls(line)?,
        "socks" | "socks5" | "socks5h" | "socks4" | "socks4a" | "http" | "https" => {
            parse_simple_proxy(line, &scheme)?
        }
        "ssh" => parse_ssh(line)?,
        "wireguard" | "wg" => parse_wireguard(line)?,
        other => return Err(Error::UnsupportedProtocol(other.to_string())),
    };
    let mut node = node;
    node.raw_link = Some(line.to_string());
    Ok(vec![node])
}

// ---------------------------------------------------------------- wireguard

/// wireguard://<private_key>@<host>:<port>?publickey=..&presharedkey=..&address=..&mtu=..&reserved=..#name
fn parse_wireguard(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(51820);
    let private_key = pct_decode(url.username());
    if private_key.is_empty() {
        return Err(Error::MissingField("private key"));
    }
    let public_key = q(&query_map(&url), "publickey")
        .map(pct_decode)
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::MissingField("publickey"))?;
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::WireGuard,
        server,
        port,
    );
    node.password = Some(private_key.clone());
    node.extra
        .insert("wg_private_key".into(), Value::String(private_key));
    node.extra
        .insert("wg_public_key".into(), Value::String(public_key));
    if let Some(v) = q(&m, "presharedkey").map(pct_decode).filter(|s| !s.is_empty()) {
        node.extra
            .insert("wg_preshared_key".into(), Value::String(v));
    }
    if let Some(v) = q(&m, "address").map(pct_decode).filter(|s| !s.is_empty()) {
        node.extra.insert("wg_address".into(), Value::String(v));
    }
    if let Some(v) = q(&m, "mtu").and_then(|v| v.parse::<u16>().ok()) {
        node.extra.insert("wg_mtu".into(), Value::from(v));
    }
    if let Some(v) = q(&m, "reserved").map(pct_decode).filter(|s| !s.is_empty()) {
        node.extra.insert("wg_reserved".into(), Value::String(v));
    }
    Ok(node)
}

// ---------------------------------------------------------------- helpers

fn split_fragment(s: &str) -> (&str, String) {
    match s.split_once('#') {
        Some((body, frag)) => (body, pct_decode(frag)),
        None => (s, String::new()),
    }
}

fn parse_host_port(s: &str) -> Result<(String, u16)> {
    let s = s.trim_end_matches('/');
    if let Some(rest) = s.strip_prefix('[') {
        // IPv6
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| Error::InvalidField(format!("host={s}")))?;
        let port = tail.strip_prefix(':').unwrap_or("");
        return Ok((host.to_string(), parse_u16(port, "port")?));
    }
    let (host, port) = s
        .rsplit_once(':')
        .ok_or_else(|| Error::InvalidField(format!("host:port={s}")))?;
    Ok((host.to_string(), parse_u16(port, "port")?))
}

fn default_port(p: Protocol) -> u16 {
    match p {
        Protocol::Socks => 1080,
        Protocol::Http => 8080,
        Protocol::Ssh => 22,
        Protocol::Shadowsocks => 8388,
        _ => 443,
    }
}

fn friendly_name(name: &str, server: &str, port: u16) -> String {
    if name.trim().is_empty() {
        format!("{server}:{port}")
    } else {
        name.trim().to_string()
    }
}

fn query_map(url: &Url) -> BTreeMap<String, String> {
    url.query_pairs()
        .into_owned()
        .map(|(k, v)| (k, v))
        .collect()
}

fn q<'a>(m: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    m.get(key).map(|s| s.as_str())
}

fn tls_from_query(m: &BTreeMap<String, String>, default_on: bool) -> Tls {
    let security = q(m, "security").unwrap_or("");
    let reality_on = security.eq_ignore_ascii_case("reality");
    let enabled = default_on
        || security.eq_ignore_ascii_case("tls")
        || reality_on
        || q(m, "tls").map(truthy).unwrap_or(false);

    let alpn = q(m, "alpn")
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let reality = if reality_on {
        q(m, "pbk").map(|pk| Reality {
            public_key: pk.to_string(),
            short_id: q(m, "sid").map(str::to_string),
            spider_x: q(m, "spx").map(str::to_string),
        })
    } else {
        None
    };

    Tls {
        enabled,
        sni: q(m, "sni")
            .or_else(|| q(m, "peer"))
            .map(str::to_string)
            .filter(|s| !s.is_empty()),
        alpn,
        fingerprint: q(m, "fp").map(str::to_string).filter(|s| !s.is_empty()),
        allow_insecure: q(m, "allowInsecure")
            .or_else(|| q(m, "insecure"))
            .map(truthy)
            .unwrap_or(false),
        reality,
    }
}

fn transport_from_query(m: &BTreeMap<String, String>) -> Transport {
    let kind = TransportKind::from_str_loose(q(m, "type").unwrap_or("tcp"));
    let host = q(m, "host").map(str::to_string).filter(|s| !s.is_empty());
    let path = q(m, "path").map(str::to_string).filter(|s| !s.is_empty());
    let service_name = q(m, "serviceName")
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    Transport {
        kind,
        host,
        path,
        service_name,
        headers: BTreeMap::new(),
    }
}

fn put_extra(node: &mut Node, m: &BTreeMap<String, String>, known: &[&str]) {
    for (k, v) in m {
        if !known.contains(&k.as_str()) {
            node.extra
                .insert(k.clone(), Value::String(v.clone()));
        }
    }
}

// ---------------------------------------------------------------- vmess

fn json_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

fn json_u16(v: &Value, key: &str) -> Option<u16> {
    json_str(v, key).and_then(|s| s.trim().parse().ok())
}

fn parse_vmess(body: &str) -> Result<Node> {
    let (body, frag_name) = split_fragment(body);
    if body.contains('@') {
        return parse_vmess_uri(body, &frag_name);
    }
    let decoded = b64_decode(body).ok_or(Error::Base64)?;
    let text = String::from_utf8(decoded)
        .map_err(|_| Error::InvalidField("vmess JSON 非 UTF-8".into()))?;
    let v: Value = serde_json::from_str(text.trim())?;

    let server = json_str(&v, "add").ok_or(Error::MissingField("add"))?;
    let port = json_u16(&v, "port").ok_or(Error::MissingField("port"))?;
    let uuid = json_str(&v, "id").ok_or(Error::MissingField("id"))?;
    let name = json_str(&v, "ps").unwrap_or_default();

    let net = json_str(&v, "net").unwrap_or_else(|| "tcp".into());
    let host = json_str(&v, "host").unwrap_or_default();
    let path = json_str(&v, "path").unwrap_or_default();
    let tls_on = json_str(&v, "tls")
        .map(|s| s.eq_ignore_ascii_case("tls"))
        .unwrap_or(false);
    let sni = json_str(&v, "sni").unwrap_or_else(|| host.clone());
    let alpn = json_str(&v, "alpn")
        .map(|s| s.split(',').map(|x| x.trim().to_string()).collect())
        .unwrap_or_default();

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Vmess,
        server,
        port,
    );
    node.uuid = Some(uuid);
    node.alter_id = json_u16(&v, "aid").or(Some(0));
    node.cipher = json_str(&v, "scy");
    node.transport = Transport {
        kind: TransportKind::from_str_loose(&net),
        host: (!host.is_empty()).then_some(host),
        path: (!path.is_empty()).then_some(path),
        service_name: json_str(&v, "path").filter(|_| net == "grpc"),
        headers: BTreeMap::new(),
    };
    node.tls = Tls {
        enabled: tls_on,
        sni: (!sni.is_empty()).then_some(sni),
        alpn,
        fingerprint: json_str(&v, "fp"),
        allow_insecure: json_str(&v, "allowInsecure")
            .map(|s| truthy(&s))
            .unwrap_or(false),
        reality: None,
    };
    // 保留未建模字段
    if let Value::Object(map) = &v {
        for (k, val) in map {
            if !matches!(
                k.as_str(),
                "add" | "port" | "id" | "aid" | "scy" | "net" | "type" | "host" | "path"
                    | "tls" | "sni" | "alpn" | "fp" | "ps" | "v"
            ) {
                node.extra.insert(k.clone(), val.clone());
            }
        }
    }
    if !frag_name.is_empty() {
        node.name = frag_name;
    }
    Ok(node)
}

fn parse_vmess_uri(body: &str, name: &str) -> Result<Node> {
    let url = Url::parse(&format!("vmess://{body}"))?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let uuid = url.username().to_string();
    let m = query_map(&url);
    let mut node = Node::new(
        friendly_name(name, &server, port),
        Protocol::Vmess,
        server,
        port,
    );
    node.uuid = Some(uuid);
    node.cipher = q(&m, "scy").or_else(|| q(&m, "encryption")).map(str::to_string);
    node.transport = transport_from_query(&m);
    node.tls = tls_from_query(&m, false);
    put_extra(&mut node, &m, &["type", "host", "path", "serviceName", "scy", "encryption"]);
    Ok(node)
}

// ---------------------------------------------------------------- vless

fn parse_vless(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let uuid = url.username().to_string();
    if uuid.is_empty() {
        return Err(Error::MissingField("uuid"));
    }
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Vless,
        server,
        port,
    );
    node.uuid = Some(uuid);
    node.flow = q(&m, "flow").map(str::to_string).filter(|s| !s.is_empty());
    node.transport = transport_from_query(&m);
    node.tls = tls_from_query(&m, false);
    put_extra(
        &mut node,
        &m,
        &[
            "type", "host", "path", "serviceName", "security", "sni", "alpn", "fp",
            "pbk", "sid", "spx", "flow", "allowInsecure", "insecure", "encryption", "peer",
        ],
    );
    Ok(node)
}

// ---------------------------------------------------------------- trojan

fn parse_trojan(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let password = url.username();
    if password.is_empty() {
        return Err(Error::MissingField("password"));
    }
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Trojan,
        server,
        port,
    );
    node.password = Some(password.to_string());
    node.transport = transport_from_query(&m);
    node.tls = tls_from_query(&m, true);
    put_extra(
        &mut node,
        &m,
        &[
            "type", "host", "path", "serviceName", "security", "sni", "alpn", "fp",
            "allowInsecure", "insecure", "peer",
        ],
    );
    Ok(node)
}

// ---------------------------------------------------------------- shadowsocks

fn parse_ss(line: &str) -> Result<Node> {
    let (body, name) = split_fragment(&line[5..]);
    let (body, _query) = body.split_once('?').unwrap_or((body, ""));

    // 支持 userinfo 里含 percent-encoding
    let body = pct_decode(body);
    let (userinfo, hostport) = match body.rsplit_once('@') {
        Some((u, hp)) => (u.to_string(), hp.to_string()),
        None => {
            // legacy: base64(method:password@host:port)
            let decoded = b64_decode(&body)
                .ok_or_else(|| Error::InvalidLink("ss 格式无法识别".into()))?;
            let text = String::from_utf8(decoded)
                .map_err(|_| Error::InvalidField("ss base64 非 UTF-8".into()))?;
            let (u, hp) = text
                .rsplit_once('@')
                .ok_or_else(|| Error::InvalidLink("ss 缺少 @".into()))?;
            (u.to_string(), hp.to_string())
        }
    };

    let creds = if userinfo.contains(':') {
        userinfo
    } else {
        let decoded = b64_decode(&userinfo).ok_or(Error::Base64)?;
        String::from_utf8(decoded).map_err(|_| Error::InvalidField("ss 凭证非 UTF-8".into()))?
    };
    let (method, password) = creds
        .split_once(':')
        .ok_or_else(|| Error::InvalidField("ss 凭证缺少分隔符".into()))?;
    if method.is_empty() || password.is_empty() {
        return Err(Error::MissingField("ss method/password"));
    }
    let (server, port) = parse_host_port(&hostport)?;

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Shadowsocks,
        server,
        port,
    );
    node.cipher = Some(method.to_string());
    node.password = Some(password.to_string());
    node.tls = Tls::default();
    Ok(node)
}

// ---------------------------------------------------------------- ssr

fn parse_ssr(line: &str) -> Result<Node> {
    let (body, name) = split_fragment(&line[6..]);
    let decoded = b64_decode(body).ok_or(Error::Base64)?;
    let text = String::from_utf8(decoded)
        .map_err(|_| Error::InvalidField("ssr base64 非 UTF-8".into()))?;
    let (main, params) = text.split_once("/?").unwrap_or((&text, ""));
    let parts: Vec<&str> = main.split(':').collect();
    if parts.len() < 6 {
        return Err(Error::InvalidLink("ssr 字段不足".into()));
    }
    let server = parts[0].to_string();
    let port = parse_u16(parts[1], "port")?;
    let protocol = parts[2];
    let method = parts[3];
    let obfs = parts[4];
    let password = parts[5];

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::ShadowsocksR,
        server,
        port,
    );
    node.cipher = Some(method.to_string());
    // SSR 的密码字段是 base64；解不出来就按原文保留，避免吞掉合法字符。
    let decoded_pw = b64_decode(password)
        .and_then(|raw| String::from_utf8(raw).ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| password.to_string());
    node.password = Some(decoded_pw);
    node.extra.insert("ssr_protocol".into(), Value::String(protocol.to_string()));
    node.extra.insert("ssr_obfs".into(), Value::String(obfs.to_string()));

    for pair in params.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if let Some(raw) = b64_decode(v) {
                if let Ok(s) = String::from_utf8(raw) {
                    if k == "remarks" && !s.trim().is_empty() {
                        node.name = s.clone();
                    }
                    node.extra.insert(format!("ssr_{k}"), Value::String(s));
                }
            }
        }
    }
    Ok(node)
}

// ---------------------------------------------------------------- hysteria2

fn parse_hysteria2(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let password = url.username().to_string();
    if password.is_empty() {
        return Err(Error::MissingField("password"));
    }
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Hysteria2,
        server,
        port,
    );
    node.password = Some(password);
    node.tls = tls_from_query(&m, true);
    if let Some(obfs) = q(&m, "obfs") {
        node.extra.insert("obfs".into(), Value::String(obfs.to_string()));
    }
    if let Some(pw) = q(&m, "obfs-password") {
        node.extra
            .insert("obfs_password".into(), Value::String(pw.to_string()));
    }
    if let Some(pin) = q(&m, "pinSHA256") {
        node.extra
            .insert("pin_sha256".into(), Value::String(pin.to_string()));
    }
    put_extra(
        &mut node,
        &m,
        &[
            "sni", "insecure", "allowInsecure", "obfs", "obfs-password", "pinSHA256",
            "peer", "alpn", "fp", "security",
        ],
    );
    Ok(node)
}

// ---------------------------------------------------------------- tuic

fn parse_tuic(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let uuid = url.username().to_string();
    let password = url.password().map(str::to_string);
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Tuic,
        server,
        port,
    );
    node.uuid = Some(uuid);
    node.password = password;
    node.tls = tls_from_query(&m, true);
    if let Some(cc) = q(&m, "congestion_control") {
        node.extra
            .insert("congestion_control".into(), Value::String(cc.to_string()));
    }
    if let Some(mode) = q(&m, "udp_relay_mode") {
        node.extra
            .insert("udp_relay_mode".into(), Value::String(mode.to_string()));
    }
    put_extra(
        &mut node,
        &m,
        &[
            "sni", "insecure", "allowInsecure", "congestion_control", "udp_relay_mode",
            "alpn", "fp", "disable_sni", "peer",
        ],
    );
    Ok(node)
}

// ---------------------------------------------------------------- anytls / shadowtls

fn parse_anytls(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let password = url.username().to_string();
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::AnyTls,
        server,
        port,
    );
    node.password = Some(password);
    node.tls = tls_from_query(&m, true);
    put_extra(
        &mut node,
        &m,
        &["sni", "insecure", "allowInsecure", "alpn", "fp", "peer"],
    );
    Ok(node)
}

fn parse_shadowtls(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(443);
    let password = url.username().to_string();
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::ShadowTls,
        server,
        port,
    );
    node.password = Some(password);
    node.tls = tls_from_query(&m, true);
    if let Some(ver) = q(&m, "version") {
        node.extra.insert("version".into(), Value::String(ver.to_string()));
    }
    put_extra(&mut node, &m, &["sni", "version", "peer"]);
    Ok(node)
}

// ---------------------------------------------------------------- simple proxies

fn parse_simple_proxy(line: &str, scheme: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let node_protocol = Protocol::from_scheme(scheme).unwrap_or(Protocol::Socks);
    let port = url.port().unwrap_or(default_port(node_protocol));
    let name = pct_decode(url.fragment().unwrap_or(""));
    let m = query_map(&url);

    let mut node = Node::new(
        friendly_name(&name, &server, port),
        node_protocol,
        server,
        port,
    );
    if !url.username().is_empty() {
        node.username = Some(url.username().to_string());
    }
    if let Some(p) = url.password() {
        node.password = Some(p.to_string());
    }
    if scheme == "socks4" || scheme == "socks4a" {
        node.extra
            .insert("socks_version".into(), Value::String("4".into()));
    }
    if scheme == "socks5h" {
        node.extra
            .insert("remote_dns".into(), Value::Bool(true));
    }
    if scheme == "https" {
        node.tls.enabled = true;
    }
    put_extra(&mut node, &m, &[]);
    Ok(node)
}

fn parse_ssh(line: &str) -> Result<Node> {
    let url = Url::parse(line)?;
    let server = url
        .host_str()
        .ok_or(Error::MissingField("host"))?
        .to_string();
    let port = url.port().unwrap_or(22);
    let name = pct_decode(url.fragment().unwrap_or(""));
    let mut node = Node::new(
        friendly_name(&name, &server, port),
        Protocol::Ssh,
        server,
        port,
    );
    if !url.username().is_empty() {
        node.username = Some(url.username().to_string());
    }
    if let Some(p) = url.password() {
        node.password = Some(p.to_string());
    }
    Ok(node)
}

#[cfg(test)]
mod tests {

    #[test]
    fn parses_wireguard_link() {
        let line = "wireguard://yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=@162.159.192.1:2408?publickey=bmXOC%2BF1FxEMF9dyiK2H5%2F1SUtzH0JuVo51h2wPfgyo%3D&address=172.16.0.2%2F32&mtu=1280&reserved=0,0,0#WG";
        let node = parse_link(line).unwrap().remove(0);
        assert_eq!(node.protocol, Protocol::WireGuard);
        assert_eq!(node.server, "162.159.192.1");
        assert_eq!(node.port, 2408);
        assert_eq!(node.name, "WG");
        assert_eq!(
            node.extra.get("wg_public_key").and_then(|v| v.as_str()),
            Some("bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=")
        );
        assert_eq!(
            node.extra.get("wg_address").and_then(|v| v.as_str()),
            Some("172.16.0.2/32")
        );
        assert_eq!(
            node.extra.get("wg_mtu").and_then(|v| v.as_u64()),
            Some(1280)
        );
    }
    use super::*;

    #[test]
    fn vless_reality() {
        let link = "vless://11111111-2222-3333-4444-555555555555@example.com:443?encryption=none&security=reality&sni=www.microsoft.com&fp=chrome&pbk=PUBKEY&sid=abcd&type=grpc&serviceName=grpcsvc&flow=xtls-rprx-vision#HK%2001";
        let nodes = parse_link(link).unwrap();
        let n = &nodes[0];
        assert_eq!(n.protocol, Protocol::Vless);
        assert_eq!(n.name, "HK 01");
        assert_eq!(n.server, "example.com");
        assert_eq!(n.port, 443);
        assert_eq!(n.transport.kind, TransportKind::Grpc);
        assert_eq!(n.transport.service_name.as_deref(), Some("grpcsvc"));
        assert_eq!(n.tls.reality.as_ref().unwrap().public_key, "PUBKEY");
        assert_eq!(n.flow.as_deref(), Some("xtls-rprx-vision"));
    }

    #[test]
    fn trojan_ws() {
        let link = "trojan://pass@example.com:443?security=tls&type=ws&path=%2Fws&host=cdn.example.com&sni=cdn.example.com#JP";
        let n = &parse_link(link).unwrap()[0];
        assert_eq!(n.protocol, Protocol::Trojan);
        assert_eq!(n.password.as_deref(), Some("pass"));
        assert_eq!(n.transport.kind, TransportKind::Ws);
        assert_eq!(n.transport.path.as_deref(), Some("/ws"));
        assert!(n.tls.enabled);
    }

    #[test]
    fn ss_sip002() {
        let link = "ss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8388#SS1";
        let n = &parse_link(link).unwrap()[0];
        assert_eq!(n.protocol, Protocol::Shadowsocks);
        assert_eq!(n.cipher.as_deref(), Some("aes-256-gcm"));
        assert_eq!(n.password.as_deref(), Some("pass"));
        assert_eq!(n.server, "1.2.3.4");
    }

    #[test]
    fn ss_legacy() {
        let raw = "aes-128-gcm:secret@5.6.7.8:9999";
        let link = format!("ss://{}#legacy", crate::util::b64_encode(raw));
        let n = &parse_link(&link).unwrap()[0];
        assert_eq!(n.cipher.as_deref(), Some("aes-128-gcm"));
        assert_eq!(n.server, "5.6.7.8");
        assert_eq!(n.port, 9999);
    }

    #[test]
    fn vmess_json() {
        let json = r#"{"v":"2","ps":"VM","add":"v.example.com","port":"443","id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","aid":"0","scy":"auto","net":"ws","host":"v.example.com","path":"/ray","tls":"tls","sni":"v.example.com"}"#;
        let link = format!("vmess://{}", crate::util::b64_encode(json));
        let n = &parse_link(&link).unwrap()[0];
        assert_eq!(n.protocol, Protocol::Vmess);
        assert_eq!(n.name, "VM");
        assert_eq!(n.transport.kind, TransportKind::Ws);
        assert_eq!(n.transport.path.as_deref(), Some("/ray"));
        assert!(n.tls.enabled);
    }

    #[test]
    fn hysteria2_link() {
        let link = "hysteria2://pw@h.example.com:8443?sni=h.example.com&insecure=1&obfs=salamander&obfs-password=ob#HY";
        let n = &parse_link(link).unwrap()[0];
        assert_eq!(n.protocol, Protocol::Hysteria2);
        assert_eq!(n.password.as_deref(), Some("pw"));
        assert!(n.tls.enabled);
        assert!(n.tls.allow_insecure);
        assert_eq!(
            n.extra.get("obfs").and_then(|v| v.as_str()),
            Some("salamander")
        );
    }

    #[test]
    fn multi_line_report() {
        let input = "ss://YWVzLTI1Ni1nY206cGFzcw==@1.2.3.4:8388#a\n\nbadline\n";
        let r = parse_links(input);
        assert_eq!(r.nodes.len(), 1);
        assert_eq!(r.errors.len(), 1);
    }
}
