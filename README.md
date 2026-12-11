# Lepao Killer

**零 Python 依赖的原生 Rust + Tauri v2 校园定向跑桌面工作台（Sotto Fluent UI）**

[![Language](https://img.shields.io/badge/Core-Rust%20%2B%20TypeScript-dea584?logo=rust)](https://github.com/WENlink106795/lepao-killer)
[![Framework](https://img.shields.io/badge/Desktop-Tauri%20v2-24C8DB?logo=tauri)](https://v2.tauri.app/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?logo=windows)](https://github.com/WENlink106795/lepao-killer/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

> **免责声明**：本项目仅用于学习与研究 **Rust/Tauri v2 桌面端开发、Windows 原生 WinRT OCR、空间几何路径规划与拟人运动仿真算法**，不分发任何第三方 APK，严禁用于任何违规或商业代跑用途。

---

## 为什么做这个项目

传统的脚本方案往往依赖本地 Python 环境、ONNXRuntime 与 RapidOCR 模型包——在普通 Windows 电脑上极易遇到 `Microsoft Store python.exe` 占位符报错（退出码 `9009`）、依赖冲突或动辄几百 MB 的打包体积。

**Lepao Killer** 将核心引擎、路网吸附、配速生成、画面识别与三栏地图工作台全部用 **Rust + Tauri v2 + React/TypeScript** 重写：

- **真正零 Python**：单文件 `LepaoKiller.exe`（约 14 MB，LTO + Strip 优化），双击即用，无需装 Python、Conda 或第三方 OCR 运行时。
- **Windows 原生离线 OCR**：直接调用系统内置 WinRT `Windows.Media.Ocr` API 与纯 Rust 像素特征守卫，**0 MB 额外模型体积**。
- **隐私干净、任意校区通用**：不含任何个人路径或特定高校内置数据，首次启动默认落点北京并优先通过用户自身 GPS 定位，支持随时导入通用 `.campus.json` 档案或在线拉取任意城市 OSM 路网。

![Lepao Killer Sotto Workbench](docs/screenshots/workbench-beijing.png)

---

## 核心功能

| 模块 | 能力说明 |
| --- | --- |
| **首次定位、省市区手选与自定义地点** | 启动顶部轻浮条不遮挡地图，支持 **自动定位 (GPS)**、**省 → 市 → 区/县三级手选区域**（内置全国 35 省 / 373 市 / 3,341 区县离线坐标，逐级缩放 `Z7→Z11→Z14`）、**多级地名搜索**（离线区划 + 免 Key ArcGIS + 高德可选 + Nominatim + 自动识别 Windows 系统代理）、**地图右键快捷菜单**（设起点 / 加控制点 / 保存自定义地点 / 复制坐标）与完整自定义地点增删改。 |
| **双层非破坏式路线规划** | 左键加点、拖拽微调、线段中点 `+` 插点、右键删点、`Ctrl+Z/Y` 撤销重做；支持 **折线闭合 / 单路往返 / 6点操场** 三种模式；内置 OSM/Overpass 路网拉取缓存与自动吸附，吸附绕行过大时琥珀色高亮预警，支持单段切换「吸附 / 直线」。 |
| **断点保护与中途改线续跑** | 任意时刻按 `Space` 急停即原子持久化断点；暂停后若修改/拖拽轨迹控制点，地图自动绘出 **绿色虚线归队引导线**，点击「继续沿路巡航」即从当前坐标平滑接入新轨迹，**绝不重置里程或瞬移回起点**。 |
| **4 层拟人随机配速引擎** | 内置 `3'30"~10'30"/km` 安全硬限幅与可自定义区间（默认 `5'20"~6'40"`），提供 **稳健 / 随性 / 渐慢** 三种波形、`>28°` 急弯自动提前减速、实时步频（`spm`）同步与 `48px` 实时配速曲线（Sparkline）。 |
| **360° 摇杆与离线仿真演练** | 内置 **仿真模式**（`1x / 5x / 10x` 倍速），无需安装模拟器即可演练全流程，并支持一键模拟「人脸验证中断 / 暂停」检验零延迟急停与断点恢复；联机支持 360° 浮层摇杆与 `WASD`/方向键接管。 |
| **MuMu12 全自动部署与乐跑 4.3.1 联网安装** | 内置 7 项环境自检（Android 12 实例锁定、ADB 连接与竖屏分辨率、客户端版本、ROOT 状态、Mock Location、设备指纹与传感器）；支持 **一键解析下载网易 MuMu12 64 位离线完整包并自动申请 Windows UAC 管理员静默安装**，以及 **一键联网拉取并严格校验 SHA-256 的步道乐跑 `v4.3.1` (`versionCode=231`) 官方历史锁定包**（内置多节点加速与系统代理自动分流）并自动锁定防更新策略。 |
| **Sotto Fluent 三栏工作台与智能操作提示** | 复刻现代 Fluent Dark/Light 三栏布局与 8 色主题强调色；内置 **交互式新手操作提示弹窗 (`F1`)**、未画线/离线起跑/自动部署实时进度引导弹窗，以及 **全局毛玻璃指针悬浮注释卡片（支持注释浮现时自动隐藏鼠标指针防遮挡、微移即恢复）**。 |

---

## 快速开始

### 方式一：直接下载便携版（推荐，无需环境）

1. 前往 [Releases](https://github.com/WENlink106795/lepao-killer/releases) 下载最新 `lepao-killer-v1.2.2-win64-portable.zip`。
2. 解压至任意目录，双击 **`LepaoKiller.exe`** 启动（Windows 10 / 11 64 位自带 WebView2 运行时）。
3. 首次打开可在引导卡片点击 **`自动定位 (GPS)`** 飞移到当前位置，或直接开启顶栏 **`仿真模式`** 体验完整地图规划、路网吸附、随机配速与断点续跑。
4. 详细图文步骤与 `.campus.json` 校区档案导入说明见 [`使用教程.md`](使用教程.md)。

### 方式二：从源码编译

环境要求：
- **Rust**（stable `x86_64-pc-windows-msvc`）
- **Node.js** 20+ 与 **npm**
- Windows 10/11（需 MSVC 构建工具与 WebView2 运行时）

```powershell
git clone https://github.com/WENlink106795/lepao-killer.git
cd lepao-killer

# 1. 安装前端依赖并编译前端资源
npm ci
npm run build

# 2. 运行 Rust 单元测试（73 项）
cargo test --manifest-path src-tauri/Cargo.toml

# 3. 本地开发模式启动（热重载）
npm run tauri dev

# 4. 构建发布版单文件二进制（启用 LTO + Strip）
cargo build --manifest-path src-tauri/Cargo.toml --release
# 产物位于: src-tauri/target/release/LepaoKiller.exe
```

---

## 命令行诊断模式

同一可执行文件内置 CLI 诊断入口（通过 `AttachConsole` 在终端直接输出，不弹出 GUI 窗口）：

```powershell
# 烟雾自检（验证二进制完整性）
.\LepaoKiller.exe --smoke-test

# 运行 11 场景离线仿真回归套件
.\LepaoKiller.exe --sim

# 执行 MuMu12 环境 7 项自检
.\LepaoKiller.exe --check

# 查看帮助与版本
.\LepaoKiller.exe --help
.\LepaoKiller.exe --version
```

---

## 项目架构

```text
lepao-killer/
├── src/                           # React + TypeScript + Sotto Fluent UI 前端
│   ├── App.tsx                    # 主工作台状态编排与快捷键（Ctrl+1/2/3, Space, Ctrl+Z/Y）
│   ├── api.ts                     # Tauri IPC 桥接与浏览器离线预览桩
│   ├── types.ts                   # 前后端共享类型契约
│   ├── styles/sotto.css           # Fluent Dark/Light 8 色主题样式表
│   └── components/
│       ├── TitleBar.tsx           # 无边框标题栏、连接状态、仿真模式与主题切换
│       ├── LeftRail.tsx           # 定位/GPS、控制点管理、预设路线、校区侧载
│       ├── MapWorkbench.tsx       # 瓦片底图（GCJ-02/WGS-84 对齐）、路径编辑、360° 摇杆
│       ├── RightRail.tsx          # 拟人配速控制、仿真控制台、MuMu12 环境自检
│       └── PaceSparkline.tsx      # 48px 实时配速曲线与阶段指示器
├── src-tauri/                     # Rust 核心后端（Tauri v2）
│   ├── Cargo.toml                 # 依赖与 Release LTO/Strip 配置
│   ├── tauri.conf.json            # Tauri v2 窗口与打包配置
│   ├── data/campuses/
│   │   └── generic_template.campus.json  # 通用校区档案模板
│   └── src/
│       ├── lib.rs                 # 应用状态、Tauri Commands、三级 GPS 定位、运行循环
│       ├── engine.rs              # 巡航运动引擎、零瞬移断点续跑与中途改线归队投影
│       ├── pace_profile.rs        # 4 层拟人随机配速、急弯减速与步频同步
│       ├── routes.rs              # 折线/往返/6点操场生成、控制点编辑与轨迹导出
│       ├── road_snap.rs           # OSM/Overpass 路网拉取缓存、图搜索道路吸附与绕行检测
│       ├── geo.rs                 # WGS-84 / GCJ-02 / BD-09 高精度坐标转换与测地线计算
│       ├── ocr.rs                 # Windows WinRT 原生离线 OCR 与纯 Rust 像素安全守卫
│       ├── mumu.rs                # MuMu12 ADB 控制、GPS 注入与传感器模拟
│       ├── provisioner.rs         # Android 12 7 项自检、UAC 离线静默装 MuMu12 与 SHA-256 联网装乐跑 4.3.1
│       ├── sim.rs                 # 离线仿真驱动与异常事件注入
│       ├── tiles.rs               # 多源地图瓦片异步代理与磁盘缓存
│       ├── campus.rs              # `.campus.json` 校区档案解析与侧载管理
│       ├── storage.rs             # 原子断点持久化、预设路线库与偏好存储
│       └── cli.rs                 # `--smoke-test` / `--sim` / `--check` 终端诊断入口
├── docs/screenshots/              # 工作台实机截图
├── 使用教程.md                    # 面向普通用户的分步使用指南
└── LICENSE                        # MIT License
```

---

## 致谢与开源许可

- 本项目在校园跑自动化思路、MuMu12 联调实践与部分领域概念上参考并致敬了开源项目 [`wmuj/budao-lepao`](https://github.com/wmuj/budao-lepao)（MIT License），在此向原作者及社区贡献者表示感谢。
- 本仓库代码已完全基于 **Rust + Tauri v2 + TypeScript/React** 独立重写，继续以 **[MIT License](LICENSE)** 开源。
