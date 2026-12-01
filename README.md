# proxytui

> 终端里的代理客户端。管理订阅、切换节点、编排内核 —— 全在一个 TUI 里完成。

[![Rust](https://img.shields.io/badge/rust-1.85%2B-informational)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Platform](https://img.shields.io/badge/platform-linux-lightgrey)](#)

面向 Linux 终端的 TUI 代理客户端。订阅导入、节点管理、路由规则、DNS、TUN、测速、内核自更新
都收在一个界面里；底层可以切换 **sing-box** / **Xray** / **mihomo** 三种内核。

灵感来自 Windows 上的 [v2rayN](https://github.com/2dust/v2rayN)：借它的信息架构（主列表优先、
高级项独立成页、排序与选择持久化），扔掉托盘、右键菜单和多窗口，换成一个键盘驱动的终端界面。

---

## 界面

节点页：分组作为过滤器在左，节点列表居中，选中项详情在右，底部常驻操作提示。

```
 PROXYTUI  ○ 已停止  core sing-box 1.14.6  节点 未连接  内核均为最新
╭  分组 ────────────────────╮ ╭▶ 节点 全部 (4) 原序  ─────────────────────────────╮ ╭ 详情 ────────────────────────────╮
│ ≡ 全部  4                 │ │   名称                协议      延迟     速度     │ │                                  │
│                           │ │   HK-HK-04            VLESS     --       --       │ │ HK-HK-04                         │
│                           │ │   JP-Tokyo-01         VLESS     --       --       │ │ VLESS  hk04.example.com:443      │
│                           │ │   SG-Singapore-02     VMESS     --       --       │ │ ────────────────────────         │
│                           │ │   US-LA-03            VMESS     --       --       │ │ 传输    ws                       │
│                           │ │                                                   │ │ 安全    TLS · hk04.example.com   │
│                           │ │                                                   │ │ path    /ws                      │
│                           │ │                                                   │ │ 来源    本地                     │
│                           │ │                                                   │ │                                  │
│                           │ │                                                   │ │ Enter 连接   t 测速   e 编辑     │
│                           │ │                                                   │ │                                  │
│                           │ │                                                   │ │                                  │
╰───────────────────────────╯ ╰───────────────────────────────────────────────────╯ ╰──────────────────────────────────╯
 Tab 分组  Enter  连接  i  导入  r  路由  ,  设置  ?  帮助  q  退出  t/T  测速  /  搜索  Space  标记  A  全选 …
```

设置页：左侧分类，右侧就地改值，`←/→` 调整，`:搜索` 直达。

```
│     ╭ 设置 · 基础 ─────────────────────────────────────────────────────────────────────────────────────────────╮     │
│     │  基础                          内核        sing-box 1.14.6  ←/→                                          │     │
│     │  网络                          连接策略    手动选择  ←/→                                                 │     │
│     │  路由                          启动连接    开启  ←/→                                                     │     │
│     │  DNS                           系统代理    自动设置  ←/→                                                 │     │
│     │  TUN                           前置节点    无  Enter 选择                                                │     │
│     │  测速                          落地节点    无  Enter 选择                                                │     │
│     │  高级                                                                                                    │     │
│     ╰──────────────────────────────────────────────────────────────────────────────────────────────────────────╯     │
```

> 以上为真实运行界面截图（120×30 终端），示例节点已脱敏。空白行有裁剪。

## 特性

**订阅**

- 导入：URL 订阅、单条分享链接、本地文件
- 格式自动识别：base64 / Clash YAML / sing-box JSON / SIP008 / 纯链接列表
- 订阅设置：主地址 + 多个备用地址（合并去重）、启用开关、自动更新间隔、UA、自定义请求头、
  别名正则过滤、排序（按名称/延迟）、指定核心、备注
- 保留机场的「剩余流量 / 套餐到期 / 导航页」信息行（ℹ 图标，只看不连，不参与测速）
- 更新保护：手动编辑过的节点不会被订阅更新覆盖
- 后台到期自动更新，不阻塞界面

**协议**

vmess、vless（含 REALITY）、trojan、shadowsocks、hysteria2、tuic、anytls、socks、http、ssh、
wireguard（sing-box endpoint / mihomo wireguard）。

**三种内核**

sing-box（默认）、Xray、mihomo，设置页随时切换。核心没装也没关系 —— 「高级 → 核心更新」
可以检测上游 release 版本、一键下载到 `$PROXYTUI_DATA_DIR/cores/`，带备份、校验和失败回滚。

**分组与选择**

全部节点 / 每个订阅自动成组 / 手动分组（新建、重命名、移动节点）。
连接策略支持手动选择与「自动最快」。

**路由**

- 域名规则：`domain:` / `full:` / `keyword:` / `regexp:` / `geosite:` / 通配符，自动去重转小写，
  geosite 规则集按需下载
- 三种模式：规则 / 全局 / 直连，外加绕过大陆
- 域名、IP、端口、进程四类规则，动作可选直连 / 代理 / 阻断，可排序、可启停
- 多套路由方案并存（`p` 切换、`n` 新建、`d` 删除），各自保存规则与开关
- 内置预设一键添加：私网直连、本机域名、私有域名、大陆直连、广告拦截、苹果、微软、Google、
  电报、OpenAI
- 首次启动自带「广告拦截」（`geosite:category-ads-all`）
- 自定义规则优先于「绕过大陆」，可覆盖国内域名/IP
- 单条规则用 `$EDITOR` 编辑 JSON

**DNS**

直连 / 远程 DoH / Bootstrap、阻止 AAAA、并行查询、乐观缓存、Fake-IP（TUN + 绕过大陆），
支持多套 DNS 方案。

**TUN 与系统代理**

栈、MTU、auto_route、strict_route、IPv4/IPv6 地址都能在 UI 改；GNOME 系统代理可自动设置/清除。

**联网**

- 真实代理测速（临时起一个 core 实例走完整链路）、下载测速（MB/s）、tcping 快筛（不起内核）
- 批量测速可取消，`X` 一键清理本次失败节点
- UDP 测试（经当前连接查 `1.1.1.1:53`）
- Geo / 规则集刷新：`geoip.dat` / `geosite.dat` 与配置引用到的 `.srs` 一次性更新，上游未变则跳过
  下载；已连接时走本地代理拉取，避免直连 GitHub 超时

**运行时**

- 连接管理：配置校验 → 启动 → 端口探活，失败自动回滚
- TUI 重启自动接管仍在运行的 core，代理不中断（`R` 手动重启）
- 记住上次分组/节点，启动自动恢复
- 状态栏实时速率、累计流量、活动连接数（sing-box / mihomo 的 clash API）
- 连接列表：查看活动连接、关闭单条
- 实时日志（`L` 显隐）
- 备份/恢复数据库、导出分享链接、终端内二维码分享
- `proxytui daemon` 无 TUI 常驻，配 systemd user service 开机自启

**局域网**

主端口默认 `7890` 只监听 `127.0.0.1`；打开「允许局域网」后才额外监听 `0.0.0.0:2080`
（对齐 v2rayN 的 `NewPort4LAN` 语义），关掉即完全不对外。

## 安装

### 预编译二进制

从 [Releases](https://github.com/CLICGGER-TYPES/proxytui/releases) 下载对应压缩包：

```bash
tar xzf proxytui-*-linux-x86_64.tar.gz
install -m755 proxytui-*/proxytui ~/.local/bin/proxytui
```

### 从源码构建

需要 Rust 1.85+（edition 2024）。

```bash
git clone https://github.com/CLICGGER-TYPES/proxytui.git
cd proxytui
./scripts/build-release.sh      # 产出 dist/proxytui-<ver>-linux-x86_64.tar.gz
install -m755 dist/proxytui-*/proxytui ~/.local/bin/proxytui
```

### 内核

三选一即可（也可以让程序自己装）：

- sing-box — <https://github.com/SagerNet/sing-box/releases>
- Xray — <https://github.com/XTLS/Xray-core/releases>
- mihomo — <https://github.com/MetaCubeX/mihomo/releases>

放进 `PATH` 就会被自动探测。TUN 模式需要 root 或给核心加 capabilities：

```bash
sudo setcap cap_net_admin,cap_net_raw+ep "$(command -v sing-box)"
```

### 常驻服务

先用 TUI 连接过一次（daemon 会读取上次的节点），然后：

```bash
cp scripts/proxytui.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now proxytui
```

## 快速开始

```bash
proxytui                      # 打开 TUI
proxytui import https://...   # 或者直接导入订阅
```

进界面后 `j/k` 选节点，`t` 测速，`Enter` 连接，`,` 进设置，`?` 看完整键位。

## 命令行

```bash
proxytui                        # 启动 TUI
proxytui import <url|file>      # 导入订阅或分享链接
proxytui list                   # 列出节点
proxytui test <name> [--core xray]   # 真实代理测速
proxytui speed <name>           # 下载测速
proxytui update [url]           # 更新全部或指定订阅
proxytui export                 # 导出分享链接
proxytui edit <name>            # 用 $EDITOR 编辑节点 JSON
proxytui backup <path>          # 备份数据库
proxytui restore <path>         # 恢复数据库
proxytui import-v2rayn <guiNDB.db>   # 从 v2rayN 数据库导入（best-effort）
proxytui geo-update             # 更新 Geo 文件与规则集
proxytui core-check             # 检查三个内核的上游版本
proxytui core-update [--core xray] [--force]   # 内核升到上游最新版
proxytui daemon                 # 无 TUI 常驻
proxytui service                # 打印 systemd user service
proxytui selftest proxy         # GNOME 系统代理自检（需 dbus + schema）
proxytui doctor                 # 环境自检
```

## 键位

| 按键 | 动作 |
|------|------|
| `j` / `k` | 移动 |
| `g` / `G` | 顶部 / 底部 |
| `Tab` | 切换 分组页 / 节点页（分组页 `Enter` 进入节点页） |
| `Enter` | 连接选中节点（分组焦点下应用过滤） |
| `s` | 断开 |
| `R` | 重启 core |
| `t` / `T` | 测速选中 / 当前分组（`Esc` 取消） |
| `p` / `P` | tcping 快筛（选中 / 当前分组，不起内核） |
| `S` | 下载测速 |
| `u` | 节点页 UDP 测试 / 分组页 更新当前订阅 |
| `o` | 排序循环：原序 → 名称 → 延迟↑ → 延迟↓ → 速度↓ |
| `J` / `K` | 原序模式下移 / 上移节点（顺序持久化） |
| `Space` / `A` | 标记节点 / 全选（标记后 `t/T/p/P/d` 作用于标记集） |
| `D` | 按指纹去重（同协议/地址/端口/凭据） |
| `X` | 清理本次测速失败的节点 |
| `/` | 搜索 |
| `i` | 导入链接或订阅 |
| `n` | 新建分组（分组页） |
| `d` | 删除分组 / 节点（带确认） |
| `r` | 分组页重命名 / 节点页打开路由规则 |
| `m` | 移动节点到其他分组 |
| `x` | 从当前手动分组移出节点 |
| `e` | 编辑节点配置（`$EDITOR`） |
| `E` | 导出分享链接 |
| `B` | 备份数据库到数据目录 |
| `Q` | 节点分享二维码 |
| `c` | 连接列表（`d` 关闭选中连接） |
| `L` | 显示 / 隐藏日志 |
| `,` | 设置页（页内 `/` 搜索、`1`-`7` 直达分类） |
| `?` | 帮助 |
| `q` | 退出并停止核心 |

路由页：`j/k` 选择，`n` 新建，`e` 编辑，`Space` 启停，`J/K` 排序，`d` 删除，`p` 切换方案。

## 数据位置

| 路径 | 内容 |
|------|------|
| `~/.local/share/proxytui/proxytui.db` | 节点、订阅、设置（SQLite） |
| `~/.cache/proxytui/run/` | 运行期生成的 core 配置 |
| `~/.cache/proxytui/proxy-backup.json` | 系统代理原值备份 |

环境变量：

- `PROXYTUI_DATA_DIR` — 覆盖数据目录
- `PROXYTUI_NO_SYSTEM_PROXY=1` — 禁用系统代理接管

## 架构

```
crates/pt-core   数据模型、链接/订阅解析、配置生成（纯逻辑，无 IO）
crates/pt-app    存储、订阅拉取、进程管理、系统代理
crates/pt-tui    ratatui 界面
crates/pt-cli    二进制入口（clap）
```

开发：

```bash
cargo test           # 单元测试
cargo build          # 调试构建
./scripts/smoke.sh   # 冒烟验收（需已安装三个 core）
```

## 与 v2rayN 互通

- **导入**：标准分享链接、base64 链接列表、Clash YAML、sing-box JSON、SIP008；
  `import-v2rayn` 可读 v2rayN 的 `guiNDB.db`（ProfileItem / SubItem 表，best-effort，字段随版本可能变）
- **导出**：`proxytui export` 输出标准分享链接，可直接被 v2rayN 导入
- 不支持 v2rayN 本地数据库整库读写（没有稳定公开格式）

## 已知限制

- 仅在 Linux 测试；Windows / macOS 未适配
- SSR 只有 mihomo 支持；WireGuard 尚未实现
- TUN 已实测：sing-box（`tun0`）、Xray（`xray-tun`）、mihomo（`Meta`）
- `T` 批量测速是 TCP 握手延迟，`t` 才是真实代理延迟
- Xray 没有 clash API，不显示流量和连接数

## 免责声明

本项目只是一个代理客户端，不提供任何节点、订阅或服务器。请遵守所在地区的法律法规，
仅用于合法用途。

## License

双许可，任选其一：

- [MIT](LICENSE-MIT)
- [Apache-2.0](LICENSE-APACHE)
