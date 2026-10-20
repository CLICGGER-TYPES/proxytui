//! 内置路由预设（类似 v2rayN 的“预定义规则集”），可在路由页一键添加。
//!
//! 条件里用的 `geosite:` / `geoip:` 由各内核的规则集/geo 文件解释；
//! sing-box 会在连接前按需下载对应的 rule-set 文件。

use crate::settings::{RouteAction, RouteRule};

pub struct RulePreset {
    pub name: &'static str,
    pub note: &'static str,
    pub action: RouteAction,
    pub domains: &'static [&'static str],
    pub ip_cidrs: &'static [&'static str],
}

impl RulePreset {
    pub fn to_rule(&self) -> RouteRule {
        RouteRule {
            name: self.name.to_string(),
            enabled: true,
            action: self.action,
            domains: self.domains.iter().map(|s| s.to_string()).collect(),
            ip_cidrs: self.ip_cidrs.iter().map(|s| s.to_string()).collect(),
            ports: Vec::new(),
            process: None,
        }
    }

    pub fn action_label(&self) -> &'static str {
        match self.action {
            RouteAction::Direct => "DIRECT",
            RouteAction::Proxy => "PROXY",
            RouteAction::Block => "BLOCK",
        }
    }
}

pub const PRESETS: &[RulePreset] = &[
    RulePreset {
        name: "私网直连",
        note: "局域网 / 回环地址不走代理",
        action: RouteAction::Direct,
        domains: &[],
        ip_cidrs: &[
            "127.0.0.0/8",
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
        ],
    },
    RulePreset {
        name: "本机域名直连",
        note: "localhost / *.local",
        action: RouteAction::Direct,
        domains: &["localhost", "*.local"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "大陆直连",
        note: "geosite:cn + geoip:cn，优先于“绕过大陆”开关",
        action: RouteAction::Direct,
        domains: &["geosite:cn"],
        ip_cidrs: &["geoip:cn"],
    },
    RulePreset {
        name: "广告拦截",
        note: "geosite:category-ads-all",
        action: RouteAction::Block,
        domains: &["geosite:category-ads-all"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "苹果直连",
        note: "geosite:apple",
        action: RouteAction::Direct,
        domains: &["geosite:apple"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "微软直连",
        note: "geosite:microsoft",
        action: RouteAction::Direct,
        domains: &["geosite:microsoft"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "私有域名直连",
        note: "geosite:private，局域网/内网域名",
        action: RouteAction::Direct,
        domains: &["geosite:private"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "Google 走代理",
        note: "geosite:google（v2rayN 白名单同款）",
        action: RouteAction::Proxy,
        domains: &["geosite:google"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "电报走代理",
        note: "geosite:telegram",
        action: RouteAction::Proxy,
        domains: &["geosite:telegram"],
        ip_cidrs: &[],
    },
    RulePreset {
        name: "OpenAI 走代理",
        note: "geosite:openai",
        action: RouteAction::Proxy,
        domains: &["geosite:openai"],
        ip_cidrs: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_usable() {
        for p in PRESETS {
            assert!(!p.name.is_empty());
            assert!(
                !p.domains.is_empty() || !p.ip_cidrs.is_empty(),
                "{} 没有条件", p.name
            );
            let r = p.to_rule();
            assert_eq!(r.name, p.name);
            assert!(r.enabled);
        }
    }
}
