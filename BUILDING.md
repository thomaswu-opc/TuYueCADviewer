# 编译和打包

以下命令使用 PowerShell，工作目录是解压后包含 `Cargo.toml` 的项目根目录。建议使用路径较短的可写目录。不要把源文件放进原图目录。

## 构建环境

- Windows x64，Rust MSVC 工具链。项目使用 Rust 2024 edition，清单声明最低 Rust 1.95。此发布版本使用 Rust 1.101.0。
- Visual Studio C++ 构建工具、x64 MSVC 链接器及带有 `rc.exe` 的 Windows SDK。若 SDK 在自定义目录，可通过环境变量 `RC` 指定资源编译器路径。
- 归档脚本使用 Python 3.11 或更高版本的标准库。编译程序本身和使用看图功能均无需 Python。

## 构建 GUI 和 CLI

从 GitHub 下载的源码或 `-source.zip` 使用锁定依赖。第一次构建需联网取得 Cargo 依赖，或使用已准备好的本地缓存。

```powershell
cargo build --release --locked --bin tuyue --bin tuyue-cli
```

附带 `vendor/` 的 `-offline.zip` 适合离线环境。保留隐藏的 `.cargo/config.toml` 和 `Cargo.lock`。Rust、MSVC 和 Windows SDK 需要提前安装。

```powershell
cargo build --release --frozen --bin tuyue --bin tuyue-cli
```

默认输出在 `target\x86_64-pc-windows-msvc\release\`。`tuyue.exe` 是桌面端，`tuyue-cli.exe` 是无头静默入口。若设置了 `CARGO_TARGET_DIR`，输出根目录相应改变。`src/bin/probe.rs` 是独立的 DWG 诊断工具，不随两个用户程序分发。它可能将图纸内容打印到终端或写入 `TUYUE_PROBE_DIR` 指定的目录，使用前请确认数据授权。

## 生成源码包

只生成精简源码 ZIP 和校验清单，无需先编译程序。

```powershell
python .\tools\package.py --sources
```

从标准源码准备完整的离线包时，用 Cargo 拉取锁定依赖。请使用全新的暂存目录，避免对已有依赖目录执行 vendor 操作。脚本会读取原始 acadrust 源包及当前工具链附带的许可文件。Rust 的文档组件需包含 `share\doc\rust\licenses`。

```powershell
$rustDocs = Join-Path (rustc --print sysroot) 'share\doc\rust'
cargo fetch --locked
cargo vendor --locked --versioned-dirs .\dist\vendor
python .\tools\package.py --sources --vendor .\dist\vendor --rust-docs $rustDocs
```

若已经解压离线包，直接使用下面的命令即可。原始的 `sources\acadrust-0.6.9.crate` 需要保留。

```powershell
$rustDocs = Join-Path (rustc --print sysroot) 'share\doc\rust'
python .\tools\package.py --sources --vendor .\vendor --rust-docs $rustDocs
```

精简包使用普通注册表配置，离线包启用本地源并禁止 Cargo 联网。两份源码共用同一套程序文件、锁文件和 MIT 许可。依赖按 `.cargo-checksum.json` 的文件列表和 `Cargo.lock` 的包摘要核对，不会收集工作目录中的其他文件。

## 生成 Windows 免安装 ZIP

先编译两个程序。以下示例适用于离线源码根目录。在普通源码目录中，可在上一步准备好依赖后将 `$vendor` 改为 `'.\dist\vendor'`。

```powershell
$rustDocs = Join-Path (rustc --print sysroot) 'share\doc\rust'
$vendor = '.\vendor'
python .\tools\package.py --vendor $vendor --rust-docs $rustDocs
python .\tools\package.py --cli --vendor $vendor --rust-docs $rustDocs
python .\tools\bundle.py --release-dir .\dist
```

前两条 Python 命令分别打包桌面端和静默 CLI。最后一条生成含两个程序、使用手册、MCP 示例、许可和原始 acadrust 源包的免安装 ZIP。合并脚本核对版本、x64 文件头、SHA-256 和两份许可目录，在同名合并包内容不同时停止。更新发行包请另选新的 `--output-dir`。

输出目录默认是 `dist`。发行时可用 `Get-FileHash -Algorithm SHA256` 核对结果。源码 ZIP 和运行版 ZIP 的用途不同。源码包包含构建脚本，运行版解压后即可按 [看图手册](VIEWER.md) 或 [命令行手册](CLI.md) 使用。
