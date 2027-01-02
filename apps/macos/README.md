# Remote for macOS

Apple Silicon Mac 上下载 [Remote-Online-macos-aarch64.pkg](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.pkg)，用系统安装器将应用放入 `/Applications/ROpenSource/Remote.app`。已有匹配的 `/Applications/Remote.app` 时原地升级。应用为本地签名，安装包未签名且未经公证，系统可能拦截。请先核对 [SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/SHA256SUMS)。另有[便携版](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.zip)。

在登录页点「搜索局域网」选择地址，或粘贴 Reign「连接客户端」提供的完整链接，保留 `#` 后的内容，核对来源、地址或永久 ID 和指纹后再继续。也可单独输入地址和指纹。详见[登录与授权](../../README.md#登录与授权)。

在 Apple Silicon Mac 上使用 Rust、Apple Command Line Tools 和 Python 3，按[构建说明](../../docs/build.md)准备 SDK。在 Remote 根目录执行以下命令。

```sh
./apps/macos/build.sh --check-ui
open dist/Remote.app
```

最低系统为 macOS 13。加上 `--debug` 可切换到调试构建，如 `./apps/macos/build.sh --debug --check-ui`。默认生成本机临时签名的 `dist/Remote.app` 和同一应用的 PKG、ZIP，调试构建仅生成应用。替换前会检查现有应用身份、签名、版本和进程占用。切换安装位置或更新签名后，系统可能要求重新授权。

`--check-ui` 需要可用的图形会话。它在临时包中检查 WKWebView 能否加载离线页面、向 Rust 报告就绪并接收首次未登录状态。测试完成后退出，不会申请屏幕录制、辅助功能或访问个人账号。已有安装包可直接用 `dist/Remote.app/Contents/MacOS/Remote --check-ui` 复查。

点击「我的设备」下方的账号可设置[本机 Rift 快捷登录](../../README.md#本机-rift-快捷登录)。默认关闭，需要 Reign 0.5.5-pre.1 支持。也可在登录页主动勾选。事后开启时，Reign 可能需要用当前密码确认。设备列表与远控无需开启它。

## 共享主屏幕

在 Mac 和另一台设备上登录同一 Reign 账号。保持 Mac 上的 Remote 在线，从另一端「我的设备」选中这台 Mac 发起连接。需要改名时在 Mac 选中「本机」并点铅笔。

被控 Mac 需要在「系统设置 → 隐私与安全性」中允许 Remote 录制屏幕。要让对端操作键鼠，还需要授权「辅助功能」。依系统提示重新打开 Remote，再发起共享并核对双方指纹。授权只看时不需要键鼠权限。Mac 只作为查看端时也无需授权本机录屏。

共享期间可随时在系统菜单栏点「停止共享」，或关闭主窗口。应用在退出前发送停止指令，等待输入线程释放按键。WebKit 只呈现随包文件和内存中的远程画面。Remote 通过 Route 原生登录。服务器信任与设备配对存放在本机用户的 Application Support 目录，文件仅允许当前用户读写。
