# Remote for iPhone 和 iPad

[下载待签名 IPA](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-ios-aarch64-unsigned.ipa) · [下载设备构建 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-ios-aarch64-unsigned.zip)。两种文件都包含 Remote 和 Broadcast 扩展。真机安装前须为两者签名并配置共享的 App Group，详见[构建和签名](#构建和签名)。

支持 iOS / iPadOS 17 及以上。登录页支持搜索局域网、扫码、从图片识别或粘贴完整链接。也可输入 Route 地址或已配对的永久 ID，在本机完成[登录与授权](../../README.md#登录与授权)。两端登录同一账号后，在「我的设备」中选择在线目标，发起连接并在两端核对指纹。屏幕、反向输入和 Rift 请求由 Rust 核心通过 Route 传输，优先直连，必要时使用中继。

- **作为主控端**，可查看对端画面，在对方允许后使用触摸、键盘和文本输入。目标桌面已安装 Rift 且允许打开终端时，可点「Rift」。
- **作为共享端**，对方只能查看。Remote 不会在 iOS 注入系统按键或触摸，不转发相机或麦克风。请先隐藏通知及敏感内容，系统可能遮蔽受保护画面。

点地址栏右侧的扫码图标时主应用才申请相机权限。拒绝后可用「从图片识别」或粘贴完整链接。系统照片选择器只提供用户选择的图片，二维码由本机 Vision 识别。请核对目标和指纹后再继续。广播扩展不使用相机。

## 在 iPhone 上共享

**使用 iOS 27 SDK 和 Swift 6.4 或更新版本构建时**，iOS 27 及以上使用系统 [ScreenCaptureKit 共享选择器](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-on-ios)。收到其他设备的观看请求后，接受请求并核对双方指纹，再通过系统选择器批准共享。系统的屏幕采集后台模式允许切换应用时继续提供画面。使用较旧 SDK 构建的包只包含下方的 ReplayKit 路径。

**iOS 17 至 26**使用 [ReplayKit 广播扩展](https://developer.apple.com/documentation/replaykit/rpbroadcastsamplehandler)。另一台设备选择这部 iPhone 并点「观看屏幕」。收到请求后点「开始屏幕直播」，在系统弹窗选择 Remote 并开始直播。留在 Remote 中，核对双方指纹后点「指纹一致，开始共享」。系统直播在配对前启动，扩展在双方确认前丢弃所有画面。仅从控制中心单独启动扩展无法建立 Remote 会话。

在 Remote 点「停止共享」或从系统停止直播即可结束。拒绝授权、连接失效或应用退出也会停止。若设备时间错误、授权过期或后台进程被系统终止，请重新登录并发起一次新共享。

## 构建和签名

以下命令在 Remote 仓库根目录运行。依赖准备见[构建说明](../../docs/build.md)。使用完整 Xcode、Rust stable 和 CMake。

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
./apps/ios/build.sh device
./apps/ios/build.sh simulator
```

Intel Mac 模拟器改用 `x86_64-apple-ios`。模拟器构建使用本地签名，真机包保持未签名。脚本生成 Rust 静态库，检查主程序、扩展和本地页面资源。真机构建默认在 `dist/` 生成待签名 IPA 和 ZIP，应用本体在 `target/ios-iphoneos/Build/Products/Release-iphoneos/Remote.app`。使用模拟器可验证界面和主控流程，系统直播及跨应用后台共享需要真机验收。

真机安装请先在 [Remote.xcconfig](Remote.xcconfig) 将 `REMOTE_BUNDLE_ID` 设为自己的唯一标识，例如 `com.example.remote`。用 Xcode 打开 [Remote.xcodeproj](Remote.xcodeproj)，在 Remote 和 Broadcast 两个目标选择相同签名团队，两者共用 `group.com.example.remote` 形式的 App Group。保留扩展的 `.broadcast` 后缀。两个目标的配置文件与描述文件都需要包含该 [App Groups 权限](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.application-groups)。选择 Remote scheme、目标真机，执行 Run。

## 隔离和回归

WKWebView 只加载本地页面。主应用与广播扩展在 App Group 的受保护目录中共享设备配对和目录版本，该目录不参与设备备份。iOS 17 至 26 通过 App Group 内的 Unix 域套接字交付已核验的服务器信息、短期访问授权和一次性的观看请求标识。扩展通过原永久 ID 查询目录，禁止使用过期版本。刷新令牌和密码不交给扩展，账号令牌与画面不写入共享文件，不向页面暴露令牌。扩展进程独立持有 Route 会话。主程序断开套接字时，扩展停止采集和传输。

运行 `./apps/ios/check.sh` 可在 macOS 上检查项目引用、配置、套接字传输与断开、模拟画面旋转缩放和 JPEG 编码。安装有 Catalyst 头文件时还会对两个目标执行 Swift 类型检查。这些检查不能代替 iPhoneOS 链接或真机测试。

模拟器构建完成后可执行 `./apps/ios/Tests/check-launch.sh`。脚本创建独立的 iPhone 模拟器，验证应用返回的首个状态、图标、扫码入口、登录按钮及实际截图，完成后删除这台测试设备。针对 iOS 18.4 和 18.5 模拟器的 [WebKit 动态库加载问题](https://developer.apple.com/forums/thread/785964)，只在该次模拟器启动时补充运行时自带的 Swift 库路径。真机应用的最低版本仍是 iOS 17。

若已构建同一版本的 macOS 客户端，可运行 `REMOTE_MAC_LIB="$PWD/target/release/libremote_core.a" ./apps/ios/check.sh` 额外验证 Swift 调用实际 Rust 接口、离线启动和拒绝无效授权的行为。

建议真机分别验证以下操作。

1. 两端登录，按需允许本地网络访问。在确认前取消请求、拒绝观看或等待请求过期，确认没有画面传输。
2. 双方同意后切换前后台并旋转设备，确认画面方向正确。结束系统直播后，另一端应断开。再次连接须重新授权。
3. 用其他设备分别尝试向 iOS 注入操作和打开 Rift。iOS 端应始终只允许查看。
4. 从 iOS 控制允许输入的桌面，验证触控、键盘、中文文本和 Rift。中断直连后核对路径显示及权限，退出登录后验证连接失效。

预发布工作流在新启动的 iPhone 模拟器上运行 `--check-ui`。应用收到真实的离线状态后，检查本地标识图片、iOS 平台名、Route 输入框和登录按钮。构建机还会检查模拟器合成画面里是否能看到连接按钮。该检查只在模拟器或 Catalyst 测试构建中启用，不会在设备包里写入标记文件。
