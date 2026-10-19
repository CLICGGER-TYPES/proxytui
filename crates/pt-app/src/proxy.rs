use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Command;

const SCHEMA: &str = "org.gnome.system.proxy";

/// 把 "http host" 这类逻辑键映射到 (schema, key)。
fn target(key: &str) -> (&'static str, &'static str) {
    match key {
        "mode" => (SCHEMA, "mode"),
        "ignore-hosts" => (SCHEMA, "ignore-hosts"),
        "http host" => ("org.gnome.system.proxy.http", "host"),
        "http port" => ("org.gnome.system.proxy.http", "port"),
        "https host" => ("org.gnome.system.proxy.https", "host"),
        "https port" => ("org.gnome.system.proxy.https", "port"),
        "socks host" => ("org.gnome.system.proxy.socks", "host"),
        "socks port" => ("org.gnome.system.proxy.socks", "port"),
        _ => (SCHEMA, "mode"),
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Backup {
    mode: String,
    http_host: String,
    http_port: String,
    https_host: String,
    https_port: String,
    socks_host: String,
    socks_port: String,
    ignore_hosts: String,
}

/// GNOME 系统代理管理。仅在 gsettings 与 schema 可用时生效。
pub struct SystemProxy {
    backup_path: PathBuf,
}

impl SystemProxy {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            backup_path: cache_dir.join("proxy-backup.json"),
        }
    }

    pub fn available() -> bool {
        if std::env::var_os("PROXYTUI_NO_SYSTEM_PROXY").is_some() {
            return false;
        }
        let ok = Command::new("gsettings")
            .args(["list-keys", SCHEMA])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        ok
    }

    pub fn is_enabled(&self) -> bool {
        self.backup_path.exists()
    }

    fn ensure_backup(&self) -> Result<()> {
        if self.backup_path.exists() {
            return Ok(());
        }
        let backup = Backup {
                mode: get("mode")?,
                http_host: get("http host")?,
                http_port: get("http port")?,
                https_host: get("https host")?,
                https_port: get("https port")?,
                socks_host: get("socks host")?,
                socks_port: get("socks port")?,
            ignore_hosts: get("ignore-hosts")?,
        };
        if let Some(parent) = self.backup_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(&self.backup_path, serde_json::to_vec_pretty(&backup)?)
            .context("保存系统代理原始设置失败")?;
        Ok(())
    }

    pub fn enable(&self, host: &str, port: u16, bypass: &[String]) -> Result<()> {
        if !Self::available() {
            return Ok(());
        }
        self.ensure_backup()?;

        set("http host", host)?;
        set("http port", &port.to_string())?;
        set("https host", host)?;
        set("https port", &port.to_string())?;
        set("socks host", host)?;
        set("socks port", &port.to_string())?;
        if !bypass.is_empty() {
            let list = bypass
                .iter()
                .map(|x| format!("'{}'", x.replace('\'', "")))
                .collect::<Vec<_>>()
                .join(", ");
            set_raw("ignore-hosts", &format!("[{list}]"))?;
        }
        set("mode", "manual")?;
        Ok(())
    }

    /// 清除系统代理（先备份原值，断开时仍可恢复）。
    pub fn clear(&self) -> Result<()> {
        if !Self::available() {
            return Ok(());
        }
        self.ensure_backup()?;
        set("mode", "none")?;
        Ok(())
    }

    pub fn disable(&self) -> Result<()> {
        if !self.backup_path.exists() {
            return Ok(());
        }
        let raw = std::fs::read(&self.backup_path)?;
        let b: Backup = serde_json::from_slice(&raw)?;

        set("http host", &b.http_host)?;
        set("http port", &b.http_port)?;
        set("https host", &b.https_host)?;
        set("https port", &b.https_port)?;
        set("socks host", &b.socks_host)?;
        set("socks port", &b.socks_port)?;
        set_raw("ignore-hosts", &b.ignore_hosts)?;
        set(&"mode", &b.mode)?;
        std::fs::remove_file(&self.backup_path).ok();
        Ok(())
    }
}

fn get(key: &str) -> Result<String> {
    let (schema, name) = target(key);
    let out = Command::new("gsettings")
        .args(["get", schema, name])
        .output()
        .context("执行 gsettings get 失败")?;
    if !out.status.success() {
        bail!("gsettings get {key} 失败");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string())
}

fn set_raw(key: &str, value: &str) -> Result<()> {
    let (schema, name) = target(key);
    let out = Command::new("gsettings")
        .args(["set", schema, name, value])
        .output()
        .context("执行 gsettings set 失败")?;
    if !out.status.success() {
        bail!("gsettings set {key} 失败");
    }
    Ok(())
}

fn set(key: &str, value: &str) -> Result<()> {
    let (schema, name) = target(key);
    // 字符串值按 GVariant 语法加引号；数字不加
    let quoted;
    let v = if value.parse::<u32>().is_ok() || value == "true" || value == "false" {
        value
    } else {
        quoted = format!("'{value}'");
        &quoted
    };
    let out = Command::new("gsettings")
        .args(["set", schema, name, v])
        .output()
        .context("执行 gsettings set 失败")?;
    if !out.status.success() {
        bail!("gsettings set {key} 失败: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(())
}
