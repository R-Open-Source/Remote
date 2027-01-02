# Remote 服务端签名包

Remote 使用 Reign 受管服务。以下命令从 `Remote/` 执行。构建使用公开的 Reign 0.5.4-pre.1 SDK、Route/1、Rust、C 编译器及 CMake。服务包最低要求 Reign 0.5.1-pre.2。若要自行编译签名工具，可将 [Reign 源码](https://github.com/R-Open-Source/Reign/tree/v0.5.4-pre.1) 放在 `../Reign`。安装到 Reign 容器时，按容器的 Linux 架构选择服务包。Mac 包仅用于原生运行的 Reign 联调。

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

Reign 0.5.4-pre.1 的服务中心可[从 GitHub 发现 Remote](https://github.com/R-Open-Source/Reign/blob/v0.5.4-pre.1/docs/services.md#github-自动发现)，再由管理员预览和确认。服务包继续使用 `remote-server-<版本>-<平台>.reign`。离线安装或使用旧版 Reign 时按以下步骤操作。

1. 在 Reign 的 `publishers` 配置数组中加入已核验的公钥，或将其加入进程环境变量 `REIGN_PUBLISHERS` 的逗号分隔公钥列表。保留其他可信发布者。配置变更后重启 Reign。
2. 管理员打开「服务中心 → 导入签名包」，上传与宿主平台匹配的 `.reign`，核对发布者、版本、`remote:connect` 权限和 `udp.observe` 的 QUIC 来源读取申请，选择「批准并安装」。
3. 状态显示「运行中」后，两个自有客户端可以通过 Route 原生登录。管理员可在「连接客户端」配置公网或内网入口，向用户展示二维码或复制链接。也可从可信终端执行 `reign route-info` 单独核对指纹。详见[登录与授权](../README.md#登录与授权)。管理后台仍可使用独立的管理 Portal。

## 从旧版升级

0.4.0-pre.1 仍使用服务清单 v3。业务数据版本为 4，PostgreSQL 结构版本为 2，升级前由 Reign 备份。原有失败计数表保留，新增同一账号的设备记录表。请先确认备份可恢复，迁移后不要直接换回旧服务程序。旧客户端无法通过共享码接入新服务，新客户端发现旧服务会提示升级。

| 当前部署 | 操作 |
| --- | --- |
| Remote 0.3.0-pre.2 或 pre.3 | 先在服务中心原地更新 Remote，确认新增的 `devices.attach` 操作。保留个人空间和配置，旧授权会被撤销。两端都须更新并重新登录 |
| Reign 0.5 与 Remote 0.3.0-pre.1（清单 v3） | 先[备份并升级 Reign 与 Portal](https://github.com/R-Open-Source/Reign/blob/v0.5.4-pre.1/docs/deployment.md#备份与升级)，然后在服务中心导入本版更新。保留个人空间与配置，两端更新后重新登录 |
| 全新 Reign 0.5.4-pre.1 或 0.5.1-pre.2 | 在服务中心选择已发现的 Remote 或手动导入本版 v3 包 |
| Reign 0.4 与 Remote 0.2.0-pre.1 或 pre.2（清单 v2） | 先离线迁移 Reign 卷，再在新服务中心安装本版 v3 包 |
| Remote 0.1.1（清单 v1） | 保留原卷，在 Reign 0.4.0-pre.1 用原公钥更新到 [Remote 0.2.0-pre.2](https://github.com/R-Open-Source/Remote/releases/tag/v0.2.0-pre.2)，确认运行正常后再走 v2 迁移 |

更新后将 `stun_server` 留空即可由 Remote Server 通过 Reign 的原 UDP 端口协助打洞，无需外部服务。旧配置会保留。若原来填过地址，清空后保存即可切回内置方式。

### 从 Reign 0.4 离线迁移

Reign 0.5.4-pre.1 [将 v1 服务统一视为有文件存储](https://github.com/R-Open-Source/Reign/blob/v0.5.4-pre.1/crates/reign-package/src/resources.rs#L161-L172)。即使 Remote 0.1.1 声明 `storage = "none"`，直接升级也会被拒绝。请在原来的 Reign 0.4 宿主上完成中间升级。已经导出 v1 卷时，保留该副本，使用原宿主和原卷副本完成中间升级后重新导出。不要改写数据库或清单来跳过宿主检查。

1. 等待共享结束，停止旧 Reign 和全部组件。保存完整原卷快照、旧镜像、原 `issuer`、配置及原发布者公钥。按 [Reign 离线迁移步骤](https://github.com/R-Open-Source/Reign/blob/v0.5.4-pre.1/docs/recovery.md#从-sqlite-离线迁移)用新版 `migrate-sqlite.py` 导出只读副本。导出包含敏感数据，请限制访问权限。
2. 为新宿主准备空目录、空的 PostgreSQL 17 或 18 数据库、原 `issuer` 和受信公钥。其他组件若声明持久文件，还需按 Reign 要求配置 S3。在新环境执行 `reign import-legacy --input <导出目录>`，不要提前运行 `init`。启动新宿主并重新签发管理入口。旧会话和授权不再有效。
3. 在服务中心核对原服务归属，导入本版签名包。候选实例完成旧行转换、审计连接和健康检查后才接受业务流量。核对个人空间、无效请求计数和配置，重新登录两台客户端并发起测试共享。完成新卷备份与恢复演练前保留原卷。

Reign 0.5 的备份与恢复使用当前签名程序。恢复成功后需要重新登录。跨清单版本回退时先停新版，再用原镜像和原卷恢复，新环境产生的写入不会自动回流。参考[数据与配置](README.md)和[恢复手册](https://github.com/R-Open-Source/Reign/blob/v0.5.4-pre.1/docs/recovery.md)。
