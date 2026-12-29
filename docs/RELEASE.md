# Remote 0.1.1 · 预发布版

这是 Remote 首个公开预发布版。两台设备分别用系统浏览器登录同一个 Reign 账号，输入一次性共享码，核对指纹，再由被控端决定允许的操作。

## 连接与控制

- 优先通过 Route 直连，先试 QUIC，再试 TCP + TLS。不可达时使用端到端加密中继。直连中断后可切换至中继，切换时丢弃排队输入。
- macOS 和 Windows 提供主屏共享、键鼠及文本操作。Android 支持系统录屏、经授权的单指手势、文字操作及系统导航。iOS 可以发起控制，被控时只能共享画面。
- 目标电脑已安装 Rift 且允许打开终端时，可从控制栏直接请求打开该机的本机终端。正在运行的 Mac 版 Rift 需要本机终端控制读写权限才能直接创建标签。

## 安装前请注意

需要支持受管服务的 Reign 0.2.0。按 Reign 所在系统选择一个 `.reign` 包，在服务中心核对发布者和权限后安装。Docker 使用 Linux 包。先通过可信渠道核对 `publisher.pub`。私有部署需要可用的本机 OAuth 入口，移动应用没有捆绑独立的 `reign-portal`。本版不提供无人值守访问、音频、跨账号配对或 STUN 打洞。

macOS 应用使用临时签名，Windows 需要 WebView2，Android 为 ARM64 调试签名包。iOS 未签名产物需使用自己的开发团队和 App Group 签名才能安装。请先在可信设备上试用。

[安装说明](https://github.com/R-Open-Source/Remote/blob/v0.1.1/README.md) · [服务端](https://github.com/R-Open-Source/Remote/blob/v0.1.1/server/PACKAGING.md) · [构建与许可](https://github.com/R-Open-Source/Remote/blob/v0.1.1/docs/build.md)
