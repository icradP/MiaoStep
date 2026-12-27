# 喵步 MiaoStep

一只跟着鼠标走、跑、后退、伸爪和睡觉的桌面猫。角色由 Rust 软件渲染器绘制，皮肤和行为配置保存在 JSON 里。

| 版本 0.4.26 | 当前可用范围 |
| --- | --- |
| Windows x64 | 桌面指针、试玩窗口、托盘、控制面板和离线预览 |
| macOS | Rust 核心测试、角色八视图与离线动作帧。原生窗口、指针和设置面板仍待开发 |

## 从 Mac 开始

使用支持 Rust 2024 edition 的 stable 工具链。在仓库根目录运行以下命令，先验证动作和渲染核心，再查看黑猫的八个姿态。

```sh
cargo test --locked
cargo run --release --locked -- --sheet cats/01-Black.json target/black.bmp
open target/black.bmp
```

查看 [Mac 开发交接](docs/macos.md)，了解可复用模块、平台边界和验证顺序。

## Windows 使用与构建

[Windows 使用与构建说明](docs/windows.md) 包含完整的构建命令、试玩操作和面板参数。构建后先在控制面板点击“窗口试玩”。使用桌面模式前退出其他接管系统指针的程序。

- 在“角色与指针”中导入或切换角色。可用 [Editor.html](Editor.html) 编辑 JSON 皮肤。
- 在“点击与拖动”中分别调节慢拖伸爪、松手回弹和靠近光标的幅度。普通拖动、划词和带徽标的文件拖放有不同的让位方式。
- “事件气泡”包含 48 个文字输入框。初始为空，点“补全示例”可填充当前组。

[动作验证记录](docs/validation.md) 说明各项测量和已知偏差。原始录屏、对照视频、编译产物和本地设置不随源码提交。

## 代码和资源

| 路径 | 内容 |
| --- | --- |
| `src/motion.rs`、`src/motion/` | 输入状态、步态、转向、拖动、休息、动作切换和气泡 |
| `src/pose.rs`、`src/model.rs`、`src/raster.rs` | 姿态、角色几何、光栅化和阴影 |
| `src/win.rs`、`src/win/`、`src/playground/` | Windows 原生输入、光标合成、屏幕边缘和交互验证 |
| `panel/`、`defaults.json` | WPF 面板及 168 个配置字段 |
| `cats/`、`thumbnails/`、`examples/` | 内置皮肤、缩略图和自定义示例 |
| `tools/` | 动作图鉴和回放生成脚本 |

## 许可

按 [GNU AGPL-3.0-only](LICENSE) 发布。动作和姿态的部分实现源自 [Mars-Sea/cat-cursor](https://github.com/Mars-Sea/cat-cursor/tree/0ab3c7dc27e9372a9ccd04d651ee9c006cde1974)。详见[来源说明](docs/windows.md#来源与许可证)和[依赖许可](notices/)。
