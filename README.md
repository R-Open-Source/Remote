# <img src="ui/icon.png" width="40" height="40" alt="" align="center"> Remote

在自己的 Reign 上登录同一账号，从「我的设备」选择一台在线设备即可发起连接。双方核对指纹后，共享端决定是否允许控制和打开 Rift。每次会话都需要双方确认。

[预发布版与下载](https://github.com/R-Open-Source/Remote/releases) · [iOS 模拟器截图](docs/screenshots/phone.png) · [Android 模拟器截图](docs/screenshots/android.png) · [服务端安装](server/PACKAGING.md) · [连接协议](link/README.md) · [Rift 终端](rift/README.md) · [联调测试](tests/README.md)

![我的设备，桌面布局示例](docs/screenshots/devices-desktop.png)

[Windows 窄窗口](docs/screenshots/devices-windows.png) · [手机列表](docs/screenshots/devices-phone.png) · [Android 模拟器实测](docs/screenshots/devices-android.png) · [桌面登录页](docs/screenshots/desktop.png)

桌面和手机布局使用示例设备。连接前看到的湖景是内置插画，双方同意后才会传送屏幕画面。

## 0.4.0-pre.1 预发布版

**请先在 Reign 服务中心更新 Remote Server，再更新两端客户端并重新登录。** 本版改为设备列表连接，无需共享码或临时协助链接。旧服务缺少设备列表，客户端会提示升级。登录时仍可[搜索局域网](#搜索局域网)。UDP 打洞无需另配 STUN。

手机可扫码或从图片识别，四端都能粘贴完整的 Reign 连接链接。也可单独核对 Route 地址和指纹，或使用在线目录管理的永久 ID。账号登录和权限确认都在 Remote 内完成，无需在用户设备上运行 Portal。v3 服务包使用 Reign 分配的 PostgreSQL 数据库。[图标资源包](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-icons.zip)可独立下载。

**仍在用 Reign 0.4 的管理员请先阅读[离线升级步骤](server/PACKAGING.md#从旧版升级)。** 旧卷需要单独导出和导入。Remote 0.1.1 请先在旧宿主上升级到 0.2.0-pre.2。

| 设备 | 作为主控端 | 作为被控端 | 客户端 |
| --- | --- | --- | --- |
| macOS 13+，Apple Silicon | 键鼠、文本、操作目标桌面的 Rift | 主屏、键鼠、文本、打开 Rift | [安装包 PKG](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.pkg) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-macos-aarch64.zip) · [构建](apps/macos/README.md) |
| Windows x64 | 键鼠、文本、操作目标桌面的 Rift | 主屏、键鼠、文本、打开 Rift | [安装向导 EXE](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-windows-x86_64-Setup.exe) · [便携 ZIP](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-windows-x86_64.zip) · [构建](apps/windows/README.md) |
| Android 11+，ARM64 | 触控、软键盘、操作目标桌面的 Rift | 系统录屏、单指手势、系统导航及部分文本框输入 | [调试签名 APK](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-android-aarch64.apk) · [构建](apps/android/README.md) |
| iPhone / iPad，iOS 17+ | 触控、软键盘、操作目标桌面的 Rift | 经系统授权共享画面，只允许观看 | [待签名 IPA](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-ios-aarch64-unsigned.ipa) · [签名与构建](apps/ios/README.md) |

Windows 安装向导在选择目录后显示完整安装路径。新安装默认放在 `%LOCALAPPDATA%\Programs\ROpenSource\Remote`，优先复用 Rime 或 Rift 已有的 `ROpenSource` 目录。macOS 新安装位于 `/Applications/ROpenSource/Remote.app`。两个系统都会先检查旧版 Remote 并原地更新。Windows 安装向导未做 Authenticode 签名，macOS 应用为本地签名，PKG 未签名、未经公证。

iOS 作为被控端时，Remote 只共享画面，不向其他应用发送触摸或按键。IPA 含主应用与广播扩展，两者都需要开发者签名和同一个 App Group，不能直接安装。iOS 17–26 使用 ReplayKit 广播扩展。源码另有 iOS 27 的 ScreenCaptureKit 分支，需使用 iOS 27 SDK 和 Swift 6.4 或更新版本重新构建。详见 [Apple 的屏幕共享说明](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-on-ios) 和 [ReplayKit 广播扩展](https://developer.apple.com/documentation/replaykit/rpbroadcastsamplehandler)。

## 在 Reign 后台安装或更新

1. 部署 [Reign v0.5.5-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.5-pre.1)，配置 PostgreSQL 17 或 18。新实例可以使用[配套部署](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/deployment.md#首次部署)，再按[首次启动](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/deployment.md#首次启动)完成管理员设置。本版服务包最低要求 Reign 0.5.1-pre.2。Remote 使用 0.5.5-pre.1 的 `reign-client` 和 `reign-service`，遵循[统一接入规范 v3](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/integration.md)。Remote 不依赖 S3，其他服务对 S3 的要求按各自清单执行。
2. Reign 0.5.5-pre.1 在服务中心支持 [GitHub 自动发现](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/services.md#github-自动发现)，可直接选择 Remote。使用旧宿主或离线导入时，核对 [发布者公钥](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/publisher.pub)，确认与下方值相同，再将该公钥加入 Reign 的 `publishers`，保留已有发布者。重启 Reign 后，在「服务中心」导入对应 Reign 进程所在系统的签名包。Docker 容器使用 Linux 包。选择 [Linux AMD64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-linux-amd64.reign)、[Linux ARM64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-linux-arm64.reign) 或 [原生 macOS ARM64](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/remote-server-0.4.0-pre.1-macos-arm64.reign)。
3. 核对 Remote、版本、发布者和权限。`udp.observe` 仅在需要打洞时读取这次 QUIC 请求的来源 IP 和 UDP 端口。确认后批准安装或更新。状态变为「运行中」后，桌面和移动 OAuth 客户端会自动注册。无需为 Remote 再开业务端口。后续更新需沿用同一个发布密钥。服务器只需公钥。

升级、重启或恢复会结束当前共享，请在空闲时操作。本次会迁移设备数据表，请先备份。从 0.3.0-pre.1、pre.2 或 pre.3 原地更新会保留个人空间和配置。新增的 `devices.attach` 操作会使 Reign 撤销旧授权，请在两端重新登录。旧卷迁移和恢复也会使旧授权失效。配置、日志、审计、备份和恢复见[服务管理](server/README.md)。

Remote 0.4.0-pre.1 的 Reign 发布者公钥为 `LbJTVI0KrXA-8andsTTRv1SEl88T_n5j09bBAjDYIGk`。如有之前保存的公钥，请与其核对。

## 登录与授权

日常远控时，两台设备连接同一台 Reign，登录同一账号，在[我的设备](#连接与操作)中选中目标。「设备配对」用于导入管理员为本机签发的 Reign 入口配置，仅在使用设备专属链接或永久 ID 时需要。

### 搜索局域网

地址栏默认留空。点「搜索局域网」，在[搜索结果](docs/screenshots/lan-android.png)中选一台服务器，核对地址后点「继续」。首次连接时向管理员单独获取并核对完整指纹。已保存的地址和永久 ID 可从输入框右侧的[下拉菜单](docs/screenshots/saved-android.png)选择。

- 搜索由你主动发起，仅检查本机所在的私有 IPv4 Wi-Fi 或有线网段，使用 Reign 默认的 8788/TCP。桌面端也会检查本机。最多检查两个网络，每个网络最多覆盖当前地址所在的 /24，实际子网更小时只检查该子网。
- 搜索只读取候选证书，不登录、不保存服务器或发送账号信息。选中地址也不会自动信任服务器。关闭弹窗即可停止。
- 首次使用时若系统提示，请允许本地网络访问。跨网段、IPv6、自定义端口或禁止设备互访的访客网络可能搜索不到。可手动填写可达地址，或使用管理员提供的连接链接。

### 扫码或粘贴链接

管理员在 Reign 后台的「连接客户端」保存手机或电脑实际能访问的公网或内网 Route 地址，选择网络后生成连接码。也可以使用下方的手动方式连接。

| 连接码 | 何时使用 | 在 Remote 中核对 |
| --- | --- | --- |
| 通用码 | 管理员可直接分享同一服务器地址 | Route 地址和根证书 SHA-256 指纹 |
| 设备专属码 | 在「设备配对」中复制本机公钥，管理员核对后单独签发。只有对应设备可解出目标地址 | 永久入口 ID 和配对指纹 |

1. 在 Android 或 iOS 点地址框右侧的扫码图标，对准二维码或点「从图片识别」。相机权限可选。四端都可以在登录页粘贴完整的 `route://…#…` 链接，保留 `#` 后的全部内容，再选择「继续」。
2. 确认链接来自可信管理页或已核实的管理员，[检查目标与指纹](docs/screenshots/connection-review.png)，选择「信任并继续」。来源不明时请取消，另行向管理员核实。Remote 在本机解析链接，确认前不连接目标服务器。无效链接会被拒绝。
3. 核对应用名称与权限，再登录并授权。连接码只用来配置服务器。发起远控需要同一账号，双方都要确认同一组会话指纹。

也可以在部署终端签发，替换示例地址和设备公钥。`--format link` 输出完整链接，`--format png` 输出二维码图片。请只交给预期的接收者。

```sh
docker compose exec -T reign /reign route-info --address 192.168.1.50:8788 --format link
docker compose exec -T reign /reign route-invite --offline --device-public "$DEVICE_PUBLIC" \
  --address route://192.168.1.50:8788 --days 30 --format png > phone.png
```

设备专属码是离线签发的，过期、目标地址或叶证书变更时需重新签发。需要自动跟随地址变更时，请使用下方的在线目录配对。已绑定在线目录的设备不能用离线码覆盖已有记录。

### 手动输入地址和指纹

1. 管理员在可信终端执行下方命令，将示例 IP 和端口替换为客户端实际可到达的 Route 入口。通过独立可信渠道把输出的地址和完整 SHA-256 指纹交给用户。首次核对指纹需要 TCP 可达。

   ```sh
   docker compose exec -T reign /reign route-info --address 192.168.1.50:8788
   ```

2. 在 Remote 输入 `route://192.168.1.50:8788` 并选择「继续」。首次连接会显示服务器根证书指纹。输入管理员提供的 64 位指纹，核对成功后才会出现账号和密码输入框。已保存的服务器证书不匹配时登录会停止。手机上的 `localhost` 指手机本身。
3. 核对应用名称和权限，在两端分别输入同一账号并选择「登录并授权」。Remote 经 Route 使用一次性票据和 PKCE 获取授权。账号密码只交给指定 Reign。权限包括 `profile`、`offline_access` 和 `remote:connect`，分别用于核对账号、会话续期、列出设备与建立连接。登录后仍需逐次核对两台设备的会话指纹。

### 使用永久 ID 和在线目录

1. 在 Remote 选择「设备配对」，将本机公钥交给管理员。每台设备单独配对。管理员核对公钥后，在已开启[在线可信目录](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/deployment.md#在线可信目录)的宿主执行下面的命令。离线签发时追加 `--offline --address route://192.168.1.50:8788`，替换为实际地址。

   ```sh
   docker compose exec -T reign /reign route-invite --device-public "$DEVICE_PUBLIC" --days 30 > device.route-pairing.json
   ```

2. 粘贴配置文件全文，另行核对管理员提供的 `Pairing SHA-256` 配对指纹。直连时的根证书指纹不能用于配对。验证通过后仍需登录账号。之后可以使用已绑定的 `route://id/…`。
3. 在线目录会在新连接时更新加密入口。目录不可用、设备登记被撤销、版本回退、同版本内容冲突或无法保存版本时，连接会停止。离线配置到期或地址变更时需要重新签发并导入。同一设备密钥只绑定一个入口。换信任根或换 ID 前请先核实管理员信息，再从地址框的下拉菜单选择「清除本机配对」并重新申请配置。

Remote 将已验证的服务器信息、配对密钥和目录版本保存在本机应用私有目录。退出账号会请求撤销本次授权，保留本机配对。清除配对会删除本机的设备密钥，服务端登记仍需管理员另行撤销。设备丢失时应同时撤销目录登记和账号授权。详见 [Reign 原生登录说明](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/native-login.md)。

密码与账号令牌不会写入本机配对记录。应用重启后需要重新登录。在同一进程内可以连续发起多次远控，切换到 Relay 或打开 Rift 都不会重复发起登录。若退出时网络不可用，Remote 会提示远端撤销未确认，请在 Reign 检查授权。

[Android 登录页](docs/screenshots/android.png) · [局域网搜索](docs/screenshots/lan-android.png) · [反向 QUIC 只读共享示例](docs/screenshots/sharing-android.png)

## 连接与操作

1. 两端打开 Remote，连接同一台 Reign 并登录同一账号。桌面端在左侧选择设备，手机端点设备名查看详情。列表会更新在线、连接中和离线状态。下方账号栏保留头像、账号名和退出入口，服务器地址只在配置与登录时核对。
2. 选一台在线设备，点「连接设备」。只想看画面时先打开「仅观看」，再点[「观看屏幕」](docs/screenshots/watch-android.png)。iPhone 或 iPad 共享时始终只允许观看。目标设备需要保持 Remote 在线，收到请求后可以直接拒绝。
3. 核对两端显示的三组指纹。指纹不相同就取消。被控端默认只允许观看。授权控制前，先隐藏隐私信息并确认对端可信。允许键鼠控制意味着对端能操作当前登录用户有权使用的程序和文件。
4. Mac 共享需要屏幕录制权限，控制还需辅助功能。Android 每次共享都要系统录屏授权，控制还需手动启用 Remote 辅助功能。Windows 进程按当前用户权限运行，不能操作安全桌面和更高权限的窗口。
5. 会话中会显示实际路径。主控端用鼠标或单指点击、拖动，可展开软键盘发送中文文本和常用按键。操作 Android 时还可使用返回、主页和最近任务。任一方结束会话都会停止传输，已在主机打开的程序继续运行。

**设备名称与隐私**　选择标有「本机」的设备，点名称旁的铅笔即可改名。初始名称取自系统，重登后沿用同一安装的名称。Reign 为每个个人空间保留最多 32 台设备的记录，优先保留在线设备。退出登录后设备会离线。其他账号看不到这份列表。没有设备时请检查账号、服务版本和目标设备网络，再点列表右上角刷新。

**打开 Rift**　仅当被控电脑检测到 Rift，且本次允许操作和打开 Rift 时，主控端才会显示入口。点击后在对方机器上打开内置本机终端，通过当前画面操作。Mac 上已运行的 Rift 需要启用「终端设置 → 本机终端控制 → 读写」才能直接新建标签。Windows 和 Mac 冷启动会先检查默认本机连接是否可用。没有回执时请在画面中确认。该选项控制 Remote 的快捷入口，无法限制已获完整桌面控制的人通过界面自行打开应用。

## 本机 Rift 快捷登录

在同一台 Windows 或 Mac 上，已登录的 Remote 可以为 [Rift Online](https://github.com/R-Open-Source/Rift/releases/tag/v0.5.3-pre.1) 确认登录。默认关闭。需要 [Reign 0.5.5-pre.1 的快捷登录功能](https://github.com/R-Open-Source/Reign/blob/v0.5.5-pre.1/docs/quick-login.md)。请先在服务中心确认两项服务已运行，并让两个应用分别验证同一台服务器。Remote 只提供根指纹供匹配，不向其他应用提供服务器地址。

1. 登录 Remote 时勾选「允许本机 Rift 请求快捷登录」。已登录时，点设备列表下方的账号，勾选「允许本机 Rift 请求登录」。如果该授权尚未允许审批，用当前 Reign 密码确认。也可以在 Reign「我的账号」为这条授权开启审批。
2. 在同一系统用户下打开 Rift 的「账号与同步」，选中 Remote 提供的账号，核对服务器后点「发送登录请求」。若提示尚未信任此服务器，请先在 Rift 单独核验入口。
3. 在 Remote 核对账号、目标、全部权限和[两端显示的六位数字](docs/screenshots/rift-login.png)。无需输入数字。非本人发起或信息不符时请选择「拒绝」。仅登录不会开启连接库同步。同步需要另行勾选并配对设备。

Remote 在远控期间暂停审批，回到设备列表后恢复。停留在设备列表时锁屏会停止发布，解锁后可点击账号重新开启。关闭开关会移除本机提示并请求 Reign 撤销本次审批权限。已授予 Rift 的独立会话需在 Rift 或 Reign 中撤销。[接入细节](BRIDGE.md#本机快捷登录)

旧版 Reign 或管理员禁用审批时不会出现开关，可继续在各应用内登录。设备列表、屏幕共享和远控中的 Rift 终端入口不依赖快捷登录。

## 连接如何选择

- Reign 负责账号授权和个人空间。原生登录、刷新、撤销、配对、画面、输入和中继均使用 **Route/1**。受管服务只接收 Reign 核验过的调用上下文。
- 双方先核对临时证书指纹。候选地址与探测凭据经 Reign 转交，使用端到端双向 TLS 加密。
- **优先 P2P**。两端同时尝试正向和反向 QUIC，通过局域网、VPN 或可路由的 IPv4、IPv6 地址连接。未连通时从相同 UDP 端口双向探测，成功后保留映射运行 Route QUIC。UDP 不可用时再试 TCP + TLS 直连。
- **无需单独配置 STUN**。在 Reign 服务中心保持 Remote 的 `stun_server` 为空。双方确认后，如直接拨号失败，客户端从打洞用的 UDP 端口连接已验证的 Reign 网关，向 Remote Server 查询本机映射。网关需能收到客户端的 UDP 流量，默认入口为 8788/UDP。此前填写的 STUN 地址会继续优先使用，清空即可切回内置方式。若代理改写来源、NAT 按目标改写端口或网络限制 UDP，可能无法打洞。
- 直连不可达或会话中途失去直连时，若管理员允许，双方在原 Reign 会话中协商切至 Relay。中继只转发内层双向 TLS 密文。证书、协议或授权错误会结束会话。切换期间丢弃旧输入，保留同一移动端采集许可，恢复时发送当前画面。
- 直连建立后仍保留 Reign 授权和心跳。撤销、失去信令或超时会停止共享。每次会话最长一小时，活动连接使用原授权续期。iOS 的 ReplayKit 广播扩展只获得短期令牌，剩余有效时间可能短于 15 分钟。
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

[完整联调](tests/README.md)会在临时目录安装签名包，以两个独立客户端和合成画面验证双向 P2P、双 NAT 下的 UDP 打洞和丢包、Relay、切换、只读权限、账号隔离与撤销。它不采集真实桌面。Windows 和 iOS 的原生构建入口见上表。将下载的附件与 [SHA256SUMS](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/SHA256SUMS) 放在同一目录，下载全部附件后可用 `shasum -a 256 -c SHA256SUMS` 检查。只下载单个附件时，用 `shasum -a 256 文件名` 与清单对应行比较。

## 许可

Copyright © 2026 AyasukaRan。Remote 源码采用 [GNU AGPL v3](LICENSE)（`AGPL-3.0-only`），附 [Route 链接例外](ROUTE-EXCEPTION)。[Route SDK](https://github.com/R-Open-Source/Route-SDK/releases/tag/v1.0.0-pre.3) v1.0.0-pre.3 的预编译运行库适用其单独的[二进制许可](https://github.com/R-Open-Source/Route-SDK/blob/v1.0.0-pre.3/BINARY-LICENSE)。各第三方组件保留原有许可。
