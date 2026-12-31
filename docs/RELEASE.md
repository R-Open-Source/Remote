# Remote 0.3.0-pre.1 · 预发布版

适配 [Reign v0.5.1-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.1-pre.1)。Android 和 iOS 支持扫描 Reign 的通用码、设备专属码或从图片识别，四端支持粘贴完整链接。登录和授权在 Remote 内完成。

**管理员请先检查旧版本。** 受管服务已改为 v3 签名包和 PostgreSQL，Reign 0.4 需要离线迁移。正在使用 Remote 0.1.1 的用户请先在旧宿主上更新到 [Remote 0.2.0-pre.2](https://github.com/R-Open-Source/Remote/releases/tag/v0.2.0-pre.2)。[查看升级步骤](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/server/PACKAGING.md#从旧版升级)

## 本版变化

- 管理员在 Reign「连接客户端」选择公网或内网地址。通用码显示服务器地址和根证书指纹，设备专属码需先在 Remote 选择「设备配对」并向管理员提供本机公钥。扫码或粘贴后，核对目标与指纹，确认来源可信再连接。
- 仍可手动输入 Route 地址，首次连接时向管理员核对根证书指纹。通过验证后，查看应用名称和所需权限，再登录并授权。用户端无需浏览器或 Portal。
- 设备配对支持离线签发和在线可信目录。设备专属码过期或目标变化需重新签发。使用在线目录时，新连接可自动获得最新入口，遇到过期、回退、冲突或未获授权的配置时停止连接。
- 服务保留原发布者、服务 ID、客户端 ID 和授权范围。迁移保留个人空间、共享码错误计数和管理配置。共享码、屏幕、输入、会话密钥均不写入业务数据库。Remote 不额外要求 S3 或独立的服务容器。
- Android 版本号和 Apple 构建号为 5。保留[四端图标素材](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/Remote-icons.zip)。

## 下载

| 运行平台 | 预发布附件 | 安装说明 |
| --- | --- | --- |
| Linux amd64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/remote-server-0.3.0-pre.1-linux-amd64.reign) | 在 Reign 服务中心导入 |
| Linux arm64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/remote-server-0.3.0-pre.1-linux-arm64.reign) | 在 Reign 服务中心导入 |
| macOS arm64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/remote-server-0.3.0-pre.1-macos-arm64.reign) | 仅用于原生 macOS 的 Reign |
| macOS 13+ Apple Silicon | [Remote.app](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/Remote-macOS-arm64.zip) | 解压后启动，本地签名，未经公证 |
| Windows x64 | [Remote.exe 及依赖](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/Remote-Windows-x64.zip) | 解压后启动，需 WebView2 |
| Android 11+ ARM64 | [调试签名 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/Remote-Android-arm64.apk) | 共享屏幕需要系统授权，控制另需辅助功能 |
| iPhone / iPad | [未签名应用和广播扩展](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/Remote-iOS-arm64-unsigned.zip) | [真机安装需开发者签名和 App Group](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/apps/ios/README.md)，被控时只允许观看 |

[桌面登录页](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/docs/screenshots/desktop.png) · [iOS 模拟器](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/docs/screenshots/phone.png) · [Android 模拟器](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/docs/screenshots/android.png) · [设备专属码确认页](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/docs/screenshots/connection-review.png)

## 管理员更新

- Reign 0.5.1-pre.1 提供两种二维码。服务包最低要求为 [Reign v0.5.0-pre.3](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.0-pre.3)。按 Reign 进程架构选择一个服务包，容器使用 Linux 包。核对 [SHA256SUMS](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/SHA256SUMS) 及[发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.1/publisher.pub)，在「服务中心」导入，确认版本和权限后批准。无需单独部署 Remote 容器或开放新业务端口。
- 发布者公钥沿用 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`。请与原可信记录核对。使用 PostgreSQL 17 或 18。按 [Reign 恢复手册](https://github.com/R-Open-Source/Reign/blob/v0.5.1-pre.1/docs/recovery.md#从-sqlite-离线迁移)保留原卷、导出旧库并导入空实例。重新建立管理入口后在服务中心安装签名包。旧授权失效，两端需要重新登录。
- 手动连接时使用管理员通过 `reign route-info` 提供的 64 位指纹。使用配对配置时单独核对 `reign route-invite` 的配对指纹。请勿混用两类指纹。

## 验证范围

- Linux 两个架构都通过了安装、离线升级、账号隔离、UDP 打洞、加密中继、撤销、审计与恢复测试。另用两个原生进程验证跨过 15 分钟的令牌到期时间后仍能传输画面。
- macOS 与 Windows 均完成启动检查。Android 15 模拟器验证了两种二维码、登录和向 Mac 共享只读画面。iOS 18.5、26.5 模拟器验证了登录界面和原生桥接。移动端未在物理设备上验证摄像头和录屏。

## 连接方式

两端登录同一个 Reign 账号，输入一次性共享码，逐组核对指纹并确认。仅当目标电脑已安装 Rift 且本次已明确授权时，主控工具栏才提供打开该机终端的快捷入口。登录状态在应用运行期间有效，退出登录会请求撤销授权，应用重启后需要重新登录。

双方都支持新版协商时先尝试正向和反向 QUIC，再进行双向 UDP 探测，仍不通时试 TCP + TLS 直连，最后按策略切换到端到端加密的 Relay。探测和 QUIC 复用同一外部 UDP 端口。地址协商经 Reign 转交，使用独立的双向 TLS。与旧客户端互通时采用旧版协商，候选地址对服务可见。

默认不访问公共 STUN。若双方都在 IPv4 NAT 后，管理员可将 `stun_server` 设为受信的自建地址，如 `stun.example.net:3478`。探测服务可见来源 IP 和端口。按目的地址改写端口或限制 UDP 的网络仍可能需要中继。客户端显示实际连接路径。

[安装与使用](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/README.md) · [服务管理](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/server/README.md) · [连接协议](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/link/README.md) · [验证方法](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/tests/README.md)

源码按 [AGPL-3.0-only](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/LICENSE) 发布，附 [Route 链接例外](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.1/ROUTE-EXCEPTION)。[Route SDK v1.0.0-pre.3](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3) 的运行库条款和第三方声明随附件提供。
