# Lepao Killer

**零 Python 依赖的原生 Rust + Tauri v2 校园定向跑桌面工作台（Sotto Fluent UI）**

[![Language](https://img.shields.io/badge/Core-Rust%20%2B%20TypeScript-dea584?logo=rust)](https://github.com/WENlink106795/lepao-killer)
[![Framework](https://img.shields.io/badge/Desktop-Tauri%20v2-24C8DB?logo=tauri)](https://v2.tauri.app/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4?logo=windows)](https://github.com/WENlink106795/lepao-killer/releases)
[![Code Quality](https://img.shields.io/badge/fuck--u--code%20v2.2.1-87.43%2F100-brightgreen)](https://github.com/WENlink106795/lepao-killer#%E4%BB%A3%E7%A0%81%E8%B4%A8%E9%87%8F%E4%BD%93%E6%A3%80fuck-u-code-v221-ast-%E5%AE%9E%E6%B5%8B)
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
| **首次定位、省市区手选与自定义地点** | 启动顶部轻浮条不遮挡地图，支持 **自动定位 (GPS)**、**省 → 市 → 区/县三级手选区域**（内置全国 35 省 / 373 市 / 3,341 区县离线坐标，逐级缩放 `Z7→Z11→Z14`）、**大陆直连可用地名搜索**（离线区划 + 免 Key **Photon** / ArcGIS + 高德可选 + Nominatim + 自动读取 Windows 注册表系统代理）、**地图右键快捷菜单**（设起点 / 加控制点 / 保存自定义地点 / 复制坐标）与完整自定义地点增删改。 |
| **双层非破坏式路线规划与大陆直连吸附** | 左键加点、**拖拽控制点虚线预览（松手提交）**、线段中点 `+` 插点、**右键控制点菜单防误删**、`Ctrl+Z/Y` 撤销重做；支持 **折线闭合 / 单路往返 / 6点操场** 三种模式；内置 **Overpass 多镜像竞速** 与路网平移防抖缓存，本地路网不足时自动切换 **步行 OSRM (`routed-foot`) / 高德步行** 在线吸附，绕行过大时琥珀色高亮预警，支持单段切换「吸附 / 直线」。 |
| **离线区域地图包与瓦片防闪黑引擎** | 工具栏支持按 **当前视野或框选矩形** 估算并后台限速下载 `Z14~Z18` 离线区域地图包（单次上限 `5,000` 张，可随时取消并顺带预取路网）；瓦片代理支持 **指数退避自动重试**、**父/子级瓦片防闪黑兜底**、并发 6 路优先当前屏幕与前端 `512` 张 LRU 缓存。 |
| **断点保护、中途改线与跑步防误操作** | 任意时刻按 `Space` 急停即原子持久化断点；暂停后修改轨迹自动绘出 **绿色虚线归队引导线**，续跑平滑归队 **绝不瞬移回起点**；新增 **巡航/断点瞬移守卫拦截**、**`开始 → 暂停(Space) → 继续` 三态主按钮**、**目标里程失焦/回车提交** 及 **清空控制点与删除预设可撤销 Toast**。 |
| **网络状态徽章与检查更新** | 标题栏实时 **「网络状态」徽章** 分项探测高德底图 / OSM / Overpass / 步行 OSRM / Photon / GitHub 连通性与系统代理分流状态；内置 **GitHub Release 一键检查更新** 与镜像加速 + `SHA-256` 校验便携包下载。 |
| **4 层拟人随机配速与 33Hz 三轴步态波形** | 内置 `3'30"~10'30"/km` 安全硬限幅与可自定义区间（默认 `5'20"~6'40"`），提供 **稳健 / 随性 / 渐慢** 三种波形、`>28°` 急弯自动提前减速、实时步频（`spm`）同步与 `48px` 实时配速曲线；配合 **25~50Hz（默认 33Hz）三轴步态加速度波形与步频相位同步脉冲**，在 MuMu12 网关同步注入重力矢量摆动与支撑峰计步冲量。 |
| **360° 摇杆与离线仿真演练** | 内置 **仿真模式**（`1x / 5x / 10x` 倍速），无需安装模拟器即可演练全流程，并支持一键模拟「人脸验证中断 / 暂停」检验零延迟急停与断点恢复；联机支持 360° 浮层摇杆与 `WASD`/方向键接管。 |
| **MuMu 全自动部署、微信小程序模式与官方 64 位应用安装** | 内置 7 项环境自检（Android 12 实例锁定、ADB 连接与竖屏分辨率、客户端版本、ROOT 状态、Mock Location、设备指纹与传感器）；支持 **「乐跑 4.3.1 独立版 / 校方定制微信小程序」运行目标一键切换**（小程序模式自动核验微信宿主并切为通用验证弹窗 OCR 守卫）；支持 **一键从网易官网下载最新版 MuMu 安装器**，自动配置 **Android 12 + DirectX 渲染模式（兼容微信）**；内置 **一键从官网下载安装最新版 64 位微信 / QQ**（附腾讯模拟器风控提醒），以及 **SHA-256 校验步道乐跑 `v4.3.1` (`versionCode=231`) 官方锁定包**与防更新锁定。 |
| **Sotto Fluent 三栏工作台与智能操作提示** | 复刻现代 Fluent Dark/Light 三栏布局与 8 色主题强调色；内置 **交互式新手操作提示弹窗 (`F1`)**、未画线/离线起跑/自动部署实时进度引导弹窗，以及 **全局毛玻璃指针悬浮注释卡片（支持注释浮现时自动隐藏鼠标指针防遮挡、微移即恢复）**。 |

---

## 快速开始

### 方式一：直接下载便携版（推荐，无需环境）

1. 前往 [Releases](https://github.com/WENlink106795/lepao-killer/releases) 下载最新 `lepao-killer-v1.3.1-win64-portable.zip`。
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

# 1. 安装前端依赖、编译前端资源并运行前端单元测试（24 项）
npm ci
npm run build
npm run test

# 2. 运行 Rust 单元测试（111 项）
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

## 代码质量体检（fuck-u-code v2.2.1 AST 实测）

为确保桌面端核心引擎与前端工作台的长期可维护性，我们在 `v1.3.0` 迭代期间持续遵循按职责拆分的模块化架构并补充全链路单测（Rust `108` 项 + TypeScript `24` 项）。使用 [`fuck-u-code v2.2.1`](https://www.npmjs.com/package/eff-u-code) 全量 AST 静态扫描实测（`111` 个源码文件：Rust `73` + TypeScript `38`）：

- **综合质量评分**：**`87.43 / 100`**（*清新宜人，初闻像早晨的露珠* · 诊断等级：`🌸 偶有异味`）

| 评估维度 | 实测不良率 / 指标 | 体检评语 |
| --- | --- | --- |
| **循环 / 认知复杂度** | `9.1%` / `8.8%` | ✓✓ 结构清晰，不绕弯子 |
| **代码重复度** | `6.8%` | ✓✓ 公共逻辑收敛，表驱动分发 |
| **文件与函数体积** | `5.3%` / `2.3%`（参数 `8.5%`） | ✓✓ 模块短小精悍 |
| **结构与嵌套深度** | `5.3%` / `7.9%` | ✓✓ 浅层早返回，结构优美 |
| **错误处理** | `28.2%` | ✓ 关键 I/O 与进程调用显式校验 |
| **注释比例** | `51.1%`（待补充维度） | ○ 核心协议、锁边界与防坑契约已对齐 |
| **命名规范** | `0.0%` | ✓✓ 命名清晰，无违规 |

本地一行复现验证：
```powershell
fuck-u-code analyze . -l zh -e "dist/**" -e "dist_release/**" -e "target/**" -e "node_modules/**"
```

---

## 项目架构

```text
lepao-killer/
├── src/                                  # React + TypeScript + Sotto Fluent UI 前端
│   ├── App.tsx                           # 主工作台状态编排与快捷键（Ctrl+1/2/3, Space, Ctrl+Z/Y）
│   ├── api.ts                            # Tauri IPC 桥接与离线预览入口
│   ├── geo.ts / types.ts / runState.ts   # 坐标转换、前后端契约与巡航三态状态机
│   ├── mock/                             # 浏览器离线表驱动 Mock 引擎（mockState.ts / mockHandlers.ts）
│   ├── hooks/                            # 快捷键、工作台动作、自动吸附与离线包轮询钩子
│   ├── styles/sotto.css                  # Fluent Dark/Light 8 色主题样式表
│   └── components/
│       ├── TitleBar.tsx / NetworkBadge.tsx # 无边框标题栏、网络状态徽章、仿真模式与主题切换
│       ├── LeftRail.tsx / RightRail.tsx  # 左右侧栏与子面板编排
│       ├── MapWorkbench.tsx              # 瓦片底图（GCJ-02/WGS-84 对齐）、路径编辑、360° 摇杆
│       ├── map/                          # 地图投影、Canvas 绘制、tileLoader LRU/兜底与离线包框选弹窗
│       ├── rail/                         # 省市区级联选点、三态主按钮、配速、自动部署与检查更新
│       ├── PaceSparkline.tsx             # 48px 实时配速曲线与阶段指示器
│       └── GuideModal.tsx / ConfirmModal.tsx / HoverTipOverlay.tsx  # 新手引导、确认弹窗与悬浮批注
├── src-tauri/                            # Rust 核心后端（Tauri v2）
│   ├── Cargo.toml / tauri.conf.json      # 依赖、Release LTO/Strip 与窗口配置
│   ├── data/campuses/
│   │   └── generic_template.campus.json  # 通用校区档案模板
│   └── src/
│       ├── main.rs / lib.rs              # GUI/AttachConsole 双模式入口与模块导出
│       ├── net.rs                        # 统一网络客户端、注册表代理分流与 LEPAO_FORCE_DIRECT 开关
│       ├── app_core/                     # 应用状态、IPC 命令（含 network/offline）、IP 定位与后台监控
│       ├── engine/                       # 巡航运动引擎、零瞬移断点续跑与中途改线归队投影（mod/cruise）
│       ├── pace_profile/                 # 4 层拟人随机配速、急弯减速与步频同步
│       ├── gait_waveform.rs              # 25~50Hz（默认 33Hz）三轴步态加速度波形与支撑峰相位同步
│       ├── routes/                       # 折线/往返/6点操场生成、控制点编辑与轨迹导出（polyline/stadium/active/document/track_io）
│       ├── road_snap/                    # Overpass 多镜像竞速、步行 OSRM、高德步行、双向 A* 吸附与自然化
│       ├── geo.rs                        # WGS-84 / GCJ-02 / BD-09 坐标转换与测地线计算
│       ├── ocr/                          # Windows WinRT 原生离线 OCR 与像素安全守卫（winrt/detectors）
│       ├── mumu/                         # MuMu12 网关/ADB 控制、GPS 注入与 33Hz 传感器馈送（gateway/adb/discovery/feeder）
│       ├── provisioner/                  # Android 12 自检、UAC 装 MuMu12、乐跑 4.3.1 安装与 Release 检查更新
│       ├── sim.rs / cli/                 # 离线仿真驱动与 `--smoke-test` / `--sim` / `--check` 诊断入口
│       ├── tiles/                        # 瓦片退避重试代理、Dark 滤镜、磁盘 LRU 缓存与离线区域包任务
│       ├── campus/                       # `.campus.json` 校区档案解析与侧载管理
│       └── storage/                      # 原子断点持久化、预设路线库、偏好存储与 Photon/三级搜地名
├── docs/screenshots/                     # 工作台实机截图
├── 使用教程.md                           # 面向普通用户的分步使用指南
└── LICENSE                               # MIT License
```

---

## 致谢与开源许可

- 本项目在校园跑自动化思路、MuMu12 联调实践与部分领域概念上参考并致敬了开源项目 [`wmuj/budao-lepao`](https://github.com/wmuj/budao-lepao)（MIT License），在此向原作者及社区贡献者表示感谢。
- 本仓库代码已完全基于 **Rust + Tauri v2 + TypeScript/React** 独立重写，继续以 **[MIT License](LICENSE)** 开源。
