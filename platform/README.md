# 桌面共享与输入

Remote 在双方核对设备并同意共享后，才为主屏创建一个 `Desktop`。观看模式不请求控制权限，主机仍会校验每条输入。主机需处于已登录的交互桌面。视频仅含主屏及光标，不含声音或剪贴板内容。

| 主机 | 允许观看 | 允许输入 | 适用范围 |
| --- | --- | --- | --- |
| macOS 13+ · Apple Silicon | 在「系统设置 → 隐私与安全性 → 屏幕与系统录音」中允许 Remote，较旧系统称为「屏幕录制」 | 同一设置下开启「辅助功能」 | 更改权限后按系统提示重新打开 Remote。主屏切换、休眠或系统停止录制时，重新发起共享 |
| Windows x64 | 当前交互桌面通过 GDI 采集，线程使用 Windows 10 1703 起提供的每显示器 DPI 感知模式 | 当前用户权限范围内通过 SendInput 操作 | 无法控制安全桌面或权限更高的程序。受保护的画面可能显示为黑色 |

主屏画面按比例缩小到长边不超过 1600 像素，返回 JPEG。无新画面时 `capture()` 返回空字节数组。调用方在独立工作线程中管理对象，停止共享、授权失效和网络中断时及时销毁它。断开时或收到 `{"kind":"release"}` 时只释放本次会话已按下的键和鼠标按钮。

键鼠消息遵循 [界面约定](../BRIDGE.md)。键盘使用物理键位置，响应主机当前布局。需要插入中文等文字时使用 `text`，每条最多 4096 个 UTF-8 字节。指针坐标从主屏左上角的 (0, 0) 到右下角的 (1, 1)。仅支持左、右键。滚动以像素为单位，正值向右或向下。

## 本地验证

在项目根目录执行 `cargo test --locked -p remote-platform` 验证当前系统的按键映射、越界输入拒绝及释放行为。macOS 还可以用内存生成的模拟视频帧验证画面选择、JPEG 编解码及停止状态。测试不会申请录屏、辅助功能权限或发送真实按键。

```sh
(
  set -eu
  out=$(mktemp -d)
  trap 'unlink "$out/frames"; rmdir "$out"' EXIT
  clang -fobjc-arc -fblocks -mmacosx-version-min=13.0 -Wall -Wextra -Werror \
    -framework Foundation -framework ScreenCaptureKit -framework CoreGraphics \
    -framework CoreVideo -framework CoreMedia -framework CoreImage -framework ImageIO \
    platform/tests/frames.m -o "$out/frames"
  "$out/frames"
)
```
