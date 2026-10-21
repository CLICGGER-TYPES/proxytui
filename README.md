# proxytui

轻量 TUI 代理客户端。面向 Linux 终端，管理订阅与节点，编排 sing-box / Xray / mihomo 三种内核。

## 特性

- 订阅导入：URL 订阅、单条分享链接、本地文件；自动识别 base64 / Clash YAML / sing-box JSON / SIP008 / 纯链接列表
- 订阅设置：地址、更多地址（多地址合并去重）、启用、自动更新间隔、UA、请求头、别名正则过滤、排序（名称/延迟）、指定核心、备注
- 手动分组备注（分组页 e）
- 保留并标记机场的“剩余流量 / 套餐到期 / 导航页”等信息条目（ℹ 图标，可查看，不可连接、不参与测速）
- 协议：vmess、vless（含 REALITY）、trojan、shadowsocks、hysteria2、tuic、anytls、socks、http、ssh、wireguard（sing-box endpoint / mihomo wireguard）
- 三种核心：sing-box（默认）、Xray、mihomo，可在设置中切换
- 分组：全部（所有节点）/ 每个订阅自动成组 / 手动分组（新建、重命名、移动节点）
- 连接策略：手动选择 / 自动最快（设置页 基础 → 连接策略）
- 路由：域名规则支持 `domain:` / `full:` / `keyword:` / `regexp:` / `geosite:` / 通配符，自动去重并转小写，按需下载 geosite 规则集
- 设置页进入“自定义规则”管理，支持 规则/全局/直连 三种模式、绕过大陆、域名/IP/端口/进程规则（直连/代理/阻断），规则可排序、启停
  - 首次启动自带“广告拦截”规则（`geosite:category-ads-all`），页面不再是空的
  - 路由页 `p` 切换多套路由方案（`n` 新建、`d` 删除），方案各自保存规则与开关
  - 路由页 `n` 打开内置预设：私网直连 / 本机域名 / 私有域名 / 大陆直连 / 广告拦截 / 苹果 / 微软 / Google / 电报 / OpenAI，`Enter` 一键添加
  - 自定义规则优先于“绕过大陆”，可覆盖国内域名/IP；重复引用同一 geosite 时自动去重 rule-set 标签
  - 规则编辑用 `$EDITOR` 打开单条 JSON
- DNS：直连 / 远程 DoH / Bootstrap / 阻止 AAAA / 并行查询 / 乐观缓存 / Fake-IP（TUN+绕过大陆）；支持多套 DNS 方案
- TUN：开关 / 栈 / MTU / auto_route / strict_route / IPv4·IPv6 地址全部可在 UI 修改
- 限速：上传/下载（KB/s，仅 mihomo 生效）；订阅转换：可选 subconverter 地址
- mihomo：sniffer 流量探测
- Geo / 规则集更新（对齐 v2rayN 的“更新 Geo 文件”）：
  - `geoip.dat` / `geosite.dat` 与当前配置引用到的 `.srs` 规则集一次性刷新
  - 定时（Geo 更新间隔，0=关）到期才真正下载；上游发布未变时跳过 16MB 的 `.dat`
  - 已连接时走本地代理下载，避免直连 GitHub 超时；设置页显示上次更新时间
  - 广告规则集启动时后台预取
- 内核自动更新：检测 sing-box / Xray / mihomo 上游 release 版本，一键下载替换（备份 + 校验 + 失败回滚），启动时自动检查
- 局域网端口默认 `2080`：`允许局域网` 打开时才监听 `0.0.0.0:2080`，主端口仍只在本机（v2rayN `NewPort4LAN` 语义）；关掉 `允许局域网` 即完全不对外
- 连接管理：配置校验 → 启动 → 端口探活，失败自动回滚
- TUI 重启自动接管仍在运行的 core，不中断代理；`R` 手动重启 core
- 记住上次分组/节点，启动自动恢复（设置页 `a` 开关）
- `o` 按延迟排序，无效值沉底
- TUN 模式与系统代理（GNOME）
- 真实代理测速（临时 core 实例走完整链路）、下载测速（MB/s）、批量测速可取消
- 订阅自动更新（到期后台拉取，不阻塞界面）
- 状态栏实时速率、累计流量与活动连接数（sing-box / mihomo 的 clash API）
- 连接列表：查看活动连接、关闭单条连接
- 备份/恢复数据库、导出节点分享链接、终端内二维码分享
- 实时日志
- 订阅更新保护：编辑过的节点不会被覆盖

## 安装

```bash
./scripts/build-release.sh
tar xzf dist/proxytui-*-linux-x86_64.tar.gz
install -m755 proxytui-*/proxytui ~/.local/bin/proxytui

# 常驻服务（先用 TUI 连接过一次，daemon 会读取上次节点）
cp proxytui-*/proxytui.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now proxytui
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

把核心放到 `PATH` 中即可，程序自动探测；没装的核心也可以在“高级 → 核心更新”里一键安装到
`$PROXYTUI_DATA_DIR/cores/`（默认 `~/.local/share/proxytui/cores/`），之后自动发现。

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
proxytui test <name> [--core xray]  # 真实代理测速
proxytui update [url]    # 更新全部或指定订阅
proxytui speed <name>    # 下载测速
proxytui backup <path>   # 备份数据库
proxytui restore <path>  # 恢复数据库
proxytui export          # 导出分享链接
proxytui import-v2rayn <guiNDB.db>  # 从 v2rayN 数据库导入（best-effort）
proxytui geo-update      # 更新 Geo 文件与规则集
proxytui core-check      # 检查三个内核的上游版本
proxytui core-update     # 下载并替换到上游最新版（--core xray / --force）
proxytui daemon          # 无 TUI 常驻
proxytui service         # 打印 systemd user service
proxytui selftest proxy  # GNOME 系统代理自检（需 dbus + schema）
proxytui edit <name>     # 用 $EDITOR 编辑节点 JSON
proxytui doctor          # 环境自检
```

## 键位

| 按键 | 动作 |
|------|------|
| `j` / `k` | 移动 |
| `g` / `G` | 顶部 / 底部 |
| `Tab` | 切换 分组页 / 节点页；分组页 Enter 进入节点页 |
| `,` | 设置页：j/k 选择，Enter 修改，←/→ 调整，Esc 关闭 |
| 系统代理 | 设置页“基础 → 系统代理”：自动设置 / 清除 / 不改变 |
| `Q` | 节点分享二维码（节点页） |
| 路由页 | 设置页选中“自定义规则”后 Enter：j/k 选择，n 新建，e 编辑，Space 启停，J/K 排序，d 删除 |
| `Enter` | 连接选中节点（分组焦点下应用过滤） |
| `s` | 断开 |
| `R` | 重启 core |
| `o` | 排序循环：原序 → 名称 → 延迟↑ → 延迟↓ → 速度↓ |
| `Space` / `A` | 标记节点 / 全选（标记后 t/T/p/P/d 作用于标记集） |
| `J` / `K` | 原序模式下下移 / 上移节点（顺序持久化） |
| `p` / `P` | tcping 快筛（选中 / 当前分组，不起内核） |
| `D` | 按指纹去重（同协议/地址/端口/凭据） |
| `u` | UDP 测试（经当前连接查 1.1.1.1:53） |
| `X` | 清理本次测速失败的节点 |
| `B` | 备份数据库到数据目录 |
| `E` | 导出分享链接到数据目录 |
| `i` | 导入链接或订阅 |
| `/` | 搜索 |
| `t` / `T` | 测速选中 / 当前分组（节点页，Esc 取消） |
| `S` | 下载测速（节点页） |
| `c` | 连接列表（节点页，d 关闭选中连接） |
| `u` | 更新当前订阅 |
| `d` | 分组页删分组 / 节点页删节点（带确认） |
| `n` | 新建分组（分组页） |
| `r` | 分组页重命名 / 节点页直接打开路由规则 |
| `m` | 移动节点到其他分组（节点页） |
| `x` | 从当前手动分组移出节点（节点页） |
| `e` | 编辑节点配置（`$EDITOR`） |
| `,` | 设置页（core / 策略 / TUN / 直连）；页内 `/` 搜索设置项、`1-7` 直达分类 |
| `L` | 显示或隐藏日志 |
| `?` | 帮助（分组/节点/设置/全局键位，j/k 滚动） |
| `q` | 退出并停止核心 |

## 数据位置

- 数据库：`~/.local/share/proxytui/proxytui.db`（SQLite）
- 运行配置：`~/.cache/proxytui/run/`
- 系统代理备份：`~/.cache/proxytui/proxy-backup.json`

设置 `PROXYTUI_DATA_DIR` 可覆盖数据目录；设置 `PROXYTUI_NO_SYSTEM_PROXY=1` 可禁用系统代理接管。

## 开发

```bash
cargo test           # 单元测试
./scripts/smoke.sh   # 冒烟验收（需已安装三个 core）
cargo build          # 调试构建
```

目录：

```
crates/pt-core   数据模型、链接/订阅解析、配置生成（无 IO）
crates/pt-app    存储、订阅拉取、进程管理、系统代理
crates/pt-tui    ratatui 界面
crates/pt-cli    二进制入口
```

## 与 v2rayN 互通

- 导入：标准分享链接、base64 链接列表、Clash YAML、sing-box JSON、SIP008
- v2rayN 数据库：`import-v2rayn` 按 ProfileItem/SubItem 表导入（best-effort，字段随版本可能不同）
- 导出：`proxytui export` 输出标准分享链接，可直接被 v2rayN 导入
- 不支持 v2rayN 的本地数据库整库导入（没有稳定公开格式）

## 已知限制

- 仅 Linux 测试；Windows/macOS 未适配
- SSR 仅 mihomo 支持；WireGuard 未实现
- TUN 已实测：sing-box（tun0）、Xray（xray-tun）、mihomo（Meta）
- `T` 批量测速仍为 TCP 握手延迟；`t` 为真实代理延迟
- 状态栏只有连接数，尚无逐条连接列表；Xray 无 clash API，不显示流量
- 订阅自动更新在 TUI 运行期间生效，间隔 20 秒检查一次
