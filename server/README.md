# Remote 受管服务

[构建签名包并安装到 Reign](PACKAGING.md) · [服务清单](service.toml) · [客户端清单](clients.toml)

本仓库的 `server/` 遵循 [Reign v0.5.5-pre.1 接入规范 v3](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/integration.md) 和[原生服务发布规范](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/services.md)，参考 [relay-lab](https://github.com/R-Open-Source/Reign/tree/v0.5.5-pre.1/examples/relay-lab)。Reign 通过标准输入一次性交付引导和受管资源。`remote-server` 使用 `reign-service` 完成配置校验、迁移、双向 TLS 注册和续租，从本机私有连接接收 Route 调用。无需额外容器、业务端口、数据库 URL 或管理员环境变量。

## 数据与配置

在 Reign 后台选择 Remote 的「数据与配置」页面修改下列配置。保存后 Reign 在副本上验证，启动失败时回退。服务重启会结束当前会话。

| 配置 | 默认值 | 作用 |
| --- | --- | --- |
| `rooms_per_space` | 3 | 每个个人空间同时持有 1–12 个房间，单实例总数最多 12 |
| `misses_per_minute` | 10 | 第一次请求无效目标起 60 秒内允许的失败次数，范围 1–60。达到上限后暂停该账号在该空间的新连接请求 |
| `stun_server` | 空 | 留空时 Remote Server 通过 Reign 的原 UDP 端口返回本机映射。若需要覆盖默认行为，可选自建 IPv4 STUN。填写主机名或 IPv4 加端口，例如 `stun.example.net:3478`。端口范围 1024–65535，不接受协议前缀、路径或凭据。留空不联系外部探测服务 |
| `allow_relay` | true | 允许直连失败或中断时切换到加密中继。关闭后仍可通过 Reign 配对，直连失败就结束共享 |

- **数据库**使用 Reign 分配的 `ServiceDb`。PostgreSQL 结构版本为 2，保留版本 1 的失败计数表，增加 `remote_devices`。两张表都按签发方、账号和个人空间分区，写入时在事务内加锁。同一空间最多保存 32 条设备记录，优先保留在线设备，其余按最近登记时间排序。设备表只保存分区键、不可逆的设备标识摘要、设备名、平台和最近登记时间。在线状态取自当前连接。失败计数保留窗口起点与次数，刷新授权或重启服务不会清零。
- **文件和缓存**按需在 Reign 清单中声明。Remote 无需持久文件或磁盘缓存，故 `files` 和 `cache` 都关闭。在线连接、待确认请求、房间和转发队列只驻留在内存，服务不保存画面、按键或终端内容。
- **日志与审计**由 Reign 管理。结构化日志默认 info、14 天、16 MiB，管理员可覆盖。可用请求 ID 关联 Route 记录和 `device.list`、`device.call`、`device.answer`、`session.approve`、`session.deny`、`udp.observe`、`relay.attach` 等事件。中继在转交首个密文分片前等待审计确认。审计未确认时停止操作并报告 `OUTCOME_UNKNOWN`，不会自动重放。
- **备份与恢复**由 Reign 管理。当前业务数据版本为 4，`migrate_from = [2, 3]`，迁移前自动备份。旧卷先离线迁移，再由同一发布者的 v3 包在候选库启动时处理 `reign_legacy_rows`。按顺序每批最多 256 行，校验表名、列、签发者与账号派生的空间、时间戳和计数范围，在一个事务内写入并消费全部记录。未知结构、重复项或行数不符时中止发布，保留待迁移数据。恢复后仍需重新登录。恢复不包含在线状态、待确认请求、控制权限或旧版恢复点历史。
- **升级路径**见[打包安装说明](PACKAGING.md#从旧版升级)。使用 0.1.1 的用户需先在 Reign 0.4 上升级到 Remote 0.2.0-pre.2。Reign 0.5 对旧 v1 服务统一要求保留文件区域，而 Remote 不需要文件存储。

## 接入顺序

1. 桌面端和移动端分别使用 `remote-desktop`、`remote-mobile`。两个客户端都声明 `native_login = true`，保留原 OAuth 回调和设备码登记。连接链接通过 `ConnectionLink` 在本机解析。用户确认来源后，客户端使用 `NativeClient` 完成 Route 原生登录。验证直连根证书或设备配对后，申请 `profile`、`offline_access` 和 `remote:connect`。
2. 各端通过 `reign-client` 建立认证的 Route 连接。先用 `core / 1 / services.list` 核对服务操作，再打开 `remote / 1 / devices.attach` 登记本机。主控从同一账号的在线设备中选一台发起请求。服务核对签发方、账号、个人空间、授权、会话及实例代次。设备名、设备标识和历史记录都不能单独用于远控。
3. 服务撮合后，双方交换本次会话的公开证书，用户核对指纹并在被控设备确认权限。配对成功本身不授权屏幕捕获、输入或调用 Rift。这些动作由被控设备执行并校验。
4. 保持信令流和网关授权，先尝试 Route 对等直连。只有直连不可达时，双方才在各自原连接上打开 `remote / 1 / relay.attach`。中继仅连接已配对的两个端点，应用在中继流内执行独立的双向 TLS 握手，核验已确认的对端证书。屏幕、输入和 Rift 操作都通过端到端通道传输。证书或权限校验失败时结束连接。
5. 信令通道断开时，即使直连仍可达，客户端也应立即停止共享。断线后重新配对，不自动重放任何操作。

## Route 操作

`devices.attach`、`session.attach` 和 `relay.attach` 为 `bidi`，OPEN 预算上限 5 秒，空闲上限 60 秒，流寿命上限 1 小时，同时受到 Reign 授权租约和访问令牌剩余时间限制。持有刷新令牌的客户端在过期前通过 NativeClient 刷新并对原 Route 连接发起 REAUTH。网关须支持活动流续期。刷新或重认证失败时关闭会话。iOS 的独立广播扩展只获得短期访问令牌，到期后需要重新发起。

| 操作 | 编码和保护 | 消息上限 | 每方向速率上限 |
| --- | --- | ---: | ---: |
| `devices.attach` | `json` · `transport` | 32 KiB | 128 KiB/s |
| `session.attach` | `json` · `transport` | 32 KiB | 128 KiB/s |
| `udp.observe` | `json` · `transport` | 请求 256 B，响应 128 B | 单次查询 |
| `relay.attach` | `bytes` · `end_to_end` | 4 MiB | 16 MiB/s |

### devices.attach

登录后打开设备列表流，10 秒内提交首条登记消息。`key` 为 64 位十六进制字符串，由本机随机种子和已核实的账号上下文派生。设备名为 1 至 48 个字符。桌面客户端只能登记 Windows 或 macOS，移动客户端只能登记 Android 或 iOS。服务仅向同一账号的个人空间返回设备，不接受由请求自行填写的账号或空间。

| 方向 | 消息 |
| --- | --- |
| 客户端 → 服务 | `{"key":"<本机派生标识>","name":"书房电脑","platform":"Windows"}` |
| 服务 → 客户端 | `{"type":"devices","local":{"id":"<设备标识>","name":"书房电脑","platform":"Windows"},"devices":[],"incoming":null}` |
| 客户端 → 服务 | `{"type":"ping"}` |
| 服务 → 客户端 | `{"type":"pong"}` |

`devices` 只包含其他设备，附带 `status`（`online`、`busy`、`offline`）和 `lastLogin`。客户端每 6 秒发送心跳，服务在 24 秒未收到心跳时清理在线登记。用户退出后只保留离线记录。

### session.attach

会话流也要求在 10 秒内提交首条消息。主控端在登记设备的同一条 Route 连接上请求在线目标。目标在设备列表流里收到仅供原生核心处理的 `incoming`。服务签发的请求标识只在该次呼叫中使用，最长等待 90 秒。旧协议的角色与共享码请求会被拒绝。

| 方向 | 消息 |
| --- | --- |
| 主控端 → 服务 | `{"target":"<列表中的设备标识>","viewOnly":true}` |
| 服务 → 被控端设备列表流 | `incoming` 变为 `{"request":"<一次性请求标识>","peer":{"id":"<主控标识>","name":"书房电脑","platform":"Windows"},"viewOnly":true}` |
| 被控端 → 服务 | `{"request":"<一次性请求标识>"}` |
| 服务 → 双方 | `{"type":"paired"}` |
| 任一端 → 服务 | `{"type":"ping"}` |
| 服务 → 心跳发起方 | `{"type":"pong"}` |

仅原目标的会话可以响应。iOS 的 ReplayKit 扩展可在同一授权之下另开 Route 连接响应观看请求。服务分配的请求标识不交给页面。双方都要核对指纹并批准，目标设备仍须进行系统授权。

新版客户端在 `commit` 之前用 `{"type":"ping","paths":2}` 声明支持加密协商。仅当双方都支持时，服务在转交对端的 `hello` 前发送带 `paths` 策略的 `pong`。服务保留 `waiting`、`paired`、`pong`，对端不可伪造。双方依次发送 `commit`、`hello`、`approved`，确认后才允许建立中继和交换 `sealed` 密文。关于探测和选择顺序见[连接协议](../link/README.md)。

Reign 和服务可见设备登记信息、角色、平台、临时公钥及确认状态。新版双方在内层双向 TLS 中交换候选地址和打洞凭据。旧版兼容路径保留 `candidates` 与 `selected`，候选地址在该模式下对服务可见。禁止在外层信令放入令牌、私钥、画面或终端内容。

### udp.observe

仅限经授权的 Route QUIC 短调用（`unary`，预算 2 秒，禁止自动重试）。请求只含原信令连接的会话标识，例如 `{"session":"<session_id>"}`。客户端从打洞所用套接字建立一条独立的 QUIC 连接，沿用已验证网关的信任根和当前授权。Reign 只向显式声明 `udp_source = true` 的操作提供该连接的来源。

Remote Server 要求同一签发方、账号、个人空间、客户端、授权、连接代次和服务代次。仅在双方支持加密协商、已确认、尚未进入中继时允许各自查询一次。返回形如 `{"endpoint":"203.0.113.10:42100"}` 的本机映射，拒绝客户端传入目标地址。审计事件记操作和结果，不记录映射地址或探测凭据。配置外部 STUN、网关没有提供 UDP 来源或使用 TCP 时，此操作不可用。双方在端到端加密通道中交换候选地址。

### relay.attach

在原 Route 连接上通过 `open_ciphertext` 打开，数据为非空的二进制密文通道分片。每个会话只允许一次中继接入。服务根据受信任的 `session_id`、`grant_id`、`client_id` 和空间找到预留的唯一对端，不接受目标地址、端口或其他选路前缀。两个方向独立转发，保留消息边界，每个方向最多排队 4 个 Route 分片。服务不持有内层 TLS 私钥。

## 与 Rift 的本机登录

桌面端的 `quick.*` 调用属于 Reign 的 `core / 1`，由客户端在已认证的连接上发出。Remote Server 无权为 Rift 签发登录凭据，也不保存快捷登录记录。从 Reign 0.5.5-pre.1 起可开启本机审批。两项服务都需启用，管理员可以通过 `quick_login_sources` 和 `quick_login_targets` 分别限制来源与目标。旧宿主保留正常登录和设备列表。[桌面端接入说明](../BRIDGE.md#本机快捷登录)

## 拒绝行为与验证

| 情况 | 结果 |
| --- | --- |
| `{"role":"viewer","code":12345678}` 或额外提交 `sub` | `INVALID_ARGUMENT` |
| 目标不在线、请求已过期、授权或账号不匹配 | `NOT_FOUND` |
| 重复登记同一在线设备、重复响应同一请求或重复打开中继 | `CONFLICT` |
| 未配对就申请中继、伪造服务事件、错误权限或保护级别 | `FORBIDDEN` |
| 达到连接、速率、等待队列或失败次数上限 | `BUSY` |
| 单条消息过大 | `TOO_LARGE` |
| 等待超时 | `DEADLINE` |

从 Remote 仓库根目录执行单元测试。联调脚本另需相邻 Reign 的调试构建，详见[联调前置步骤](../tests/README.md)。脚本只在临时目录启动隔离的 Reign 实例。

```sh
cargo test --locked -p remote-server
cargo build --locked -p remote-server
python3 -B tests/reign.py --service-only
```
