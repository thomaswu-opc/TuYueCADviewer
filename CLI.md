# 图阅 CAD CLI 3.4.0

Windows x64 免安装命令行程序。双击不会打开看图窗口。自动化调用时，直接启动 `图阅CAD-CLI.exe`，传入 DWG 或 DXF 路径并等待进程结束。常规命令默认静默，没有进度条、控制台日志、提示框或交互确认。无需安装桌面版、AutoCAD、ODA、Python 或大语言模型。文件解析不启动常驻进程。

若文件可读但图形缺失，请按[样本缺口与告警排查表](CORPUS.md)核对 `warnings`、`drawing.proxy` 和 `drawing.model3d`。报告没有已知告警时，仍需核对工程单位和关键尺寸。

## 一次导出

以下假设解压到 C:\Tools。请替换程序、图纸和输出路径。输出使用**新目录**，同名结果会被保留。PowerShell 示例会等待完成，退出码在 `$job.ExitCode`。

```powershell
$job = Start-Process -FilePath 'C:\Tools\图阅CAD-3.4.0\CLI\图阅CAD-CLI.exe' `
    -ArgumentList 'export "D:\CAD\原图.dwg" "D:\CAD输出\项目-001" --strict' `
    -WindowStyle Hidden -Wait -PassThru
```

建议先看 `项目-001\manifest.json` 中的 `status`、`warnings`、`drawing.source.mmPerUnit`、`drawing.proxy` 和 `drawing.model3d`。文件路径支持中文和空格。图纸原件保持只读。程序采用 Windows 无控制台子系统，脚本应显式等待，不能用窗口是否出现判断处理进度。

Python 调用方可用参数列表传递路径，不需要拼接 shell 命令。

```python
from pathlib import Path
import json, subprocess

exe = Path(r"C:\Tools\图阅CAD-3.4.0\CLI\图阅CAD-CLI.exe")
dwg = Path(r"D:\CAD\原图.dwg")
out = Path(r"D:\CAD输出\项目-002")
job = subprocess.run([str(exe), "export", str(dwg), str(out), "--strict"],
                     creationflags=subprocess.CREATE_NO_WINDOW, check=False)
if job.returncode not in (0, 6):
    raise RuntimeError(f"图纸导出失败，退出码 {job.returncode}")
result = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
if result["status"] == "ok":
    with (out / "geometry.jsonl").open(encoding="utf-8") as stream:
        for line in stream:
            entity = json.loads(line)
            # 按 entity["id"] 和 entity["paths"] 处理图元
```

## 命令

所有位置参数都须单独传递。每个进程只做一次作业，`--mcp` 除外。

| 参数形式 | 结果 |
| --- | --- |
| `inspect 输入.dwg 摘要.json` | 单图摘要、单位、图层和图元数量、代理诊断与三维清单 |
| `export 输入.dwg 新目录` | 一份清单和十份 UTF-8 JSONL 数据。可省略 export |
| `batch 输入目录 新目录 --recursive` | 依次导出目录和子目录中的 DWG、DXF。省略 --recursive 只处理当前层 |
| `query 输入.dwg 请求.json 结果.json` | 读取一次图纸，在同一快照上执行一条或多条只读查询。无需启动 MCP 客户端 |
| `tools 接口.json` | 输出支持的工具定义和 JSON 参数约束。不需要图纸 |
| `--mcp --drawing 原图绝对路径` | 通过标准输入输出提供单图 MCP 服务，等待客户端请求 |
| `--t3-audit 原图.dwg 报告.json` | 预检天正代理的显示缓存 |
| `--t3-export 原图.dwg 新副本.dwg 报告.json` | 对可处理缓存生成新的 T3 副本 |
| `--t3-check 原图.dwg 候选.dwg 报告.json` | 对比原图和候选文件。T3 命令不会启动外部专业软件 |

- `-i` 或 `--input`、`-o` 或 `--output`、`--request` 可代替普通命令的位置参数。示例为 `export -i "D:\CAD\A.dxf" -o "D:\输出\A1"`。
- `--headless`、`--silent` 或 `--quiet` 可显式声明无头和静默。默认已启用。无效参数直接退出，不会转入桌面程序。
- 普通单图命令支持 `--sha256 64位十六进制摘要`。校验当前读取的文件内容，图纸指纹不符会停止处理。原始文件上限为 1 GiB。
- `--strict` 让存在读取告警的作业返回 6，并保留已有输出。适用于下游只接收无告警结果的管线。
- `--stdout` 显式启用一条 UTF-8 JSON 响应，需要调用方重定向标准输出。`inspect`、`query` 和 `tools` 此时可省略结果文件。`export` 和 `batch` 仍须指定新目录。不要和 `--silent`、`--quiet` 混用。`--version`、`--help` 也支持通过已重定向的标准输出读取。
- T3 和 MCP 使用各自的协议、参数及退出码。MCP 的标准输出只用于协议通信，不能重定向到空设备。更多说明见 [MCP.md](MCP.md) 和 [T3.md](T3.md)。

## 退出码和提交顺序

| 退出码 | 普通命令含义 |
| ---: | --- |
| 0 | 处理成功，默认也允许带告警的结果。请读取 status |
| 2 | 参数、选项组合或输出类型错误 |
| 3 | 输入文件、指纹、目录读取或查询请求失败 |
| 4 | 输出已存在、不可写、无法提交文件或缺少请求的输出管道 |
| 5 | 进程初始化或内部处理异常 |
| 6 | 开启严格模式后发现告警，结果可复核 |
| 7 | 批处理至少一张图失败。正常完成的其他结果仍保留 |

`export` 和 `batch` 只创建新目录。单图写完数据后才提交 `manifest.json`。清单 `status` 为 `ok` 或 `warning` 时才可消费数据。出现 `error` 或没有清单时，目录中的数据可能不完整。遇到输出冲突、参数错误、无法落盘或进程被外部终止时，可能没有新报告，先检查本次进程退出码。始终为不同任务提供独立输出路径。

`batch` 先收集并排序输入路径，逐张释放图纸内存。每张图写入一个编号子目录，其清单位于 `000001\manifest.json` 等位置。顶层 `jobs.jsonl` 每行包含输入相对路径、子目录、状态、退出码和告警。普通单图错误不会阻止后续处理。顶层状态为 `partial_failure` 时，按 jobs 清单重试失败的图。扫描跳过目录联接、符号链接等重解析点，避免循环。无法列出输入目录、输出盘写满或进程异常终止等全局错误会影响整批。

## 导出数据

清单版本为 `tuyue.headless.v1`。`export.rows` 中给出每个文件的行数。所有图层都会导出，含关闭或冻结的图层。按 `visible` 或图层状态过滤，不能仅凭文件中存在该图元就判定用户当前可见。

| 文件 | 主要字段和用途 |
| --- | --- |
| `layers.jsonl` | 图层索引、名称、颜色、开关、冻结和原图锁定标记 |
| `geometry.jsonl` | 二维模型空间路径、闭合状态、弧凸度、文字、锚点、图层及完整对象路径。`paths[].knots[].pt` 为原图 XY，`bulge` 作用于从该点出发的段 |
| `proxies.jsonl` | 展开后的代理记录。按 `index` 与二维图元的 `proxyRecord` 关联，核对 `proxy.status`、`proxy.reason` 和缓存诊断 |
| `instances.jsonl` | 已展开的普通图块、嵌套块、MINSERT 行列、父路径、局部到世界变换。纯二维块也保留位置 |
| `objects3d.jsonl` | 三维部分序号、实例路径、图层、范围、线面数量和数据来源。有原生定义时可含 `modelerToWorld` |
| `edges3d.jsonl` | 每行一个三维显示线段，包含 `partIndex` 和两点的 `xyz` |
| `triangles3d.jsonl` | 每行一个三角面，包含 `partIndex` 和三个顶点的 `xyz` |
| `solid-definitions.jsonl` | 每个可解析 SAT/SAB 定义的体、壳、面、边、点数量、曲面类型及定义内部变换 |
| `solid-features.jsonl` | 以 `sourceHandle` 和 `recordIndex` 关联的局部原生几何参数和拓扑引用 |
| `missing3d.jsonl` | 缺少可绘制面和边的专用对象。部分记录仍有原生定义，还应检查清单的数量限制 |

索引从 0 开始。二维 `index` 和三维 `partIndex` 独立。阵列首格沿用原句柄，其他单元附 `[行,列]`。同一个定义可以有多个实例，须按完整路径和本次快照的序号关联。线段及三角面已经是世界坐标，不能再次应用块变换。原生参数在模型内核的局部坐标系中，需使用具体实例的 `modelerToWorld`。未知单位的 `mmPerUnit` 为 null。普通输出不会凭空补尺寸、楼层或构件分类。可参考 [三维精度与限制](ORBIT.md)。

数据覆盖受原图、解析库、代理缓存、外部参照及几何数量上限影响。显示线框、三角面和代理缓存不能证明实体完整。`status=ok` 表示命令处理完成且没有识别到已知告警，不能据此确认设计语义或施工精度。

## 查询和接入

[cli-query.example.json](cli-query.example.json) 可以作为 query 的输入。每条请求由 `name` 和 `arguments` 构成，支持单个对象或 1 至 128 条请求的数组。请求文件最大 1 MiB，使用 UTF-8，允许 BOM。每次查询结果上限 64 MiB，较大的几何集合请用 export。返回的 `results` 与请求顺序一致。查询只接受本地磁盘的图纸，预览工具使用离屏绘图，图片按 `pngBase64` 返回。普通 inspect、export、batch 不请求预览、不生成窗口截图。

[cli-mcp.example.json](cli-mcp.example.json) 给出 MCP 启动参数。请将其中的程序和图纸路径替换为本机绝对路径。服务不搜索当前打开的窗口，也不自动加载你的标注文件。
