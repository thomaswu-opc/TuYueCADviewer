# 图阅 CAD · TuYue CAD

Windows x64 上的 Rust 看图工具。桌面端用于浏览、测量和批注 DWG / DXF，静默命令行用于批量解析、代理对象检查和几何导出。两端共享读取与几何处理代码。

A native Windows CAD viewer and headless DWG/DXF extraction tool written in Rust. Includes a read-only MCP server. The viewer and CLI work locally without a CAD host or a language model.

[看图和测量](VIEWER.md) · [三维视口](ORBIT.md) · [命令行](CLI.md) · [天正 T3](T3.md) · [MCP 接入](MCP.md) · [编译和打包](BUILDING.md)

## 选择入口

| 任务 | 入口 | 操作 |
| --- | --- | --- |
| 打开图纸 | `图阅CAD-Rust.exe` | 拖入 DWG / DXF 或按 Ctrl+O。滚轮缩放，中键平移，F 查看全图 |
| 量长度和面积 | 桌面端 | 用 K 校准已知长度，D 量距离，L 量连续长度，A 量面积 |
| 查看三维构件 | 模型空间 | F4 切换视图，左键拖动旋转，双击指定旋转中心，Shift+D 量空间距离与高差 |
| 批量提取数据 | `CLI\图阅CAD-CLI.exe` | `inspect` 看摘要，`export` 导出单图，`batch` 处理目录，`query` 查询同一份图纸快照 |
| 接入本地工具 | `--mcp --drawing` | 通过标准输入输出对指定图纸提供只读查询。[配置示例](cli-mcp.example.json) |

使用免安装包时先全部解压。直接从源码构建的程序分别叫 `tuyue.exe` 和 `tuyue-cli.exe`。下载 GitHub 的 Source code 得到的是源码，需要先编译。

## 从源码构建

使用 Windows x64、Rust MSVC 工具链、Visual Studio C++ 构建工具及 Windows SDK。在包含 `Cargo.toml` 的目录执行以下命令。

```powershell
cargo build --release --locked --bin tuyue --bin tuyue-cli
```

输出位于 `target\x86_64-pc-windows-msvc\release\`。若使用附带 `vendor` 的离线源码包，把 `--locked` 换为 `--frozen`。构建环境和发布步骤见 [BUILDING.md](BUILDING.md)。

## 静默导出一张图纸

在源码根目录运行下面的 PowerShell 示例。替换图纸路径，输出目录须为新路径。

```powershell
$exe = (Resolve-Path '.\target\x86_64-pc-windows-msvc\release\tuyue-cli.exe').Path
$job = Start-Process -FilePath $exe -ArgumentList 'export "D:\CAD\原图.dwg" "D:\CAD输出\任务001" --strict' -WindowStyle Hidden -Wait -PassThru
$job.ExitCode
```

CLI 默认不弹窗。请检查退出码和输出目录中的 `manifest.json`。开启 `--strict` 后，返回 6 表示结果带有需要复核的告警。批量任务另有 `jobs.jsonl`。字段、退出码和 Python 调用方法见 [CLI.md](CLI.md)。

## 读取范围

- 通过 acadrust 读取图纸。缺少显示缓存的专业对象可能无法展开。请先看代理报告，保留原图及外部参照。离线 T3 转换只处理可完整展开的已识别对象。
- 三维视图展示可读取的几何。平面绘图本身不提供高度，离散曲面和屏幕拾取可能影响测量。单位、比例和关键尺寸需要独立核对。
- 导出的线段、弧线、实例路径及三角面可供下游使用。构件类别、楼层、标高和连接关系仍需另行判定。此项目不自动创建 Revit 或 Blender 模型。
- 常规看图和解析均在本机完成。可选的外部专业软件转换需要用户自行安装并授权相应软件。连接 MCP 客户端时，请确认允许将查询结果交给该客户端。

## 代码导航

| 位置 | 内容 |
| --- | --- |
| [main.rs](src/main.rs) · [cli_main.rs](src/cli_main.rs) · [shared.rs](src/shared.rs) | Windows 图形界面和静默入口、共享模块 |
| [reader.rs](src/reader.rs) · [proxy.rs](src/proxy.rs) · [t3.rs](src/t3.rs) | DWG / DXF 读取、代理图形、T3 预检和转换 |
| [spatial.rs](src/spatial.rs) · [orbit.rs](src/orbit.rs) | 三维几何、实例变换与视口 |
| [headless.rs](src/headless.rs) · [mcp](src/mcp) | 静默任务、JSONL 导出、单图查询和 MCP |
| [tools](tools) | Windows 程序及源码归档、GUI 与 CLI 合并打包 |

## 许可与参与

图阅 CAD 自有代码和文档采用 [MIT 许可证](LICENSE)。第三方依赖保留原许可，详情见 [第三方说明](THIRD_PARTY.md) 和 [依赖清单](DEPENDENCIES.md)。项目独立开发，与文中提到的其他软件厂商无隶属关系。

提交问题或改动前请阅读 [贡献指南](CONTRIBUTING.md)。请勿公开上传真实工程图、客户资料、目录清单或含图纸内容的解析结果。
