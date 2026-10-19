use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default)]
pub struct Traffic {
    pub upload: u64,
    pub download: u64,
    pub connections: usize,
}

/// 从 clash 兼容 API 读取累计流量与活动连接数。
pub fn snapshot(port: u16) -> Option<Traffic> {
    let addr: std::net::SocketAddr = (Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(500))).ok()?;
    stream
        .write_all(b"GET /connections HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).ok()?;
    let body = raw.split("\r\n\r\n").nth(1)?;
    let v: Value = serde_json::from_str(body).ok()?;
    Some(Traffic {
        upload: v.get("uploadTotal").and_then(Value::as_u64).unwrap_or(0),
        download: v.get("downloadTotal").and_then(Value::as_u64).unwrap_or(0),
        connections: v
            .get("connections")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0),
    })
}
