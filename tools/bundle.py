"""Assemble the Windows portable distribution from the two published ZIPs.

Python 3.11+, standard library only. Does not launch the application, run
drawings or scan the release directory. All inputs are explicitly selected.
"""
from __future__ import annotations

import argparse
from hashlib import file_digest, sha256
import json
from pathlib import Path, PureWindowsPath
import re
import struct
from tempfile import TemporaryDirectory
import tomllib
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

PROJECT = Path(__file__).resolve().parents[1]
GUI = "图阅CAD-Rust.exe"
CLI = "图阅CAD-CLI.exe"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def hash_file(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def digest(data):
    return sha256(data).hexdigest()


def read_text(archive, name):
    return archive.read(name).decode("utf-8-sig").replace("\r\n", "\n")


def windows_text(text):
    return (text.strip() + "\n").replace("\n", "\r\n").encode("utf-8-sig")


def quick_start(version):
    return windows_text(fr"""
图阅 CAD {version}    |    Windows x64 免安装版

打开图纸

  1. 先把 ZIP 全部解压到可写的文件夹。
  2. 双击「{GUI}」，按 Ctrl+O 选择 DWG 或 DXF。
     也可以直接把图纸拖到这个程序图标上。

  普通看图无需另外安装 AutoCAD、ODA 或 Python，也无需启动 CLI 或 MCP。

浏览和测量

  滚轮缩放，中键拖动平移。按 F 查看全图，Ctrl+F 查文字。
  按 D 量两点距离，L 量连续长度，A 量面积。按 Esc 取消操作。
  先看图纸单位。比例不明时按 K 用已知尺寸校准，再核对另一处尺寸。
  按 F4 切换三维视图，左键拖动旋转，双击设旋转中心，Home 恢复视图。
  在三维视图按 Shift+D 量空间距离和高差。平面图纸不会自动生成高度。
  Ctrl+S 保存独立标注文件。请保留原图和外部参照，转换时使用副本。

批量处理和接入

  「CLI\{CLI}」供命令行或脚本调用，默认静默，双击不会出现看图窗口。
  打开「CLI\快速使用.txt」查看一次导出、批量导出和退出码说明。
  「帮助」内的 README.md、ORBIT.md、T3.md、CLI.md 和 MCP.md
  分别介绍看图量算、三维视口、天正转换、命令行和本地接口，可用记事本打开。

转发和核对

  请转发原始 ZIP。使用后的目录可能生成 TuYueCAD.settings.json，
  里面有显示设置和最近打开的文件路径。请勿把个人工作目录一起发出。
  图阅 CAD 采用 MIT 许可。「第三方」内含图阅许可、依赖声明和 acadrust 源包。
  转发时请完整保留。

  本包未做运行验收。历史样图的读取结果和已知缺口见「帮助\CORPUS.md」。
  遇到自定义对象、代理缓存缺失或单位不明时，
  请结合原图复核显示和测量结果，确认后再用于工程量或建模。
""")


def cli_start():
    return windows_text(fr"""
图阅 CAD CLI    |    无头静默调用

在文件资源管理器里打开当前 CLI 文件夹，在地址栏输入 powershell 后回车。
将下面命令里的图纸和输出路径改为你的路径。输出目录必须尚不存在。
运行一次导出时，将以下三行一起粘贴到 PowerShell。

$exe = (Resolve-Path -LiteralPath '.\{CLI}').Path
$job = Start-Process -FilePath $exe -ArgumentList 'export "D:\CAD\原图.dwg" "D:\CAD输出\任务001" --strict' -WindowStyle Hidden -Wait -PassThru
$job.ExitCode

批量导出一个目录和它的子目录

$exe = (Resolve-Path -LiteralPath '.\{CLI}').Path
$job = Start-Process -FilePath $exe -ArgumentList 'batch "D:\CAD" "D:\CAD输出\批次001" --recursive --strict' -WindowStyle Hidden -Wait -PassThru
$job.ExitCode

如何判断结果

  CLI 默认不打开窗口，不弹出提示。请等待进程结束，检查本次退出码。
  0 表示命令完成，6 表示严格模式下存在告警，7 表示批次中有图纸失败。
  2、3、4、5 分别表示参数、输入、输出或内部处理错误。
  单图查输出目录的 manifest.json，批量另查 jobs.jsonl 和每张图的清单。
  没有本次清单、清单报错或存在未复核的告警时，先不要把结果交给下游。
  重新导出请换一个新的目录名，已有结果不会被覆盖。

  详细参数、Python 示例及 JSONL 字段见上一级「帮助\CLI.md」。
  如有代理图形缺失、单位未知或图形为空，请查看「帮助\CORPUS.md」。
  同一帮助文件夹中有 cli-query.example.json 和 cli-mcp.example.json。
  接入 MCP 需把配置中的程序和图纸路径改为本机实际绝对路径。
  --mcp 模式通过标准输入输出等待客户端请求，请勿丢弃协议输出。
""")


def check_release(folder, archive, exe, version):
    name = Path(exe).stem
    zip_name = f"{name}-Windows-x64.zip"
    report = (folder / f"{name}-SHA256.txt").read_text("utf-8-sig")
    hashes = {file: value for value, file in
              (line.split("  ", 1) for line in report.splitlines() if line.strip())}
    require(hash_file(folder / zip_name) == hashes[zip_name], f"ZIP mismatch: {zip_name}")
    require(len(set(archive.namelist())) == len(archive.namelist()), "Duplicate release member")
    data = archive.read(exe)
    require(digest(data) == hashes[exe], f"EXE mismatch: {exe}")
    if (folder / exe).exists():
        require(hash_file(folder / exe) == hashes[exe], f"Loose EXE mismatch: {exe}")
    require(read_text(archive, "SHA256.txt").strip() == f"{hashes[exe]}  {exe}",
            f"Internal checksum mismatch: {exe}")
    # Check x64, the Windows subsystem, and the fixed file version without running either EXE.
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    require(data[:2] == b"MZ" and data[pe:pe+6] == b"PE\0\0\x64\x86" and
            struct.unpack_from("<H", data, pe+24+68)[0] == 2, f"Unexpected PE: {exe}")
    major, minor, patch = map(int, version.split("."))
    fixed_info = struct.pack("<II4H", 0xFEEF04BD, 0x10000, minor, major, 0, patch)
    require(fixed_info in data, f"Version mismatch: {exe} vs {version}")
    return data


def third_party(gui, cli):
    def notices(z):
        return {n for n in z.namelist() if n.startswith(("licenses/", "sources/"))}

    lock = tomllib.loads((PROJECT / "Cargo.lock").read_text("utf-8"))
    dep, = (p for p in lock["package"] if p["name"] == "acadrust")
    source = f"sources/acadrust-{dep['version']}.crate"
    files = notices(gui)
    require(files == notices(cli) and "licenses/README.md" in files, "Notices differ")
    require({n for n in files if n.startswith("sources/")} == {source}, "Unexpected sources")
    require(digest(gui.read(source)) == dep["checksum"], "acadrust checksum mismatch")
    for path in sorted(files):
        data = gui.read(path)
        require(data == cli.read(path), f"Conflicting third-party file: {path}")
        yield f"第三方/{path}", data


def manuals(gui, cli, top):
    """Bundle the public user guides only. Keep all local links resolvable."""
    guides = ["VIEWER.md", "T3.md", "ORBIT.md", "MCP.md", "CLI.md", "CORPUS.md",
              "mcp.example.json", "cli-mcp.example.json", "cli-query.example.json",
              "codex.example.toml"]
    docs = {}
    for name in guides:
        body = gui.read(name)
        require(body == cli.read(name), f"Conflicting manual: {name}")
        docs["README.md" if name == "VIEWER.md" else name] = body
    for name, body in docs.items():
        text = body.decode("utf-8-sig")
        if name.endswith(".md"):
            for ref in re.findall(r"\]\(([^)]+)\)", text):
                if not ref.startswith(("#", "https://", "http://")):
                    require(ref.split("#")[0] in docs, f"{name}: broken link {ref}")
        elif name.endswith(".json"):
            json.loads(text)
        elif name.endswith(".toml"):
            tomllib.loads(text)
        yield f"帮助/{name}", body


def check_names(files, top):
    seen = set()
    for tail, data in files.items():
        path = top + "/" + tail
        for part in path.split("/"):
            require(part and part.rstrip(" .") == part and not PureWindowsPath(part).is_reserved()
                    and not re.search(r'[\\:*?"<>|\x00-\x1f]', part), f"Invalid ZIP path {path}")
        require(path.casefold() not in seen, f"Duplicate filename {path}")
        seen.add(path.casefold())
        if tail in (GUI, "CLI/" + CLI):
            continue
        require(not tail.casefold().endswith((".exe", ".ps1", ".dll", ".cmd", ".lnk", ".bat",
                                              ".dwg", ".dxf", ".pdf", ".xlsx", ".rs", ".settings.json")),
                f"Unexpected distribution file {path}")
        if not tail.startswith("第三方/"):
            content = data.decode("utf-8-sig")
            require(not re.search(r"(?i)[a-z]:\\+Users\\+|(?:/home/|/Users/)|\.cargo\\+registry\\+", content),
                    f"Internal text in {path}")


def bundle(folder, output):
    version = tomllib.loads((PROJECT / "Cargo.toml").read_text("utf-8"))["package"]["version"]
    require(re.fullmatch(r"\d+\.\d+\.\d+", version), "Expected a numbered release")
    top = "图阅CAD-" + version
    base = top + "-Windows-x64-免安装"
    output.mkdir(parents=True, exist_ok=True)
    result, checksum = output / (base + ".zip"), output / (base + "-SHA256.txt")
    with ZipFile(folder / (Path(GUI).stem + "-Windows-x64.zip")) as gui, \
            ZipFile(folder / (Path(CLI).stem + "-Windows-x64.zip")) as cli:
        files = {GUI: check_release(folder, gui, GUI, version),
                 "先读我.txt": quick_start(version),
                 "CLI/" + CLI: check_release(folder, cli, CLI, version),
                 "CLI/快速使用.txt": cli_start()}
        for legal in ("LICENSE", "THIRD_PARTY.md", "DEPENDENCIES.md"):
            document = gui.read(legal)
            require(document == cli.read(legal), f"Conflicting legal file: {legal}")
            files["第三方/" + legal] = document
        files.update(manuals(gui, cli, top))
        files.update(third_party(gui, cli))
        stamp = max(gui.getinfo(GUI).date_time, cli.getinfo(CLI).date_time)
    files["帮助/程序校验值.txt"] = windows_text(
        "SHA-256    相对于解压后主程序所在的文件夹\n\n" +
        "\n".join(f"{digest(files[f])}  {f}" for f in [GUI, "CLI/" + CLI]))
    check_names(files, top)
    with TemporaryDirectory(dir=output, prefix=".tuyue-bundle-") as work:
        tmp = Path(work) / result.name
        with ZipFile(tmp, "x") as z:
            for name, data in files.items():
                info = ZipInfo(top + "/" + name, date_time=stamp)
                info.create_system = 0
                info.external_attr = 0x20  # Windows archive bit; no links or host-specific attributes.
                method = ZIP_STORED if name.endswith(".crate") else ZIP_DEFLATED
                z.writestr(info, data, compress_type=method, compresslevel=9)
        with ZipFile(tmp) as z:
            require(z.namelist() == [top + "/" + tail for tail in files], "ZIP listing mismatch")
            for name, data in files.items():
                # Reading all members checks CRC as well as comparing their bytes.
                require(z.read(top + "/" + name) == data, f"Corrupt member {name}")
        value = hash_file(tmp)
        sidecar = Path(work) / checksum.name
        sidecar.write_text(f"{value}  {result.name}\n", encoding="utf-8")
        # Preserve any different earlier release; publishing a new version is explicit.
        for new, final in [(tmp, result), (sidecar, checksum)]:
            if final.exists():
                require(hash_file(new) == hash_file(final), f"Different release exists: {final}")
        for new, final in [(tmp, result), (sidecar, checksum)]:
            if not final.exists():
                new.rename(final)
    print(result)
    print(f"{len(files)} files, {result.stat().st_size:,} bytes, {sum(map(len, files.values())):,} unpacked")
    print("SHA256", value)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release-dir", type=Path, default=PROJECT / "dist")
    parser.add_argument("--output-dir", type=Path)
    options = parser.parse_args()
    bundle(options.release_dir, options.output_dir or options.release_dir)
