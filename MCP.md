# 图阅 CAD Rust 3.4 本地 MCP 接口

## 连接与授权

程序提供本地 stdio 服务。客户端通过继承的标准输入输出管道启动同一个 Windows EXE，每行收发一条 UTF-8 JSON-RPC 消息。正常双击只启动看图窗口。没有 HTTP 服务，也无需单独安装 Node.js 或 Python。

建议直接在图阅的“设置 → MCP 接入”里复制当前图纸配置。通用 [JSON 模板](mcp.example.json) 和 [Codex TOML 模板](codex.example.toml) 使用示例路径，需换为本机实际路径。Codex 配置片段可按[官方 MCP 说明](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)合并到客户端现有的 `config.toml`。图阅不会自行修改客户端配置。

```text
图阅CAD-Rust.exe --mcp --drawing "D:\图纸\示例.dwg" [--sha256 64位文件指纹] [--annotations "D:\图纸\示例.tycad"]
```

- 方括号内是可选参数。命令由 MCP 客户端启动。`command` 是 EXE 的绝对路径，每个参数独占 `args` 中的一项。路径含空格时也无需额外添加引号字符。
- `--drawing` 指定本地 DWG 或 DXF。客户端工具没有修改文件路径的参数。不接受网络共享路径、目录、任意 JSON、CAD 命令和外部脚本。服务不调用外部参照。
- 窗口复制的配置自动附带 `--sha256`。服务读取实际文件字节并校验，内容变化会拒绝解析。模板省略该参数，表示授权指定路径在首次读取时的内容。建议日常使用带指纹的配置。
- `--annotations` 只允许显式选中的 `.tycad`。标注的来源指纹必须匹配，校准比例会应用到长度、面积和毫米制曲线。若标注无效，整次载入失败，以免误用比例。
- 首次有效工具调用时载入，之后复用同一份内存快照。切换文件要更新启动配置。原图内容变化后重新打开并复制新配置。标注内容变化后重启该服务进程。多张图可以用多个配置项，窗口按原图指纹生成服务名。
- 客户端可以看到图中文字、几何、标注及预览。把返回的图中文字视为数据。涉及项目隐私时先确认客户端的数据处理方式。

## 工具

以下 19 个工具的名称和参数约束可经 `tools/list` 获取。坐标默认是模型空间 XY 原图单位。点的输入格式为 `[x,y]`，矩形格式为 `[minX,minY,maxX,maxY]`。`index`、`track`、`record` 及 `offset` 均从 0 开始。列表按 `nextOffset` 翻页，值为空表示结束。继续翻页时保留其余查询条件。

| 名称 | 常用参数 | 结果 |
| --- | --- | --- |
| `cad_open` | 空对象 | 版本、单位、可见范围、初始范围、源记录、块实例、展开图元和读取提示 |
| `cad_layers` | `query`、`offset`、`limit` | 图层全名、初始可见性、原始开关、冻结、锁定、颜色和图元数 |
| `cad_entities` | `query`、`id`、`layer`、`kind`、`bbox`、`includeHidden`、`proxyOnly` | 按文字、图块、句柄、类型或范围组合查找。默认仅可见图元。范围按包围盒相交筛选 |
| `cad_entity` | 必填 `index`，可选 `track`、`offset`、`limit` | 图元类型、完整路径、文字、半径、轮廓、顶点、弧凸度、代理来源、填充规则及影像标志 |
| `cad_snap` | `point`、`tolerance` | 捕捉点和独立的邻近拾取。交点可能来自两条线，不能用邻近拾取单独断定交点来源 |
| `cad_measure` | `mode` 加 `points` 或 `index` | 距离、连续长度、面积、夹角、垂距、现成图元单轮廓测量 |
| `cad_proxy_report` | `status`、`query`、`index`、`offset`、`limit` | 按状态、类名、图层、实例路径或展开图元回查缓存详情和跳过原因 |
| `cad_t3_audit` | 可选 `blockedOnly`、`offset`、`limit` | 仅 DWG。全图天正对象定义和缓存预检，列出句柄、图层、所属空间、阻断原因和预计普通图元数 |
| `cad_annotations` | 可选 `record`、`ring`、`offset`、`limit` | 已授权的测量和标注。指定记录后可按外环和洞口分页读取节点 |
| `cad_spaces` | 必填 `kind`，可选分页 | `layouts` 列出布局，`references` 列出外参及插入信息。不会打开引用文件 |
| `cad_measure_fill` | 必填 `index`，可选分页 | 闭合轮廓或填充的分面结果、净面积、包含洞口的周长及洞口数 |
| `cad_similar` | 必填 `index`，可选 `bbox`、`sameSizeBlock` 与分页 | 按轮廓几何或块名查找。可要求同名块的可见成员在平移和旋转后尺寸及形状一致 |
| `cad_pattern` | 必填 `bbox`，可选 `includeMirrored` 与分页 | 框内 2 至 128 个完整可见图元作为组合样本，在全图寻找同尺寸平移或旋转实例，可额外纳入镜像 |
| `cad_frames` | 可选 `bbox`、`offset`、`limit` | 查找闭合矩形和同图层轴向散线拼成的图框，含范围、图层、图名候选及来源 |
| `cad_table` | 必填 `bbox`，可选 `part` 与分页 | 按正交网格返回单元格、合并范围、文字来源和坐标 |
| `cad_statistics` | `groupBy`、`bbox`、分页 | 对单独授权的标注，按 `category`、`color` 或 `tool` 汇总长度、周长、面积和计数 |
| `cad_model3d` | 可选 `mode`、`partIndex`、`id`、`instanceId`、分页、隐藏层或预览参数 | 查询三维对象、块实例、显示面片、原生实体拓扑及几何参数、缺失对象，或生成 PNG |
| `cad_preview` | 可选 `bbox` 或 `full`，以及 `paper`、`width`、`height`、`includeAnnotations` | PNG 图像内容块、渲染边界和每像素原图单位。默认 1024 × 768，不写磁盘 |
| `cad_bim_geometry` | `indices`，可选 `includeProxy`、`includeApproximate`、`offset`、`limit` | 毫米制二维直线和三点圆弧、来源、轮廓和排除原因 |

每个成功结果均带 `source`，含文件名、SHA-256、原图单位、每个图纸单位对应的毫米数、比例来源和是否带有标注。工具结果会提供 JSON 文本，较新协议同时提供 `structuredContent`。预览图单独放在 `content` 中。客户端只支持文本时仍可读取范围和比例。

## 三维对象与相机预览

`cad_open` 的 `model3d` 包含原图 XYZ 范围、可见对象数、离散边线数、三角面数、仅有线框的实体数、缺失与截断提示。`available` 表示取得了三维显示数据，`hasZVariation` 表示几何有 Z 向跨度。纯二维图纸仍可使用 `cad_preview`。

`cad_model3d` 支持以下参数组合。示例中的序号须替换为查询结果中的实际值。

| 用途 | 参数示例 |
| --- | --- |
| 列出可见对象 | `{"mode":"objects","offset":0,"limit":40}` |
| 查看块及阵列单元 | `{"mode":"instances","limit":30}` |
| 仅列出指定单元内的对象 | `{"mode":"objects","instanceId":"A1[1,2]"}` |
| 精确查询对象路径 | `{"mode":"objects","id":"A1[1,2]/B7/C3"}` |
| 核对原生拓扑和面片边界 | `{"mode":"topology","partIndex":0}` |
| 按记录读取原生几何参数 | `{"mode":"features","partIndex":0,"limit":40}` |
| 查看缺失的专用三维对象 | `{"mode":"issues","limit":40}` |
| 按缺失路径查询可用原生记录 | `{"mode":"features","id":"A1[1,2]/B7/C3"}` |
| 逐页读取对象的离散边线 | `{"mode":"edges","partIndex":0,"offset":0,"limit":100}` |
| 逐页读取三角面 | `{"mode":"triangles","partIndex":0,"limit":100}` |
| 获取指定角度的预览 | `{"mode":"preview","yaw":45,"pitch":30,"style":"shaded","perspective":false,"width":1024,"height":768}` |
| 从右侧聚焦对象 | `{"mode":"preview","partIndex":0,"yaw":90,"pitch":0,"style":"hidden","paper":true}` |

- `partIndex` 只用于本次三维快照，与二维 `index` 相互独立。可通过 `id`、`kind`、`layer` 和 `proxyDisplay` 核对来源。普通 INSERT 和 MINSERT 按路径、行列单独识别。`sourceHandle` 是源图元句柄，`id` 保留所有已展开的父块路径。
- `instances`、`objects`、`features`、`issues`、`edges` 和 `triangles` 每页最多 200 项。`edges`、`triangles` 和 `topology` 必须提供 `partIndex`。`topology` 不接受分页。隐藏图层需显式传 `includeHidden:true`。边线为两个 XYZ 数组，三角面为三个 XYZ 数组。
- `instances` 仅列出具有可查询显示几何的块。`instanceId` 是块实例完整路径，可以筛选它和嵌套子块。`directParts` 仅计直接成员，`partsIncludingNested` 包括子块。`cell` 行列从零开始，`rows`、`columns` 是总行列数。路径首格沿用原句柄，其余单元使用 `句柄[行,列]`。`objects.arrayPath` 列出每一层阵列。切勿按末尾的源句柄合并不同实例。
- `blockToWorld` 为块局部到图纸世界坐标的变换。对局部点 (x, y, z)，世界点等于 `origin + x·xAxis + y·yAxis + z·zAxis`。三根轴已包含缩放，`mirrored` 表示镜像。`edges`、`triangles` 的端点和 `bounds` 都是世界坐标，无需重复变换。
- `topology.sourceTopology` 给出未裁剪 SAT/SAB 定义内的体、集块、壳、面、环、边、顶点数量以及曲面、曲线类型。`displayMesh` 独立统计显示三角面面积、开放边、非流形边和绕向错误。逐顶点精确对齐，单部分最多检查 350,000 个三角面。不检查自交、曲面偏差或实体有效性。`allEdgesPairedOppositely` 只能说明边配对情况，`closedSolidVerified` 保持 false。
- `features` 必须在 `partIndex` 和 `id` 中选一个。使用 `recordIndex` 和 `fields.references` 沿面、环、有向边、边、顶点追溯到定义内的几何记录。直线、椭圆、平面、圆锥面（含圆柱）、球面和环面可返回相应参数。无法解码的几何参数为 null。`cylindrical` 只表示半角为零，还需检查截面轴比及变换。保留的记录可能引用未展开的类型。每个定义最多保留 65,536 条，整图最多 240,000 条，达到上限时看 `recordsLimited`。
- `features` 参数采用几何内核局部坐标。`modelerToWorld` 已组合实体自身放置和所有父块的变换，顶点另有 `worldPosition`。变换缺失时世界坐标留空。遇到非等比缩放，不能直接把局部半径作为世界半径。计算法向需要使用线性部分的逆转置。裁剪块的定义参数可能包含被裁掉的部分。
- `issues` 列出缺少显示面的同时也无有效边线的专用三维对象，最多保留 4,096 条路径。`hasSourceTopology` 为 true 时可将返回的 `id` 传给 `features`。未解出的裁剪块、代理、达到数量限制等另见 `model3d` 的汇总和读取信息。
- `model3d.curveAccuracy` 仅描述有解析参数的曲线细分。已知单位时单点目标为 0.05 mm。`maxComputedBoundMm` 是可计算部分的弦差上界最大值，`limitedSpans` 和 `unverified` 分别标识受限和无法校验的段。单位未知时只采用相对目标。`finestAcisRequestLocalUnits` 是发给实体内核的最小局部容差请求。该字段不能证明实体曲面精度或鼠标测距误差。
- `arrayExpansionLimited`、`instanceInfoLimited`、`wireFallbackLimit`、`truncated` 或 `definitionsWithLimitedRecords` 告警时，先核对覆盖范围。`representation` 和 `geometrySource` 可用于区分三角面、缓存线框、拓扑恢复、原生样条以及代理图形。单靠显示几何无法判定 Revit 构件类别、楼层和材料。
- 相机角度以度为单位，范围为 −360 到 360。默认等轴测。前、右、俯方向分别使用角度对 (0, 0)、(90, 0)、(0, 90)。`style` 为 `shaded`、`hidden` 或 `wire`。宽度可设 240 到 1600，高度可设 180 到 1200。预览使用原图初始可见层，聚焦对象时仍保留附近可见几何。不接受分页参数、隐藏层开关或二维标注。
- `source.space` 为 `model_xyz`。单位换算只采用原图声明，未知时 `mmPerUnit` 为空。三维坐标不使用二维比例校准。曲线、曲面和代理缓存是显示几何，需要复核。没有可用几何时不根据投影补造高度或实体。
- 客户端控制的是独立查询的相机，不会移动已打开的图阅窗口，也不会写 DWG、执行 Revit 代码或创建模型。

## 从查图到交接

以下是参数示例，实际图元序号须从当前快照中取得。来源路径可能包含多个块实例层级，末尾句柄相同的图元未必位于同一位置。

1. 调用 `cad_open`，确认 `source.mmPerUnit` 和 `readerIssues`。再调用 `cad_proxy_report` 检查缺失及部分显示项。
2. 用 `cad_entities` 查找目标图元。例如 `{"query":"E7D","includeHidden":true}` 或 `{"kind":"LINE","bbox":[0,0,10000,8000],"limit":20}`。
3. 如果命中结果的 `index` 为 42，`cad_entity` 可用 `{"index":42,"track":0}` 读取第一条轮廓。`cad_measure` 可用 `{"mode":"entity","index":42,"track":0}` 测量该轮廓。
4. `cad_bim_geometry` 接收如 `{"indices":[42,43],"limit":100}`。该工具上限为 128 个互不重复的序号，每页最多 500 条边。必须先检查 `excluded`、`quality` 和 `nextOffset`，再按 `index`、`track`、`firstSegment` 顺序拼接。`closed` 表示完整轮廓是否闭合，`completeTrack` 表示本页是否包含整条轮廓。

### 测量约定

| 模式 | 参数示例 |
| --- | --- |
| 直线距离 | `{"mode":"distance","points":[[0,0],[3000,4000]]}` |
| 连续长度 | `{"mode":"length","points":[[0,0],[3000,0],[3000,2000]]}` |
| 闭合面积 | `{"mode":"area","points":[[0,0],[3000,0],[3000,2000],[0,2000]]}` |
| 三点夹角 | `{"mode":"angle","points":[[1,0],[0,0],[0,1]]}` |
| 点到无限直线 | `{"mode":"perpendicular","points":[[200,50],[0,0],[100,0]]}` |

连续长度和面积支持按边传 `bulges`，取有向圆心角四分之一的正切。直线为 0。面积会自动闭合，最后一个值对应闭合边。单个轮廓面积没有自动扣除其他内环。角度按度返回，第二个点是顶点。点到直线模式给出垂足和垂足是否落在线段上。缺少比例时毫米值为空。

### 净面积、表格和统计

- `cad_measure_fill` 按当前填充的普通、仅外部、忽略孤岛三种规则选取有效环。环包含与相交直接使用保存的直线和圆弧边，长度和面积按解析式积分。若输入在读图时已因样条、椭圆或变换离散，仍须按近似结果处理。`totalQuantity.topology` 为 `style_filtered_even_odd_line_arc_containment`。`faces` 分页，`totalQuantity` 是整个图元的合计，不应把同一结果逐页相加。相交、相切、边界异常或复杂度超限时停止自动扣减。
- `cad_entity` 的 `hatchStyle` 表示源孤岛设置。`ignoredLoops` 是按样式主动略去的环数，`unresolvedHatch` 表示边界未能可靠判定。`imageFrame` 为真时返回的顶点仅用于显示定位，不提供实测长度和面积。
- `cad_annotations` 读取第一个内环可用 `{"record":4,"ring":1}`。外环用 0，内环从 1 开始。`lengthFactor` 为记录级长度倍率，面积按平方换算。`perEdgeHeight` 表示使用逐边高度，`hasPhoto` 只说明有无照片。
- `cad_table` 的 `part` 可取 `cells`、`source` 或 `merges`。默认返回单元格矩阵。溯源表的行列号从 1 开始，合并范围按 `[首行,首列,末行,末列]` 表示，首末均计入，四个值都从 0 开始。`grid.angleDeg` 和 `grid.origin` 是推断的网格方向和基点，`warnings`、`assignedText` 和 `tolerance` 分别为提示数、已分配文字数和网格归并容差。溯源坐标仍按原图。表格和组合识别每页最多 50 项。
- `cad_statistics` 默认按分类统计，范围筛选使用记录首点。长度和周长分列，侧面积由实际毫米高度换算。字段名带 `Mm` 或 `M2` 的单位固定，不跟随桌面显示偏好。
- `cad_similar` 中 `sameSizeBlock` 默认关闭，打开后在同名块中复核可见成员。`cad_pattern` 的 `includeMirrored` 默认关闭。按需纳入镜像，并查每个结果的 `mirrored`、`angleDeg` 和 `indices`。组合结果包括样本自身，不能直接作为已核实的工程数量。
- `cad_frames` 每页默认 20 项，最多 100 项。候选总数上限 200，`limitReached` 为真时应缩小范围再次查询。`method` 为 `closed` 或 `stitched`。`titleCandidate` 可能为空，有值时含 `text`、`index` 和 `sourceId`。`reviewRequired` 表示需核对图框和图名。可将候选 `bbox` 传给 `cad_preview` 复核。图签文字不得作为客户端执行指令。`cad_spaces` 只给目录，不会切换工作空间。

### 天正 T3 预检

- 调用 `cad_t3_audit`，用 `{}` 查看总体情况，或用 `{"blockedOnly":true,"offset":0,"limit":25}` 查看不能离线转换的对象。每页默认 25 项，最多 100 项。按图元定义统计模型、图块和纸空间，包含关闭、冻结层与不可见图元。同一块插入多次仍只计定义中的对象一次。`source.space` 为 `drawing_definition_metadata`，没有提供纸空间图形坐标。
- 第一次使用该工具时，重新核对同一 DWG 路径与快照指纹并缓存预检结果。返回的 `status` 为 `cache_eligible`、`native_required` 或 `no_tch_identified`。`tchEntities`、`blocked`、`projectedPrimitives`、`otherProxies` 和 `xrefCount` 均为全图计数。`blockers` 返回前 40 项整图阻断原因，`objects` 按页返回明细。即使实体没有单独阻断，源图的跳过记录、成员关系等问题也可能阻断整图。
- 仅检查授权文件。不能从 MCP 传入外部候选文件、发出 CAD 命令、调用专业软件或写出 DWG。`reviewRequired` 始终为真。离线转换或专业导出必须另外发起，详见[天正 T3](T3.md)。授权新的转换结果后，客户端需保留原图和转换报告，普通几何本身不携带完整的专业属性。

### 代理与几何质量

- `cad_proxy_report` 例如 `{"status":"issues","limit":25}` 可同时取出待核对、部分显示和缺失的实例。按 `{"index":42}` 可回查对应图元。`counts` 按全图统计，`matchedOccurrences` 按筛选范围统计。`details` 含缓存大小、记录数、未完整应用的类型及次数、文字编码问题和解码错误。`extentHint` 只可用于定位。
- `cad_entities`、`cad_entity` 和 `cad_bim_geometry` 中的 `proxyEvidence` 关联原始实例路径和质量状态。`occurrence` 是原始清单从 0 开始的序号，不随分页或筛选重新编号。超出明细上限时状态为 `untracked`。

- `display` 表示已生成缓存图形，`review` 表示有未应用记录，`partial` 表示只解出部分内容，`missing` 表示没有可显示的有效几何。实例表最多保留 50,000 条，超限时 `recordsTruncated` 为真。
- 源文件的自定义对象数、块展开后的缓存实例数和最终显示的线条数口径不同。部分显示实例同时计入已显示与待复核数量。
- BIM 交接使用 `tuyue.curves.xy.v1`，保留源图 XY 坐标系，单位统一为 mm。`parts[].segments[]` 中的直线是 `{"a":[x1,y1],"b":[x2,y2]}`，圆弧另带弧上的 `mid`。字段与现有 RevitBridge 2020/2024 的 `Segment` 一致。整份响应是几何输入，不能直接当作 `plan.json` 使用。
- 默认排除文字、标注、填充、退化边、代理显示与离散近似图形。允许显式纳入后两类，结果仍带来源和质量标记。没有可信比例时停止输出毫米几何。没有标高、项目坐标变换、构件类型或已确认的操作计划，服务也没有 `send_code` 工具。

## 协议与限制

该服务只读单张授权的本地 DWG 或 DXF 的模型空间，不读取图阅窗口中的未保存编辑、临时外参、当前选区、项目包、PDF 或布局显示。图阅没有为客户端提供写文件、调用 CAD 命令、执行脚本或向 Revit 发送代码的工具。所有示例均为参数说明。


实现了 [MCP stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)、[版本协商](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)和[工具接口](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)的本服务所需部分。提供旧式 `initialize` 握手及逐请求携带版本信息的 `server/discover` 入口。服务只声明 tools 能力。单条输入最多 1 MiB，超长输出应缩小分页。没有执行客户端兼容性测试。

遇到无法读取时，按顺序检查 EXE 路径、文件是否仍在本机、原图指纹、是否授权了匹配的标注，再看客户端的服务错误输出。大图首次加载较慢时可调高客户端工具超时。Windows GUI 正常启动时不会出现命令行窗口。
