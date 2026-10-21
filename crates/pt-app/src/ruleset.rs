use anyhow::{Context, Result, bail};
use std::path::Path;
use std::time::Duration;

/// 规则集来源：SagerNet 的 geosite / geoip rule-set 分支（上游每日重新生成）。
fn urls_for(kind: &str, name: &str) -> Vec<String> {
    let file = format!("{kind}-{name}.srs");
    vec![
        format!("https://cdn.jsdelivr.net/gh/SagerNet/sing-{kind}@rule-set/{file}"),
        format!("https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-{kind}/rule-set/{file}"),
        format!("https://ghproxy.net/https://raw.githubusercontent.com/SagerNet/sing-{kind}/rule-set/{file}"),
        format!("https://raw.githubusercontent.com/SagerNet/sing-{kind}/rule-set/{file}"),
    ]
}

/// 确保一个 rule-set 文件存在；`force` 时无论是否已有都重新下载。
pub fn ensure_srs(dir: &Path, kind: &str, name: &str, force: bool) -> Result<bool> {
    ensure_srs_proxied(dir, kind, name, force, None)
}

/// `proxy` 形如 `http://127.0.0.1:7890`；有代理时走代理下载。
pub fn ensure_srs_proxied(
    dir: &Path,
    kind: &str,
    name: &str,
    force: bool,
    proxy: Option<&str>,
) -> Result<bool> {
    let name = name.trim().to_ascii_lowercase();
    if name.is_empty() {
        return Ok(false);
    }
    let file = format!("{kind}-{name}.srs");
    ensure_one(dir, &file, &urls_for(kind, &name), force, proxy)
}

/// 确保 sing-box 的 CN rule-set 已缓存。返回是否可用。
pub fn ensure_cn(dir: &Path) -> Result<bool> {
    ensure_srs(dir, "geosite", "cn", false)?;
    ensure_srs(dir, "geoip", "cn", false)
}

pub fn ensure_ads(dir: &Path) -> Result<bool> {
    ensure_srs(dir, "geosite", "category-ads-all", false)
}

/// 按需下载任意 geosite 规则集（geosite-<name>.srs）。
pub fn ensure_geosite(dir: &Path, name: &str) -> Result<bool> {
    if name.trim().is_empty() || name.eq_ignore_ascii_case("cn") {
        return Ok(false);
    }
    ensure_srs(dir, "geosite", name, false)
}

fn ensure_one(
    dir: &Path,
    name: &str,
    urls: &[String],
    force: bool,
    proxy: Option<&str>,
) -> Result<bool> {
    let start = std::time::Instant::now();
    const BUDGET: std::time::Duration = std::time::Duration::from_secs(60);
    std::fs::create_dir_all(dir)
        .with_context(|| format!("创建 ruleset 目录失败: {}", dir.display()))?;
    let dest = dir.join(name);
    if !force && dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(true);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut last_err = None;
    for url in urls {
        if start.elapsed() > BUDGET {
            last_err = Some("下载预算耗尽".to_string());
            break;
        }
        match rt.block_on(download(url, proxy)) {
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

async fn download(url: &str, proxy: Option<&str>) -> Result<Vec<u8>> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(25));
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
