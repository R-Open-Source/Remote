# 构建 Remote

Remote 使用 Rust 2024 edition。0.4.0-pre.1 使用 Rust 1.100.1 验证。需要平台原生 C 工具链、CMake 和 Python 3。各平台的额外工具及签名要求见 [Mac](../apps/macos/README.md)、[Windows](../apps/windows/README.md)、[Android](../apps/android/README.md) 和 [iOS](../apps/ios/README.md)。

## 依赖

构建客户端和服务程序只需克隆本仓库。Cargo 从公开的 [Reign v0.5.4-pre.1 标签](https://github.com/R-Open-Source/Reign/tree/v0.5.4-pre.1) 取得 `reign-client` 和 `reign-service`。两者共用随该提交提供的 [Route SDK 绑定](https://github.com/R-Open-Source/Reign/tree/v0.5.4-pre.1/vendor/route-sdk)，不需要访问私有实现。

运行库来自 [Route SDK v1.0.0-pre.3](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3)。首次构建会验证 Ed25519 签名的清单，再检查所需平台的压缩包及静态库大小和 SHA-256。离线构建时，将官方发布的 `route-<target>.gz` 原样保存在 `ROUTE_SDK_DIR` 指向的目录，同时准备好 Cargo 依赖缓存。不要将服务器凭据或私有入口配置放入构建目录。

单独构建客户端无需安装 Rift。需要验证 Reign 服务安装、原生登录、撤销和中继时，另按[联调说明](../tests/README.md)准备与当前工作区版本配套的 Reign。测试使用临时账号、临时数据库和隔离端口。

## 打包

客户端采用 `Remote-Online-平台-架构` 命名。Windows 安装包追加 `-Setup.exe`，其他系统使用各自扩展名，iOS 设备包显式保留 `-unsigned`。服务包遵循 Reign 的独立命名规范。

- 桌面和移动客户端的本地资源来自 `ui/`。图标原稿为 [assets/remote-icon.png](../assets/remote-icon.png)，使用至少 1024 × 1024 的不透明方形 PNG。在 macOS 运行 `swift scripts/icons.swift` 可重新生成登录页标识和各端应用图标。常规构建直接使用仓库中的图标。
- Android 还会生成单独的自适应图标前景，系统按启动器的形状裁切。更换构图时同步调整 `scripts/icons.swift` 里的 `androidForeground` 轮廓和 `ic_launcher_background.xml` 的背景色。
- macOS 默认生成系统安装包 PKG 和 ZIP，应用使用本地签名，PKG 未签名且未公证。Windows 默认生成当前用户安装向导 EXE 和便携 ZIP，依赖 WebView2，打包使用 Python 3.11 以上和 Inno Setup 6.5 以上。Android 开发包使用调试签名，扫码使用 ZXing Core 3.5.4 和 JourneyApps ZXing Android Embedded 4.3.0。
- iPhone 和 iPad 分为主应用与广播扩展两个签名目标。设备构建生成待签名 IPA 和 ZIP，真机安装请使用自己的证书和 App Group。
- [Reign 服务打包](../server/PACKAGING.md)在可信签名机完成。签名私钥不进入仓库、CI 或 GitHub Release。安装端只接收受管服务包及发布者公钥。

## 预发布核验

[Remote preview builds](../.github/workflows/preview.yml) 通过 GitHub Actions 手动触发。它在 Windows 上验证安装、重装、启动、WebView2 与卸载，在隔离的 macOS 运行器用系统安装器安装和重装 PKG，使用 Xcode 构建 iOS 设备与模拟器应用，在两个 Linux 架构上运行 Rust 测试并构建静态服务程序。Linux 任务会将同一程序用一次性测试密钥打包，安装到隔离的 Reign，在 Reign 0.4 上从 0.1.1 升到 0.2.0-pre.2，再离线导入 Reign 0.5。检查原生 Route 登录、通用链接和设备专属链接、设备配对、目录版本、同账号设备列表与改名、跨账号隔离、仅观看、OAuth、双向直连、UDP 打洞、中继、授权撤销、配置与备份恢复。Apple 平台可用 `apple_runner` 选择构建机镜像。选择 Intel 时只影响 iOS 模拟器及编译主机，iOS 设备包仍为 ARM64，macOS 安装测试始终运行在 Apple Silicon 上。启动检查要求原生核心返回 iOS 状态，登录按钮和扫码入口完成渲染，模拟器截图中可见主按钮。工作流只有读取仓库的权限。签名前要核对运行记录中的提交、构建输出和下载文件的摘要。

发布时仅创建带有 Pre-release 标记的版本。发布后在对应标签上选择 `platform=linux-published` 重跑工作流。任务先用已知摘要核验发布者公钥，再在两种 Linux 架构上检查全新安装、从 0.3.0-pre.1、pre.2 和 pre.3 原地更新，以及从 0.1.1 经 0.2.0-pre.2 离线迁移至本版签名包。

macOS、iOS 和 Android 构建可用 `REMOTE_DIST` 指定独立的暂存目录，默认写入 `dist/`。在 Apple Silicon 签名机上，将同一提交构建的 Windows 安装向导、macOS PKG、iOS IPA 与这三个平台各自的 ZIP 放入独立的发布目录。使用同一提交构建 Android APK 和三个服务包，按[服务打包步骤](../server/PACKAGING.md)签名。以下命令假定 `out` 里已有四端客户端、三个签名服务包和公钥。可信公钥要来自独立保存的发布记录，避免用待检查的附件为自身背书。

```sh
out="$PWD/target/preview/out"
python3 -B scripts/release-licenses.py "$out"
python3 -B scripts/verify-release.py "$out" --trusted-key "$TRUSTED_PUBLISHER" --pack-icons --write-checksums
python3 -B scripts/verify-release.py "$out" --trusted-key "$TRUSTED_PUBLISHER"
```

脚本需要 Python 3.9 以上、curl 和支持 Ed25519 的 OpenSSL 3 或更新版本，可通过 `OPENSSL` 指定程序。许可脚本读取锁定的 Rust 依赖、Route SDK 自带的运行库条款和声明，缺少的第三方声明按固定摘要下载。核验脚本在 macOS 上展开 PKG，核对 PKG 和 IPA 的内容与各自 ZIP 一致，检查安装向导格式、文件集合、处理器架构、客户端页面、服务清单、Ed25519 签名和 SHA-256。`--pack-icons` 从仓库中的定稿生成独立的 `Remote-icons.zip`，同名文件存在时停止。下载后复验请省略 `--pack-icons` 和 `--write-checksums`。安装和升级的验证见[联调说明](../tests/README.md)。
