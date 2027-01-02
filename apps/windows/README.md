# Remote · Windows x64

在登录页点「搜索局域网」选择地址，或粘贴 Reign「连接客户端」提供的完整链接，保留 `#` 后的内容，核对来源、地址或永久 ID 和指纹后再继续。也可单独输入地址和指纹。详见[登录与授权](../../README.md#登录与授权)。

下载并运行 [Remote-Online-windows-x86_64-Setup.exe](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/Remote-Online-windows-x86_64-Setup.exe)。安装向导支持中文和英文，仅为当前用户安装，通过开始菜单启动，在系统应用列表中卸载。此预发布包未做 Authenticode 签名，请先核对 [SHA-256](https://github.com/R-Open-Source/Remote/releases/download/v0.4.0-pre.1/SHA256SUMS)。也可解压完整的 `Remote-Online-windows-x86_64.zip`，运行其中的 `Remote.exe`。应用包含 .NET 运行环境，网页控件使用本机的 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。程序使用普通用户权限。共享只覆盖本机主屏幕，Windows 安全桌面、UAC 和更高完整性级别的窗口可能无法查看或操作。

两端登录同一个 Reign 账号。在「我的设备」中选择在线设备并点「连接设备」，也可打开「仅观看」。核对双方指纹后，在共享端选择是否允许输入和打开 Rift。共享期间可以从界面或右键单击通知区域的 Remote 图标停止共享。锁屏、注销、远程桌面断开或界面进程异常也会通知核心停止会话。

点击「我的设备」下方的账号可设置[本机 Rift 快捷登录](../../README.md#本机-rift-快捷登录)。默认关闭，需要 Reign 0.5.5-pre.1 支持。也可在登录页主动勾选。事后开启时，Reign 可能需要用当前密码确认。设备列表与远控无需开启它。

## 安装位置

在安装向导中点「浏览」选择 `D:\Software`，返回后会直接显示 `D:\Software\ROpenSource\Remote`。已经选到 `ROpenSource` 或它下面的 `Remote` 时无须再次添加目录。手动输入的路径在点「下一步」时补全。若目标目录已存在但无法确认是原安装，请先检查其中的文件。

安装器先核对当前用户的 Remote 卸载登记与实际程序。已安装的旧版或自选目录原地升级，旧目录 `%LOCALAPPDATA%\Programs\Remote` 也可识别。新安装会检查 Rime、Rift 的登记和程序，复用它们已有的 `ROpenSource` 上级目录，分别保留各自的应用子目录。没有现成目录时，默认使用 `%LOCALAPPDATA%\Programs\ROpenSource\Remote`。卸载只清理 Remote 安装的文件，保留其他应用和用户数据。

## 构建与检查

准备 64 位 Windows 交互式桌面、Visual Studio C++ 桌面工具和 Windows SDK、CMake、NASM、Rust MSVC 稳定版、.NET 10 SDK、Python 3.11 以上、Inno Setup 6.5 以上和 WebView2 Runtime。Rust 依赖准备见[构建说明](../../docs/build.md)。首次发布需要还原 NuGet 和 Cargo 依赖。

在 Remote 根目录打开 x64 Developer PowerShell 并执行

```powershell
rustup target add x86_64-pc-windows-msvc
.\apps\windows\build.ps1
```

脚本按根目录锁文件构建 `remote_core.dll`，发布 WinForms 应用，压缩后重新解压，使用临时 WebView2 配置运行 `--smoke-test`。自检检查登录步骤和命令限制，要求页面发出 ready，Rust 返回 Windows 未登录状态，页面收到并处理此状态。测试不会登录账号、截屏或控制其他设备。只有测试通过，脚本才输出 `dist\Remote-Online-windows-x86_64-Setup.exe` 和 `dist\Remote-Online-windows-x86_64.zip` 并显示 SHA-256。GitHub 托管运行器还会实际安装、重装、启动和卸载程序，检查卸载时保留用户文件。可对已经解压的程序再次执行自检。

```powershell
$test = Start-Process .\Remote.exe -ArgumentList '--smoke-test' -PassThru -Wait
$test.ExitCode
```

返回 0 表示启动自检通过。实际远控需要两台获得授权的测试设备。请分别核对只看模式、鼠标拖动、中文输入、打开 Rift、切换窗口时释放修饰键，以及点击停止或锁屏之后远端立即失去控制。

## 实现边界

页面、样式和脚本编入应用资源。WebView2 只解析这些本地资源，禁止外部导航、下载、新窗口、子框架和脚本调用主机对象。首次核对管理员指纹后在应用内登录。配对记录保存在当前用户的 `LocalAppData\Ran\Remote\Reign` 目录，与 WebView2 资料隔离。Remote 的 Route 连接、画面采集、输入验证和 Rift 调用都由 Rust 核心执行。桌面端没有本地 HTTP 服务。
