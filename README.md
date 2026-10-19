# proxytui

轻量 TUI 代理客户端。面向 Linux 终端，管理订阅与节点，编排 sing-box / Xray / mihomo 三种内核。

## 特性

- 订阅导入：URL 订阅、单条分享链接、本地文件；自动识别 base64 / Clash YAML / sing-box JSON / 纯链接列表
- 协议：vmess、vless（含 REALITY）、trojan、shadowsocks、hysteria2、tuic、anytls、socks、http、ssh
- 三种核心：sing-box（默认）、Xray、mihomo，可在设置中切换
- 分组过滤：全部 / 按订阅 / 本地节点
- 连接管理：配置校验 → 启动 → 端口探活，失败自动回滚
- TUN 模式与系统代理（GNOME）
- 实时日志、TCP 延迟测速、订阅更新
- 订阅更新保护：编辑过的节点不会被覆盖

## 安装

```bash
cargo build --release
install -m755 target/release/proxytui ~/.local/bin/proxytui
```

核心二选一（按需安装）：

```bash
# sing-box
# https://github.com/SagerNet/sing-box/releases
# Xray
# https://github.com/XTLS/Xray-core/releases
# mihomo
# https://github.com/MetaCubeX/mihomo/releases
```

把核心放到 `PATH` 中即可，程序自动探测。

TUN 模式需要 root 或给核心加 capabilities：

```bash
sudo setcap cap_net_admin,cap_net_raw+ep "$(command -v sing-box)"
```

## 使用

```bash
proxytui                 # 启动 TUI
proxytui import <url>    # 导入订阅
proxytui import <file>   # 导入本地文件
proxytui list            # 列出节点
proxytui edit <name>     # 用 $EDITOR 编辑节点 JSON
proxytui doctor          # 环境自检
```

## 键位

| 按键 | 动作 |
|------|------|
| `j` / `k` | 移动 |
| `g` / `G` | 顶部 / 底部 |
| `Tab` | 切换分组 / 节点焦点 |
| `Enter` | 连接选中节点（分组焦点下应用过滤） |
| `s` | 断开 |
| `i` | 导入链接或订阅 |
| `/` | 搜索 |
| `t` / `T` | 测速选中 / 全部 |
| `u` | 更新当前订阅 |
| `d` | 删除（带确认） |
| `,` | 设置（core / TUN） |
| `L` | 显示或隐藏日志 |
| `?` | 帮助 |
| `q` | 退出并停止核心 |

## 数据位置

- 数据库：`~/.local/share/proxytui/proxytui.db`（SQLite）
- 运行配置：`~/.cache/proxytui/run/`
- 系统代理备份：`~/.cache/proxytui/proxy-backup.json`

设置 `PROXYTUI_DATA_DIR` 可覆盖数据目录；设置 `PROXYTUI_NO_SYSTEM_PROXY=1` 可禁用系统代理接管。

## 开发

```bash
cargo test           # 单元测试
cargo build          # 调试构建
```

目录：

```
crates/pt-core   数据模型、链接/订阅解析、配置生成（无 IO）
crates/pt-app    存储、订阅拉取、进程管理、系统代理
crates/pt-tui    ratatui 界面
crates/pt-cli    二进制入口
```

## 已知限制

- 仅 Linux 测试；Windows/macOS 未适配
- SSR 仅 mihomo 支持；WireGuard 未实现
- 测速为 TCP 握手延迟，非真实代理延迟
- Xray 的 TUN 入站尚未验证
- 订阅自动更新定时器尚未实现（手动 `u` 更新）
