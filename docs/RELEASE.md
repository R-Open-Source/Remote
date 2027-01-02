# Remote 0.4.0-pre.1 · 我的设备

**请先备份，在 Reign 服务中心更新 Remote Server，再更新两端客户端并重新登录。** 0.3.0 系列服务原地更新会保留个人空间和配置。新版新增设备列表权限，Reign 会撤销原来的 Remote 授权。旧客户端和新服务无法通过共享码互连。

## 从设备列表连接

两端登录同一台 Reign 的同一账号，选一台在线设备，点「连接设备」。想只看画面时打开「仅观看」。每次都要在双方核对指纹并确认，控制与打开 Rift 需要共享端另行允许。

- 桌面左侧显示设备及在线状态，右侧显示所选设备。设备多时可在列表内部滚动。手机点设备名进入详情，选「本机」可改名。
- 账号栏保留头像、账号名和退出入口，隐藏服务器地址。远控无需共享码或临时链接。登录前仍支持搜索局域网、输入服务器地址和使用已配对的永久 ID。
- 优先 Route QUIC 直连和 UDP 打洞，无法直连时按策略转到加密中继。保持 `stun_server` 为空即可复用 Reign 的 UDP 端口。

[Windows 窄窗口](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/docs/screenshots/devices-windows.png) · [手机列表](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/docs/screenshots/devices-android.png) · [仅观看](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/docs/screenshots/watch-android.png) · [Android 共享中](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/docs/screenshots/sharing-android.png)

## 客户端下载

| 平台 | 下载 | 安装说明 |
| --- | --- | --- |
| Windows x64 | [安装向导 EXE](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-windows-x86_64-Setup.exe) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-windows-x86_64.zip) | 当前用户安装，需 WebView2，未做 Authenticode 签名 |
| macOS 13+ Apple Silicon | [系统安装包 PKG](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.pkg) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.zip) | 应用为本地签名，PKG 未签名、未经公证 |
| Android 11+ ARM64 | [安装包 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-android-aarch64.apk) | 调试签名。录屏需要系统授权，控制另需辅助功能 |
| iPhone / iPad，iOS 17+ | [待签名 IPA](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-ios-aarch64-unsigned.ipa) · [设备构建 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-ios-aarch64-unsigned.zip) | 不能直接安装。主应用和广播扩展均需[开发者签名和 App Group](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/apps/ios/README.md)。被控时只允许观看 |

[校验 SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/SHA256SUMS) · [四端图标资源](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-icons.zip)

Windows 安装器会原地更新已有 Remote，新装优先复用 Rime 或 Rift 的 `ROpenSource` 目录。例如选择 `D:\Software` 后，完整路径为 `D:\Software\ROpenSource\Remote`。macOS 新装使用 `/Applications/ROpenSource/Remote.app`，保留旧版安装位置。

## 签名服务包

[Linux amd64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-linux-amd64.reign) · [Linux arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-linux-arm64.reign) · [原生 macOS arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-macos-arm64.reign) · [发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/publisher.pub)

本版使用 [Reign 0.5.4-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.4-pre.1) 的 SDK。管理员在服务中心选择 Remote，核对发布者、版本和 `devices.attach` 等权限后安装或更新。使用 Docker 时按容器的 Linux 架构选择。发布者公钥沿用 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`。旧版 Reign 0.4 需先做[离线迁移](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/server/PACKAGING.md#从旧版升级)。

## Rift 快捷登录的支持范围

Windows 和 macOS 已接入 [Rift 约定的来源端](https://github.com/R-Open-Source/Rift/blob/0e1301800011de050ef92d389a69e267804d5cfb/docs/reign-quick-login.md)，默认关闭。允许后只共享本机账号提示和已核验的根指纹。**Reign 0.5.4-pre.1 尚未提供快捷登录接口，请继续在 Rift 内登录。** 这不影响远控和经授权打开 Rift 终端。

[安装与使用](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/README.md) · [服务管理](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/server/README.md) · [连接协议](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/link/README.md) · [验证方法](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/tests/README.md)

源码按 [AGPL-3.0-only](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/LICENSE) 发布，附 [Route 链接例外](https://github.com/R-Open-Source/Remote/blob/v0.4.0-pre.1/ROUTE-EXCEPTION)。[Route SDK v1.0.0-pre.3](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3) 的运行库条款和第三方声明随附件提供。
