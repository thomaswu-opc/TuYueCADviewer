"""Build source kits or package compiled Windows binaries. Python 3.11+.

Nothing in this script runs an application or a drawing. Release inputs are
selected explicitly to avoid publishing local CAD files or user settings.
"""
from __future__ import annotations

import argparse
from hashlib import file_digest, sha256
from pathlib import Path, PurePosixPath
from tempfile import TemporaryDirectory
import json
import os
import re
import tomllib
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

PROJECT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((PROJECT / "Cargo.toml").read_text("utf-8"))["package"]["version"]
LOCK = tomllib.loads((PROJECT / "Cargo.lock").read_text("utf-8"))["package"]
PACKAGES = [p for p in LOCK if p.get("source", "").startswith("registry+")]
LEGAL = ["LICENSE", "THIRD_PARTY.md", "DEPENDENCIES.md"]
USER_FILES = ["VIEWER.md", "CLI.md", "CORPUS.md", "ORBIT.md", "T3.md", "MCP.md", "mcp.example.json",
              "codex.example.toml", "cli-query.example.json", "cli-mcp.example.json"]
SOURCE = [".gitignore", ".gitattributes", ".cargo/config.toml", "README.md", "BUILDING.md",
          "CONTRIBUTING.md", "Cargo.toml", "Cargo.lock", "build.rs", "TuYue.ico",
          "tuyue.rc", "tuyue.manifest", "tuyue-cli.rc", "tuyue-cli.manifest",
          "tools/package.py", "tools/bundle.py"] + USER_FILES + LEGAL
OFFLINE = """
# Offline kit
[source.crates-io]
replace-with = "tuyue-vendor"

[source.tuyue-vendor]
directory = "vendor"

[net]
offline = true
"""


def ident(item):
    return f"{item['name']}-{item['version']}"


def hash_file(path):
    with path.open("rb") as f:
        return file_digest(f, "sha256").hexdigest()


def checked(path, expected):
    data = path.read_bytes()
    if sha256(data).hexdigest() != expected:
        raise ValueError(f"SHA-256 mismatch: {path}")
    return data


def sources():
    for name in SOURCE:
        yield name
    for p in sorted((PROJECT / "src").rglob("*.rs")):
        if p.is_symlink() or not p.resolve().is_relative_to(PROJECT / "src"):
            raise ValueError(f"External source path: {p}")
        yield p.relative_to(PROJECT).as_posix()


def add_sources(z, prefix, offline):
    for name in sources():
        file = PROJECT / name
        if file.is_symlink() or not file.resolve().is_relative_to(PROJECT):
            raise ValueError(f"External file: {file}")
        if name == ".cargo/config.toml":
            cfg = file.read_text("utf-8").split("# Offline kit")[0].rstrip() + "\n"
            z.writestr(prefix + name, cfg + (OFFLINE if offline else ""))
        else:
            z.write(file, prefix + name)


def add_vendor(z, base, prefix):
    """Copy only locked, checksummed files from cargo vendor --versioned-dirs."""
    for item in PACKAGES:
        package = ident(item)
        folder = base / package
        checksum = folder / ".cargo-checksum.json"
        manifest = checksum.read_bytes()
        checks = json.loads(manifest)
        if checks.get("package") != item["checksum"] or "Cargo.toml" not in checks["files"]:
            raise ValueError(f"Dependency does not match Cargo.lock: {package}")
        root = prefix + "vendor/" + package + "/"
        z.writestr(root + checksum.name, manifest)
        for relative, expected in sorted(checks["files"].items()):
            name = PurePosixPath(relative)
            if (not relative or name.is_absolute() or name.as_posix() != relative
                    or ".." in name.parts or ":" in relative or "\\" in relative):
                raise ValueError(f"Invalid path in {package}: {relative}")
            file = folder / relative
            if file.is_symlink() or not file.resolve().is_relative_to(folder.resolve()):
                raise ValueError(f"External dependency path: {file}")
            z.writestr(root + relative, checked(file, expected), compresslevel=3)


def cargo_home():
    return Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))


def registry_folder():
    for folder in sorted((cargo_home() / "registry" / "src").glob("*")):
        if all((folder / ident(p) / "Cargo.toml").is_file() for p in PACKAGES):
            return folder
    raise FileNotFoundError("No complete registry. Run cargo fetch --locked or pass --vendor.")


def original_crate(item, registry):
    filename = ident(item) + ".crate"
    paths = [PROJECT / "sources" / filename]
    if registry.parent.name == "src":
        paths.append(registry.parents[1] / "cache" / registry.name / filename)
    paths.extend(sorted((cargo_home() / "registry" / "cache").glob("*/" + filename)))
    for path in paths:
        if path.is_file():
            return filename, checked(path, item["checksum"])
    raise FileNotFoundError(f"Provide the unmodified crate at sources/{filename}")


def add_notices(z, registry, rust_docs, prefix=""):
    notice_prefixes = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE",
                       "THIRD_PARTY_NOTICES", "UNLICENSE")
    for item in PACKAGES:
        package = ident(item)
        folder = registry / package
        manifest = tomllib.loads((folder / "Cargo.toml").read_text("utf-8"))["package"]
        if (manifest["name"], manifest["version"]) != (item["name"], item["version"]):
            raise ValueError(f"Incorrect package metadata: {folder}")
        for entry in sorted(folder.iterdir()):
            if not entry.name.upper().startswith(notice_prefixes):
                continue
            for file in [entry] if entry.is_file() else sorted(entry.rglob("*")):
                if file.is_file() and file.resolve().is_relative_to(folder.resolve()):
                    z.write(file, f"{prefix}licenses/{package}/{file.relative_to(folder).as_posix()}")
        if item["name"] == "acadrust":
            filename, data = original_crate(item, registry)
            z.writestr(prefix + "sources/" + filename, data, compress_type=ZIP_STORED)
    if not (rust_docs / "licenses").is_dir():
        raise FileNotFoundError("Supply the Rust documentation directory with --rust-docs.")
    for f in sorted((rust_docs / "licenses").glob("*")) + sorted(rust_docs.glob("COPYRIGHT*")):
        if f.is_file():
            z.write(f, prefix + "licenses/rust/" + f.name)
    z.writestr(prefix + "licenses/README.md",
               "# Third-party notices\n\nSee [dependency inventory](../DEPENDENCIES.md) "
               "and [distribution notes](../THIRD_PARTY.md). "
               "The unmodified acadrust source archive is in the adjacent sources directory.\n")


def check_zip(path):
    with ZipFile(path) as z:
        names = z.namelist()
        if not names or len(names) != len({name.casefold() for name in names}):
            raise ValueError(f"Missing or duplicate archive entries: {path}")
        bad = z.testzip()
        if bad:
            raise ValueError(f"Invalid archive entry: {bad}")


def create_zip(output, name, populate):
    with TemporaryDirectory(dir=output, prefix=".tuyue-") as temp:
        path = Path(temp) / name
        with ZipFile(path, "x", ZIP_DEFLATED, compresslevel=8, strict_timestamps=False) as z:
            populate(z)
        check_zip(path)
        checksum = hash_file(path)
        size = path.stat().st_size
        os.replace(path, output / name)
    print(f"{name}    {size:,} bytes", flush=True)
    return f"{checksum}  {name}"

def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--sources", action="store_true", help="Package both program sources without binaries")
    ap.add_argument("--cli", action="store_true", help="Package the silent CLI instead of the viewer")
    ap.add_argument("--binary", type=Path, help="Override the compiled Windows binary location")
    ap.add_argument("--output", type=Path, default=PROJECT / "dist")
    ap.add_argument("--registry", type=Path, help="Cargo registry source folder with all locked crates")
    ap.add_argument("--vendor", type=Path, help="Versioned vendor directory. Adds an offline source ZIP with --sources")
    ap.add_argument("--rust-docs", type=Path, help="Path to the active toolchain's share/doc/rust directory")
    args = ap.parse_args()
    if args.sources and (args.cli or args.binary):
        ap.error("--sources includes both targets and requires no binary")
    if not re.fullmatch(r"\d+\.\d+\.\d+", VERSION):
        ap.error("Expected a numbered release")
    if any("source" in p and p not in PACKAGES for p in LOCK):
        ap.error("Non-registry dependencies require a separate source distribution plan")
    output = args.output
    output.mkdir(parents=True, exist_ok=True)
    if not args.sources or args.vendor:
        if not args.rust_docs:
            ap.error("Use --rust-docs for binaries or an offline source kit")
        registry = args.vendor or args.registry or registry_folder()
    if args.sources:
        base = "TuYueCAD-" + VERSION
        report = [create_zip(output, base + "-source.zip",
                             lambda z: add_sources(z, base + "/", False))]
        if args.vendor:
            def offline(z):
                top = base + "-offline/"
                add_sources(z, top, True)
                add_notices(z, registry, args.rust_docs, top)
                add_vendor(z, args.vendor, top)

            report.append(create_zip(output, base + "-offline.zip", offline))
        report_name = base + "-source-SHA256.txt"
    else:
        prefix = "图阅CAD-CLI" if args.cli else "图阅CAD-Rust"
        exe = prefix + ".exe"
        target = Path(os.environ.get("CARGO_TARGET_DIR", PROJECT / "target"))
        binary = args.binary or target / "x86_64-pc-windows-msvc" / "release" / (
            "tuyue-cli.exe" if args.cli else "tuyue.exe")
        report = [f"{hash_file(binary)}  {exe}"]

        def program(z):
            z.write(binary, exe)
            z.writestr("SHA256.txt", report[0] + "\n")
            for name in USER_FILES + LEGAL:
                z.write(PROJECT / name, name)
            add_notices(z, registry, args.rust_docs)

        report.append(create_zip(output, prefix + "-Windows-x64.zip", program))
        report_name = prefix + "-SHA256.txt"
    (output / report_name).write_text("\n".join(report) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
