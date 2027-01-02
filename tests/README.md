# 用临时 Reign 验证 Remote

需要 [Reign 0.5.5-pre.1 源码](https://github.com/R-Open-Source/Reign/tree/v0.5.5-pre.1)、Python 3.11 以上、PostgreSQL 17 或 18 的服务端和客户端工具，以及 Rust 工具链。将 `initdb`、`pg_ctl`、`psql`、`pg_dump` 和 `pg_restore` 放在 PATH 中，以非 root 用户运行。测试使用 Reign 的 `tests/e2e.py` 和 `tests/services.py`。在 Remote 根目录执行，使用 Cargo 默认输出目录。可用 `REMOTE_TEST_REIGN` 显式指定受信任的本地 Reign 源码目录，或用 `REMOTE_TEST_SERVER` 指定该架构下自己构建的服务程序。Linux 构建任务用后者直接验证即将交给签名机的静态程序。

```sh
cargo build --locked --manifest-path ../Reign/Cargo.toml -p reign -p reign-package -p reign-portal --bins
cargo build --locked --manifest-path ../Reign/Cargo.toml -p reign-client --example route-check
cargo build --locked -p remote-server
cargo build --locked -p remote-core --lib
cargo build --locked -p remote-core --example probe --example quick_receiver
python3 -B tests/postgres.py
python3 -B tests/lan.py
python3 -B tests/devices.py
python3 -B tests/quick.py
python3 -B tests/directory_move.py
python3 -B tests/links.py
python3 -B tests/reign.py --with-bridge
python3 -B tests/reign.py --with-bridge --portal --managed --nat
```

只测签名安装、账号授权和服务准入时，可省去两条 `remote-core` 的编译命令并运行 `python3 -B tests/reign.py --service-only`。添加 `--with-bridge` 需要调试版原生动态库。

测试使用 Reign 的 `pg.Lab` 在临时目录内创建隔离的 PostgreSQL 集群、发布测试密钥、服务包和本地测试账号。无需 S3。它使用随机回环端口，屏蔽已有的 `REIGN_*` 部署配置，在结束时关闭自己的进程并清理临时目录。Reign 在每次安装前输出「服务包校验失败」是预期结果，脚本先验证被改动的包会遭到拒绝，再安装有效签名包。

- 安装后检查受管服务的双向 TLS 注册及健康状态，分别完成桌面端和移动端的 OAuth PKCE 授权，验证同一账号共享个人空间，另一账号不能指定该空间。缺少权限、降低中继保护级别、错误的信令格式和无效目标均须失败。
- `tests/devices.py` 使用独立原生进程验证同一账号设备列表、在线状态、改名、另一账号隔离、拒绝、重试、双方确认、仅观看、iOS 广播扩展交接、退出离线和重登去重。加 `--package-dir dist` 可直接测发布包。使用 `--legacy --package-dir /path/to/pre3` 可验证新客户端识别旧服务后不回退到共享码。
- `cargo test --locked -p remote-core --lib quick::` 检查完整授权范围、待确认请求身份、核对数字前导零和审批界面可见字段。
- `tests/quick.py` 在独立的用户目录和 Reign 中运行 Remote。临时注册只用于登录的 `rift-desktop`，由 `quick_receiver` 通过官方 SDK 请求独立授权。测试默认关闭、密码确认、拒绝错误密码、无地址的本机文件、取消、拒绝、批准、远控期间撤下提示、禁用和退出。`REMOTE_QUICK_RENEW=1` 可另测 60 秒续期，`REMOTE_QUICK_ROTATE=1` 会等待访问令牌轮换后再次申请登录。可用 `--package-dir dist` 验证发布包。
- `tests/links.py` 用 Reign 现场签发通用链接与设备专属链接。核对确认前取消、无效片段、替换证书、错误设备、版本回退、重启恢复和在线目录防降级。在 macOS 上还会调用 iOS 的 Vision 识别代码，分别读取两种原始 PNG。
- `--with-bridge` 使用原生 C 接口验证错误指纹、拒绝授权、过期请求标识、账号隔离、连续共享、原生撤销和离线与在线设备配对。独立进程重读永久 ID 和版本记录，测试 iOS 上传扩展只经私有通道收到短期授权。目录更新和撤销均通过 Reign 管理命令完成。
- `--portal` 为管理后台和兼容性用例创建独立的临时管理入口。Remote 本身始终直连 Route，另一次测试完全不启动 Portal。
- `tests/postgres.py` 验证并发请求不存在的设备、按账号分区、计数过期、结构摘要、257 行跨批导入和最后一批失败时整个事务回滚。该测试在常规 cargo test 中标记为 ignored，脚本为其提供新建的临时库。
- `tests/directory_move.py` 在客户端保持登录期间停止旧 Route 监听，启动同一服务的新端口，验证原端口确实已关闭。随后仅凭永久 ID 刷新设备列表，核对版本递增、重启后重新登录以及配对记录中没有解密后的目标地址。可指定 `--package-dir dist` 验证签名包。
- `python3 -B tests/renew.py` 在两个独立进程运行实时续期测试，约需 16 分钟。每 15 秒检查一次合成帧，跨过 900 秒的原令牌寿命，检查两个授权各轮换一次、连接继续可用、退出后授权归零。可用 `REMOTE_TEST_LIB` 指定已构建的原生库。
- 完整测试在同一主机运行两个 Rust 客户端，使用合成画面和输入。首轮要求实际建立 Route 点对点通道，主机需要至少一个可用的非回环网络接口。第二轮模拟直连不可用，要求建立经过 Reign 的加密 Relay。第三轮在直连期间模拟丢失数据通道，验证同一会话退到中继、静止画面恢复并接受新输入。第四轮使用桌面端和移动端的授权，核对只读中继不会传递控制输入，并保持在线超过初始的 12 秒授权租约。
- 每轮连接成功后，脚本撤销查看端授权。两端应在短租约内结束连接，原令牌无法再用，主机自身的授权仍然有效。

- 新版的常规测试还会限制可用路径，分别验证仅被控端能拨出、仅 TCP 可用以及对端使用旧版协商时的连接。
- `--nat` 需要非回环 IPv4 接口和 macOS 的 `ifconfig` 或 Linux 的 `ip`。在 `stun_server` 为空时，使用真实的 Reign 网关和 Remote Server 观察打洞套接字的来源。每对设备只允许两次成功查询，检查业务日志和审计中没有映射 IP。随后配置本地 STUN 验证可选的覆盖路径。本机模拟两个会改写端口的 NAT，只有两边都向对方发包后才允许回包。测试分别验证正常打洞、单向丢掉前四包后继续打洞，以及禁止这些 UDP 探测且普通直连不可用时回退到中继。对每轮成功打洞，检查画面数据确实经过映射端口并能在断线后切到中继。测试不访问公网 STUN，不更改系统路由或防火墙。
- `--managed` 通过临时管理员页面测试配置范围、错误配置回退、关闭中继、按账号计数、服务重启、备份恢复、撤销授权、日志与审计关联，并检查敏感值没有写入日志。故意提交错误配置时会看到服务就绪失败的提示。旧版 SQLite 恢复点历史不随离线迁移导入。

这些测试覆盖传输和授权。屏幕采集、输入权限、跨网络可达性和 Rift 窗口行为需要各平台另行验证。

## 验证发行包

要验证已经下载到本机的签名包，可运行 `python3 -B tests/reign.py --package-dir dist --with-bridge`。该模式直接从指定目录加载发布者公钥和与测试机架构匹配的受管服务包，在临时 Reign 中实际运行。仅对自己构建并信任的包使用。默认模式仍使用临时密钥自行打包。

### 验证局域网发现

`tests/lan.py` 使用隔离的回环监听器，验证直接发现与额外延迟 600 毫秒的握手。验证搜索没有产生账号授权，错误指纹被拒绝，独立核对后可以登录并撤销。使用 `--package-dir dist` 可直接验证已签名的包。界面用 `node ui/tests/flow.cjs` 检查空输入、重试、取消、迟到的结果、地址选取、已保存的连接和扫码。

### 验证 v3 原地更新

分别放置 0.3.0-pre.1、pre.2 或 pre.3 和当前版本的签名包，每个目录都要包含此前核验的 `publisher.pub`。在同一个临时 Reign 中先安装旧包并修改并发设置，再更新服务。检查安装权限提示、新增设备列表操作后的撤权与重新登录、个人空间与配置保留，并在未填 STUN 地址的情况下验证打洞和中继。

```sh
python3 -B tests/reign.py --portal --nat --update-from target/previous --package-dir dist
```

### 验证离线升级

需要独立的 [Reign 0.4.0-pre.1](https://github.com/R-Open-Source/Reign/tree/v0.4.0-pre.1) 宿主。下例将旧源码解到空的临时目录。若使用 `ROUTE_SDK_DIR`，旧宿主需单独使用 Route SDK 1.0.0-pre.2，Remote 与新版宿主使用 1.0.0-pre.3。

```sh
export REMOTE_TEST_LEGACY="$PWD/target/lab/Reign-04"
mkdir -p "$REMOTE_TEST_LEGACY"
git -C ../Reign archive v0.4.0-pre.1 | tar -x -C "$REMOTE_TEST_LEGACY"
env -u ROUTE_SDK_DIR cargo build --locked --manifest-path "$REMOTE_TEST_LEGACY/Cargo.toml" -p reign -p reign-package --bins
python3 -B tests/reign.py --portal --with-bridge --nat --managed \
  --upgrade-from /path/to/0.2.0-pre.2 --package-dir dist
```

两个发行目录都需要同一可信发布者的 `publisher.pub` 及对应平台的包。追加 `--from-v1 /path/to/remote-server-0.1.1-linux-amd64.reign` 可以从 v1 开始，按实际架构替换文件名。脚本在旧宿主上升级到 v2，配置策略并产生一条真实失败记录。停机后用新版迁移脚本导出原卷，执行 `import-legacy` 到新库，确认旧包被拒、原授权失效、个人空间和计数保留、旧行全部消费，再复测新服务。请勿指向真实部署目录。

签名前可用 `--previous-sample /path/to/remote-server-0.2.0-pre.2-linux-amd64.reign` 替代发行目录参数。脚本核对样本 SHA-256 后用同一临时测试密钥封装。GitHub Actions 的 `linux-published` 会从 GitHub 取得公开签名包重复验证。

## 0.4.0-pre.1 预发布验收

[产品代码](https://github.com/R-Open-Source/Remote/commit/802a4c988843c75b7e053255e56d951b27a29a51)使用 Reign 0.5.5-pre.1 的 `reign-client` 和 `reign-service`。受管服务和账号测试只连接临时实例。

- 本地工作区常规测试 48 项，另执行三个需要环境的测试，覆盖实际 Rift CLI 与隔离套接字、PostgreSQL 和局域网发现。签名服务包分别从 0.3.0-pre.1、pre.2 和 pre.3 原地更新，核对旧授权失效、个人空间与配置保留、重新登录和备份恢复。另在 Reign 0.4 上从 0.1.1 升级到 0.2.0-pre.2，离线迁移后安装本版。用受限网络模拟验证 UDP 打洞、丢包恢复和中继切换。两个独立进程使用发布模式核心和 Reign 0.5.5-pre.1 保持 P2P QUIC 连接，跨过 900 秒令牌有效期。两端各续期一次，继续收帧，退出后授权归零。
- 专门验证了设备列表备份。两台设备登录后给手机改名，退出并备份。再次改名后恢复备份，桌面重新登录时只看到同一个离线设备标识和原名称，没有重复设备、在线连接或旧授权。
- Chromium 与 WebKit 各测 5 种窗口，包括 791 × 324、1186 × 485，以及 320 × 568。核对仅显示账号名、没有服务器地址和共享码入口、长列表滚动、移动端返回、离线与忙碌状态、拒绝登录和指纹确认。
- Android 15 ARM64 模拟器从 0.3.0-pre.3 的版本号 7 覆盖安装到 8。登录隔离的 Reign，通过实际 APK 验证[设备列表与改名](../docs/screenshots/devices-android.png)、[仅观看](../docs/screenshots/watch-android.png)、双端指纹一致、拒绝连接、系统录屏和退出后离线。对端调用发布模式的 Rust 核心。反向连接时，Android 通过系统录屏许可[共享模拟器画面](../docs/screenshots/sharing-android.png)，Mac 测试端经反向 P2P QUIC 收到真实的 JPEG 帧。断开后系统 MediaProjection 状态为空。没有采集真实 Mac 桌面。
- [iOS 主应用和广播扩展](https://github.com/R-Open-Source/Remote/actions/runs/53351561105/job/165227060280)均生成 ARM64 可执行文件。IPA 与设备 ZIP 中的应用内容一致，未签名。在全新 iPhone 16 Pro 模拟器（iOS 18.5）验证原生桥接，检查[登录页截图](../docs/screenshots/phone.png)中的「继续」按钮确实可见。本机通过 App Group 套接字测试和 Swift 接口检查。iOS 的真实设备广播仍需签名后验证，作为共享端只支持观看。
- [macOS ARM64](https://github.com/R-Open-Source/Remote/actions/runs/53351578836/job/165227114347) 在隔离的 GitHub 运行器上安装、重装 PKG，并从 0.3.0-pre.2 升级。每次都通过签名检查和启动测试，旧版安装位置得到保留。
- [Windows x64](https://github.com/R-Open-Source/Remote/actions/runs/53351566705/job/165227078023) 完成程序解压启动、安装向导、重装、原地升级、复用 Rime / Rift 目录、卸载保护和快捷登录相关测试。另在 [Linux amd64](https://github.com/R-Open-Source/Remote/actions/runs/53351572178/job/165227095149) 和 [Linux arm64](https://github.com/R-Open-Source/Remote/actions/runs/53351572178/job/165227094907) 运行同账号连接和 v2 迁移到清单 v3 的用例。两个签名服务包内的二进制程序均与对应运行器上的测试程序逐字节一致。
- 在本机临时 Reign 0.5.5-pre.1 同时安装正式签名的 Remote 服务和以测试密钥打包的 [Rift 0e13018](https://github.com/R-Open-Source/Rift/tree/0e1301800011de050ef92d389a69e267804d5cfb/server/reign) 服务。Remote 用发布模式的原生核心，Rift 用同一提交的账号核心和独立的内存凭据库。两边只通过各自的 Route 连接与同一 Reign 通信。本机发现文件不含地址或令牌。取消和拒绝均没有保存 Rift 授权。仅登录时两项权限，显式申请同步时完整显示五项权限。批准后 Rift 拿到自己的授权，未自动配对设备。退出 Rift 后 Remote 仍然可用。
- 使用 Rift 接收端验证本机提示按分钟续期。跨过原访问令牌的有效期后，再次请求、批准并登录成功。远控期间提示撤回，结束连接后恢复。关闭快捷登录或退出后，文件已删除。另在等待确认时分别从 Reign 关闭审批、发送桌面锁屏使用的 `stop` 命令、退出 Remote，三次均取消待处理请求，Rift 未获授权。
- 并发发起两次 Rift 登录，第一条取消后重放它的确认操作，第二条仍然等待独立确认。拒绝第二条，再单独发起新的登录可成功。另测 Reign 0.5.4-pre.1，不展示快捷登录选项，原有登录、设备列表、连接和退出正常。

## 0.3.0-pre.3.1 Windows 安装向导

[Windows 安装测试](https://github.com/R-Open-Source/Remote/actions/runs/53329928006/job/165157843109)使用已发布的 0.3.0-pre.3 Windows ZIP，核对 SHA-256 后重新封装。客户端版本不变。

- 在中文向导的「浏览」对话框中分别选择已有的 Rime 目录、`ROpenSource` 和其上级 `Software`。返回后检查目录框已经显示完整的 `Software\ROpenSource\Remote`。
- 创建一个未登记的目标目录，确认真实目标路径触发警告，选择「否」并移除空测试目录。分别用浏览选择和手动输入父目录，点击「下一步」并返回，检查路径完整且没有父目录警告。
- 通过 `/DIR` 分别指定父目录、套件目录、Rime 目录和目标目录，实际安装并校验注册表及所有文件。另测旧版默认目录、自选目录、复用 Rime 或 Rift 的安装目录、中英文启动及卸载保留用户文件。

## 0.3.0-pre.3 预发布验收

[构建源码](https://github.com/R-Open-Source/Remote/commit/789ed0616ae3324f8fa8137a86914a8874463e80)使用 Reign 0.5.2-pre.1 SDK。Reign 0.5.1-pre.2 和 Remote Server 0.3.0-pre.2 也通过了隔离环境中的发现、首次指纹核对、登录与退出测试。

- Rust 工作区的 43 项常规测试全部通过。另在隔离环境运行 3 项依赖 PostgreSQL、Rift 和真实 Reign 的测试。两个独立进程保持 P2P 连接超过 15 分钟，双方各续期一次，旧令牌到期后仍能接收画面，退出后授权归零。
- Chromium 和 WebKit 覆盖桌面与手机布局、空地址框、手动选择历史连接、扫描与配对入口、取消、重试、迟到的搜索结果和登录权限。
- Android 15 ARM64 模拟器从上版覆盖安装。[登录页](../docs/screenshots/android.png)初始为空。使用默认 Route 端口与隔离的虚拟网络，[查找到测试 Reign](../docs/screenshots/lan-android.png)。搜索和选中地址后账号授权数仍为零，输入独立核对的指纹并登录后产生一份授权，退出后授权归零。模拟器重启后地址框仍为空，可在[下拉菜单](../docs/screenshots/saved-android.png)选回连接。取消清除后仍能选回，确认清除后重启应用不再显示该连接。
- [iOS 设备包与模拟器](https://github.com/R-Open-Source/Remote/actions/runs/53322935174/job/165135657999)使用 Xcode 16.4。主应用和广播扩展均为 ARM64，待签名 IPA 和设备 ZIP 内的文件逐项一致。在 iOS 18.5 的 iPhone 16 Pro 模拟器确认[登录页](../docs/screenshots/phone.png)、扫码入口和原生核心加载成功。
- [Windows x64](https://github.com/R-Open-Source/Remote/actions/runs/53320926240/job/165129282671) 验证中英文安装、启动、重装和卸载。使用上一版公开安装包实测默认目录和自选目录原地升级，分别模拟 Rime、Rift 的安装记录和现有程序，核对共用上级目录、单份安装和保留用户文件。
- [macOS Apple Silicon](https://github.com/R-Open-Source/Remote/actions/runs/53324406758/job/165140315857) 使用相同的产品源码和[增加备用构建机选项的工作流](https://github.com/R-Open-Source/Remote/commit/84f8e2512a00f6ace70ce6437254f99efd3cc178)，用系统安装器实测全新安装、重装及从上一版公开 PKG 升级。核对安装位置、程序内容和应用签名，启动离线页面并与 Rust 核心通信。
- [Linux amd64](https://github.com/R-Open-Source/Remote/actions/runs/53320926240/job/165129282648) 和 [Linux arm64](https://github.com/R-Open-Source/Remote/actions/runs/53320926240/job/165129282606) 分别通过慢响应测试和 47 项联调检查。另在 Mac 上验证 PostgreSQL、Rift、二维码、授权、打洞、中继和恢复。移动端使用模拟器，未在手机真机上验证网络、录屏或摄像头。

## 0.3.0-pre.2 预发布验收

[构建源码](https://github.com/R-Open-Source/Remote/commit/c2213a5cd8b6f23cba18a36e80666c0c1e336bae)使用 [Reign v0.5.1-pre.2](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.1-pre.2)。运行环境、账号与数据库均为隔离的测试实例。

### 用 Android 安装包验证免配 STUN

Android 15 ARM64 模拟器从上一版 APK 覆盖安装，版本号从 5 升到 6。应用从 Reign 连接链接登录，在双方核对指纹后发起连接。Mac 上的测试对端调用实际 Remote 核心，关闭其普通直连路径，用 [NAT 测试程序](nat.py) 改写 UDP 端口。保持 `stun_server` 为空。测试对端发送预先在模拟器内采集的两帧画面，并在内存中核对来自 APK 的触控按下、抬起和主页指令。

| 模拟条件 | Android 显示的路径 | 画面与输入 |
| --- | --- | --- |
| 双端端口转换 | P2P · QUIC · UDP 打洞 | 通过 |
| 额外丢弃前 4 个对端探测包 | [P2P · QUIC · UDP 打洞](../docs/screenshots/remote-server-punch.png) | 通过 |
| 封锁对端 UDP 探测 | [Relay](../docs/screenshots/remote-server-relay.png) | 通过 |

三轮合计 6 次经授权的映射查询，每轮双方各一次。中继场景的模拟对等通道转发量为零。另将 Android 用作共享端，通过系统录屏授权向 Mac 发送实时只读画面。实际路径为反向 QUIC，远端主页指令未生效，本地停止后对端退出。以上只验证受控场景，公网成功率受网络环境影响。

### 安装、升级和权限

- [Windows 安装向导](https://github.com/R-Open-Source/Remote/actions/runs/52936854670/job/163893045488)通过中文安装、英文重装、WebView2 与原生核心启动和卸载检查。卸载后测试用用户文件仍在。
- [macOS 系统安装包](https://github.com/R-Open-Source/Remote/actions/runs/52936854670/job/163893045449)在全新的 Apple Silicon 运行器上通过系统安装器安装并重装到应用程序目录，两轮均核对程序字节、应用签名和离线页面与原生核心的通信。
- [iOS](https://github.com/R-Open-Source/Remote/actions/runs/52936854670/job/163893045404)通过主应用与扩展的设备构建、iPhone 17 Pro 模拟器（iOS 26.5）启动及登录页检查。核对 IPA 内的两个 arm64 可执行文件和 ZIP 中的内容一致。未做真机签名、录屏及摄像头验收。
- [Linux amd64](https://github.com/R-Open-Source/Remote/actions/runs/52936854670/job/163893045547) 和 [Linux arm64](https://github.com/R-Open-Source/Remote/actions/runs/52936854670/job/163893045127) 分别完成 45 项集成检查。核对上传产物与原构建日志摘要，再用独立保存的发布者公钥验签并逐字节核对包内程序。
- macOS 原生 Reign 使用真实签名包从 0.3.0-pre.1 原地更新，检查个人空间和配置保留、操作权限展示、旧授权撤销与重新登录。另验证从 0.1.1 经 0.2.0-pre.2 离线迁移、新安装、账号隔离、故障恢复、二维码和永久 ID 换端口。Remote 工作区 41 项测试全部通过，包含 PostgreSQL 和 Rift 测试。两个独立进程在同一条 P2P 连接上跨过 15 分钟的令牌有效期，两端各完成一次续期，原令牌到期后继续收到画面，退出登录后授权全部撤销。

## 0.3.0-pre.1 预发布验收

[Windows x64](https://github.com/R-Open-Source/Remote/actions/runs/52924288958/job/163851564240)、[Linux amd64](https://github.com/R-Open-Source/Remote/actions/runs/52924288958/job/163851564291) 和 [Linux arm64](https://github.com/R-Open-Source/Remote/actions/runs/52924288958/job/163851564357) 使用 [752a391](https://github.com/R-Open-Source/Remote/commit/752a391272481b8bafd4a26959375d923750fed4) 和 [Reign v0.5.1-pre.1](https://github.com/R-Open-Source/Reign/releases/tag/v0.5.1-pre.1)。两个 Linux 架构分别用临时密钥验证静态程序的全新安装和分步迁移，各通过 38 项联调检查。签名前核对了程序与构建记录的摘要，签名后解包确认程序逐字节一致。

- macOS 的同一份签名服务包在 Reign 0.5.1-pre.1 和 0.5.0-pre.3 均通过安装、账号隔离、原生登录、设备配对、管理员策略、审计与恢复检查。二维码由 0.5.1 签发。
- [Xcode 16.4 和 iOS 18.5](https://github.com/R-Open-Source/Remote/actions/runs/52925679902)、[Xcode 26.6 和 iOS 26.5](https://github.com/R-Open-Source/Remote/actions/runs/52926019149) 都通过了原生桥接、扫码入口和登录按钮的冷启动检查。该版本的模拟器截图和预发布设备包来自后一次构建。主应用与广播扩展均为 arm64，最低系统版本为 iOS 17。
- 在 Android 15 模拟器中，通过系统文件选择器和模拟后置摄像头分别识别 Reign 的通用码与设备专属码。摄像头使用本地展示的临时二维码，未访问物理摄像头。登录前核对地址或入口 ID 和指纹，使用专属码完成登录、退出，应用重启后通过同一 ID 再次进入授权页。拒绝相机权限时仍能选择图片。iOS 端的 Vision 图片解码代码在 Mac 上处理这两类 PNG，并将识别结果交给真实原生核心。
- 在 Reign 0.4 的独立卷上安装旧服务，产生真实的共享码错误记录和管理员配置。用新版导出工具和 `import-legacy` 迁到 PostgreSQL，验证原个人空间、记录及配置保留，旧授权失效，v3 接管后没有待处理旧行。另测 257 行跨批迁移，一条错误行会使整批回滚。
- 在 Android 15 ARM64 模拟器上从 0.2.0-pre.2 覆盖安装。Android 通过 TCP 端口转发直连本机测试 Reign，Mac 上的 Remote 核心通过独立设备配对的永久 ID 登录。核对两端指纹并在模拟器中只允许观看，系统批准录屏后，[Mac 收到实际共享画面](../docs/screenshots/reign-v3-android.jpg)，选中的路径为反向 QUIC。远程主页操作被拒绝，在模拟器本地切换画面后接收端可以看到变化。测试使用隔离账号和模拟器，未采集个人电脑桌面。
- 使用 WebKit 和 Chromium 加载预发布包内的本地界面，分别模拟四种平台的页面桥接并接入 Mac 上实际的 Rust 核心和临时 Reign。验证取消、通用链接、专属链接、权限显示、生成共享码、退出撤销和无外部页面请求。移动系统权限与真机交互另行验证。
- 两个独立的发布版原生核心在 Reign 0.5.1 上保持 QUIC 会话超过 915 秒。两端授权分别轮换一次，原令牌到期后收到新帧，双方退出登录后授权归零。
- 原生登录和配对测试包括错误指纹、取消、旧确认请求、刷新、撤销、离线签发、在线目录换端口及重新启动。iOS 进程间授权在独立进程中模拟，广播扩展仅收到短期访问令牌和服务器信息。未在 iOS 真机验证摄像头和录屏。

## 0.2.0-pre.1 预发布验收

[构建与集成测试](https://github.com/R-Open-Source/Remote/actions/runs/52519012213)使用 [fdc8286](https://github.com/R-Open-Source/Remote/commit/fdc82862768365b91ce9478b8a41871d65b1ebca) 和 Reign v0.4.0-pre.1。签名前核对了源代码提交、GitHub 下载包与内部程序各自的 SHA-256。签名后解包，逐字节确认两份 Linux 程序都与构建机上通过测试的文件相同。

### UDP 打洞与回退

在一台 Apple Silicon Mac 上启动临时 Reign，安装 macOS 签名服务包，再运行两个 Rust 客户端。`tests/nat.py` 在本机模拟两台会改写端口的 NAT 网关和一个 STUN 应答器。双方都向对方发过包后，模拟网关才开始转发。测试限制普通直连路径以单独测量 IPv4 打洞与回退。每种条件轮流测 10 次，从测试程序向两端发出批准指令开始计时，直到两端都报告连接可用。每次再校验完整 JPEG、指针输入和授权撤销。

| 测试条件 | 选中的路径 | 结果 | 建连耗时中位数 | 范围 |
| --- | --- | ---: | ---: | ---: |
| 两侧端口都被改写 | P2P · QUIC · UDP 打洞 | 10/10 | 19 ms | 14–24 ms |
| 额外丢弃一个方向的前 4 包 | P2P · QUIC · UDP 打洞 | 10/10 | 505 ms | 384–519 ms |
| 阻断所有对端 UDP 探测 | Relay | 10/10 | 989.5 ms | 985–996 ms |

逐包核对了 UDP 来源端口，成功打洞的会话全程复用了探测端口。还验证了直接 QUIC 可用时不会向配置的 STUN 地址发包，以及关闭中继后直连不可用会终止连接。以上为受控环境下的路径选择与时间，不代表公网成功率、真实跨网延迟或画面帧率。

### Android 与 Mac

在隔离的 Android 15 ARM64 模拟器中从 0.1.1 覆盖安装到 0.2.0-pre.1。用 ADB 仅转发本机账号入口和测试 Route 的 TCP 端口。Android 在系统浏览器完成 OAuth，Mac 端通过原生接口调用发行版 Rust 核心，以临时账号配对。两端核对指纹，Android 端经系统授权使用 MediaProjection 实际采集。两次均选中 Android 向 Mac 拨号的反向 QUIC，未使用中继。

| 允许控制 | 仅观看 |
| --- | --- |
| [主控端收到的画面](../docs/screenshots/android-reverse.jpg) | [主控端收到的画面](../docs/screenshots/android-read-only.jpg) |
| Mac 发送主页操作，模拟器回到桌面，接收端同步看到桌面 | 同一个操作未使模拟器离开共享页 |

两次结束后，系统录屏会话均已释放。第二次配对没有重复发起 OAuth。模拟器测试未使用手机真机、个人账号或真实桌面采集。

### 兼容性与管理

- 从 [GitHub 预发布页](https://github.com/R-Open-Source/Remote/releases/tag/v0.2.0-pre.1)匿名下载全部 13 个附件，逐字节比对并用 0.1.1 的公钥验签。[Linux 签名包复测](https://github.com/R-Open-Source/Remote/actions/runs/52524832990)在 amd64 和 arm64 上分别直接导入 0.1.1 和新版签名包。两种架构都通过升级、打洞、中继、授权撤销、重启、配置回退、审计和恢复检查。对照运行日志，两个版本共四份 Linux 包的 SHA-256 都与对应发行文件一致。
- 使用签名包在原生 macOS ARM64 上全新安装，从 0.1.1 升级，再恢复 v1 迁移前备份和 v2 手动备份。验证配置错误回退、按账号限额、审计与日志关联、普通升级保留授权、停用和恢复后撤销授权。
- 0.1.1 客户端连接新服务、新客户端连接 0.1.1 服务，均通过 OAuth、直连、中继、会话内切换和撤销检查。另在两个独立进程中互换新旧客户端主控与被控角色，验证了画面、文字输入和撤销。混用时仍按旧版方式协商地址。
- Windows x64 和 macOS ARM64 均从解压后的客户端验证了界面与核心启动。macOS 为本地签名，Android 为调试签名，iOS 为未签名设备包。主应用和广播扩展都通过了 arm64 检查，模拟器冷启动后展示了 Reign 登录页。此次未在 iOS 真机上验证广播和控制。

## 0.1.1 预发布验收

- 在原生 macOS ARM64 的临时 Reign 0.2.0 和 0.3.0-pre.1 上安装 0.1.0 后升级到 0.1.1 签名包，原有授权继续有效。另在 0.3.0-pre.1 上验证全新安装。均已通过配对和传输测试。
- 在 GitHub 的 Linux AMD64 和 ARM64 运行器中，用一次性测试密钥打包静态程序，实际安装到临时 Reign 0.3.0-pre.1。两端分别通过 OAuth、账号隔离、P2P、Relay、切换、只读与撤销检查。核对三个服务包的正式发布者签名和内部清单，并逐字节比较了两个 Linux 包内的服务程序与对应的联调程序。
- Windows x64 解压启动后，用 WebView2 校验页面与 Rust 核心的首次通信。Mac 客户端从预发布 ZIP 解压后也完成了相同的离线启动检查。

## 0.1.1 Android 与 macOS 联调记录

在隔离的 Android 15 ARM64 模拟器上从 0.1.0 覆盖安装 0.1.1，并以最后打包的 APK 复测。使用临时 Reign 0.2.0 和 0.3.0-pre.1、实际签名包和测试账号，通过 ADB 仅将模拟器的本机入口和 Route 测试端口映射到 Mac。Mac 端使用联调程序调用发布版 Rust 核心。测试未读取个人设备或个人账号。

1. Android 在浏览器核对权限并点击允许，授权码回环返回 Remote，进入同账号设备连接页。
2. Mac 核心使用同一账号独立授权，输入 Android 生成的共享码。双方显示同一指纹。Android 端允许操作，手动授予辅助功能和屏幕采集权限。
3. 直连不可达时自动切换到 Relay。Mac 收到模拟器实际画面。经加密通道发出主页操作，模拟器回到桌面，Mac 端画面同步更新。
4. Mac 结束会话后，Android 的 MediaProjection 已释放。再次创建共享码时执行了 OAuth 刷新，没有再次打开授权页。退出后 Reign 对应授权记录减少一条。

模拟器端口映射只用于测试。没有在手机真机、Windows 实机或 iPhoneOS 环境重复这一流程。
