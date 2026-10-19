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

pub fn has_xray_geo(dir: &Path) -> bool {
    dir.join("geoip.dat").is_file() && dir.join("geosite.dat").is_file()
}

/// 下载/更新 Xray geoip.dat 与 geosite.dat。
pub fn ensure_xray_geo(dir: &Path, force: bool) -> Result<()> {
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
            match rt.block_on(download(url)) {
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

async fn download(url: &str) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()?;
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}
