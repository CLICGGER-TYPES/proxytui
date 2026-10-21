use anyhow::{Context, Result, bail};
use pt_core::model::NodeSort;
use pt_core::sub::{ParsedSubscription, parse_subscription};
use pt_core::Subscription;
use std::time::Duration;

pub struct Fetcher {
    client: reqwest::Client,
    /// 订阅转换服务地址；设置后所有订阅请求会先过转换器
    convert_base: Option<String>,
}

impl Fetcher {
    pub fn new(timeout: Duration) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent("proxytui/0.1")
            .build()
            .context("创建 HTTP 客户端失败")?;
        Ok(Self {
            client,
            convert_base: None,
        })
    }

    /// 拉订阅并保留 `subscription-userinfo` 头（流量/到期）。
    pub async fn fetch_with_traffic(
        &self,
        url: &str,
        ua: Option<&str>,
        headers: &std::collections::BTreeMap<String, String>,
    ) -> Result<(String, pt_core::sub::SubTraffic)> {
        let target = match self.convert_base.as_deref().filter(|b| !b.is_empty()) {
            Some(base) => {
                let sep = if base.contains('?') { '&' } else { '?' };
                let encoded: String =
                    url::form_urlencoded::byte_serialize(url.as_bytes()).collect();
                format!("{base}{sep}url={encoded}")
            }
            None => url.to_string(),
        };
        let (text, info) = self.fetch_full(&target, ua, headers).await?;
        Ok((
            text,
            pt_core::sub::SubTraffic {
                upload: info.upload,
                download: info.download,
                total: info.total,
                expire: info.expire,
            },
        ))
    }

    async fn fetch_full(
        &self,
        url: &str,
        ua: Option<&str>,
        headers: &std::collections::BTreeMap<String, String>,
    ) -> Result<(String, TrafficInfo)> {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            bail!("订阅地址必须是 http(s) URL");
        }
        let mut req = self.client.get(url);
        if let Some(ua) = ua {
            req = req.header(reqwest::header::USER_AGENT, ua);
        }
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req.send().await.with_context(|| format!("请求订阅失败: {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!("订阅返回 HTTP {status}");
        }
        let info = parse_traffic_headers(resp.headers());
        let text = resp.text().await.context("读取订阅内容失败")?;
        Ok((text, info))
    }

    /// 设置订阅转换服务（v2rayN 的 subconverter 用法）。
    pub fn with_converter(mut self, base: Option<String>) -> Self {
        self.convert_base = base.filter(|s| !s.trim().is_empty());
        self
    }

    pub async fn fetch(
        &self,
        url: &str,
        ua: Option<&str>,
        headers: &std::collections::BTreeMap<String, String>,
    ) -> Result<String> {
        Ok(self.fetch_full(url, ua, headers).await?.0)
    }

    pub async fn fetch_and_parse(
        &self,
        url: &str,
        ua: Option<&str>,
    ) -> Result<ParsedSubscription> {
        let text = self
            .fetch(url, ua, &std::collections::BTreeMap::new())
            .await?;
        parse_subscription(&text).context("解析订阅内容失败")
    }

    /// 按订阅配置拉取：自定义 UA / 请求头 / 别名正则过滤 / 排序。
    pub async fn fetch_for_subscription(&self, sub: &Subscription) -> Result<ParsedSubscription> {
        let mut urls = vec![sub.url.clone()];
        urls.extend(
            sub.more_urls
                .iter()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty()),
        );

        let mut parsed = ParsedSubscription::default();
        let mut seen = std::collections::HashSet::new();
        let mut succeeded = 0usize;
        for url in &urls {
            match self
                .fetch_with_traffic(url, sub.user_agent.as_deref(), &sub.headers)
                .await
                .and_then(|(text, traffic)| {
                    parse_subscription(&text)
                        .map(|mut p| {
                            p.traffic = traffic;
                            p
                        })
                        .context("解析订阅内容失败")
                })
            {
                Ok(mut part) => {
                    succeeded += 1;
                    if !part.traffic.is_empty() {
                        parsed.traffic = part.traffic.clone();
                    }
                    for n in part.nodes.drain(..) {
                        if seen.insert(n.fingerprint()) {
                            parsed.nodes.push(n);
                        }
                    }
                    for w in part.warnings {
                        parsed.warnings.push(format!("{url}: {w}"));
                    }
                }
                Err(e) => parsed.warnings.push(format!("{url}: {e}")),
            }
        }
        if succeeded == 0 {
            anyhow::bail!(
                "所有订阅地址都失败: {}",
                parsed.warnings.join("; ")
            );
        }

        if !sub.filter.trim().is_empty() {
            let re = regex::Regex::new(&sub.filter)
                .with_context(|| format!("别名过滤正则无效: {}", sub.filter))?;
            parsed.nodes.retain(|n| re.is_match(&n.name));
        }
        if sub.sort == NodeSort::Name {
            parsed.nodes.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Ok(parsed)
    }
}

/// 订阅流量信息（部分机场在 HTTP 头里返回）
#[derive(Debug, Default, Clone)]
pub struct TrafficInfo {
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expire: Option<i64>,
}

pub fn parse_traffic_headers(headers: &reqwest::header::HeaderMap) -> TrafficInfo {
    headers
        .get("subscription-userinfo")
        .and_then(|v| v.to_str().ok())
        .map(parse_userinfo)
        .unwrap_or_default()
}

/// 从 `subscription-userinfo: upload=1; download=2; total=3; expire=4` 解析
pub fn parse_userinfo(value: &str) -> TrafficInfo {
    let mut info = TrafficInfo::default();
    for part in value.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "upload" => info.upload = v.parse().ok(),
            "download" => info.download = v.parse().ok(),
            "total" => info.total = v.parse().ok(),
            "expire" => info.expire = v.parse().ok(),
            _ => {}
        }
    }
    info
}

pub fn merge_subscription(sub: &mut Subscription, parsed: &ParsedSubscription) {
    sub.node_count = parsed.nodes.len();
    sub.last_updated = Some(chrono::Utc::now());
    sub.last_error = None;
    if !parsed.traffic.is_empty() {
        if parsed.traffic.upload.is_some() || parsed.traffic.download.is_some() {
            sub.traffic_used = Some(
                parsed.traffic.upload.unwrap_or(0) + parsed.traffic.download.unwrap_or(0),
            );
        }
        if parsed.traffic.total.is_some() {
            sub.traffic_total = parsed.traffic.total;
        }
        if let Some(exp) = parsed.traffic.expire {
            sub.expires_at = chrono::DateTime::from_timestamp(exp, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_userinfo() {
        let info = parse_userinfo("upload=1024; download=2048; total=10240; expire=1735689600");
        assert_eq!(info.upload, Some(1024));
        assert_eq!(info.download, Some(2048));
        assert_eq!(info.total, Some(10240));
        assert_eq!(info.expire, Some(1735689600));
    }
}
