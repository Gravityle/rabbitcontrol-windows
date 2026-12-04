# RabbitControl Windows (`rabbitcontrol-windows`)

基于 [`TokenBoom/rabbitcontrol-core`](https://github.com/TokenBoom/rabbitcontrol-core) (`v0.2.31`) 从零构建的 Rust + `windows-rs` (Win32 / WinUI 3 XAML Islands) Windows 客户端。

## 工作区结构

- `crates/rc-win-platform`：Windows 平台适配层，向 `rabbitcontrol-core` 注册：
  - `ClientPlatformHooks`（线程 QoS、主显示器分辨率、系统硬件信息）
  - `PlatformMediaProvider`（QPC 单调主机时钟、媒体管线扩展点）
  - `AudioBackendProvider`（WASAPI 采集/播放扩展点）
- `crates/rc-win-app`：Windows 桌面端入口与 Win32 / WinRT STA 宿主窗口壳（支持 `--probe` 命令行硬件自检）。

## 本地构建与验证

```powershell
# 类型检查（仅需 Rust 工具链）
cargo check --workspace

# 编译与测试（需要 VS 2022 C++ 桌面开发工具链 link.exe）
cargo test --workspace
cargo run -p rc-win-app -- --probe
```
