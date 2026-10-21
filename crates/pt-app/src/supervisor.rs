use anyhow::{Context, Result, bail};
use pt_core::settings::CoreKind;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const LOG_CAPACITY: usize = 2000;

struct LogCache {
    offset: u64,
    lines: VecDeque<String>,
}

#[derive(Debug, Clone)]
pub struct CoreSpec {
    pub kind: CoreKind,
    pub binary: PathBuf,
}

impl CoreSpec {
    pub fn detect(kind: CoreKind) -> Result<Self> {
        let name = kind.binary();
        let binary = which(name)
            .or_else(|| {
                let p = crate::coreupdate::managed_core_path(kind);
                p.is_file().then_some(p)
            })
            .with_context(|| {
                format!("未找到 core 可执行文件: {name}（可用“核心更新”自动安装）")
            })?;
        Ok(Self { kind, binary })
    }

    pub fn version(&self) -> Option<String> {
        let args: &[&str] = match self.kind {
            CoreKind::Mihomo => &["-v"],
            _ => &["version"],
        };
        let out = Command::new(&self.binary).args(args).output().ok()?;
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        if text.trim().is_empty() {
            text = String::from_utf8_lossy(&out.stderr).to_string();
        }
        text.lines().next().map(|s| s.trim().to_string())
    }

    fn check_args(&self, config: &Path) -> Vec<String> {
        match self.kind {
            CoreKind::SingBox => vec!["check".into(), "-c".into(), path_s(config)],
            CoreKind::Xray => vec!["-test".into(), "-config".into(), path_s(config)],
            CoreKind::Mihomo => vec!["-t".into(), "-f".into(), path_s(config)],
        }
    }

    fn run_args(&self, config: &Path) -> Vec<String> {
        match self.kind {
            CoreKind::SingBox => vec!["run".into(), "-c".into(), path_s(config)],
            CoreKind::Xray => vec!["-c".into(), path_s(config)],
            CoreKind::Mihomo => vec!["-f".into(), path_s(config)],
        }
    }
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// 进程存在、不是僵尸、comm 与预期 core 名一致。
fn process_alive(pid: i32, expected: &str) -> bool {
    let comm = match std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        Ok(c) => c,
        Err(_) => return false,
    };
    if comm.trim() != expected {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(')')
            .map(|(_, rest)| rest.split_whitespace().next() != Some("Z"))
            .unwrap_or(false),
        Err(_) => false,
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub struct Supervisor {
    spec: CoreSpec,
    run_dir: PathBuf,
    child: Option<Child>,
    /// 接管的上一个 TUI 实例留下的 core 进程
    adopted_pid: Option<i32>,
    envs: Vec<(String, String)>,
    log_path: PathBuf,
    log_cache: Mutex<LogCache>,
    pub started_at: Option<Instant>,
}

impl Supervisor {
    pub fn new(spec: CoreSpec, run_dir: impl Into<PathBuf>) -> Self {
        let run_dir = run_dir.into();
        let log_path = run_dir.join("core.log");
        // 从文件末尾开始：新实例不该显示上一个 core 进程残留的日志。
        let offset = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
        Self {
            spec,
            log_path,
            run_dir,
            child: None,
            adopted_pid: None,
            envs: Vec::new(),
            log_cache: Mutex::new(LogCache {
                offset,
                lines: VecDeque::with_capacity(LOG_CAPACITY),
            }),
            started_at: None,
        }
    }

    /// 检查 pidfile 指向的 core 是否还活着（排除僵尸），活着则返回 pid 供接管。
    pub fn adopt_pid(run_dir: &Path, expected: &str) -> Option<i32> {
        let text = std::fs::read_to_string(run_dir.join("core.pid")).ok()?;
        let pid: i32 = text.trim().parse().ok()?;
        process_alive(pid, expected).then_some(pid)
    }

    /// core 是否还活着：自己起的看子进程状态，接管来的看进程与 comm。
    pub fn is_alive(&mut self) -> bool {
        if let Some(child) = self.child.as_mut() {
            return child.try_wait().ok().flatten().is_none();
        }
        if let Some(pid) = self.adopted_pid {
            return process_alive(pid, self.spec.kind.binary());
        }
        false
    }

    pub fn adopt(&mut self, pid: i32) {
        // 接管的是正在跑的 core：从头回放它的日志才有意义。
        if let Ok(mut c) = self.log_cache.lock() {
            c.offset = 0;
            c.lines.clear();
        }
        self.adopted_pid = Some(pid);
        self.push_log(format!("[core] 已接管运行中的进程 pid={pid}"));
    }

    /// 清理上次异常退出残留的 core 进程（TUI 被 SIGKILL 时 Drop 不会执行）。
    pub fn cleanup_stale(run_dir: &Path) {
        let pidfile = run_dir.join("core.pid");
        if let Ok(text) = std::fs::read_to_string(&pidfile) {
            if let Ok(pid) = text.trim().parse::<i32>() {
                let _ = nix::sys::signal::killpg(
                    nix::unistd::Pid::from_raw(pid),
                    nix::sys::signal::Signal::SIGTERM,
                );
            }
            let _ = std::fs::remove_file(&pidfile);
        }
    }

    pub fn set_envs(&mut self, envs: Vec<(String, String)>) {
        self.envs = envs;
    }

    pub fn spec(&self) -> &CoreSpec {
        &self.spec
    }

    /// 从 core.log 增量读取，TUI 重启/接管后也能看到历史日志。
    pub fn logs(&self) -> Vec<String> {
        let mut cache = match self.log_cache.lock() {
            Ok(c) => c,
            Err(_) => return Vec::new(),
        };
        let len = std::fs::metadata(&self.log_path).map(|m| m.len()).unwrap_or(0);
        if len < cache.offset {
            cache.offset = 0;
            cache.lines.clear();
        }
        if len > cache.offset {
            let mut start = cache.offset;
            if len - start > 512 * 1024 {
                start = len - 512 * 1024;
                cache.lines.clear();
            }
            if let Ok(mut f) = std::fs::File::open(&self.log_path) {
                if f.seek(SeekFrom::Start(start)).is_ok() {
                    let mut buf = Vec::new();
                    if f.read_to_end(&mut buf).is_ok() {
                        let text = String::from_utf8_lossy(&buf);
                        let mut consumed = 0usize;
                        for part in text.split_inclusive('\n') {
                            if part.ends_with('\n') {
                                consumed += part.len();
                                let line = strip_ansi(part.trim_end_matches(['\r', '\n']));
                                if cache.lines.len() >= LOG_CAPACITY {
                                    cache.lines.pop_front();
                                }
                                cache.lines.push_back(line);
                            }
                        }
                        cache.offset = start + consumed as u64;
                    }
                }
            }
        }
        cache.lines.iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        let _ = std::fs::write(&self.log_path, "");
        if let Ok(mut c) = self.log_cache.lock() {
            c.offset = 0;
            c.lines.clear();
        }
    }

    fn config_path(&self) -> PathBuf {
        let ext = match self.spec.kind {
            CoreKind::Mihomo => "yaml",
            _ => "json",
        };
        self.run_dir.join(format!("config.{ext}"))
    }

    /// 写入配置并调用 core 自带校验；失败不落盘到运行配置。
    pub fn write_and_check(&self, config_text: &str) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.run_dir)
            .with_context(|| format!("创建运行目录失败: {}", self.run_dir.display()))?;
        let ext = match self.spec.kind {
            CoreKind::Mihomo => "yaml",
            _ => "json",
        };
        let tmp = self.run_dir.join(format!("config.check.{ext}"));
        std::fs::write(&tmp, config_text).context("写入临时配置失败")?;

        let out = Command::new(&self.spec.binary)
            .args(self.spec.check_args(&tmp))
            .output()
            .with_context(|| format!("执行 {} 配置校验失败", self.spec.binary.display()))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let msg = format!(
                "配置校验未通过:\n{}{}",
                stdout.trim(),
                if stderr.trim().is_empty() {
                    String::new()
                } else {
                    format!("\n{}", stderr.trim())
                }
            );
            let _ = std::fs::write(self.run_dir.join("check-error.log"), &msg);
            let _ = std::fs::remove_file(&tmp);
            bail!(msg);
        }

        let final_path = self.config_path();
        std::fs::rename(&tmp, &final_path).context("替换运行配置失败")?;
        Ok(final_path)
    }

    /// 启动 core；若已有实例先停。调用方应先 write_and_check。
    pub fn start(&mut self) -> Result<()> {
        self.stop().ok();
        let config = self.config_path();
        if !config.exists() {
            bail!("运行配置不存在: {}", config.display());
        }

        std::fs::create_dir_all(&self.run_dir).ok();
        let log_file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.log_path)
            .with_context(|| format!("创建 core 日志失败: {}", self.log_path.display()))?;
        if let Ok(mut c) = self.log_cache.lock() {
            c.offset = 0;
            c.lines.clear();
        }

        let mut cmd = Command::new(&self.spec.binary);
        cmd.args(self.spec.run_args(&config))
            .envs(self.envs.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file.try_clone()?))
            .stderr(Stdio::from(log_file));
        // 独立进程组，便于整组终止
        cmd.process_group(0);

        let child = cmd.spawn().with_context(|| {
            format!("启动 core 失败: {}", self.spec.binary.display())
        })?;
        let pid = child.id();

        self.child = Some(child);
        let _ = std::fs::write(self.run_dir.join("core.pid"), pid.to_string());
        self.started_at = Some(Instant::now());
        Ok(())
    }

    /// 等待本地端口可用，返回是否在超时内就绪。
    pub fn wait_ready(&mut self, port: u16, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !self.is_running() {
                return false;
            }
            if std::net::TcpStream::connect_timeout(
                &(std::net::Ipv4Addr::LOCALHOST, port).into(),
                Duration::from_millis(300),
            )
            .is_ok()
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        false
    }

    pub fn is_running(&mut self) -> bool {
        if let Some(pid) = self.adopted_pid {
            if process_alive(pid, self.spec.kind.binary()) {
                return true;
            }
            self.adopted_pid = None;
            self.push_log("[core] 接管的进程已退出".into());
        }
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    self.push_log(format!("[core] 进程已退出: {status}"));
                    self.child = None;
                    self.started_at = None;
                    false
                }
                Err(_) => false,
            },
            None => false,
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.child
            .as_ref()
            .map(|c| c.id())
            .or_else(|| self.adopted_pid.map(|p| p as u32))
    }

    pub fn stop(&mut self) -> Result<()> {
        if let Some(pid) = self.adopted_pid.take() {
            let p = nix::unistd::Pid::from_raw(pid);
            let _ = nix::sys::signal::killpg(p, nix::sys::signal::Signal::SIGTERM);
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline && process_alive(pid, self.spec.kind.binary()) {
                std::thread::sleep(Duration::from_millis(100));
            }
            if process_alive(pid, self.spec.kind.binary()) {
                let _ = nix::sys::signal::killpg(p, nix::sys::signal::Signal::SIGKILL);
            }
            let _ = std::fs::remove_file(self.run_dir.join("core.pid"));
            self.push_log("[core] 已停止接管的进程".into());
        }
        if let Some(mut child) = self.child.take() {
            let pid = child.id() as i32;
            // 先杀进程组
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGTERM,
            );
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    _ => {
                        let _ = nix::sys::signal::killpg(
                            nix::unistd::Pid::from_raw(pid),
                            nix::sys::signal::Signal::SIGKILL,
                        );
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
            self.push_log("[core] 已停止".into());
        }
        let _ = std::fs::remove_file(self.run_dir.join("core.pid"));
        self.started_at = None;
        Ok(())
    }

    fn push_log(&self, line: String) {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// 去掉 core 输出里的 ANSI 转义序列，避免污染 TUI 文本。
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&n) = chars.peek() {
                    chars.next();
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_finds_sh() {
        assert!(which("sh").is_some());
        assert!(which("definitely-not-a-real-binary-xyz").is_none());
    }
}
