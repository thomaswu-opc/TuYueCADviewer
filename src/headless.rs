//! One-shot, file-oriented CLI. Normal runs have no standard stream output.
//! A new manifest is committed last; existing results are never overwritten.
use crate::{
    mcp::{self, offline},
    t3,
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    os::windows::fs::MetadataExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};

const SCHEMA: &str = "tuyue.headless.v1";
const USAGE: i32 = 2;
const INPUT: i32 = 3;
const OUTPUT: i32 = 4;
const INTERNAL: i32 = 5;
const REVIEW: i32 = 6;
const MIXED: i32 = 7;
type Response = (i32, Value);
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Inspect,
    Export,
    Batch,
    Query,
    Tools,
}
impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Inspect => "inspect",
            Self::Export => "export",
            Self::Batch => "batch",
            Self::Query => "query",
            Self::Tools => "tools",
        }
    }
    fn directory(self) -> bool {
        matches!(self, Self::Export | Self::Batch)
    }
}
struct Job {
    mode: Mode,
    input: PathBuf,
    request: Option<PathBuf>,
    output: Option<PathBuf>,
    recursive: bool,
    strict: bool,
    expected: Option<String>,
}
pub fn error(code: i32, message: &str) -> Value {
    json!({"schema":SCHEMA,"version":env!("CARGO_PKG_VERSION"),"status":"error","exitCode":code,"message":message})
}
fn fail(code: i32, msg: impl AsRef<str>) -> Response {
    (code, error(code, msg.as_ref()))
}
fn panic_response() -> Response {
    fail(INTERNAL, "解析或导出发生内部异常，结果不可用。")
}
fn help() -> Value {
    json!({"schema":SCHEMA,"version":env!("CARGO_PKG_VERSION"),"headless":true,"silentByDefault":true,
        "commands":["inspect INPUT.dwg SUMMARY.json","export INPUT.dwg NEW_DIRECTORY",
        "batch SOURCE_DIRECTORY NEW_DIRECTORY [--recursive]","query INPUT.dwg REQUEST.json RESULT.json",
        "tools SCHEMAS.json","--mcp --drawing ABSOLUTE_PATH","--t3-audit INPUT.dwg REPORT.json",
        "--t3-export INPUT.dwg COPY.dwg REPORT.json","--t3-check INPUT.dwg COPY.dwg REPORT.json"],
        "options":["--input","--output","--request","--strict","--sha256","--recursive","--stdout","--silent"],
        "exitCodes":{"0":"complete","2":"usage","3":"input or query","4":"output","5":"internal","6":"strict review","7":"batch failure"},
        "notes":"Use a new destination. JSON files and JSONL use UTF-8. T3 and MCP retain their native exit codes. See CLI.md."})
}
pub fn run(args: Vec<OsString>) -> (i32, Option<Value>) {
    if matches!(
        args.first().and_then(|s| s.to_str()),
        Some("--t3-audit" | "--t3-export" | "--t3-check")
    ) {
        return (t3::cli(&args), None);
    }
    if args.len() == 1 {
        match args[0].to_str() {
            Some("--help" | "-h") => return (0, Some(help())),
            Some("--version") => {
                return (
                    0,
                    Some(json!({"name":"TuYue CAD CLI","version":env!("CARGO_PKG_VERSION")})),
                );
            }
            _ => {}
        }
    }
    let job = match parse(&args) {
        Ok(j) => j,
        Err(e) => return (USAGE, Some(error(USAGE, &e))),
    };
    let (code, data) =
        catch_unwind(AssertUnwindSafe(|| execute(&job))).unwrap_or_else(|_| panic_response());
    (code, Some(data))
}
fn parse(args: &[OsString]) -> Result<Job, String> {
    let (mut mode, mut dest, mut src, mut req, mut expected) = (None, None, None, None, None);
    let (mut recursive, mut strict, mut stdout, mut quiet, mut named) =
        (false, false, false, false, true);
    let mut positional = Vec::<PathBuf>::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let s = arg.to_str().ok_or("参数必须是有效 Unicode。")?;
        if named {
            if s == "--" {
                named = false;
                continue;
            }
            let command = match s {
                "inspect" | "--inspect" => Some(Mode::Inspect),
                "export" | "--export" => Some(Mode::Export),
                "batch" | "--batch" => Some(Mode::Batch),
                "query" | "--query" => Some(Mode::Query),
                "tools" | "--tools" => Some(Mode::Tools),
                _ => None,
            };
            if let Some(k) = command
                && mode.is_none()
                && positional.is_empty()
            {
                mode = Some(k);
                continue;
            }
            let mut next = || -> Result<PathBuf, String> {
                let raw = args.next().ok_or_else(|| format!("{s} 缺少参数。"))?;
                if raw.is_empty() || raw.to_string_lossy().starts_with('-') {
                    return Err(format!("{s} 需要一个路径。"));
                }
                Ok(PathBuf::from(raw))
            };
            match s {
                "--silent" | "--quiet" => {
                    quiet = true;
                    continue;
                }
                "--headless" => continue,
                "--strict" if !strict => {
                    strict = true;
                    continue;
                }
                "--recursive" if !recursive => {
                    recursive = true;
                    continue;
                }
                "--stdout" if !stdout => {
                    stdout = true;
                    continue;
                }
                "--input" | "-i" if src.is_none() => {
                    src = Some(next()?);
                    continue;
                }
                "--output" | "-o" if dest.is_none() => {
                    dest = Some(next()?);
                    continue;
                }
                "--request" if req.is_none() => {
                    req = Some(next()?);
                    continue;
                }
                "--sha256" if expected.is_none() => {
                    let arg = args
                        .next()
                        .and_then(|a| a.to_str())
                        .ok_or("缺少 SHA-256。")?;
                    if arg.len() != 64 || !arg.bytes().all(|c| c.is_ascii_hexdigit()) {
                        return Err("SHA-256 应为 64 位十六进制文本。".into());
                    }
                    expected = Some(arg.to_ascii_lowercase());
                    continue;
                }
                _ if s.starts_with('-') => return Err(format!("不支持或重复的参数 {s}。")),
                _ => (),
            }
        }
        if s.is_empty() {
            return Err("路径不能为空。".into());
        }
        positional.push(PathBuf::from(arg));
    }
    if stdout && quiet {
        return Err("--stdout 与 --silent 不能同时使用。".into());
    }
    let mode = mode.unwrap_or(Mode::Export);
    let mut pos = positional.into_iter();
    let input = if mode == Mode::Tools {
        if src.is_some() || strict {
            return Err("tools 不接受图纸或 --strict。".into());
        }
        PathBuf::new()
    } else {
        src.or_else(|| pos.next()).ok_or("缺少输入路径。")?
    };
    if mode == Mode::Query {
        req = Some(req.or_else(|| pos.next()).ok_or("缺少查询 JSON 文件。")?);
    } else if req.is_some() {
        return Err("--request 只适用于 query。".into());
    }
    let output = dest.or_else(|| pos.next());
    if pos.next().is_some() {
        return Err("参数过多，请检查命令和路径。".into());
    }
    if output.is_none() && (!stdout || mode.directory()) {
        return Err("需要输出路径。".into());
    }
    if let Some(ref p) = output {
        if !mode.directory()
            && !p
                .extension()
                .is_some_and(|n| n.eq_ignore_ascii_case("json"))
        {
            return Err("inspect、query 和 tools 的输出须为新 JSON 文件。".into());
        }
        if p.file_name().is_none()
            || p.file_name()
                .is_some_and(|s| s.to_string_lossy().contains(':'))
        {
            return Err("输出路径无效。".into());
        }
        if p == &input || req.as_ref() == Some(p) {
            return Err("输入与输出必须分开。".into());
        }
    }
    if recursive && mode != Mode::Batch {
        return Err("--recursive 只适用于 batch。".into());
    }
    if expected.is_some() && matches!(mode, Mode::Batch | Mode::Tools) {
        return Err("--sha256 适用于单张图纸。".into());
    }
    Ok(Job {
        mode,
        input,
        request: req,
        output,
        recursive,
        strict,
        expected,
    })
}

fn prepare(target: &Path, folder: bool) -> Result<(), String> {
    if target.try_exists().map_err(|e| e.to_string())? {
        return Err("输出路径已存在，请为每次任务指定新路径。".into());
    }
    if let Some(p) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(p).map_err(|e| format!("无法创建输出父目录。{e}"))?;
    }
    if folder {
        fs::create_dir(target).map_err(|e| format!("无法独占创建输出目录。{e}"))?;
    }
    Ok(())
}
fn complete(file: &Path, result: Response) -> Response {
    let write = || -> Result<(), String> {
        let mut buf = serde_json::to_vec_pretty(&result.1).map_err(|e| e.to_string())?;
        buf.push(b'\n');
        t3::fresh(file, &buf, "json")
    };
    match write() {
        Ok(()) => result,
        Err(e) => fail(OUTPUT, e),
    }
}
fn execute(job: &Job) -> Response {
    if let Some(out) = &job.output
        && let Err(e) = prepare(out, job.mode.directory())
    {
        return fail(OUTPUT, e);
    }
    let operation = || match job.mode {
        Mode::Tools => (0, offline::tools()),
        Mode::Batch => batch(job),
        Mode::Query => query(job),
        Mode::Export | Mode::Inspect => drawing(
            &job.input,
            job.output.as_deref().filter(|_| job.mode == Mode::Export),
            job.expected.as_deref(),
            job.strict,
        ),
    };
    let (code, mut val) =
        catch_unwind(AssertUnwindSafe(operation)).unwrap_or_else(|_| panic_response());
    val["schema"] = json!(SCHEMA);
    val["version"] = json!(env!("CARGO_PKG_VERSION"));
    val["operation"] = json!(job.mode.name());
    val["exitCode"] = json!(code);
    if val.get("status").is_none() {
        val["status"] = json!("ok")
    }
    let result = (code, val);
    match job.output.as_deref() {
        Some(path) if job.mode.directory() => complete(&path.join("manifest.json"), result),
        Some(path) => complete(path, result),
        None => result,
    }
}
fn outcome(mut val: Value, strict: bool) -> Response {
    let warn = val["warnings"].as_array().is_some_and(|a| !a.is_empty());
    let code = if warn && strict { REVIEW } else { 0 };
    val["status"] = json!(if warn { "warning" } else { "ok" });
    val["exitCode"] = json!(code);
    (code, val)
}
fn drawing(path: &Path, dir: Option<&Path>, digest: Option<&str>, strict: bool) -> Response {
    let d = match offline::open(path, digest) {
        Ok(d) => d,
        Err(e) => return fail(INPUT, e),
    };
    let mut result = json!({"schema":SCHEMA,"version":env!("CARGO_PKG_VERSION"),
        "operation":if dir.is_some(){"export"}else{"inspect"},
        "warnings":offline::flags(&d),"drawing":offline::summary(&d)});
    if let Some(dir) = dir {
        match offline::dump(&d, dir) {
            Ok(fields) => result["export"] = fields,
            Err(e) => return fail(OUTPUT, e),
        }
    }
    outcome(result, strict)
}
fn query(job: &Job) -> Response {
    let read = || -> Result<Value, String> {
        let f =
            File::open(job.request.as_ref().ok_or("缺少查询文件。")?).map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        f.take(1_048_577)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() > 1_048_576 {
            return Err("单次查询输入上限为 1 MiB。".into());
        }
        let json = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
            .map_err(|e| format!("查询 JSON 格式无效。{e}"))?;
        offline::request(&job.input, job.expected.clone(), &json)
    };
    match read() {
        Ok(val) => outcome(val, job.strict),
        Err(e) => fail(INPUT, e),
    }
}

// Snapshot file names before creating any child results. Never follow
// directory junctions or symlinks and never use drawing names as output paths.
fn collect(source: &Path, recursive: bool) -> Result<(Vec<PathBuf>, usize), String> {
    if !source.is_dir() {
        return Err("batch 的输入必须为目录。".into());
    }
    let mut dirs = vec![source.to_owned()];
    let mut files = Vec::new();
    let mut skipped = 0usize;
    while let Some(dir) = dirs.pop() {
        let list =
            fs::read_dir(&dir).map_err(|e| format!("无法列出目录 {}。{e}", dir.display()))?;
        for item in list {
            let entry = item.map_err(|e| e.to_string())?;
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            if meta.file_attributes() & 0x400 != 0 {
                skipped += 1;
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                if recursive {
                    dirs.push(path)
                }
            } else if meta.is_file() && mcp::is_drawing(&path) {
                files.push(path)
            }
        }
    }
    files.sort_unstable();
    if files.is_empty() {
        return Err("目录中没有可处理的 DWG 或 DXF。".into());
    }
    Ok((files, skipped))
}
fn batch(job: &Job) -> Response {
    let Some(out) = job.output.as_deref() else {
        return fail(USAGE, "缺少批处理输出目录。");
    };
    let (paths, skipped) = match collect(&job.input, job.recursive) {
        Ok(list) => list,
        Err(e) => return fail(INPUT, e),
    };
    let mut index = match File::create_new(out.join("jobs.jsonl")) {
        Ok(f) => BufWriter::new(f),
        Err(e) => return fail(OUTPUT, e.to_string()),
    };
    let (mut ok, mut warnings, mut failed) = (0usize, 0usize, 0usize);
    for (i, path) in paths.iter().enumerate() {
        let name = format!("{:06}", i + 1);
        let dir = out.join(&name);
        let work = || drawing(path, Some(&dir), None, job.strict);
        let (code, val) = match fs::create_dir(&dir) {
            Ok(()) => complete(
                &dir.join("manifest.json"),
                catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| panic_response()),
            ),
            Err(e) => fail(OUTPUT, e.to_string()),
        };
        match val["status"].as_str() {
            Some("ok") => ok += 1,
            Some("warning") => warnings += 1,
            _ => failed += 1,
        }
        let row = json!({"input":path.strip_prefix(&job.input).unwrap_or(path).to_string_lossy(),"directory":name,
            "status":val["status"],"exitCode":code,"message":val.get("message"),
            "warnings":val.get("warnings"),"sha256":val["drawing"]["source"]["sha256"]});
        if let Err(e) = writeln!(index, "{row}").and_then(|_| index.flush()) {
            return fail(OUTPUT, e.to_string());
        }
    }
    if let Err(e) = index.get_ref().sync_all() {
        return fail(OUTPUT, e.to_string());
    }
    let warn = warnings > 0 || skipped > 0;
    let code = if failed > 0 {
        MIXED
    } else if warn && job.strict {
        REVIEW
    } else {
        0
    };
    (
        code,
        json!({"status":if failed>0{"partial_failure"}else if warn{"warning"}else{"ok"},
        "jobs":"jobs.jsonl","recursive":job.recursive,"total":paths.len(),"ok":ok,"warnings":warnings,"failed":failed,
        "skippedReparsePoints":skipped}),
    )
}
