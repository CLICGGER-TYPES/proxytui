use anyhow::{Context, Result, bail};
use pt_core::Node;
use pt_core::settings::{CoreKind, Settings};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use url::Url;
use uuid::Uuid;

use crate::supervisor::{CoreSpec, Supervisor};

/// 直接 TCP 连接节点 server:port，不启动任何内核；用于快速筛掉死节点。
pub fn tcping(node: &Node, timeout: Duration) -> Option<u32> {
    let addr = format!("{}:{}", node.server, node.port);
    let sock = addr.to_socket_addrs().ok()?.next()?;
    let start = Instant::now();
    TcpStream::connect_timeout(&sock, timeout).ok()?;
    Some(start.elapsed().as_millis().min(u32::MAX as u128) as u32)
}

/// 通过本地 SOCKS5 端口做 UDP ASSOCIATE，向 1.1.1.1:53 发 DNS 查询，返回 RTT。
/// 用于判断当前节点是否真的支持 UDP 转发。
pub fn udp_test(proxy_port: u16, timeout: Duration) -> Result<u32> {
    use std::net::SocketAddr;
    use std::time::Instant;

    let mut ctrl = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, proxy_port)),
        timeout,
    )
    .context("连接本地代理失败")?;
    ctrl.set_read_timeout(Some(timeout))?;
    ctrl.set_write_timeout(Some(timeout))?;

    // SOCKS5 无认证
    ctrl.write_all(&[0x05, 0x01, 0x00])?;
    let mut greet = [0u8; 2];
    ctrl.read_exact(&mut greet)?;
    if greet != [0x05, 0x00] {
        bail!("SOCKS5 协商失败");
    }
    // UDP ASSOCIATE
    ctrl.write_all(&[0x05, 0x03, 0x00, 0x01, 0, 0, 0, 0, 0, 0])?;
    let mut reply = [0u8; 4];
    ctrl.read_exact(&mut reply)?;
    if reply[1] != 0x00 {
        bail!("UDP ASSOCIATE 被拒绝 (0x{:02x})", reply[1]);
    }
    let relay: SocketAddr = match reply[3] {
        0x01 => {
            let mut a = [0u8; 4];
            ctrl.read_exact(&mut a)?;
            let mut p = [0u8; 2];
            ctrl.read_exact(&mut p)?;
            SocketAddr::from((a, u16::from_be_bytes(p)))
        }
        0x04 => {
            let mut a = [0u8; 16];
            ctrl.read_exact(&mut a)?;
            let mut p = [0u8; 2];
            ctrl.read_exact(&mut p)?;
            SocketAddr::from((a, u16::from_be_bytes(p)))
        }
        _ => bail!("不支持的 SOCKS5 地址类型"),
    };
    let relay = if relay.ip().is_unspecified() {
        SocketAddr::from((Ipv4Addr::LOCALHOST, relay.port()))
    } else {
        relay
    };

    // 最小 DNS 查询：example.com A
    let mut dns = vec![
        0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    for label in ["example", "com"] {
        dns.push(label.len() as u8);
        dns.extend_from_slice(label.as_bytes());
    }
    dns.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x01]);

    let mut pkt = vec![0x00, 0x00, 0x00, 0x01, 1, 1, 1, 1, 0x00, 0x35];
    pkt.extend_from_slice(&dns);

    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_read_timeout(Some(timeout))?;
    let start = Instant::now();
    sock.send_to(&pkt, relay).context("发送 UDP 失败")?;
    let mut buf = [0u8; 2048];
    let (n, _) = sock.recv_from(&mut buf).context("等待 UDP 响应超时")?;
    if n < 12 + 10 {
        bail!("UDP 响应过短");
    }
    Ok(start.elapsed().as_millis().min(u32::MAX as u128) as u32)
}

pub fn free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// 同时占用 n 个空闲端口再统一释放，避免两次分配撞到同一个端口。
pub fn free_ports(n: usize) -> Result<Vec<u16>> {
    let mut listeners = Vec::with_capacity(n);
    for _ in 0..n {
        listeners.push(TcpListener::bind(("127.0.0.1", 0))?);
    }
    Ok(listeners
        .iter()
        .filter_map(|l| l.local_addr().ok().map(|a| a.port()))
        .collect())
}

/// 用临时 core 实例走一次真实代理请求，返回首字节延迟（毫秒）。
///
/// 每个节点独立进程、独立端口，测试完立即回收，不影响正在运行的连接。
pub fn real_test(node: &Node, settings: &Settings, core: CoreKind) -> Result<u32> {
    let ports = free_ports(2)?;
    let port = ports[0];
    let mut s = settings.clone();
    s.mixed_port = port;
    // 临时实例必须用独立 API 端口，否则会和主实例抢控制端口
    s.api_port = ports[1];
    // 测速实例不能接管 TUN
    s.tun.enabled = false;

    let config = match core {
        CoreKind::SingBox => pt_core::config::singbox_config(node, &s)?,
        CoreKind::Xray => pt_core::config::xray_config(node, &s)?,
        CoreKind::Mihomo => pt_core::config::mihomo_config(node, &s)?,
    };

    let dir = std::env::temp_dir().join(format!("proxytui-test-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;

    let spec = CoreSpec::detect(core)?;
    let mut sup = Supervisor::new(spec, &dir);
    if core == CoreKind::Xray {
        let g = crate::geo::geo_dir(&settings.ruleset_dir);
        if crate::geo::has_xray_geo(&g) {
            sup.set_envs(vec![("XRAY_LOCATION_ASSET".into(), g.to_string_lossy().to_string())]);
        }
    }

    let result = (|| -> Result<u32> {
        sup.write_and_check(&config)?;
        sup.start()?;
        if !sup.wait_ready(port, Duration::from_secs(6)) {
            let tail = sup.logs().join("\n");
            bail!(
                "测速 core 未就绪\n{}",
                tail.chars().take(400).collect::<String>()
            );
        }
        // Xray 的 socks 与 http 分端口；sing-box/mihomo 是 mixed 单端口
        let http_port = match core {
            CoreKind::Xray => port + 1,
            _ => port,
        };
        proxy_probe(http_port, &settings.test_url, Duration::from_secs(8))
            .with_context(|| format!("节点 {} 真实请求失败", node.name))
    })();

    sup.stop().ok();
    std::fs::remove_dir_all(&dir).ok();
    result
}

/// 通过临时 core 实例下载测速，返回 MB/s。
pub fn speed_test(node: &Node, settings: &Settings, core: CoreKind) -> Result<f64> {
    let ports = free_ports(2)?;
    let port = ports[0];
    let mut s = settings.clone();
    s.mixed_port = port;
    s.api_port = ports[1];
    s.tun.enabled = false;

    let config = match core {
        CoreKind::SingBox => pt_core::config::singbox_config(node, &s)?,
        CoreKind::Xray => pt_core::config::xray_config(node, &s)?,
        CoreKind::Mihomo => pt_core::config::mihomo_config(node, &s)?,
    };
    let dir = std::env::temp_dir().join(format!("proxytui-speed-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    let spec = CoreSpec::detect(core)?;
    let mut sup = Supervisor::new(spec, &dir);
    if core == CoreKind::Xray {
        let g = crate::geo::geo_dir(&settings.ruleset_dir);
        if crate::geo::has_xray_geo(&g) {
            sup.set_envs(vec![("XRAY_LOCATION_ASSET".into(), g.to_string_lossy().to_string())]);
        }
    }

    let result = (|| -> Result<f64> {
        sup.write_and_check(&config)?;
        sup.start()?;
        if !sup.wait_ready(port, Duration::from_secs(6)) {
            bail!("测速 core 未就绪");
        }
        let http_port = match core {
            CoreKind::Xray => port + 1,
            _ => port,
        };
        proxy_download(http_port, &settings.speed_url, Duration::from_secs(6))
    })();
    sup.stop().ok();
    std::fs::remove_dir_all(&dir).ok();
    result
}

fn proxy_download(proxy_port: u16, url: &str, timeout: Duration) -> Result<f64> {
    let u = Url::parse(url).with_context(|| format!("无效的测速 URL: {url}"))?;
    if u.scheme() != "http" {
        bail!("下载测速 URL 仅支持 http://");
    }
    let host = u.host_str().context("测速 URL 缺少主机名")?;
    let port = u.port_or_known_default().context("测速 URL 缺少端口")?;
    let path = match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_string(),
    };
    let path = if path.is_empty() { "/".to_string() } else { path };

    let addr: std::net::SocketAddr = (Ipv4Addr::LOCALHOST, proxy_port).into();
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .with_context(|| format!("连接本地代理 127.0.0.1:{proxy_port} 失败"))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = format!(
        "GET http://{host}:{port}{path} HTTP/1.1\r\nHost: {host}\r\nProxy-Connection: close\r\nUser-Agent: proxytui\r\n\r\n"
    );
    let start = Instant::now();
    stream.write_all(request.as_bytes())?;
    stream.flush()?;

    let mut buf = [0u8; 16384];
    let mut total: u64 = 0;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => total += n as u64,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => break,
            Err(e) => return Err(e).context("下载失败"),
        }
    }
    if total < 4096 {
        bail!("测速下载无有效响应");
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    Ok(total as f64 / 1_000_000.0 / secs)
}

/// 通过本地 HTTP 代理探测 URL，返回发出请求到收到响应首行的耗时。
fn proxy_probe(proxy_port: u16, url: &str, timeout: Duration) -> Result<u32> {
    let u = Url::parse(url).with_context(|| format!("无效的测速 URL: {url}"))?;
    let scheme = u.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("测速 URL 仅支持 http/https");
    }
    let host = u.host_str().context("测速 URL 缺少主机名")?;
    let port = u
        .port_or_known_default()
        .context("测速 URL 缺少端口")?;

    let addr: std::net::SocketAddr = (Ipv4Addr::LOCALHOST, proxy_port).into();
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .with_context(|| format!("连接本地代理 127.0.0.1:{proxy_port} 失败"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let request = if scheme == "https" {
        format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n")
    } else {
        let path = match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        };
        let path = if path.is_empty() { "/".to_string() } else { path };
        format!(
            "GET {scheme}://{host}:{port}{path} HTTP/1.1\r\nHost: {host}\r\nProxy-Connection: close\r\nUser-Agent: proxytui\r\n\r\n"
        )
    };

    let start = Instant::now();
    stream.write_all(request.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .context("等待代理解析响应超时")?;
    let elapsed = start.elapsed().as_millis() as u32;

    let code = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .to_string();
    if !code.starts_with('2') {
        bail!("代理返回 {status_line}", status_line = status_line.trim());
    }
    Ok(elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_port_is_usable() {
        let p = free_port().unwrap();
        assert!(p > 1024);
    }

    #[test]
    fn bad_scheme_rejected() {
        assert!(proxy_probe(1, "socks://example.com", Duration::from_millis(100)).is_err());
    }
}
