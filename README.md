# <img src="ui/icon.png" width="40" height="40" alt="" align="center"> Remote

Remote 用于同一个 Reign 账号下的两台设备互相协助。被控端生成一次性共享码，双方核对设备指纹后，由被控端决定这次只共享画面，还是允许操作和打开 Rift。每次连接都需要本机确认。

[预发布版与下载](https://github.com/R-Open-Source/Remote/releases) · [Android 模拟器截图](docs/screenshots/android.png) · [服务端安装](server/PACKAGING.md) · [连接协议](link/README.md) · [Rift 终端](rift/README.md) · [联调测试](tests/README.md)

![Remote 桌面端登录界面](docs/screenshots/desktop.png)

## 0.2.0-pre.2 预发布版

本版更新了四端应用图标和登录页标识。[下载图标资源包](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/Remote-icons.zip)可单独获取 PNG 原稿、ICNS、ICO、移动端切图及生成脚本。已使用 0.2.0-pre.1 服务端的用户可直接更新客户端。

| 设备 | 作为主控端 | 作为被控端 | 客户端 |
| --- | --- | --- | --- |
| macOS 13+，Apple Silicon | 键鼠、文本、操作目标桌面的 Rift | 主屏、键鼠、文本、打开 Rift | [下载并解压 Remote.app](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/Remote-macOS-arm64.zip) · [构建](apps/macos/README.md) |
| Windows x64 | 键鼠、文本、操作目标桌面的 Rift | 主屏、键鼠、文本、打开 Rift | [解压后运行 Remote.exe](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/Remote-Windows-x64.zip) · [构建](apps/windows/README.md) |
| Android 11+，ARM64 | 触控、软键盘、操作目标桌面的 Rift | 系统录屏、单指手势、系统导航及部分文本框输入 | [调试签名 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/Remote-Android-arm64.apk) · [构建](apps/android/README.md) |
| iPhone / iPad，iOS 17+ | 触控、软键盘、操作目标桌面的 Rift | 经系统授权共享画面，只允许观看 | [未签名应用](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/Remote-iOS-arm64-unsigned.zip) · [签名与构建](apps/ios/README.md) |

iOS 作为被控端时，Remote 只共享画面，不向其他应用发送触摸或按键。预发布 ZIP 是未签名设备构建，不能直接安装。iOS 17–26 使用 ReplayKit 广播扩展。源码另有 iOS 27 的 ScreenCaptureKit 分支，需使用 iOS 27 SDK 和 Swift 6.4 或更新版本重新构建。详见 [Apple 的屏幕共享说明](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-on-ios) 和 [ReplayKit 广播扩展](https://developer.apple.com/documentation/replaykit/rpbroadcastsamplehandler)。

## 在 Reign 后台安装或更新

1. 先安装或升级到 [Reign v0.4.0-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.4.0-pre.1) 或兼容新版。Remote 客户端和服务端固定使用该标签的两个 SDK，服务包遵循[统一接入规范 v2](https://github.com/R-Open-Source/Reign/blob/v0.4.0-pre.1/docs/integration.md)。默认私有部署只对外提供 Route 服务，两台设备都需要能访问 Reign 的 Route 入口。
2. 核对 [发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/publisher.pub)，确认与下方值相同，再将该公钥加入 Reign 的 `publishers`，保留已有发布者。重启 Reign 后，在「服务中心」导入对应 Reign 进程所在系统的签名包。Docker 容器使用 Linux 包。选择 [Linux AMD64](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/remote-server-0.2.0-pre.2-linux-amd64.reign)、[Linux ARM64](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/remote-server-0.2.0-pre.2-linux-arm64.reign) 或 [原生 macOS ARM64](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/remote-server-0.2.0-pre.2-macos-arm64.reign)。
3. 核对 Remote、版本与权限，批准安装或更新。状态变为「运行中」后，桌面和移动 OAuth 客户端会自动注册。无需为 Remote 再开业务端口。后续更新需沿用同一个发布密钥。服务器只需公钥。

从 Remote 0.1.1 更新时可以沿用原发布者公钥和 OAuth 授权。Reign 会在迁移前创建备份。请在无人共享时更新，重启或切换实例会结束现有会话。配置、日志、审计、备份和恢复见[服务管理](server/README.md)。

Remote 0.2.0-pre.2 的 Reign 发布者公钥为 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`。如有之前保存的公钥，请与其核对。

## 登录与授权

**连通 Reign 后，两端还要分别完成 OAuth 授权。** 在私有部署中，先按 [Reign 入口说明](https://github.com/R-Open-Source/Reign/blob/v0.4.0-pre.1/docs/deployment.md)为每台设备准备独立的 `reign-portal`，再在 Remote 输入该设备的回环地址，默认是 `http://localhost:8780`。这个地址指向当前设备。Remote 通过已验证的入口取得 Route 地址，不读取 `.portal` 密钥文件。若服务器提供独立可达的 HTTPS 账号入口，可直接填写该账号根地址。

手机端也需要可到达的 OAuth 入口。Remote 移动包没有捆绑 `reign-portal`，不能直接把服务器的 Route 端口当作登录地址。

登录页在系统浏览器打开。已有 Reign 浏览器登录状态时，可能只需点「允许访问」。Remote 会申请 `profile`、`offline_access` 和 `remote:connect`，分别用于核对账号、刷新授权、配对和中继。即使只有观看权限也必须登录。共享码、设备核对和主机授权仍需逐次完成。

一次登录可在同一进程内发起多次远控。P2P 切换到 Relay 或点「打开 Rift」都不会重复发起 Reign OAuth。会话结束后账号仍可用，主动退出会撤销本次授权。重启应用、刷新失败或授权被撤销后，请重新登录。远程操作系统和终端内其他服务的登录要求保持原样。

[Android 授权页](docs/screenshots/android-oauth.png) · [登录后的连接页](docs/screenshots/android-connected.png) · [反向 QUIC 直连](docs/screenshots/android-reverse.jpg) · [只读共享](docs/screenshots/android-read-only.jpg) · [中继会话](docs/screenshots/android-relay.png)

## 连接与操作

1. 在两端登录同一个 Reign 账号，确认当前设备都显示「连接远程设备」。
2. 在目标设备点「共享本机屏幕」，把 8 位共享码输入主控端。共享码 5 分钟内有效，只能使用一次。只有同一账号的设备能加入。
3. 核对两端显示的三组指纹。指纹不相同就取消。被控端默认只允许观看。授权控制前，先隐藏隐私信息并确认对端可信。允许键鼠控制意味着对端能操作当前登录用户有权使用的程序和文件。
4. Mac 共享需要屏幕录制权限，控制还需辅助功能。Android 每次共享都要系统录屏授权，控制还需手动启用 Remote 辅助功能。Windows 进程按当前用户权限运行，不能操作安全桌面和更高权限的窗口。
5. 会话中会显示实际路径。主控端用鼠标或单指点击、拖动，可展开软键盘发送中文文本和常用按键。操作 Android 时还可使用返回、主页和最近任务。任一方结束会话都会停止传输，已在主机打开的程序继续运行。

**打开 Rift**　仅当被控电脑检测到 Rift，且本次允许操作和打开 Rift 时，主控端才会显示入口。点击后在对方机器上打开内置本机终端，通过当前画面操作。Mac 上已运行的 Rift 需要启用「终端设置 → 本机终端控制 → 读写」才能直接新建标签。Windows 和 Mac 冷启动会先检查默认本机连接是否可用。没有回执时请在画面中确认。该选项控制 Remote 的快捷入口，无法限制已获完整桌面控制的人通过界面自行打开应用。

## 连接如何选择

- Reign 负责账号授权和个人空间。授权使用系统浏览器与 OAuth PKCE，后续配对、画面、输入和中继都使用 **Route/1**。客户端不接收账号密码。
- 双方先核对临时证书指纹。服务和两端都升级后，候选地址与探测凭据经 Reign 转交，采用端到端双向 TLS 加密。任一端使用旧版时沿用原有协商，候选地址对服务可见。
- **优先 P2P**。两端同时尝试正向和反向 QUIC，通过局域网、VPN 或可路由的 IPv4、IPv6 地址连接。未连通时从相同 UDP 端口双向探测，成功后保留映射运行 Route QUIC。UDP 不可用时再试 TCP + TLS 直连。
- **默认不访问外部 STUN**。两端都在 IPv4 NAT 后时，可在 Reign 后台为 Remote 配置自建的 `stun_server`，如 `stun.example.net:3478`。探测服务可见源 IP 和端口，客户端会在确认前提示。未配置时仍会尝试可达地址和双向 UDP 探测。公网映射未知或网络按目的地址改变端口时，直连可能失败。
- 直连不可达或会话中途失去直连时，若管理员允许，双方在原 Reign 会话中协商切至 Relay。中继只转发内层双向 TLS 密文。证书、协议或授权错误会结束会话。切换期间丢弃旧输入，保留同一移动端采集许可，恢复时发送当前画面。
- 直连建立后仍保留 Reign 授权和心跳。撤销、失去信令或超时会停止共享。每次会话最长一小时，活动连接使用原授权续期。旧版 iOS 广播扩展只获得短期令牌，剩余有效时间可能短于 15 分钟。
- 当前使用 JPEG 屏幕帧，桌面采集主屏、长边最多 1600 像素。仅传画面和控制消息，不传音频，不同步剪贴板。适合桌面协助和终端操作。

## 开发与验证

Remote 通过 [Reign](https://github.com/R-Open-Source/Reign) 的客户端和服务端 SDK 调用 Route。构建前请先阅读[依赖与运行库说明](docs/build.md)。Rift 是可选的运行时应用。各端只加载随包提供的 [离线界面](ui/)，使用 [本地桥接接口](BRIDGE.md) 连接 Rust 核心。

```sh
cargo fmt --check -p remote-core -p remote-platform -p remote-link -p remote-rift -p remote-server
cargo clippy --locked --workspace --all-targets --no-deps -- -D warnings
cargo test --locked --workspace
./apps/macos/build.sh --check-ui
./apps/android/build.sh
```

[完整联调](tests/README.md)会在临时目录安装签名包，以两个独立客户端和合成画面验证双向 P2P、双 NAT 下的 UDP 打洞和丢包、Relay、切换、只读权限、账号隔离与撤销。它不采集真实桌面。Windows 和 iOS 的原生构建入口见上表。将下载的附件与 [SHA256SUMS](https://github.com/R-Open-Source/Remote/releases/download/v0.2.0-pre.2/SHA256SUMS) 放在同一目录，下载全部附件后可用 `shasum -a 256 -c SHA256SUMS` 检查。只下载单个附件时，用 `shasum -a 256 文件名` 与清单对应行比较。

## 许可

Copyright © 2026 AyasukaRan。Remote 源码采用 [GNU AGPL v3](LICENSE)（`AGPL-3.0-only`），附 [Route 链接例外](ROUTE-EXCEPTION)。[Route SDK](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.2) v1.0.0-pre.2 的预编译运行库适用其单独的[二进制许可](https://github.com/R-Open-Source/Route-SDK/blob/v1.0.0-pre.2/BINARY-LICENSE)。各第三方组件保留原有许可。
