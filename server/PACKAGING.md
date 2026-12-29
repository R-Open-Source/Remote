# Remote 服务端签名包

Remote 使用 Reign 受管服务。以下命令从 `Remote/` 执行。构建使用公开的 Reign 0.4.0-pre.1 SDK、Route/1、Rust、C 编译器及 CMake。服务端最低要求 Reign 0.4.0-pre.1。若要自行编译签名工具，可将 [Reign 源码](https://github.com/R-Open-Source/Reign/tree/v0.4.0-pre.1) 放在 `../Reign`。安装到 Reign 容器时，按容器的 Linux 架构选择服务包。Mac 包仅用于原生运行的 Reign 联调。

## 已有签名包

[预发布附件](https://github.com/R-Open-Source/Remote/releases)包含三个 `.reign` 和一份 `publisher.pub`，选择与 Reign 进程系统架构匹配的一个包。使用现成服务包时直接看[安装](#安装)。发布者身份由 Reign 绑定到服务。私钥只保存在签名机上，权限为 0600。后续升级需沿用该私钥，请安全备份，不要将它复制到 Reign 服务器或客户端。若已有其他发布者策略，须在首次安装前用获准的发布者签署相应制品。

## 准备发布者

在受信构建机准备与 Reign 版本匹配的签名工具。已有发布密钥时沿用原私钥和公钥。

```sh
cargo build --locked --release --manifest-path ../Reign/Cargo.toml \
  --target-dir "$PWD/target" -p reign-package --bin reign-pack
export REIGN_PACK="$PWD/target/release/reign-pack"
"$REIGN_PACK" check --dir server
```

仅在首次建立发布身份时执行下列命令。私钥保存在工作区外。将命令输出的公钥通过可信渠道提供给管理员，妥善备份私钥，服务端只需公钥。

```sh
umask 077
mkdir -p "$HOME/.config/remote-publisher"
"$REIGN_PACK" keygen --key "$HOME/.config/remote-publisher/remote.pk8"
```

## 构建与签名

```sh
key="$HOME/.config/remote-publisher/remote.pk8"
./server/package.sh "$key" macos-arm64
```

在相应架构的 Linux 构建机上，准备好 Python 3 和 musl C 工具链，再执行目标平台对应的一组命令。也可在已配置目标编译器和链接器的交叉编译环境运行。

```sh
# Linux x86_64
rustup target add x86_64-unknown-linux-musl
./server/package.sh "$key" linux-amd64

# Linux ARM64
rustup target add aarch64-unknown-linux-musl
./server/package.sh "$key" linux-arm64
```

第二个参数省略时按 Rust 宿主选择平台。第三个参数可以指定输出目录，默认生成 `dist/remote-server-<版本>-<平台>.reign`。脚本会检查 Linux 静态链接，避免在精简容器中找不到动态加载器。未指定 `REIGN_PACK` 时脚本会用 Cargo 锁定的 Reign SDK 所在仓库构建宿主工具。签名前会先执行 `reign-pack check --dir server`。

`reign-pack` 在写出前会验签、校验服务清单和客户端权限，写出后打印 SHA-256。包内仅含 `service.toml`、`clients.toml`、`platform` 和 `bin/server`。已有同名文件时停止，避免覆盖之前的包。发布新版需同步更新根目录的 `Cargo.toml`、锁文件及 `server/service.toml` 中的版本。

## 使用预构建的 Linux 服务端

如需自行签名，将单独编译的服务端放到 `target/prebuilt/<平台>/remote-server`。签名机上备好 Python 3 和可信的 `reign-pack`，核对两个二进制的来源、版本和构建摘要，再从 Remote 根目录执行。显式指定 `REIGN_PACK`、平台和 `REMOTE_SERVER_BINARY` 时，无需安装 Rust 或重新编译。

```sh
export REIGN_PACK="$PWD/../Reign/target/release/reign-pack"
key="$HOME/.config/remote-publisher/remote.pk8"
for platform in linux-amd64 linux-arm64; do
  REMOTE_SERVER_BINARY="$PWD/target/prebuilt/$platform/remote-server" \
    ./server/package.sh "$key" "$platform" || exit 1
done
```

脚本在签名前检查 ELF64 架构、入口、动态加载器和共享库依赖。检查通过仅说明文件格式符合要求，仍需在对应架构的 Reign 中验证服务注册和连接。

## 安装

1. 在 Reign 的 `publishers` 配置数组中加入已核验的公钥，或将其加入进程环境变量 `REIGN_PUBLISHERS` 的逗号分隔公钥列表。保留其他可信发布者。配置变更后重启 Reign。
2. 管理员打开「服务中心 → 导入签名包」，上传与宿主平台匹配的 `.reign`，核对发布者、版本和 `remote:connect` 权限，选择「批准并安装」。
3. 确认状态切到「运行中」。Reign 负责启动子进程、注册两个 OAuth 客户端并转发 Route 流。默认私有部署下，设备通过各自的本机 `reign-portal` 完成浏览器登录，应用使用 OAuth 令牌连接 Route。也可对接已配置的 HTTPS 账号入口。受管服务的内部端口保持在回环地址。

## 从 0.1.1 更新

先将 Reign 升级到 v0.4.0-pre.1 或兼容新版。使用原发布者公钥，在「服务中心」导入新包并核对版本。等待活动调用结束后切换，或经用户同意主动断开本服务的调用。Reign 创建迁移前备份，在数据副本中初始化受管 SQLite 库，完成注册和健康检查后切换。更新未扩大授权范围，现有 OAuth 授权可继续使用。运行中的远控需要重新配对。

需要恢复时，在 Reign 后台选择 Remote 的对应恢复点，按提示确认服务 ID。使用当前签名程序恢复，成功后要重新登录。手动备份和配置变更都可能短暂中断共享，请安排在空闲时段。详细说明见[数据与配置](README.md)和[Reign 恢复手册](https://github.com/R-Open-Source/Reign/blob/v0.4.0-pre.1/docs/recovery.md)。
