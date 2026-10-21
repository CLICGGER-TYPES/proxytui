use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;

const GEOIP: &[&str] = &[
    "https://gh-proxy.com/https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geoip.dat",
    "https://ghproxy.net/https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geoip.dat",
    "https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geoip.dat",
];
const GEOSITE: &[&str] = &[
    "https://gh-proxy.com/https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geosite.dat",
    "https://ghproxy.net/https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geosite.dat",
    "https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest/download/geosite.dat",
];

/// Xray geo 文件目录（与 ruleset 目录同级）。
pub fn geo_dir(ruleset_dir: &str) -> PathBuf {
    Path::new(ruleset_dir)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("geo")
}

/// 上游最新 release 的发布时间（Unix 秒）。用于判断本地 geo 是否已是最新。
pub fn release_published_at() -> Option<i64> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("proxytui/0.1")
            .build()
            .ok()?;
        let resp = client
            .get("https://api.github.com/repos/Loyalsoldier/v2ray-rules-dat/releases/latest")
            .send()
            .await
            .ok()?;
        let v: serde_json::Value = resp.json().await.ok()?;
        let text = v["published_at"].as_str()?;
        chrono::DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|d| d.timestamp())
    })
}

/// 本地 geo 两文件中最旧的修改时间（Unix 秒）。
pub fn local_geo_mtime(dir: &Path) -> Option<i64> {
    let mut oldest: Option<i64> = None;
    for name in ["geoip.dat", "geosite.dat"] {
        let modified = std::fs::metadata(dir.join(name)).ok()?.modified().ok()?;
        let secs = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs() as i64;
        oldest = Some(oldest.map_or(secs, |o: i64| o.min(secs)));
    }
    oldest
}

pub fn has_xray_geo(dir: &Path) -> bool {
    // 正常文件是 11MB / 16MB；几百字节的残缺下载不能算有效。
    const MIN_DAT: u64 = 512 * 1024;
    ["geoip.dat", "geosite.dat"].iter().all(|name| {
        std::fs::metadata(dir.join(name))
            .map(|m| m.len() >= MIN_DAT)
            .unwrap_or(false)
    })
}

/// 下载/更新 Xray geoip.dat 与 geosite.dat。
pub fn ensure_xray_geo(dir: &Path, force: bool) -> Result<()> {
    ensure_xray_geo_proxied(dir, force, None)
}

/// `proxy` 形如 `http://127.0.0.1:7890`；有代理时走代理下载（v2rayN 的「更新走代理」）。
pub fn ensure_xray_geo_proxied(dir: &Path, force: bool, proxy: Option<&str>) -> Result<()> {
    if !force && has_xray_geo(dir) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("创建 geo 目录失败: {}", dir.display()))?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    for (name, urls) in [("geoip.dat", GEOIP), ("geosite.dat", GEOSITE)] {
        let dest = dir.join(name);
        if !force && dest.is_file() {
            continue;
        }
        let mut last_err = None;
        let mut saved = false;
        for url in urls {
            match rt.block_on(download(url, proxy)) {
                Ok(bytes) if bytes.len() > 1024 => {
                    let tmp = dir.join(format!("{name}.tmp"));
                    std::fs::write(&tmp, &bytes)?;
                    std::fs::rename(&tmp, &dest)?;
                    saved = true;
                    break;
                }
                Ok(b) => last_err = Some(format!("{url}: 响应过小 ({}B)", b.len())),
                Err(e) => last_err = Some(format!("{url}: {e}")),
            }
        }
        if !saved {
            bail!("下载 {name} 失败: {}", last_err.unwrap_or_else(|| "未知错误".into()));
        }
    }
    Ok(())
}

async fn download(url: &str, proxy: Option<&str>) -> Result<Vec<u8>> {
    // .dat 有 16MB，弱网/镜像慢时 90s 远远不够。
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(600));
    if let Some(proxy) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    let client = builder.build()?;
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}
