use anyhow::{Context, Result, bail};
use std::path::Path;
use std::time::Duration;

// 与 geosite:category-ads-all 规则共用同一个文件，避免两套命名重复下载。
const ADS: (&str, &[&str]) = (
    "geosite-category-ads-all.srs",
    &[
        "https://cdn.jsdelivr.net/gh/SagerNet/sing-geosite@rule-set/geosite-category-ads-all.srs",
        "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-category-ads-all.srs",
        "https://ghproxy.net/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-category-ads-all.srs",
    ],
);

const FILES: &[(&str, &[&str])] = &[
    (
        "geosite-cn.srs",
        &[
            "https://cdn.jsdelivr.net/gh/SagerNet/sing-geosite@rule-set/geosite-cn.srs",
            "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-cn.srs",
            "https://ghproxy.net/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-cn.srs",
            "https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-cn.srs",
        ],
    ),
    (
        "geoip-cn.srs",
        &[
            "https://cdn.jsdelivr.net/gh/SagerNet/sing-geoip@rule-set/geoip-cn.srs",
            "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs",
            "https://ghproxy.net/https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs",
            "https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs",
        ],
    ),
];

/// 确保 sing-box 的 CN rule-set 已缓存。返回是否可用。
pub fn ensure_ads(dir: &Path) -> Result<bool> {
    ensure_files(dir, &[ADS])
}

pub fn ensure_cn(dir: &Path) -> Result<bool> {
    ensure_files(dir, FILES)
}

/// 按需下载任意 geosite 规则集（geosite-<name>.srs）。
pub fn ensure_geosite(dir: &Path, name: &str) -> Result<bool> {
    let name = name.trim().to_ascii_lowercase();
    if name.is_empty() || name == "cn" {
        return Ok(false);
    }
    let file = format!("geosite-{name}.srs");
    if dir.join(&file).metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(true);
    }
    let urls = vec![
        format!("https://cdn.jsdelivr.net/gh/SagerNet/sing-geosite@rule-set/{file}"),
        format!("https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/{file}"),
        format!("https://ghproxy.net/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/{file}"),
        format!("https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/{file}"),
    ];
    ensure_one(dir, &file, &urls)
}

fn ensure_files(dir: &Path, files: &[(&str, &[&str])]) -> Result<bool> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("创建 ruleset 目录失败: {}", dir.display()))?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let _ = rt;
    for (name, urls) in files {
        let owned: Vec<String> = urls.iter().map(|u| u.to_string()).collect();
        ensure_one(dir, name, &owned)?;
    }
    Ok(true)
}

fn ensure_one(dir: &Path, name: &str, urls: &[String]) -> Result<bool> {
    let dest = dir.join(name);
    if dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(true);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut last_err = None;
    for url in urls {
        match rt.block_on(download(url)) {
            Ok(bytes) if bytes.len() > 32 => {
                let tmp = dir.join(format!("{name}.tmp"));
                std::fs::write(&tmp, &bytes)?;
                std::fs::rename(&tmp, &dest)?;
                return Ok(true);
            }
            Ok(b) => last_err = Some(format!("{url}: 响应过小 ({}B)", b.len())),
            Err(e) => last_err = Some(format!("{url}: {e}")),
        }
    }
    bail!(
        "下载 {name} 失败: {}",
        last_err.unwrap_or_else(|| "未知错误".into())
    )
}

async fn download(url: &str) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()?;
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}
