# 喵步 MiaoStep

一只跟着鼠标走、跑、后退、伸爪和睡觉的桌面猫。Windows 和 macOS 共用 Rust 动作与绘制核心。两端读取相同的角色 JSON，Windows 将个人设置保存到 settings.json，macOS 保存到用户偏好设置。

| 版本 0.4.26 | 当前可用范围 |
| --- | --- |
| Windows x64 | 桌面指针、试玩窗口、托盘、控制面板和离线预览 |
| macOS 14+ | 原生透明桌面跟随、菜单栏、角色八视图和离线动作帧 |

## 两端共用的动作

[桌面核心](src/desktop.rs) 每帧接收鼠标位置、按键、滚轮、屏幕边界和缩放，返回相对鼠标的画面位置、像素和刷新率。桌面、Windows 试玩与回放、离线图集都调用 `desktop::Pet::sample`。

停步时，脚底稳住，胸腹回弹。回正时以鼠标为轴，前爪迈短步，后腿交叉换步，直接走到待机落点，站稳后再坐下。待机落点和距离可以独立于行走时的跟随方位设置。调节移动速度、跟随距离和回正角速度时，两端使用同一套计算。

## 从 Mac 开始

使用支持 Rust 2024 edition 的 stable 工具链和 Xcode。在仓库根目录执行以下命令。

```sh
./macos/build.sh
open dist/MiaoStep.app
```

右键点按菜单栏的猫图标可打开喵步设置。左键点按可快速换肤、选择大小、暂停或退出。系统指针保持可见，透明窗口允许点击穿透。详见 [macOS 运行与验证](docs/macos.md)。

鼠标靠近屏幕上沿时，小猫会抬头看向指针。点击时，小猫会站在原地朝指针挥爪。快速远移鼠标仍可触发追赶飞扑。小猫晕倒后会留在原地，站稳后再追向鼠标的最新位置。

仅验证动作和渲染核心时，可用以下命令查看黑猫的八个姿态。

```sh
cargo test --locked
cargo run --release --locked -- --sheet cats/01-Black.json target/black.bmp
open target/black.bmp
```

## Windows 使用与构建

[Windows 使用与构建说明](docs/windows.md) 包含完整的构建命令、试玩操作和面板参数。构建后先在控制面板点击“窗口试玩”。使用桌面模式前退出其他接管系统指针的程序。

- 在“角色与指针”中导入或切换角色。可用 [Editor.html](Editor.html) 编辑 JSON 皮肤。
- 在“点击与拖动”中分别调节慢拖伸爪、松手回弹和靠近光标的幅度。普通拖动、划词和带徽标的文件拖放有不同的让位方式。
- “事件气泡”包含 48 个文字输入框。初始为空，点“补全示例”可填充当前组。

[动作验证记录](docs/validation.md) 说明各项测量和已知偏差。原始录屏、对照视频、编译产物和本地设置不随源码提交。

## 代码和资源

| 路径 | 内容 |
| --- | --- |
| `src/desktop.rs`、`src/desktop/` | 共用的追赶、落点、边缘限制、飞扑、拍击、视线与设置映射 |
| `src/motion.rs`、`src/motion/` | 输入状态、步态、转向、拖动、休息、动作切换和气泡 |
| `src/pose.rs`、`src/model.rs`、`src/raster.rs` | 姿态、角色几何、光栅化和阴影 |
| `macos/`、`src/macos.rs` | AppKit 输入、透明窗口、菜单栏、原生设置与打包 |
| `src/win.rs`、`src/win/`、`src/playground/` | Win32 输入、DPI 换算、系统光标、拖放徽标和试玩窗口 |
| `panel/`、`defaults.json` | WPF 面板及桌面默认设置 |
| `cats/`、`thumbnails/`、`examples/` | 内置皮肤、缩略图和自定义示例 |
| `tools/` | 动作图鉴和回放生成脚本 |

## 许可

按 [GNU AGPL-3.0-only](LICENSE) 发布。动作和姿态的部分实现源自 [Mars-Sea/cat-cursor](https://github.com/Mars-Sea/cat-cursor/tree/0ab3c7dc27e9372a9ccd04d651ee9c006cde1974)。详见[来源说明](docs/windows.md#来源与许可证)和[依赖许可](notices/)。
