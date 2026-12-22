<div align="center">

# 🌙 LiveMaker WASM

### 让 LiveMaker 游戏在浏览器里重新运行

**用 Rust 从零实现的 LiveMaker 脚本虚拟机，编译为 WebAssembly，手机浏览器即可游玩。**

![Rust](https://img.shields.io/badge/Rust-2021-000000?style=for-the-badge&logo=rust&logoColor=white)
![WebAssembly](https://img.shields.io/badge/WebAssembly-654FF0?style=for-the-badge&logo=webassembly&logoColor=white)
![Android](https://img.shields.io/badge/Built_on-Termux-3DDC84?style=for-the-badge&logo=android&logoColor=white)
![Tests](https://img.shields.io/badge/tests-470_passing-success?style=for-the-badge)
![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=for-the-badge)

*不模拟 Windows，不套壳：直接解释执行游戏的 `.lsb` 脚本。*

</div>

---

## ✨ 亮点

| | 能力 | 说明 |
|---|---|---|
| 🧠 | **脚本虚拟机** | 解析 LSB 二进制，执行跨页面调用、表达式求值、事件回调与定时器 |
| ⏱️ | **虚拟时钟** | `Wait` / `Flip` 按虚拟时间推进，同样的输入得到同样的结果 |
| 🌳 | **对象树** | 组件父子关系、双屏切换、SaveCabinet / LoadCabinet |
| 🖱️ | **触屏操作** | 轻点即左键，长按即右键 |
| 🗃️ | **内存数据库** | 支持游戏的 TSV 数据表 |
| 🚪 | **完整退出流程** | `Terminate` 后先跑工程配置的退出图再停机 |
| 📱 | **手机上开发** | 整个项目可在 Android Termux 里构建和测试 |

## 🏗️ 架构

```mermaid
flowchart LR
    A[🎮 游戏归档] -->|导出| B[📜 LSB 脚本]
    A -->|导出| C[🖼️ 图片与音频]
    B --> D[🔍 解析器<br/>lsb.rs]
    D --> E[⚙️ 虚拟机<br/>vm_project.rs · vm_eval.rs]
    E <--> F[🔌 WASM 接口<br/>wasm_api.rs]
    F <--> G[🌐 网页宿主<br/>index.html]
    C --> G
```

VM 负责**游戏逻辑**，网页宿主负责**画面、声音和输入**。两者只通过 WASM 接口通信。

| 模块 | 职责 |
|---|---|
| `src/lsb.rs` | LSB 格式解析 |
| `src/vm_eval.rs` | 表达式、内置函数、对象与属性 |
| `src/vm_project.rs` | 控制流、Wait/Flip、事件、定时器 |
| `src/memory_db.rs` | 内存数据库 |
| `src/wasm_api.rs` | 浏览器与 Node 调用接口 |
| `index.html` | Canvas 渲染、音频、触控 |

## 🚀 快速开始

### 环境

```bash
pkg install rust nodejs binaryen
rustup target add wasm32-unknown-unknown   # 使用 rustup 时
cargo install wasm-bindgen-cli --version 0.2.130
```

Termux 自带的 `rust` 包不含 `rustup`，请按你的环境准备 `wasm32-unknown-unknown` 目标。

### 构建

```bash
bash tools/build_wasm.sh     # 生成 pkg/（网页）和 pkg-node/
python3 -m http.server 8080  # 打开 http://127.0.0.1:8080
```

### 游戏数据

> [!IMPORTANT]
> 本仓库**不包含任何游戏内容**。你需要拥有游戏本体，在本地生成数据。

```bash
pip install pylivemaker pillow
pkg install ffmpeg                       # 音频转码
python3 tools/prepare.py "/路径/到/游戏目录"   # 也可以直接给 .exe
bash tools/build_wasm.sh
```

一条命令导出脚本、数据表、菜单定义、图片和音频，并从游戏的 `.lpb` 读取启动页与退出页。
只想更新脚本时加 `--skip-media`。脚本会重建 `testdata/lsb` 和 `testdata/txt`。

> [!NOTE]
> Cinema（`.lcm`）只支持 `LiveCinema112`，其他版本的文件会跳过并打印原因。
> 目前只用一款游戏验证过，其他 LiveMaker 游戏可能遇到未实现的命令。

### 排查缺失资源

```bash
python3 tools/assets.py check "/路径/游戏.exe" --log 网页日志.txt   # 列出缺失项
python3 tools/assets.py find  "/路径/游戏.exe" 关键字                # 在归档里搜索
python3 tools/assets.py dump  "/路径/游戏.exe" 关键字                # 原样导出到 raw_dump/
```

## 🧪 测试

```bash
cargo test --release
```

共 470 项，覆盖单元测试和从标题画面出发的路线测试。很多测试依赖本地游戏数据，没有数据时会失败。

## 🗺️ 路线图

- [x] 标题菜单、读档界面、设置与回想界面
- [x] `Wait` 语义对齐、`Terminate` 与退出图
- [x] 左键、右键与长按
- [x] 游戏数据一键导出
- [x] Cinema（`.lcm`）转换器（`LiveCinema112`）
- [ ] 其他版本的 `.lcm`
- [ ] 统一事件队列与键盘事件
- [ ] 指针悬停、回想翻页菜单
- [ ] 按对象树的通用渲染，减少网页端特例
- [ ] 影片与 Cinema 播放状态机

详细的行为对照见 [`docs/runtime-matrix-D.md`](docs/runtime-matrix-D.md)。

## 🙏 致谢

- [**pylivemaker**](https://github.com/pmrowla/pylivemaker)：LSB 格式与语义的重要参考。
- [**CrySirror**](https://github.com/xmoezzz/CrySirror)：LiveMaker 运行时行为的对照实现。

## 📄 许可

代码以 **GPL-3.0-or-later** 发布，第三方声明见 [`NOTICE`](NOTICE)。游戏的图像、音频、脚本和文本归各自权利人所有，不在本许可范围内。

<div align="center">

---

**如果它让一个老游戏重新跑了起来，点个 ⭐ 吧。**

</div>
