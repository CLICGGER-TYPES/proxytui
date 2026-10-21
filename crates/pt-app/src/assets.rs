//! Geo / 规则集数据更新。
//!
//! 对齐 v2rayN 的“更新 Geo 文件”：一次性刷新 `geoip.dat` / `geosite.dat`，
//! 以及当前配置真正引用到的 sing-box `.srs` 规则集（大陆、广告、其余 geosite/geoip）。

use crate::{geo, ruleset};
use pt_core::settings::Settings;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Default)]
pub struct AssetReport {
    pub geo_ok: bool,
    /// 本地 geo 已与上游发布一致，跳过下载
    pub geo_skipped: bool,
    pub geo_error: Option<String>,
    pub sets_total: usize,
    pub sets_ok: usize,
    pub set_errors: Vec<String>,
}

impl AssetReport {
    pub fn ok(&self) -> bool {
        self.geo_ok && self.set_errors.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut out = if self.geo_ok && self.geo_skipped {
            "Geo 已是最新".to_string()
        } else if self.geo_ok {
            "Geo 已更新".to_string()
        } else {
            format!(
                "Geo 更新失败: {}",
                self.geo_error.clone().unwrap_or_else(|| "未知错误".into())
            )
        };
        out.push_str(&format!("，规则集 {}/{}", self.sets_ok, self.sets_total));
        if !self.set_errors.is_empty() {
            out.push_str(&format!("（{}）", self.set_errors.join("; ")));
        }
        out
    }
}

/// 当前配置需要哪些 rule-set：(kind, name)，kind 为 geosite / geoip。
///
/// 默认包含大陆与广告（与 v2rayN 的固定预取集合一致），
/// 其余从已启用规则里的 `geosite:` / `geoip:` 前缀提取。
pub fn required_sets(s: &Settings) -> Vec<(String, String)> {
    let mut set: BTreeSet<(String, String)> = BTreeSet::new();
    set.insert(("geosite".into(), "cn".into()));
    set.insert(("geoip".into(), "cn".into()));
    set.insert(("geosite".into(), "category-ads-all".into()));

    for rule in &s.routing.rules {
        if !rule.enabled {
            continue;
        }
        for d in &rule.domains {
            if let Some(name) = d.trim().to_ascii_lowercase().strip_prefix("geosite:") {
                if !name.is_empty() {
                    set.insert(("geosite".into(), name.to_string()));
                }
            }
        }
        for ip in &rule.ip_cidrs {
            if let Some(name) = ip.trim().to_ascii_lowercase().strip_prefix("geoip:") {
                // geoip:private 上游没有对应 rule-set，sing-box 用 ip_is_private 内置规则。
                if !name.is_empty() && name != "private" {
                    set.insert(("geoip".into(), name.to_string()));
                }
            }
        }
    }
    set.into_iter().collect()
}

/// 下载/刷新 geo 文件与规则集。`force=false` 只补缺失，`force=true` 全部重下。
pub fn update_all(
    geo_dir: &Path,
    ruleset_dir: &Path,
    settings: &Settings,
    force: bool,
    proxy: Option<&str>,
) -> AssetReport {
    let mut report = AssetReport::default();
    // 上游发布没变就不重下：.dat 有 16MB，弱网下重下代价太大。
    let up_to_date = !force
        && geo::has_xray_geo(geo_dir)
        && geo::local_geo_mtime(geo_dir)
            .zip(geo::release_published_at())
            .map(|(local, published)| local >= published)
            .unwrap_or(false);
    if up_to_date {
        report.geo_ok = true;
        report.geo_skipped = true;
    } else {
        // 已经判定要更新（上游有新发布或本地缺失），必须以 force 调下载器，
        // 否则会被 ensure_xray_geo 的“文件已存在就返回”短路，形成假成功。
        match geo::ensure_xray_geo_proxied(geo_dir, true, proxy) {
            Ok(()) => report.geo_ok = true,
            Err(e) => report.geo_error = Some(format!("{e:#}")),
        }
    }

    let sets = required_sets(settings);
    report.sets_total = sets.len();
    for (kind, name) in sets {
        // 规则集体积小（几十 KB），每次触发都重新拉取，和 v2rayN 一致。
        match ruleset::ensure_srs_proxied(ruleset_dir, &kind, &name, true, proxy) {
            Ok(_) => report.sets_ok += 1,
            Err(e) => report.set_errors.push(format!("{kind}-{name}: {e:#}")),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_sets_include_defaults_and_rules() {
        let mut s = Settings::default();
        s.routing.rules.push(pt_core::settings::RouteRule {
            name: "google".into(),
            enabled: true,
            action: pt_core::settings::RouteAction::Proxy,
            domains: vec!["geosite:google".into()],
            ip_cidrs: vec!["geoip:private".into(), "geoip:jp".into()],
            ports: vec![],
            process: None,
        });
        s.routing.rules.push(pt_core::settings::RouteRule {
            name: "disabled".into(),
            enabled: false,
            action: pt_core::settings::RouteAction::Proxy,
            domains: vec!["geosite:netflix".into()],
            ip_cidrs: vec![],
            ports: vec![],
            process: None,
        });
        let sets = required_sets(&s);
        let flat: Vec<String> = sets.iter().map(|(k, n)| format!("{k}:{n}")).collect();
        assert!(flat.contains(&"geosite:cn".to_string()));
        assert!(flat.contains(&"geoip:cn".to_string()));
        assert!(flat.contains(&"geosite:category-ads-all".to_string()));
        assert!(flat.contains(&"geosite:google".to_string()));
        assert!(flat.contains(&"geoip:jp".to_string()));
        assert!(!flat.contains(&"geoip:private".to_string()));
        assert!(!flat.contains(&"geosite:netflix".to_string()));
        let mut sorted = flat.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), flat.len(), "规则集列表有重复: {flat:?}");
    }
}
