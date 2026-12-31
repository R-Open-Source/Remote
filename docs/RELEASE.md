# Remote 0.3.0-pre.2 · 预发布版

**UDP 打洞默认由 Remote Server 协助，无需单独配置 STUN。** 先升级 [Reign v0.5.1-pre.2](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.1-pre.2) 和 Remote 服务包，再更新两端客户端并重新登录。新增 Windows 安装向导、macOS 系统安装包和待签名 iOS IPA。

## 客户端下载

| 平台 | 下载 | 安装说明 |
| --- | --- | --- |
| Windows x64 | [安装向导 EXE](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-Windows-x64-Setup.exe) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-Windows-x64.zip) | 当前用户安装，支持中文和英文，需 WebView2。未做 Authenticode 签名 |
| macOS 13+ Apple Silicon | [系统安装包 PKG](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-macOS-arm64.pkg) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-macOS-arm64.zip) | 安装到「应用程序」。应用为本地签名，安装包未签名、未经公证 |
| Android 11+ ARM64 | [安装包 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-Android-arm64.apk) | 调试签名。录屏需要系统授权，控制另需辅助功能 |
| iPhone / iPad，iOS 17+ | [待签名 IPA](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-iOS-arm64-unsigned.ipa) · [设备构建 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-iOS-arm64-unsigned.zip) | 不能直接安装。主应用和广播扩展均需[开发者签名和 App Group](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/apps/ios/README.md)。被控时只允许观看 |

[全部附件的 SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/SHA256SUMS) · [四端图标资源](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/Remote-icons.zip) · [界面预览](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/docs/screenshots/desktop.png)

## 管理员安装或更新

1. 在没有共享任务时[备份并升级 Reign 和管理端 Portal](https://github.com/R-Open-Source/Reign/blob/v0.5.1-pre.2/docs/deployment.md#备份与升级)。本版服务包最低要求 Reign 0.5.1-pre.2。Docker 镜像可固定为 `ghcr.io/r-open-source/reign:0.5.1-pre.2`。Reign 0.4 需要[先做离线迁移](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/server/PACKAGING.md#从旧版升级)。
2. 按 Reign 运行环境下载签名服务包。Docker 请选择 [Linux amd64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/remote-server-0.3.0-pre.2-linux-amd64.reign) 或 [Linux arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/remote-server-0.3.0-pre.2-linux-arm64.reign)。[macOS arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/remote-server-0.3.0-pre.2-macos-arm64.reign) 仅用于原生运行的 Reign。
3. 在服务中心导入签名包，核对[发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.2/publisher.pub)、版本、`remote:connect` 和 `udp.observe` 的 QUIC 来源读取申请后确认。公钥沿用 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`，请与可信记录比对。0.3.0-pre.1 可原地更新，保留个人空间和配置。新增操作会撤销 Remote 旧授权。
4. 保持 `stun_server` 为空，确保客户端可访问 Reign 原有的 Route 入口，默认 8788/UDP 和 8788/TCP。无需新增端口或部署单独的 Remote 容器。此前填写的 STUN 地址会继续使用，清空保存即可改用内置方式。

## 连接与回退

两端登录同一 Reign 账号，输入一次性共享码并核对指纹。被控端每次都可选择是否允许操作。若目标电脑装有 Rift，被控端还可单独允许主控端打开该机的 Rift 终端。

双方确认后优先双向 QUIC 直连。需要打洞时，客户端用同一个 UDP 端口向已验证的 Reign 网关发起 Route 查询、与对端互发探测包并建立连接。Remote Server 只允许已确认的会话双方各查询一次本机映射。两端通过加密信令交换候选地址。网关或代理改写来源、NAT 按目标改变映射、UDP 受限时，可能无法打洞。两端将继续尝试 TCP + TLS 直连，最后按管理员策略使用端到端加密中继。客户端显示实际路径。

Android 15 模拟器实测，使用同一个 APK 和签名服务包，保持 STUN 配置为空。[丢弃前 4 个探测包后打洞成功](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/docs/screenshots/remote-server-punch.png) · [阻断对端 UDP 后使用中继](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/docs/screenshots/remote-server-relay.png)。两种路径都校验了画面与输入。实际直连成功率取决于双方网络。

[安装与使用](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/README.md) · [服务管理](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/server/README.md) · [连接协议](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/link/README.md) · [验证方法](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/tests/README.md)

源码按 [AGPL-3.0-only](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/LICENSE) 发布，附 [Route 链接例外](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.2/ROUTE-EXCEPTION)。[Route SDK v1.0.0-pre.3](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3) 的运行库条款和第三方声明随附件提供。
