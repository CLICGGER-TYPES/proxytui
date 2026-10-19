# proxytui 调研与方案（2026-10-19）

> 工作名 `proxytui`，未定名。本文件只记录调研结论与设计决策，不含实现。

## 1. 需求拆解

用户原话要点的结构化版本：

| # | 需求 | 落地含义 |
|---|------|----------|
| 1 | TUI 工具，不要 V2rayN/Hiddify 那种重 GUI | 终端内运行，单二进制，启动快，键鼠可用 |
| 2 | 导入第三方代理分组，也支持单个 | 订阅 URL（多节点）+ 单条分享链接两种入口 |
| 3 | 链接自动适配 | 自动识别协议 scheme 与订阅格式（base64 列表 / Clash YAML / sing-box JSON） |
| 4 | 保留可修改 | 导入后的节点参数可编辑，订阅更新不覆盖用户改过的字段 |
| 5 | 功能对齐 V2rayN | 订阅管理、节点管理、测速、路由、DNS、系统代理、TUN、日志、连接、流量、多 core |
| 6 | 支持的 Core 要多 | 插件式 core adapter，至少 sing-box / Xray / mihomo |
| 7 | 简单易用，但需要时也能 | 默认只露常用项，高级项进二级页/设置页 |
| 8 | UI 好看、稳定 | 自绘主题、状态栏实时速率、崩溃自愈、配置校验后才切换 |

## 2. 现有方案调研

### 2.1 直接竞品：kvn（yarikov/kvn）

- Rust TUI，约 30 star，Arch Linux 专用（AUR）
- 后端固定 sing-box，支持 12 种出站协议
- 已有：订阅、Vim 键位、22 套主题、daemon 常驻、kill switch、geo 分流、DNS 预设、TUI detach
- 局限：单一 core、只发 Arch 包、无多 core 切换、无 V2rayN 级路由/规则管理

结论：需求成立且 TUI 赛道几乎空白，但直接照抄 kvn 没有差异化。差异点应放在**多 core + 可编辑节点 + V2rayN 级功能 + 非 Arch 分发**。

### 2.2 其他参照

- v2rayA：Go 后端 + Web UI + 外挂 v2ray/xray 进程，透明代理做得成熟，可借鉴"守护进程 + 前端分离"架构
- Hiddify / v2rayN / Clash Verge：GUI 重，功能矩阵可作验收清单
- mihomo / sing-box：配置驱动、自带 `check`/`test` 子命令，适合外挂

## 3. Core 对比（许可证已核实）

| Core | 语言 | 协议覆盖 | 许可证 | 配置格式 | 结论 |
|------|------|----------|--------|----------|------|
| sing-box | Go | vmess/vless/trojan/ss/hysteria2/tuic/anytls/shadowtls/naive/socks/http/ssh/wireguard | **GPL-3.0** | JSON | 首选主 core |
| Xray-core | Go | vmess/vless/trojan/ss/socks/http（REALITY/XTLS 强） | **MPL-2.0** | JSON | 兼容老节点/REALITY |
| mihomo | Go | 全协议 + Snell + 强规则/订阅 | **GPL-3.0** | YAML | Clash 订阅兼容 |
| hysteria | Go | 仅 hysteria2 | **MIT** | YAML | 可选独立 core |
| v2ray-core | Go | v2ray 协议集 | **MIT** | JSON | 基本停更，低优先级 |

**决策：core 一律作为外部进程调用，不链接其库。** 原因：

1. GPL-3.0 的 sing-box/mihomo 若静态链接会传染本项目许可证；独立进程 + 配置文件不构成衍生作品
2. core 可独立升级，不必重编本项目
3. 多 core 切换天然隔离，崩溃不拖垮 TUI

## 4. 技术选型

**推荐：Rust + ratatui**（crates.io 实测 ratatui 最新 0.30.2，本机 Rust 1.97.1 可用）

理由：

- 单静态二进制，分发简单（用户要"简单易用"）
- 无 GC，TUI 不卡顿；进程/日志/网络全异步（tokio）
- ratatui 渲染控制力强，做渐变、圆角、弹窗、实时图表都成熟
- 与本机现有工具链匹配，交叉编译 Linux 各架构容易

备选：Go + bubbletea。开发速度更快、交叉编译更简单，但 TUI 精细度和内存占用略逊。若更看重 2 周内出 MVP，可选 Go。

依赖草案：

- `ratatui` + `crossterm`：TUI
- `tokio`：异步运行时、进程、定时器
- `serde` / `serde_json` / `serde_yaml`：配置与订阅
- `rusqlite`（bundled）：本地存储
- `reqwest`：订阅拉取（需支持自定义 UA、超时、代理）
- `base64` / `url` / `sha2`：链接解析与去重
- `clap`：CLI 子命令（`run` / `check` / `import` / `doctor`）
- `tracing` + `tracing-appender`：日志

## 5. 架构

```
┌──────────────────────────────────────────────┐
│ pt-tui (ratatui)                             │
│ Nodes / Groups / Rules / Logs / Conns /      │
│ Traffic / Settings / Import dialogs          │
├──────────────────────────────────────────────┤
│ pt-app: 状态机 + 事件总线 + 命令分发          │
│  ├─ Store (SQLite): nodes/subscriptions/...  │
│  ├─ SubFetcher: 拉取 + 格式嗅探 + 解析        │
│  ├─ LinkParser: 12+ scheme → 统一 Node 模型   │
│  ├─ ConfigGen: Node → per-core 配置           │
│  ├─ Supervisor: spawn / health / restart      │
│  ├─ ProxyEnv: gsettings / env / TUN           │
│  └─ Tester: TCP 握手 + 通过代理 URL 测速      │
├──────────────────────────────────────────────┤
│ pt-cores: adapter trait                       │
│ sing-box | xray | mihomo | hysteria           │
└──────────────────────────────────────────────┘
```

### 5.1 统一节点模型

```rust
struct Node {
    id: Uuid,
    name: String,
    protocol: Protocol,      // Vmess / Vless / Trojan / Ss / Hy2 / Tuic / ...
    server: String, port: u16,
    params: serde_json::Value, // 协议特有字段，保留原始未知字段
    raw_link: Option<String>,  // 原始分享链接，便于回显/导出
    source: NodeSource,        // Local | Subscription{sub_id, hash}
    overrides: BTreeSet<String>, // 用户改过的字段名，订阅更新时跳过
}
```

关键：`params` 保留未知字段，避免解析器丢信息；`overrides` 实现"订阅更新不覆盖我的修改"。

### 5.2 订阅格式自动识别

按顺序嗅探，不依赖后缀：

1. 内容以 `{` 或 `[` 开头 → 尝试 sing-box JSON / Clash JSON
2. 含 `proxies:` 且能 YAML 解析 → Clash / mihomo 配置
3. 能 base64 解码且解码后含 `://` → base64 节点列表
4. 每行以已知 scheme 开头 → 纯文本链接列表
5. 以上都失败 → 报错并展示前 200 字符供判断

支持的 scheme 首批：`vmess://` `vless://` `trojan://` `ss://` `ssr://` `hysteria2://` `hy2://` `tuic://` `anytls://` `socks://` `http://` `https://`。

### 5.3 配置生成与切换

1. 由当前选中节点 + 路由/DNS 设置生成完整 core 配置
2. 写入临时文件 → 调用 `core check -c <file>`（各 core 参数不同）
3. 校验通过 → 原子 rename 到运行目录 → 启动新进程
4. 新进程健康检查（本地端口 + 通过代理访问 `generate_204`）通过后，才 kill 旧进程
5. 任一步失败 → 回滚旧配置与旧进程，TUI 报错

这保证"切换失败不断网"。

### 5.4 进程守护

- 子进程放入独立进程组，退出时 `killpg` 防僵尸
- stderr/stdout 按行读取 → 环形缓冲（TUI 日志页）+ 文件
- 崩溃自动重启：3 次指数退避（1s/3s/9s），仍失败则停止并告警
- TUI 退出默认只 detach，core 继续跑；`--stop` 或 `Ctrl+C` 两次才彻底停

### 5.5 系统代理与 TUN

- Linux/GNOME：`gsettings set org.gnome.system.proxy mode 'manual'` + http/https/socks host/port；退出恢复原值
- 通用：输出 `export http_proxy=...` 供 shell 使用
- TUN：调用 sing-box `tun` 入站，需要 `CAP_NET_ADMIN`；提供 `setcap` 安装脚本，失败则降级为系统代理
- 不做全局 nftables 透明代理（v2rayA 的活），首版不做

### 5.6 测速

- 单节点：TCP 握手 RTT（快，粗略）
- 真连接：通过该节点启动临时 core 实例或复用当前实例的 selector，请求 `https://www.gstatic.com/generate_204`，记录 TTFB
- 批量：并发上限可配（默认 8），结果写回 DB
- 不做下载吞吐测速（首版），后续加

## 6. TUI 设计

```
┌ ● sing-box  │ HK-01 vless │ ↓1.2MB/s ↑340KB/s │ 45ms ─────────┐
├ 分组 ──────┬ 节点 ────────────────────────┬ 详情 / 日志 ──────┤
│ 全部   128 │ ● HK-01    vless   45ms  0%  │ 地址 / 传输 / TLS │
│ 订阅A   64 │   JP-02    hy2     82ms  1%  │ 最近日志…          │
│ 手动    12 │   US-03    trojan 120ms  0%  │                   │
├────────────┴──────────────────────────────┴───────────────────┤
│ q退出 Enter连接 t测速 i导入 e编辑 /搜索 ?帮助                 │
└───────────────────────────────────────────────────────────────┘
```

- 主题：内置 6 套（Catppuccin / Tokyo Night / Nord / Gruvbox / Dracula / Solarized），TOML 自定义
- 布局自适应：窄屏隐藏详情栏；`Tab` 切换面板
- 所有危险操作二次确认；所有长任务有进度条

## 7. 里程碑

| 阶段 | 内容 | 估时（AI 辅助） |
|------|------|------------------|
| M0 | 仓库/CI/依赖/UI 骨架/数据模型 | 2–3 天 |
| M1 | sing-box only：订阅+单链接导入、节点列表、连接/断开、日志、测速 | 1.5–2 周 |
| M2 | 多 core adapter（xray/mihomo）、节点编辑、分组、订阅自动更新 | 1.5–2 周 |
| M3 | 路由规则、DNS、系统代理、连接详情、流量统计、TUN | 2–3 周 |
| M4 | 主题打磨、键位、doctor、打包（deb/AUR/AppImage）、文档 | 1–2 周 |

MVP 验收 = M1 结束：能给一条真实订阅，选中节点，连上，浏览器走代理，看得到日志和测速。

## 8. 风险

1. **协议解析边界多**：vmess base64 变体、ss 2022、REALITY 参数组合。对策：每个协议做 fixture 测试 + 用真实订阅回归。
2. **V2rayN 功能面过大**：容易做成半成品。对策：维护功能矩阵，M1–M3 只做高频 20 项，其余标记 backlog。
3. **订阅更新与本地修改冲突**：对策：`overrides` 字段级保护 + 冲突时保留本地并提示。
4. **TUN 权限**：不同发行版 capabilities 行为不同。对策：TUN 后置，系统代理先通。
5. **测试环境**：本机不做运行测试，全部在 192.168.31.222 的虚拟机内。需用户提供登录方式与虚拟化平台信息。

## 9. 待确认

1. 平台优先级：Linux only 先行，还是首版就要 Windows/macOS？
2. 语言：Rust（推荐，质量优先）还是 Go（速度优先）？
3. Core 优先级：sing-box 必须；Xray / mihomo 哪个先接？
4. TUN 是否首版必须？
5. 192.168.31.222 的登录方式与虚拟化平台（22/80 开放，8006 未开，不像默认 PVE）。
6. 项目正式名称。
