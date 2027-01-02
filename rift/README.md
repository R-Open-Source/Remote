# 在被控电脑上打开 Rift

在已授权的远控会话中，主控端点「打开 Rift」后，由被控电脑上的 Remote 调用本机 Rift。会话的画面和输入沿用当前远控连接。此入口不需要在主控端安装 Rift，也不向 Reign 注册 Shell、读取已有终端内容或发送终端命令。

- **macOS** 通过应用标识 `io.ayasukaran.rtermx.local` 和应用程序目录识别 Rift，支持 `/Applications/ROpenSource/Rift.app`、原有的 `/Applications/Rift.app` 以及用户目录下的相应位置。若 Rift 尚未运行、本机终端控制已关闭且保留了默认本机连接，Remote 会向系统请求用 `--profile local-default` 启动指定的 Rift。此时不需要开启读写，请在远程画面中确认。Remote 也识别沿用 rtermx 配置目录、仅指定了系统 `/bin/zsh` 的默认本机连接。包含启动参数、自定义环境或工作目录的连接不会自动打开。
- **Mac 上已运行的 Rift** 会切到前台。允许读写时，Remote 使用该包的 `rift ctl new`，只在收到有效进程编号后确认创建成功。未启用或仅读时，可点「＋ → 本机终端」。需要在运行中一键新建时，在 Rift 的「终端设置 → 本机终端控制」里选择「读写」。此授权允许同一账户下的其他本地程序读写终端，请按需开启。Remote 不改动该设置，也不会强开第二个实例。
- **Windows x64** 通过当前用户的安装记录和 `%LOCALAPPDATA%\Programs\ROpenSource\Rift\rift.exe`、旧位置 `%LOCALAPPDATA%\Programs\Rift\rift.exe` 识别 Rift。首次使用或保留原始本机连接时，调用 `rift.exe --profile local-default`。若保存的默认连接缺失、指向其他协议、含自定义命令或无法确认，Remote 仅启动 Rift，请在「＋」里选择「本机终端」。Windows 版 Rift 暂无本机控制回执，是否成功请看远程画面。
- **自选安装位置** 可在被控端启动 Remote 前设置进程环境变量 `REMOTE_RIFT_PATH`，使用 macOS 的 `Rift.app` 或 Windows 的 `rift.exe` 绝对路径。指定后不再自动查找。只应指向本人信任的本机安装包。

## 验证

运行 `cargo test -p remote-rift` 测试预置连接识别等逻辑。以下可选测试使用受信任的本地 Rift 命令行程序，并将其控制目录指向隔离的临时套接字。测试只核对新建请求和回执，不会打开实际 Shell。

```sh
REMOTE_TEST_RIFT_APP=/Applications/Rift.app cargo test -p remote-rift -- --include-ignored
```
