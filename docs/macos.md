# macOS 开发交接

当前基线为 0.4.26。Windows 上已经使用 Rust 的 Apple Silicon 和 Intel 目标分别运行 `cargo check --all-targets`。尚未在 Mac 上链接或运行应用。非 Windows 构建会报告若干平台入口未使用的警告。

## 首次运行

在 Mac 上克隆私有仓库，使用有仓库权限的 GitHub 账号。

```sh
git clone https://github.com/icradP/MiaoStep.git
cd MiaoStep
cargo check --locked --all-targets
cargo test --locked
cargo run --release --locked -- --sheet cats/01-Black.json target/black.bmp
open target/black.bmp
```

八视图输出为 1280 × 640 的 BMP。也可以替换为 `cats/02-Columbia.json` 或 `cats/03-Sesame.json`。导出完整动作帧需要约 530 MB 临时空间。

```sh
cargo run --release --locked -- --atlas target/catalog cats
```

## 从哪里接入

1. **先接窗口内试玩。** `src/main.rs` 的 `Scene` 持有角色、时钟、动作与渲染器。参考 `src/playground.rs` 的输入循环，把 macOS 的时间、位置、按钮和滚动转换成与动作引擎一致的单位。窗口坐标、屏幕坐标和像素缩放只转换一次，保留真实点击点。原生桌面模式仍需单独实现。
2. **沿用动作状态。** 查看 `Motion::advance`、`Motion::primary_offsets`、`motion/drag_turn.rs` 和 `motion/ground.rs`。本次在测试构建中启用了四个原先只给 Windows 使用的纯状态方法。接入 Mac 生产输入时，也要开放相应的平台条件。记录按下起点与释放位置，确保高频折返、跨行划词和停住再拖不会丢边沿事件。
3. **移植光标与摆位。** `src/win/rim.rs`、`src/win/glyph.rs` 和 `src/win/badge.rs` 负责点击点、屏幕边缘、文字光标和系统拖放图标。可将与 Win32 句柄无关的几何计算逐步抽出，在 Retina、多显示器和负坐标下复测。离线图鉴使用简化摆位，不能验证桌面光标。
4. **补齐面板与文字。** 对照 `defaults.json`、`src/settings.rs` 和 `panel/Panel.cs` 复用字段名、范围和默认值。WPF 面板仅适用于 Windows。非 Windows 的 `src/fx.rs` 暂时只绘制固定的矢量气泡文字，自定义中文、测宽和换行需要接入原生文字绘制。

## 优先验收

- 慢速划词时前爪接近 I 形上横杠，后脚继续走。左右折返、暂停后续拖和松手回弹连续。试着拖出文本框，再移回原处。
- 普通左键拖动靠近定位环。出现系统拖放反馈时，文字和文件徽标都保持可见。松开后气泡保持原换行直至淡出。
- 验证边缘转身、极慢后退、坐卧和熟睡唤醒。切换皮肤不改变点击点。
- 对照 [Windows 验证记录](validation.md)。重点检查框内快速划词的起身高度和普通短拖的收爪时间，这些动作仍有可见偏差。
