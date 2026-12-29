# 喵步 · MiaoStep

一只跟着鼠标跑的桌面猫，支持 **Windows 和 macOS**。你点一下，它就伸爪拍一下。滚动页面时，它会蜷成球跟着滚。你停下来读东西，它也会收起爪子，找个姿势睡觉。

**[下载最新版本](https://github.com/icradP/MiaoStep/releases/latest)**　·　**[观看 24 秒演示（MP4）](docs/media/miaostep.mp4?raw=1)**　·　[安装和设置](#安装和设置)　·　[参考与致谢](#参考与致谢)

![内置的三只猫，从左到右是小黑喵、哥伦比亚喵和芝麻酥喵](docs/media/cats.png)

## 鼠标一动，小猫就跟上

| 经典跟随 | 点击拍爪 |
| :---: | :---: |
| ![小黑喵小步走近指针，加速追赶，转身折返后站稳](docs/media/follow.gif) | ![小黑喵依次用左爪、右爪和双爪拍击，再连续拍两次](docs/media/click.gif) |
| 慢移时走小步，快移时跑起来。突然换方向，它会刹住再转身。 | 左右键分别挥爪，中键或左右键同按时双爪合拍。 |
| **长按拖动** | **滚轮翻滚** |
| ![芝麻酥喵把双爪贴在指针上，抬起后臀，用后腿推着走](docs/media/drag.gif) | ![哥伦比亚喵随滚轮蜷成球，边滚边移动，最后展开站稳](docs/media/roll.gif) |
| 按住再拖，双爪贴住指针，后腿交替蹬地。松开后收爪站稳。 | 轻拨滚轮翻一圈。连续滚动时可以移动鼠标，带着小猫转弯。 |

[完整视频](docs/media/miaostep.mp4?raw=1) 的后 8 秒还能看到哥伦比亚喵露出肉垫的招牌坐姿，以及芝麻酥喵趴下入睡。演示用喵步的 Rust 引擎回放鼠标轨迹。为了看清动作，画面放大了猫和指针，也缩短了待机等待时间。

## 安装和设置

在 [GitHub Releases](https://github.com/icradP/MiaoStep/releases/latest) 下载对应的 ZIP，完整解压后运行。

| 平台 | 启动 | 打开设置 |
| --- | --- | --- |
| Windows x64 | 解压到可写文件夹，双击 `MiaoStep.exe`。也可以先用 `Preview.cmd` 在窗口里试玩。 | 右键点击系统托盘里的猫咪图标 |
| macOS 14 及以上 | 将 `MiaoStep.app` 拖到“应用程序”后打开。通用版支持 Apple Silicon 和 Intel。 | 右键或按住 Control 点按菜单栏里的猫咪图标 |

小猫所在的透明窗口允许点击穿透。第一次打开设置，可以先试试这几项。

- **角色与常规**　切换猫咪，调整大小、透明度和投影。想让它留在桌角，可以单独暂停跟随。
- **跟随与转向**　分别设置走路时的跟随距离、响应延迟和停下后的待机位置。小猫会绕着指针挪步，站稳后再坐下。
- **动作开关与动作参数**　可单独开关拍击、翻滚和睡觉，调节滚动速度与圈数。跳跃飞扑和黑洞穿梭默认关闭，可以分别开启。
- **待机与休息**　调整多久坐下、伸懒腰、趴下和入睡。也可以恢复每只猫的默认作息。
- **快捷键**　为暂停跟随、隐藏或显示、切换角色绑定按键。默认留空，也可以一键填入推荐组合。

当前源码还支持暂停跟随后让小猫原地看向鼠标，切换跟随时会短暂冒出 `mewo` 气泡。这两项更新晚于 v0.5.0 发布包。

## 鼠标与毛线球

在 **鼠标与毛线球** 将鼠标外观切换到 **毛线球**。轻推鼠标，球面的毛线和图案会随方向滚动。按住不动时，猫会侧过身、抬起前爪搭在球上。拖动时前爪跟着球，后腿继续迈步。

![小黑喵抬起双爪搭住毛线球，推着球前进，松开后站稳](docs/media/yarn.gif)

毛线球默认开启碰撞。切回原生鼠标后可以单独开启 **指针碰撞体积**，调节看不见的碰撞半径。两种设置都只影响猫咪的身体与爪子，点击位置保持不变。

- **桌宠模式** 保留追赶距离、飞扑、黑洞和独立的待机位置。
- **鼠标模式** 让猫紧贴指针，暂时跳过追赶和远距离动作。Windows 对标准系统光标合成一张带猫咪的光标图。macOS 仅在喵步的指针试玩区域使用原生合成光标，跨应用时保留系统指针，并用紧贴指针的小浮层显示猫和球。

在 **毛线球涂装** 里可调球径、线色和绕线密度，直接绘制或导入图片。右键拖动可翻到背面，最多使用 4 个图层。模型可以单独导入和导出为 JSON，换猫不会丢失涂装。以上功能晚于 v0.5.0 发布包。

## 检查和下载更新

在设置面板打开 **软件更新**，或从 Mac 菜单栏、Windows 托盘选择 **检查更新**。更新源固定为 [MiaoStep 的 GitHub Releases](https://github.com/icradP/MiaoStep/releases/latest)，只检查正式版。v0.5.0 发布包尚未包含此功能，首次升级需要手动下载安装。

开启 **自动检查更新** 后，喵步会在启动时和持续运行期间每 24 小时查询一次。发现新版时，Mac 菜单栏或 Windows 托盘会提示。关闭自动检查后仍可手动检查。

点击 **下载更新** 后，喵步会选择当前平台的 ZIP，核对文件大小和 SHA-256。校验通过后点击 **打开所在文件夹**，退出喵步再安装。macOS 将解压出的应用替换旧版。Windows 请完整解压到新文件夹，保留原来的 `settings.json` 和自定义角色。下载不会覆盖正在运行的程序。

<details>
<summary>发布新版本时如何让客户端识别</summary>

使用 `v主版本.次版本.修订号` 标签，将正式版设为 Latest。ZIP 文件名中的版本号省略开头的 `v`，格式分别为 `MiaoStep-{版本号}-macOS-Universal.zip` 和 `MiaoStep-{版本号}-Windows-x64-Portable.zip`。客户端优先使用 GitHub 返回的 SHA-256 摘要，缺失时会读取同一 Release 附带的 `SHA256SUMS.txt`。请在公开版本前上传完整的安装包和校验文件。

</details>

## 画一只自己的猫

在 **角色与常规** 先复制一只猫，再进入 **3D 涂装工坊**。旋转模型，直接在身上画花纹，切换到行走或趴下姿势检查接缝。工坊支持多图层、左右镜像、吸管取色和参考图。保存后就能在桌面上看到新造型。

角色可以导出为 JSON。仓库里有[内置角色](cats/)和[自定义示例](examples/)。在 **指针与动作试玩台** 里，可以预览 24 种动作，也可以试着划选文字或拖动卡片。

## 从源码构建

两端使用同一套 [Rust 桌面控制器](src/desktop.rs)、[动作逻辑](src/motion.rs)、[渲染器](src/model.rs)和[设置面板](ui/)。请使用支持 Rust 2024 的 stable 工具链，在仓库根目录运行以下命令。

**macOS** 需要 Xcode 和命令行工具。默认构建当前架构。通用版和临时目录配置见 [macOS 构建说明](docs/macos.md)。

```sh
./macos/build.sh
open dist/MiaoStep.app
```

**Windows** 需要 PowerShell 7、Rust MSVC x64、Visual Studio C++ 构建工具和 Windows SDK。详见 [Windows 构建与验证](docs/windows.md#从源码构建与验证)。

```powershell
cargo test --release --locked
./tools/package-windows.ps1
```

## 参考与致谢

感谢 [Cat Cursor](https://cat-cursor-xi.vercel.app/) 的原作者 [@bitan_builds](https://x.com/bitan_builds)。把一次点击变成小猫伸爪、把滚轮变成小猫翻跟头，这些小动作正是喵步的灵感起点。欢迎去[原作网站](https://cat-cursor-xi.vercel.app/)体验并支持作者。

感谢 [Mars-Sea / PawCursor](https://github.com/Mars-Sea/PawCursor) 提供的开源实现。喵步的部分姿态和运动代码改写自[这个上游版本](https://github.com/Mars-Sea/PawCursor/tree/0ab3c7dc27e9372a9ccd04d651ee9c006cde1974)，桌面交互也参考了 [PawCursorEnglish](https://github.com/yevhenbalytskyi/PawCursorEnglish)。

喵步采用 [GNU AGPL-3.0-only](LICENSE) 许可。详见[来源与修改说明](docs/windows.md#来源与许可证)、[依赖许可](notices/)和[动作验证记录](docs/validation.md)。
