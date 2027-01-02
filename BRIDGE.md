# Remote 原生界面约定

每端只加载本地 ui/index.html、ui/app.js、ui/styles.css、ui/icon.png，无第三方资源。禁止外部导航和 iframe。原生以 `remote_start_at(platform, directory)` 启动，目录由原生端选定，不允许从页面指定。无存储的 `remote_start` 仅供启动自检。页面 ready 后主线程每 16–32ms 调 remote_poll 循环取事件，每次最多 12 个，字符串用 remote_free 释放。只向本地页面派发 window.remoteEvent(JSON对象)，安全序列化。页面发命令使用 window.webkit.messageHandlers.remote.postMessage(JSON.stringify(cmd))、window.RemoteNative.postMessage(JSON.stringify(cmd)) 或 window.chrome.webview.postMessage(JSON.stringify(cmd))。JS 启动后发 {type:"ready"}。原生先等待此消息再开始 poll。原生响应以下特别事件，其余直接派发。不要打印 JSON 或令牌。

- 登录流程只经 Route 连接。页面不能启动外部导航，不能调用本地凭据导入导出接口。禁止记录命令正文、二维码内容、完整链接、密码、配对配置和令牌。
- {type:"capture",control:bool} Android 原生启动 MediaProjection + 前台服务与可选无障碍权限，iOS ReplayKit 扩展开始交付画面。此时才允许系统截屏。原生传 JPEG 到 remote_frame，控制只在当前会话内有效。没权限、系统终止时发送 {type:"captureError",message} 给 Rust。
- {type:"input",event} 仅 Android 原生被控，event 见下文。{type:"stopCapture"} 立即释放截屏/输入。桌面 Rust 完成这些工作。原生进程退出/关闭时发送 {type:"stop"} 给 Rust。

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
| `authenticate` | 仅在 `credentials` 状态，确认权限后传当前 `attempt`、`username`、`password`，立即清空密码框。一次请求只消费一次 |
| `stop`、`logout` | 取消登录或终止当前会话。后者还会请求远程撤销并清除本机账号令牌 |
| `forget` | 仅未登录时，显式二次确认 `confirm = true` 后清除服务器信任记录和设备配对密钥 |
| `host`、`join` | 登录后申请共享码或传入 8 位数字字符串 `code` |
| `approve` | 仅在 `verify` 阶段，双方核对会话指纹。主机可传布尔值 `control`、`rift`，默认为只读。iOS 被控时始终只读 |
| `input`、`rift` | 仅在已授权的会话中传入 `event` 或请求目标桌面打开 Rift。只有原生端能报告 `captureError` |

event 是 {kind:"pointer",action:"move"|"down"|"up",x:0..1,y:0..1,button:0|2} 或 {kind:"scroll",dy:正数向下,dx:数值} 或 {kind:"key",code:"KeyA" 等 DOM KeyboardEvent.code,down:布尔} 或 {kind:"text",text:"..."} 或 {kind:"release"}。Android 支持 {kind:"system",action:"back"|"home"|"recents"}。拖动时用 pointer 序列，点击 down+up。限制移动频率。主控丢焦发 release。

## Rust → 页面

- `{type:"lan",request,addresses,done,message}` 表示同一搜索请求的地址列表快照，仅当前弹窗接收。结果仅在内存中暂存，点选后填入输入框。用户主动继续后才走原有登录和指纹核对流程。地址栏初始为空，已保存的地址从下拉菜单选取。
- {type:"state",phase,platform,issuer,user,code,peer,role,fingerprint,control,rift,path,stun,serverProbe,message} 全量快照，除了 control、rift、serverProbe 布尔型以外均为字符串，空字段为空串。phase 是 offline（显示登录）、login（正在连接或提交）、review（确认连接码来源和目标）、trust（核对服务器）、credentials（显示权限并登录）、idle（已登录可选共享或连接）、waiting（role 为 host 展示code等待或 viewer 正在加入）、verify（显示对端 peer 如 macOS 和双方一致 fingerprint，两边核对后 approve，主机选择授权）、connecting（已确认等待或正在建立）、live（主机或查看端）。platform 为本机平台，role 为 host/viewer 或空，user 为账号名，rift 在 verify 时表示主机已装，在 live 表示可直接打开，control 在 verify 时表示对端可被控或本机可被控，在 live 时为实际权限，path 显示实际路径，如 `P2P · QUIC`、`P2P · QUIC · 反向`、`P2P · QUIC · UDP 打洞`、`P2P · TCP`、`P2P · TCP · 反向` 或 `Relay`。stun 是 Reign 管理员配置的可选地址，默认空字符串。serverProbe 为真表示本次协商支持使用 Remote Server 的映射查询。在 verify 时向双方说明所选服务可见本机 IP 和 UDP 端口，界面不得自行发起探测。message 为当下状态提示或失败详情。更新时勿重置已编辑的输入。iOS 被控仅可观看。
- `offline` 另有 `savedAddress`、`boundId` 和 `devicePublic`。在登录状态中 `issuer` 显示 Route 入口，用户分区由 Reign 的可信上下文确定。
- `review` 带有 `attempt`、`linkKind`（`direct` 或 `device`）、`issuer` 和 `serverPin`。只显示地址或永久 ID 和对应的指纹，禁止回传原始链接和解密后的设备地址。
- `trust` 和 `credentials` 附带一次性的本机请求标识 `attempt`。前者给出待核实的 `serverPin`，后者给出 `clientId`、`application` 和 `permissions` 数组，每项有 `id` 和 `label`。按纯文本呈现。SDK 的登录票据与令牌不发送到页面。
- {type:"frame",jpeg} jpeg 为不含前缀的 base64 JPEG，按实际画面坐标映射。
- {type:"notice",message} 短提示。
