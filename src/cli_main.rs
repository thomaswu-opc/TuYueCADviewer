//! Separate Windows-subsystem entry point. Do not allocate a console,
//! initialize a viewer, enter a message loop, or fall back to native::run.
#![windows_subsystem = "windows"]
#![allow(dead_code)]

include!("shared.rs");
mod headless;

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::Write,
    os::windows::io::{AsRawHandle, BorrowedHandle},
};
use windows_sys::Win32::System::{
    Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle},
    Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
    },
    ErrorReporting::{WER_FAULT_REPORTING_NO_UI, WerSetFlags},
};

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        let _ = WerSetFlags(WER_FAULT_REPORTING_NO_UI);
    }
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let quiet = args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--quiet" || a == "--silent");
    let start = args
        .iter()
        .take_while(|s| *s == "--silent" || *s == "--quiet" || *s == "--headless")
        .count();
    if matches!(
        args.get(start).and_then(|s| s.to_str()),
        Some("--mcp" | "mcp" | "--t3-audit" | "--t3-check" | "--t3-export")
    ) {
        args.drain(..start);
    }
    let mcp = args.first().is_some_and(|s| s == "--mcp" || s == "mcp");
    // A requested JSON response uses a private duplicate of the inherited
    // handle. Redirect library diagnostics before any drawing is parsed.
    let reply = !mcp
        && !quiet
        && args
            .iter()
            .any(|a| a == "--stdout" || a == "--help" || a == "-h" || a == "--version");
    let output = if reply {
        let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if h.is_null() || h as isize == -1 {
            None
        } else {
            unsafe { BorrowedHandle::borrow_raw(h) }
                .try_clone_to_owned()
                .ok()
                .map(File::from)
        }
    } else {
        None
    };
    let Ok(sink) = OpenOptions::new().write(true).open(r"\\.\NUL") else {
        std::process::exit(5)
    };
    unsafe {
        if SetStdHandle(STD_ERROR_HANDLE, sink.as_raw_handle()) == 0
            || (!mcp && SetStdHandle(STD_OUTPUT_HANDLE, sink.as_raw_handle()) == 0)
        {
            std::process::exit(5)
        }
    }
    // Keep NUL alive until process teardown, including any worker threads.
    let _sink = sink;
    let result = std::thread::Builder::new()
        .name("tuyue-headless".into())
        .stack_size(48 * 1024 * 1024)
        .spawn(move || {
            if mcp {
                return match mcp::serve(&args[1..]) {
                    Ok(()) => (0, None),
                    Err(_) => (2, None),
                };
            }
            headless::run(args)
        });
    let (mut code, data) = result
        .ok()
        .and_then(|j| j.join().ok())
        .unwrap_or_else(|| (5, Some(headless::error(5, "处理线程异常退出。"))));
    if reply && let Some(data) = data {
        if let Some(mut writer) = output {
            if serde_json::to_writer(&mut writer, &data).is_err()
                || writer.write_all(b"\n").is_err()
                || writer.flush().is_err()
            {
                if code == 0 {
                    code = 4
                }
            }
        } else if code == 0 {
            code = 4
        }
    }
    std::process::exit(code);
}
