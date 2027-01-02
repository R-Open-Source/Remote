# Remote 0.3.0-pre.3.1 · Windows 安装向导修订版

**本次只更新 Windows 安装向导。** [下载修订版 EXE](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3.1/Remote-Online-windows-x86_64-Setup.exe) · [核对 SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3.1/SHA256SUMS)

点击「浏览」选择 `D:\Software` 后，向导会立即显示 `D:\Software\ROpenSource\Remote`。手动输入时，点击「下一步」会先补全路径，再检查目标目录。父目录已存在不会触发提示，遇到无法识别的已有目标目录时仍会要求确认。

此修订版沿用 [0.3.0-pre.3](https://github.com/R-Open-Source/Remote/releases/tag/v0.3.0-pre.3) 的客户端，已正常安装的用户无需重装。其他平台和服务端沿用原版附件。[查看中文安装向导、升级和卸载测试](https://github.com/R-Open-Source/Remote/actions/runs/53329928006/job/165157843109)。

## 0.3.0-pre.3 功能

**地址框默认留空。** 点「搜索局域网」选择 Reign，或从下拉菜单选回上次连接。手机端可用扫码图标扫描二维码或从图片识别。

[桌面登录页](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/docs/screenshots/desktop.png) · [Android 登录页](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/docs/screenshots/android.png) · [实际搜索结果](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/docs/screenshots/lan-android.png) · [iOS 登录页](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/docs/screenshots/phone.png)

## 客户端下载

| 平台 | 下载 | 安装说明 |
| --- | --- | --- |
| Windows x64 | [安装向导 EXE](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3.1/Remote-Online-windows-x86_64-Setup.exe) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-windows-x86_64.zip) | 当前用户安装，需 WebView2，未做 Authenticode 签名 |
| macOS 13+ Apple Silicon | [系统安装包 PKG](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-macos-aarch64.pkg) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-macos-aarch64.zip) | 应用为本地签名，PKG 未签名、未经公证 |
| Android 11+ ARM64 | [安装包 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-android-aarch64.apk) | 调试签名。录屏需要系统授权，控制另需辅助功能 |
| iPhone / iPad，iOS 17+ | [待签名 IPA](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-ios-aarch64-unsigned.ipa) · [设备构建 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-Online-ios-aarch64-unsigned.zip) | 不能直接安装。主应用和广播扩展均需[开发者签名和 App Group](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/apps/ios/README.md)。被控时只允许观看 |

[原版附件的 SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/SHA256SUMS) · [四端图标资源](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/Remote-icons.zip)

## 安装与升级

- Windows 新装默认使用 `%LOCALAPPDATA%\Programs\ROpenSource\Remote`。已有 Remote 时原地升级。若 Rime 或 Rift 已安装在其他 `ROpenSource` 目录，则复用同一个上级目录。
- macOS 新装到 `/Applications/ROpenSource/Remote.app`，已安装在 `/Applications/Remote.app` 的旧版本继续原地更新。
- 点击后才开始搜索。仅检查本机所在私有 IPv4 网段的 8788/TCP，最多两个网段，每个最多覆盖所在的 /24。其他端口、跨网段或 IPv6 可手动输入。搜索只列出候选地址，首次登录仍需核对管理员提供的完整指纹。
- [Reign 0.5.2-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.2-pre.1) 的服务中心可从 GitHub 发现 Remote。仍兼容 Reign 0.5.1-pre.2 和 Remote Server 0.3.0-pre.2。仅使用局域网搜索时，直接更新客户端即可。

## 签名服务包

[Linux amd64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/remote-server-0.3.0-pre.3-linux-amd64.reign) · [Linux arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/remote-server-0.3.0-pre.3-linux-arm64.reign) · [原生 macOS arm64](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/remote-server-0.3.0-pre.3-macos-arm64.reign) · [发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.3.0-pre.3/publisher.pub)

在服务中心核对版本和权限后安装。发布者公钥沿用 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`。从 0.3.0-pre.2 原地更新可保留个人空间、配置和授权。旧版 Reign 0.4 需先做[离线迁移](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/server/PACKAGING.md#从旧版升级)。

双方确认后优先尝试 Route QUIC 直连和 UDP 打洞，直连失败时按策略使用加密中继。保持 `stun_server` 为空即可复用 Reign 的原 UDP 端口。

[安装与使用](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/README.md) · [服务管理](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/server/README.md) · [连接协议](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/link/README.md) · [验证方法](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3.1/tests/README.md)

源码按 [AGPL-3.0-only](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/LICENSE) 发布，附 [Route 链接例外](https://github.com/R-Open-Source/Remote/blob/v0.3.0-pre.3/ROUTE-EXCEPTION)。[Route SDK v1.0.0-pre.3](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3) 的运行库条款和第三方声明随附件提供。
