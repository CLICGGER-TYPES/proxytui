//! 内核（sing-box / Xray / mihomo）上游版本检测与自动更新。
//!
//! 流程：GitHub releases/latest → 比较本地 `core version` → 下载对应架构资产 →
//! 解包校验可执行 → 备份原文件 → 原子替换 → 失败回滚。

use anyhow::{Context, Result, bail};
use pt_core::settings::CoreKind;
use serde_json::Value;
use std::cmp::Ordering;
use std::io::{Cursor, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// 下载镜像前缀；空串表示直连 GitHub。顺序即优先级。
const MIRRORS: &[&str] = &["", "https://gh-proxy.com/", "https://ghproxy.net/"];
const MIN_BINARY_BYTES: usize = 1_000_000;

#[derive(Debug, Clone)]
pub struct CoreStatus {
    pub kind: CoreKind,
    pub path: Option<PathBuf>,
    /// 本地版本，例如 `1.14.3`
    pub current: Option<String>,
    /// 上游最新版本
    pub latest: Option<String>,
    pub newer: bool,
    pub error: Option<String>,
}

impl CoreStatus {
    pub fn has_update(&self) -> bool {
        self.newer && self.latest.is_some()
    }

    /// 设置页一行摘要。
    pub fn summary(&self) -> String {
        match (&self.current, &self.latest, self.error.as_deref()) {
            (Some(cur), Some(latest), None) if self.newer => format!("{cur} → {latest}"),
            (Some(cur), _, None) => format!("{cur} 已最新"),
            (None, _, Some(err)) => err.to_string(),
            (Some(cur), _, Some(_)) => format!("{cur}（检查失败）"),
            _ => "未检测".into(),
        }
    }
}

/// 自管内核目录：PATH 里找不到内核时，proxytui 自己装到这里并自动发现。
pub fn managed_core_path(kind: CoreKind) -> std::path::PathBuf {
    let base = std::env::var_os("PROXYTUI_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("proxytui")
        });
    base.join("cores").join(kind.binary())
}

pub fn repo(kind: CoreKind) -> &'static str {
    match kind {
        CoreKind::SingBox => "SagerNet/sing-box",
        CoreKind::Xray => "XTLS/Xray-core",
        CoreKind::Mihomo => "MetaCubeX/mihomo",
    }
}

fn target_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    }
}

fn version_args(kind: CoreKind) -> &'static [&'static str] {
    match kind {
        CoreKind::Mihomo => &["-v"],
        _ => &["version"],
    }
}

/// 从 `SingBox version 1.14.3` / `Xray 26.3.27 ...` / `Mihomo Meta v1.19.32 ...` 提取版本号。
pub fn normalize_version(raw: &str) -> String {
    raw.split_whitespace()
        .find(|token| {
            let t = token.trim_start_matches('v');
            t.contains('.') && t.chars().next().is_some_and(|c| c.is_ascii_digit())
        })
        .map(|t| t.trim_start_matches('v').to_string())
        .unwrap_or_default()
}

fn version_parts(s: &str) -> Vec<u64> {
    s.split('-')
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

/// 语义化版本比较（忽略预发布后缀）。
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    let (mut pa, mut pb) = (version_parts(a), version_parts(b));
    // 1.14 与 1.14.0 是同一版本，补零后再比。
    let len = pa.len().max(pb.len());
    pa.resize(len, 0);
    pb.resize(len, 0);
    pa.cmp(&pb)
}

fn run_version(kind: CoreKind, path: &Path) -> Option<String> {
    let out = Command::new(path).args(version_args(kind)).output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.trim().is_empty() {
        text = String::from_utf8_lossy(&out.stderr).to_string();
    }
    let v = normalize_version(text.lines().next().unwrap_or_default());
    (!v.is_empty()).then_some(v)
}

fn client(proxy: Option<&str>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent("proxytui/0.1");
    if let Some(proxy) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    builder.build().context("创建 HTTP 客户端失败")
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn mirror_urls(url: &str) -> Vec<String> {
    MIRRORS.iter().map(|p| format!("{p}{url}")).collect()
}

async fn get_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}

/// 取上游最新版本号与资产列表；直连失败时依次尝试镜像。
fn latest_release(
    kind: CoreKind,
    client: &reqwest::Client,
    rt: &tokio::runtime::Runtime,
) -> Result<(String, Vec<(String, String)>)> {
    let api = format!("https://api.github.com/repos/{}/releases/latest", repo(kind));
    let mut last_err = None;
    for url in mirror_urls(&api) {
        match rt.block_on(get_bytes(client, &url)) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) => {
                    let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
                    if tag.is_empty() {
                        last_err = Some(format!("{url}: 缺少 tag_name"));
                        continue;
                    }
                    let assets = v["assets"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|a| {
                            Some((
                                a["name"].as_str()?.to_string(),
                                a["browser_download_url"].as_str()?.to_string(),
                            ))
                        })
                        .collect();
                    return Ok((tag, assets));
                }
                Err(e) => last_err = Some(format!("{url}: 响应不是合法 JSON ({e})")),
            },
            Err(e) => last_err = Some(format!("{url}: {e}")),
        }
    }
    bail!(
        "查询 {} 最新版本失败: {}",
        kind.binary(),
        last_err.unwrap_or_else(|| "未知错误".into())
    )
}

/// 按当前架构挑选发布资产。
pub fn pick_asset(kind: CoreKind, tag: &str, assets: &[(String, String)]) -> Option<(String, String)> {
    let ver = tag.trim_start_matches('v');
    let arch = target_arch();
    let wanted: Vec<String> = match kind {
        CoreKind::SingBox => vec![
            format!("sing-box-{ver}-linux-{arch}.tar.gz"),
            format!("sing-box-{ver}-linux-{arch}-glibc.tar.gz"),
            format!("sing-box-{ver}-linux-{arch}-musl.tar.gz"),
        ],
        CoreKind::Xray => {
            let a = if arch == "arm64" { "arm64-v8a" } else { "64" };
            vec![format!("Xray-linux-{a}.zip")]
        }
        CoreKind::Mihomo => vec![
            format!("mihomo-linux-{arch}-{tag}.gz"),
            format!("mihomo-linux-{arch}-compatible-{tag}.gz"),
        ],
    };
    for name in wanted {
        if let Some((n, u)) = assets.iter().find(|(n, _)| n == &name) {
            return Some((n.clone(), u.clone()));
        }
    }
    None
}

fn download_asset(
    client: &reqwest::Client,
    rt: &tokio::runtime::Runtime,
    url: &str,
) -> Result<Vec<u8>> {
    let mut errors: Vec<String> = Vec::new();
    // GitHub 直连偶发抖动：镜像全部失败后再补一次直连重试。
    let mut candidates = mirror_urls(url);
    candidates.push(url.to_string());
    for candidate in candidates {
        match rt.block_on(get_bytes(client, &candidate)) {
            Ok(bytes) if bytes.len() >= MIN_BINARY_BYTES / 8 => return Ok(bytes),
            Ok(bytes) => errors.push(format!("{candidate}: 响应过小 ({} B)", bytes.len())),
            Err(e) => errors.push(format!("{candidate}: {e:#}")),
        }
    }
    bail!("下载失败: {}", errors.join(" | "))
}

/// 从 tar.gz / zip / gz 中取出内核可执行文件内容。
pub fn extract_binary(kind: CoreKind, asset: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let name = kind.binary();
    if asset.ends_with(".tar.gz") {
        let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
        let mut archive = tar::Archive::new(decoder);
        for entry in archive.entries().context("读取 tar 失败")? {
            let mut entry = entry.context("读取 tar 条目失败")?;
            let path = entry.path().context("读取 tar 路径失败")?.to_path_buf();
            if path.file_name().and_then(|s| s.to_str()) == Some(name) {
                let mut out = Vec::new();
                entry.read_to_end(&mut out)?;
                return Ok(out);
            }
        }
        bail!("压缩包内未找到 {name}");
    }
    if asset.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("读取 zip 失败")?;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).context("读取 zip 条目失败")?;
            let entry_name = file.name().map(|n| n.to_string()).unwrap_or_default();
            if Some(name) == entry_name.rsplit('/').next() {
                let mut out = Vec::new();
                file.read_to_end(&mut out)?;
                return Ok(out);
            }
        }
        bail!("zip 内未找到 {name}");
    }
    if asset.ends_with(".gz") {
        let mut decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
        let mut out = Vec::new();
        decoder.read_to_end(&mut out)?;
        return Ok(out);
    }
    bail!("不支持的资产格式: {asset}");
}

/// 检测单个内核的上游版本（阻塞，适合后台线程）。
pub fn check(kind: CoreKind) -> CoreStatus {
    let path = crate::CoreSpec::detect(kind).ok().map(|s| s.binary);
    let current = path.as_deref().and_then(|p| run_version(kind, p));
    let mut status = CoreStatus {
        kind,
        path: path.clone(),
        current,
        latest: None,
        newer: false,
        error: None,
    };
    if path.is_none() {
        status.error = Some("未安装（高级 → 核心更新 可一键安装）".into());
        return status;
    }
    let checked = client(None).and_then(|c| Ok((c, runtime()?))).and_then(|(c, rt)| {
        latest_release(kind, &c, &rt).map(|(tag, _)| normalize_version(&tag))
    });
    match checked {
        Ok(latest) if !latest.is_empty() => {
            status.newer = match &status.current {
                Some(cur) => version_cmp(&latest, cur).is_gt(),
                None => true,
            };
            status.latest = Some(latest);
        }
        Ok(_) => status.error = Some("上游版本号为空".into()),
        Err(e) => status.error = Some(format!("{e:#}")),
    }
    status
}

pub fn check_all() -> Vec<CoreStatus> {
    CoreKind::all().iter().copied().map(check).collect()
}

/// 下载并替换单个内核；仅当本地版本落后（或 `force`）时执行。
pub fn update(kind: CoreKind, force: bool) -> Result<String> {
    update_proxied(kind, force, None)
}

/// `proxy` 形如 `http://127.0.0.1:7890`，与 geo 更新一致：弱网/受限网络走本地代理。
pub fn update_proxied(kind: CoreKind, force: bool, proxy: Option<&str>) -> Result<String> {
    let installed = crate::CoreSpec::detect(kind).ok().map(|s| s.binary);
    let dest = installed
        .clone()
        .unwrap_or_else(|| managed_core_path(kind));
    let current = installed.as_ref().and_then(|p| run_version(kind, p));

    let client = client(proxy)?;
    let rt = runtime()?;
    let (tag, assets) = latest_release(kind, &client, &rt)?;
    let latest = normalize_version(&tag);
    if latest.is_empty() {
        bail!("{} 上游版本号解析失败: {tag}", kind.binary());
    }
    if !force {
        if let Some(cur) = &current {
            if !version_cmp(&latest, cur).is_gt() {
                return Ok(format!("{} 已是最新 ({cur})", kind.binary()));
            }
        }
    }

    let (asset_name, asset_url) = pick_asset(kind, &tag, &assets).with_context(|| {
        format!(
            "{} {} 没有匹配 {} 的发布资产",
            kind.binary(),
            latest,
            target_arch()
        )
    })?;
    let bytes = download_asset(&client, &rt, &asset_url)?;
    let raw = extract_binary(kind, &asset_name, bytes)?;
    if raw.len() < MIN_BINARY_BYTES {
        bail!("{} 解包后体积异常 ({} B)", kind.binary(), raw.len());
    }

    let dir = dest.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)
        .with_context(|| format!("创建内核目录失败: {}", dir.display()))?;
    let tmp = dir.join(format!(".{}.new-{}", kind.binary(), std::process::id()));
    std::fs::write(&tmp, &raw).with_context(|| {
        format!(
            "写入 {} 失败（目录不可写；系统目录需要 sudo，建议把内核放到 ~/.local/bin）",
            tmp.display()
        )
    })?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;

    // 先确认新二进制能跑，再动原文件。
    if run_version(kind, &tmp).is_none() {
        let _ = std::fs::remove_file(&tmp);
        bail!("{} {} 无法执行（架构或格式不匹配），已放弃更新", kind.binary(), latest);
    }

    let backup = dir.join(format!("{}.bak", kind.binary()));
    // 首次安装没有原文件；升级时备份失败就不要替换（没有回滚手段）。
    let had_old = dest.is_file();
    if had_old {
        if let Err(e) = std::fs::copy(&dest, &backup) {
            let _ = std::fs::remove_file(&tmp);
            bail!("备份 {} 失败，已放弃更新: {e}", dest.display());
        }
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        bail!("替换 {} 失败: {e}", dest.display());
    }
    if run_version(kind, &dest).is_none() {
        if had_old {
            let _ = std::fs::rename(&backup, &dest);
        }
        bail!("替换后校验失败，已回滚 {}", kind.binary());
    }
    if had_old {
        let _ = std::fs::remove_file(&backup);
    }

    if installed.is_none() {
        Ok(format!(
            "已安装 {} {} → {}",
            kind.binary(),
            latest,
            dest.display()
        ))
    } else {
        Ok(format!(
            "{} {} → {}",
            kind.binary(),
            current.unwrap_or_else(|| "?".into()),
            latest
        ))
    }
}

/// 更新所有“有更新”的内核，返回逐个结果。
pub fn update_outdated(proxy: Option<&str>) -> Vec<(CoreKind, Result<String>)> {
    let statuses = check_all();
    let mut out = Vec::new();
    for st in statuses {
        // 未安装的内核也走安装流程
        if st.has_update() || st.path.is_none() {
            let result = update_proxied(st.kind, false, proxy);
            out.push((st.kind, result));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(normalize_version("sing-box version 1.14.3"), "1.14.3");
        assert_eq!(normalize_version("Xray 26.3.27 (Xray, Penetrates Everything.)"), "26.3.27");
        assert_eq!(
            normalize_version("Mihomo Meta v1.19.32 linux amd64 with go1.26.8"),
            "1.19.32"
        );
        assert_eq!(normalize_version("garbage"), "");
    }

    #[test]
    fn compares_versions() {
        assert!(version_cmp("1.15.0", "1.14.3").is_gt());
        assert!(version_cmp("1.14.3", "1.14.3").is_eq());
        assert!(version_cmp("1.9.0", "1.10.0").is_lt());
        assert!(version_cmp("26.3.27", "25.12.0").is_gt());
        assert!(version_cmp("1.19.32", "1.19.9").is_gt());
    }

    #[test]
    fn picks_assets_per_core() {
        let assets = vec![
            ("sing-box-1.15.0-linux-amd64.tar.gz".to_string(), "u1".to_string()),
            ("Xray-linux-64.zip".to_string(), "u2".to_string()),
            ("mihomo-linux-amd64-v1.20.0.gz".to_string(), "u3".to_string()),
        ];
        if target_arch() == "amd64" {
            assert_eq!(pick_asset(CoreKind::SingBox, "v1.15.0", &assets).unwrap().1, "u1");
            assert_eq!(pick_asset(CoreKind::Xray, "v26.4.0", &assets).unwrap().1, "u2");
            assert_eq!(pick_asset(CoreKind::Mihomo, "v1.20.0", &assets).unwrap().1, "u3");
        }
        assert!(pick_asset(CoreKind::SingBox, "v9.9.9", &assets).is_none());
    }

    #[test]
    fn extracts_gz_binary() {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(b"#!/bin/sh\necho fake\n").unwrap();
        let bytes = enc.finish().unwrap();
        let out = extract_binary(CoreKind::Mihomo, "mihomo-linux-amd64-v1.0.0.gz", bytes).unwrap();
        assert_eq!(out, b"#!/bin/sh\necho fake\n");
    }
}
