use anyhow::{Context, Result, bail};
use pt_core::settings::CoreKind;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const LOG_CAPACITY: usize = 2000;

#[derive(Debug, Clone)]
pub struct CoreSpec {
    pub kind: CoreKind,
    pub binary: PathBuf,
}

impl CoreSpec {
    pub fn detect(kind: CoreKind) -> Result<Self> {
        let name = kind.binary();
        let binary = which(name)
            .with_context(|| format!("未找到 core 可执行文件: {name}，请先安装或指定路径"))?;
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
    logs: Arc<Mutex<VecDeque<String>>>,
    readers: Vec<JoinHandle<()>>,
    pub started_at: Option<Instant>,
}

impl Supervisor {
    pub fn new(spec: CoreSpec, run_dir: impl Into<PathBuf>) -> Self {
        Self {
            spec,
            run_dir: run_dir.into(),
            child: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(LOG_CAPACITY))),
            readers: Vec::new(),
            started_at: None,
        }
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

    pub fn spec(&self) -> &CoreSpec {
        &self.spec
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default()
    }

    pub fn clear_logs(&self) {
        if let Ok(mut l) = self.logs.lock() {
            l.clear();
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

        let mut cmd = Command::new(&self.spec.binary);
        cmd.args(self.spec.run_args(&config))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // 独立进程组，便于整组终止
        cmd.process_group(0);

        let mut child = cmd.spawn().with_context(|| {
            format!("启动 core 失败: {}", self.spec.binary.display())
        })?;
        let pid = child.id();

        if let Some(stdout) = child.stdout.take() {
            self.readers.push(spawn_reader(stdout, self.logs.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            self.readers.push(spawn_reader(stderr, self.logs.clone()));
        }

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
        self.child.as_ref().map(|c| c.id())
    }

    pub fn stop(&mut self) -> Result<()> {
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
        if let Ok(mut l) = self.logs.lock() {
            if l.len() >= LOG_CAPACITY {
                l.pop_front();
            }
            l.push_back(line);
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn spawn_reader<R: std::io::Read + Send + 'static>(
    reader: R,
    logs: Arc<Mutex<VecDeque<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let buf = BufReader::new(reader);
        for line in buf.lines() {
            let Ok(line) = line else { break };
            let line = strip_ansi(&line);
            if let Ok(mut l) = logs.lock() {
                if l.len() >= LOG_CAPACITY {
                    l.pop_front();
                }
                l.push_back(line);
            }
        }
    })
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
