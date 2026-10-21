# proxytui 验收清单（M6）

自动项：`scripts/smoke.sh`。
手动项在 VM 里跑 TUI 验证。

## 自动

| 项 | 命令 | 期望 |
|----|------|------|
| 二进制可执行 | `smoke.sh` | `[ok]` |
| 三内核探测 | `proxytui doctor` | 无 `[miss]` |
| sing-box 配置 | `render` + `sing-box check` | 通过 |
| Xray 配置 | `render --core xray` + `xray -test` | 通过 |
| mihomo 配置 | `render --core mihomo` + `mihomo -t` | 通过 |
| 备份 | `proxytui backup` | 非空 db |
| 导出 | `proxytui export` | 至少 1 条链接 |
| 下载测速 | `proxytui speed` | 输出 MB/s（网络异常时 warn） |
| GNOME 系统代理 | `dbus-run-session -- proxytui selftest proxy` | `PROXY SELFTEST PASS` |
| 内核版本检测 | `proxytui core-check` | 三内核各自给出当前版本与上游版本 |
| 内核自动更新 | `proxytui core-update` | 落后时升级并可执行，已最新时跳过 |
| 局域网端口 | `proxytui render \| grep lan` | 三内核配置均含 `0.0.0.0:2080` 入站 |
| Geo/规则集强制刷新 | `proxytui geo-update` | `.dat` 与 `.srs` mtime 更新，输出“Geo 已更新，规则集 n/n” |

## 手动

### 主流程

- [ ] 启动后恢复上次分组/节点/core
- [ ] `Enter` 连接，header 显示运行中、速率、流量
- [ ] `s` 断开，系统代理恢复
- [ ] `q` / `Ctrl+C` 退出，终端无残留
- [ ] TUI 被 `kill -9` 后重启，接管原 core 且可继续上网
- [ ] core 被 kill 后重启 TUI，自动重连上次节点

### 分组与订阅

- [ ] `Tab` 切分组页，`Enter` 进入分组并回到节点页
- [ ] `n` 新建、`r` 改名、`d` 删除（确认框内容正确）
- [ ] `m` 移动节点，`x` 移出
- [ ] `e` 打开订阅设置：地址、间隔、UA、请求头、正则过滤、排序、核心、备注
- [ ] 非法正则/JSON 有错误提示，旧值不被破坏
- [ ] `u` 更新订阅，节点数与状态正确

### 链式代理

- [ ] 设置 → 基础 → 前置/落地节点可选、可清除
- [ ] 三内核配置 check 通过（detour / proxySettings / dialer-proxy）

### 路由与 DNS

- [ ] 设置 → 路由：规则/全局/直连切换
- [ ] 绕过大陆开启，CN 站点连接 `chains=[direct]`
- [ ] 广告拦截开启，规则集下载成功
- [ ] 自定义规则：表单增删改、启停、排序；配置中顺序为 私网 → 自定义 → 广告 → 大陆
- [ ] 路由页首次打开就有“广告拦截”默认规则，不再是空白页
- [ ] 路由页 `n` 弹出内置预设，`Enter` 添加后可连接，三内核配置 check 通过
- [ ] 自定义规则引用 `geosite:cn` 且“绕过大陆”同时开启时，sing-box 不报 duplicate rule-set tag
- [ ] DNS 分类可改启用、直连、远程；三内核 check 通过

### 设置

- [ ] 高级 → 核心更新：显示当前/上游版本，`Enter` 检查，有更新时 `Enter` 下载替换
- [ ] 网络 → 局域网端口默认 2080；`允许局域网` 关闭时 `ss -ltn` 只有 `127.0.0.1:7890`，打开后才出现 `0.0.0.0:2080`
- [ ] 高级 → Geo 更新间隔设为 1，过期后自动刷新；上游未变时 `.dat` 不变、`.srs` 刷新
- [ ] 高级 → 更新 Geo：显示上次时间，已连接时下载走代理（core 日志能看到对应连接）
- [ ] 已连接时更新 Geo/规则集成功 → core 自动重启（pid 变化），代理不中断
- [ ] 已连接时更新内核成功 → core 用新二进制重启，界面仍为“运行中”，代理可用
- [ ] 80x24：footer 至少可见 `Enter 连接 / i 导入 / , 设置 / ? 帮助 / q 退出`
- [ ] 80x24：帮助页长行换行不断字；二维码放不下时退化为文本链接

- [ ] 分类页：基础/网络/路由/DNS/TUN/测速/高级，`Tab` 切换两栏
- [ ] TUN 开关/栈/MTU 生效（root 下 `ip link` 出现 tun 设备）
- [ ] 端口、并发、UDP、局域网、认证、网卡编辑后配置生效
- [x] 系统代理：自动/清除/不改变（VM 内 gsettings/dconf 自检通过）
- [ ] `Ctrl+U` 清空输入

### 测速与连接

- [ ] `t` 单节点真实延迟；信息条目自动跳过
- [ ] `T` 全组测速，`Esc` 取消
- [ ] `S` 下载测速，速度列显示
- [ ] `o` 循环排序（名称/延迟↑/延迟↓/速度↓），无延迟值始终沉底
- [ ] `p`/`P` tcping 不启内核、状态栏显示进度；`D` 去重弹确认
- [ ] 设置页 `/` 搜索并跳转（如输入“端口”落到混合端口）、`1-7` 直达分类
- [ ] 未安装的内核可用“核心更新”装到自管目录，`doctor` 能发现
- [ ] wireguard 链接可导入；sing-box 走 endpoint、mihomo 走 wireguard proxy，两者原生 check 通过；xray 明确拒绝
- [ ] `c` 连接列表，`d` 关闭单条
- [ ] 详情显示本次流量

### 分享与数据

- [ ] `Q` 二维码可扫
- [ ] `backup` / `restore` 后节点数一致
- [ ] `export` 链接可被 v2rayN 导入
- [x] SIP008 / Clash YAML / sing-box JSON / base64 导入
- [x] v2rayN 数据库导入（合成 schema 验证：3 节点 + 1 订阅）

### 显示

- [ ] 80x24 可用；<34 列显示“窗口太窄”
- [ ] 切换弹窗/分组无字符残留
- [ ] 帮助页 `j/k` 可滚动，内容完整
