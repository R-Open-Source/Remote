# Remote 原生界面约定

每端只加载本地 ui/index.html、ui/app.js、ui/styles.css、ui/icon.png，无第三方资源。禁止外部导航和 iframe。原生以 `remote_start_at(platform, directory)` 启动，目录由原生端选定，不允许从页面指定。无存储的 `remote_start` 仅供启动自检。页面 ready 后主线程每 16–32ms 调 remote_poll 循环取事件，每次最多 12 个，字符串用 remote_free 释放。只向本地页面派发 window.remoteEvent(JSON对象)，安全序列化。页面发命令使用 window.webkit.messageHandlers.remote.postMessage(JSON.stringify(cmd))、window.RemoteNative.postMessage(JSON.stringify(cmd)) 或 window.chrome.webview.postMessage(JSON.stringify(cmd))。JS 启动后发 {type:"ready"}。原生先等待此消息再开始 poll。原生响应以下特别事件，其余直接派发。不要打印 JSON 或令牌。

- 登录流程只经 Route 连接。页面不能启动外部导航，不能调用本地凭据导入导出接口。禁止记录命令正文、二维码内容、完整链接、密码、配对配置和令牌。
- {type:"capture",control:bool} Android 原生启动 MediaProjection + 前台服务与可选无障碍权限，iOS ReplayKit 扩展开始交付画面。ReplayKit 的系统广播可更早启动，扩展在本事件之前丢弃画面。原生传 JPEG 到 remote_frame，控制只在当前会话内有效。没权限、系统终止时发送 {type:"captureError",message} 给 Rust。
- {type:"input",event} 仅 Android 原生被控，event 见下文。{type:"stopCapture"} 立即释放截屏/输入。桌面 Rust 完成这些工作。桌面原生进程关闭时发送 `shutdown`，Rust 停止会话、撤下本机登录提示后发出 `shutdownComplete`。页面不能发送 `shutdown`。

## 页面 → Rust

| 命令 | 约定 |
| --- | --- |
| `ready` | 请求当前状态快照 |
| `deviceKey` | 仅未登录时生成或读取本机公钥，私钥不返回页面 |
| `discoverLan` | 仅未登录时由用户发起，传正整数 `request`。只允许该字段和命令名，页面不得指定目标、端口或网段 |
| `cancelLan` | 传同一个 `request` 停止搜索。进入其他操作或退出应用也会停止搜索 |
| `scan` | 仅移动端在 `offline` 接收，打开本机扫码或系统图片选择器。原生端直接将识别结果交给 Rust 的 `link` 命令 |
| `link` | 传 `value`，最多 2300 字节的完整链接。保留片段，由 SDK 解析。禁止截断、调用系统导航或在确认前联网 |
| `confirmLink` | 仅在 `review` 状态，用户核对来源、目标和指纹后传当前 `attempt`。验证失败即停止 |
| `login` | 传 `issuer`（直连 Route URI 或已配对的永久 ID），或同时传 `offer`（最多 16 KiB 的配对 JSON 字符串）和 `pin`（管理员另行提供的配对指纹） |
| `trust` | 仅在 `trust` 状态，传当前 `attempt` 和管理员提供的根证书指纹 `pin`。禁止自动填入探测结果 |
| `authenticate` | 仅在 `credentials` 状态，确认权限后传当前 `attempt`、`username`、`password`，立即清空密码框。仅当桌面授权页收到 `acceptsQuick=true` 且用户主动勾选时才传 `allowQuick=true`。一次请求只消费一次 |
| `stop`、`logout` | 取消登录或终止当前会话。后者还会请求远程撤销并清除本机账号令牌 |
| `forget` | 仅未登录时，显式二次确认 `confirm = true` 后清除服务器信任记录和设备配对密钥 |
| `refreshDevices` | 已登录时重新连接设备列表。旧服务缺少 `devices.attach` 时显示升级提示 |
| `renameDevice` | 仅能改本机名称，传 `name`，1 至 48 个字符。不会产生新的设备标识 |
| `connectDevice` | 传在线目标的 `id` 和布尔值 `viewOnly`。核心只接受当前设备列表中可用的目标，iOS 目标始终只读 |
| `acceptCall` | 仅 iOS 在收到观看请求后使用。根据系统能力交给原生采集或广播扩展。设备名不代表已授权 |
| `quickLogin` | 仅桌面。传布尔值 `enabled`，默认关闭。当前授权尚未允许审批时，收到 `password` 状态再向用户请求当前密码，提交 `enabled=true` 和 `password` 后立即清空输入框 |
| `quickDecide` | 仅桌面。传本次弹窗的 `nonce` 和布尔值 `approve`。关闭审批弹窗视为拒绝 |
| `approve` | 仅在 `verify` 阶段，双方核对会话指纹。主机可传布尔值 `control`、`rift`，默认为只读。iOS 被控时始终只读 |
| `input`、`rift` | 仅在已授权的会话中传入 `event` 或请求目标桌面打开 Rift。只有原生端能报告 `captureError` |

event 是 {kind:"pointer",action:"move"|"down"|"up",x:0..1,y:0..1,button:0|2} 或 {kind:"scroll",dy:正数向下,dx:数值} 或 {kind:"key",code:"KeyA" 等 DOM KeyboardEvent.code,down:布尔} 或 {kind:"text",text:"..."} 或 {kind:"release"}。Android 支持 {kind:"system",action:"back"|"home"|"recents"}。拖动时用 pointer 序列，点击 down+up。限制移动频率。主控丢焦发 release。

## Rust → 页面

- `{type:"lan",request,addresses,done,message}` 表示同一搜索请求的地址列表快照，仅当前弹窗接收。结果仅在内存中暂存，点选后填入输入框。用户主动继续后才走原有登录和指纹核对流程。地址栏初始为空，已保存的地址从下拉菜单选取。
- `state` 是可合并的完整快照。`phase` 的取值有 `offline`、`login`、`review`、`trust`、`credentials`、`idle`、`waiting`、`verify`、`connecting` 和 `live`。`message` 为当前提示。不要在心跳或列表刷新时重置正在输入的内容。
- `offline` 带有 `savedAddress`、`boundId`、`devicePublic`。`issuer` 只在连接设置和登录确认中显示。登录后账号栏使用 `user` 和首字符头像。账号名、设备名、权限内容都以纯文本渲染。
- `idle` 的 `directory` 是 `loading`、`ready`、`unavailable` 或 `legacy`。`deviceName` 是本机名称，`devices` 中每个远端条目含 `id`、`name`、`platform`、`status`、`lastLogin`。`incoming` 只包含来电设备信息，页面不能取得内部请求标识。`machine` 仅由原生壳在登录前提供，`answer` 仅由认证设备流触发。两者都不接受页面调用。
- `waiting` 表示正在呼叫，`verify` 显示 `peerName`、`peer`（系统）和本次 `fingerprint`，`role` 为 `viewer` 或 `host`。`control` 和 `rift` 在核对阶段表示可选能力，`live` 时表示实际授权。`viewOnly` 禁止启用控制和终端。双方核对指纹并确认后才传送画面。
- `path` 显示实际路径，如 `P2P · QUIC`、`P2P · QUIC · UDP 打洞`、`P2P · TCP · 反向` 或 `Relay`。`stun` 默认为空，`serverProbe` 表示支持通过 Remote Server 查询本机映射。核对阶段向双方说明所选服务可见本机来源 IP 和端口。页面不得自行发起探测。
- `review` 带有 `attempt`、`linkKind`（`direct` 或 `device`）、`issuer` 和 `serverPin`。只显示地址或永久 ID 和对应的指纹，禁止回传原始链接和解密后的设备地址。
- `trust` 和 `credentials` 附带一次性的本机请求标识 `attempt`。前者给出待核实的 `serverPin`，后者给出 `clientId`、`application` 和 `permissions` 数组，每项有 `id` 和 `label`。按纯文本呈现。SDK 的登录票据与令牌不发送到页面。
- {type:"frame",jpeg} jpeg 为不含前缀的 base64 JPEG，按实际画面坐标映射。
- {type:"notice",message} 短提示。

## 本机快捷登录

Remote 是 [Rift 快捷登录 v1](https://github.com/R-Open-Source/Rift/blob/0e1301800011de050ef92d389a69e267804d5cfb/docs/reign-quick-login.md) 的桌面来源应用。[代码](core/src/quick.rs)使用 [Reign 0.5.5-pre.1 的公共 SDK](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/quick-login.md)。审批与屏幕共享分别授权。仅在 `remote-desktop` 收到 `accepts_quick` 后展示默认关闭的选项。

- 登录时显式选择才调用 `approve_with_quick_login`。登录后打开开关则先查询 `quick_publisher`，已有审批许可时直接发布，否则通过 `Publisher::enable` 由 Reign 核对当前密码。用户取消勾选时调用 `disable`。普通登录走原有 `approve`。
- 核心用单独的已认证 Route 通道发布，按当前授权运行一个 `Publisher`，经 `publish_local` 写入 `Disclosure::FingerprintOnly` 提示。每两秒读一次 `pending`，每 60 秒 `renew`。账号续期后传入只含访问权限的令牌调用 `reauthenticate`，刷新令牌始终由主登录流程持有。
- 只发布 `remote-desktop.json`。Windows 位置为 `%LOCALAPPDATA%\ROpenSource\Reign\quick-login\v1`，macOS 位置为 `~/Library/Application Support/ROpenSource/Reign/quick-login/v1`。文件按系统用户隔离，同目录原子替换，退出一个账号时保留其他有效账号。最后一条移除时删除文件。
- 每条记录只含 Reign 签发的短期 `offer_id`、已核实的 `username`、`expires_at` 和 `trusted_root`。不写入地址、原始链接、配对密文、密码或令牌。Rift 需有同一根指纹下独立核验的入口。Reign 签发的记录有效期为 180 秒。只在来源端可接受审批时发布。
- `idle.quickLogin.mode` 为 `off`、`starting`、`password` 或 `on`。`count` 是待确认数量。待确认的 `request` 仅含 `name`、`clientId`、`username`、`digits`、`expires`、`permissions` 和本机 UI 的 `nonce`。界面完整展示权限和六位数字，默认焦点为拒绝。核对数字保留前导零，禁止记录或用作口令。
- 只接受已登录账号向 `rift-desktop` 的授权请求。请求必须精确匹配基本登录权限或额外包含完整连接库同步权限，最长 120 秒。决定前重新核对原请求，过期、被替换、权限变更或重复的决定不能生效。禁止自动批准。Remote 从不为 Rift 兑换授权码。
- 远控期间暂停审批和本机提示。退出、关闭开关、连接失效时清理记录，网络可用时向 Reign 撤回。异常退出后接收端按过期时间忽略残留提示。
