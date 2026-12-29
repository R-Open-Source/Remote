# 构建 Remote

Remote 使用 Rust 2024 edition。0.1.1 使用 Rust 1.100.1 验证。需要平台原生 C 工具链、CMake 和 Python 3。各平台的额外工具及签名要求见 [Mac](../apps/macos/README.md)、[Windows](../apps/windows/README.md)、[Android](../apps/android/README.md) 和 [iOS](../apps/ios/README.md)。

## 依赖

开发工作区把 Remote 和 Reign 放在同一父目录。Remote 的客户端和受管服务分别通过 `reign-client` 与 `reign-service` 使用同一份 Route 绑定。使用 [Route SDK](https://github.com/R-Open-Source/Route-SDK) 提供的签名运行库，首次构建会校验当前平台对应的压缩包及静态库。离线构建时，将官方发布的 `route-<target>.gz` 原样保存在 `ROUTE_SDK_DIR` 指向的目录，同时准备好 Cargo 依赖缓存。不要将服务器凭据或私有入口配置放入构建目录。

单独构建客户端无需安装 Rift。需要验证 Reign 服务安装、OAuth、撤销和中继时，另按[联调说明](../tests/README.md)准备与当前工作区版本配套的 Reign。测试使用临时账号、临时数据库和隔离端口。

## 打包

- 桌面和移动客户端的本地资源来自 `ui/`。运行 `swift scripts/icons.swift` 可从同一 SVG 重新生成各平台图标。常规构建直接使用仓库中的图标。
- macOS 应用使用本地签名，未进行 Apple 公证。Windows ZIP 解压后运行 `Remote.exe`，需要 WebView2。Android 开发包使用调试签名。
- iPhone 和 iPad 分为主应用与广播扩展两个签名目标。未签名构建用于验证工程，真机安装请使用自己的证书和 App Group。
- [Reign 服务打包](../server/PACKAGING.md)在可信签名机完成。签名私钥不进入仓库、CI 或 GitHub Release。安装端只接收受管服务包及发布者公钥。
