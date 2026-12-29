# Remote 0.2.0-pre.1 · 预发布版

这版加入了**双向 QUIC 直连、UDP 打洞和加密的地址协商**。服务端升级到 [Reign v0.4.0-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.4.0-pre.1) 的[统一接入规范 v2](https://github.com/R-Open-Source/Reign/blob/v0.4.0-pre.1/docs/integration.md)。建议先更新 Reign，再更新 Remote 服务包和两端客户端。

## 下载

| 运行平台 | 预发布附件 | 安装说明 |
| --- | --- | --- |
| Linux amd64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/remote-server-0.2.0-pre.1-linux-amd64.reign) | 在 Reign 服务中心导入 |
| Linux arm64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/remote-server-0.2.0-pre.1-linux-arm64.reign) | 在 Reign 服务中心导入 |
| macOS arm64 | [签名服务包](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/remote-server-0.2.0-pre.1-macos-arm64.reign) | 仅用于原生 macOS 的 Reign |
| macOS 13+ Apple Silicon | [Remote.app](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/Remote-macOS-arm64.zip) | 解压后启动，本地签名，未经公证 |
| Windows x64 | [Remote.exe 及依赖](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/Remote-Windows-x64.zip) | 解压后启动，需 WebView2 |
| Android 11+ ARM64 | [调试签名 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/Remote-Android-arm64.apk) | 共享屏幕需要系统授权，控制另需辅助功能 |
| iPhone / iPad | [未签名应用和广播扩展](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/Remote-iOS-arm64-unsigned.zip) | [真机安装需开发者签名和 App Group](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/apps/ios/README.md)，被控时只允许观看 |

## 管理员更新

- 最低 Reign 版本为 `0.4.0-pre.1`。按 Reign 进程架构选择一个服务包，容器使用 Linux 包。核对 [SHA256SUMS](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/SHA256SUMS) 及[发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.1/publisher.pub)，在「服务中心」导入，确认版本和权限后批准。无需单独部署 Remote 容器或开放新业务端口。
- 原发布者公钥为 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`，请与已有可信记录核对。从 0.1.1 更新保留原 OAuth 授权，迁移前由 Reign 备份。在「数据与配置」管理共享上限、错误次数、STUN 和中继。恢复备份或停用服务会撤销授权。
- 服务使用 Reign 的 SQLite、日志和审计。共享码、画面、输入、会话密钥均不进业务数据库或备份。没有持久文件或磁盘缓存需求。

## 连接方式

两端登录同一个 Reign 账号，输入一次性共享码，逐组核对指纹并确认。仅当目标电脑已安装 Rift 且本次已明确授权时，主控工具栏才提供打开该机终端的快捷入口。移动应用未捆绑 `reign-portal`，需要可达的 OAuth 入口。

双方升级后先尝试正向和反向 QUIC，再进行双向 UDP 探测，仍不通时试 TCP + TLS 直连，最后按策略切换到端到端加密的 Relay。探测和 QUIC 复用同一外部 UDP 端口。地址协商经 Reign 转交，使用独立的双向 TLS。与旧客户端互通时采用旧版协商，候选地址对服务可见。

默认不访问公共 STUN。若双方都在 IPv4 NAT 后，管理员可将 `stun_server` 设为受信的自建地址，如 `stun.example.net:3478`。探测服务可见来源 IP 和端口。按目的地址改写端口或限制 UDP 的网络仍可能需要中继。客户端显示实际连接路径。

[安装与使用](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/README.md) · [服务管理](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/server/README.md) · [连接协议](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/link/README.md) · [验证方法](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/tests/README.md)

源码按 [AGPL-3.0-only](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/LICENSE) 发布，附 [Route 链接例外](https://github.com/R-Open-Source/Remote/blob/v0.2.0-pre.1/ROUTE-EXCEPTION)。[Route SDK v1.0.0-pre.2](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.2) 的运行库条款和第三方声明随附件提供。
