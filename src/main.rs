#![cfg_attr(not(test), windows_subsystem = "windows")]
include!("shared.rs");
mod native;
mod t3_host;
#[cfg(test)]
mod tests;
mod verify;
fn main() {
    let args = std::env::args_os().collect::<Vec<_>>();
    if args
        .get(1)
        .is_some_and(|s| s.to_string_lossy().starts_with("--t3"))
    {
        let req = args[1..].to_vec();
        let code = std::thread::Builder::new()
            .name("t3-cli".into())
            .stack_size(48 * 1024 * 1024)
            .spawn(move || t3::cli(&req))
            .ok()
            .and_then(|t| t.join().ok())
            .unwrap_or(2);
        std::process::exit(code);
    }
    if args.get(1).is_some_and(|arg| arg == "--mcp") {
        if let Err(e) = mcp::serve(&args[2..]) {
            eprintln!("图阅 CAD MCP: {e}");
            std::process::exit(2);
        }
        return;
    }
    if args.len() == 4 && (args[1] == "--verify" || args[1] == "--inspect") {
        let out = std::path::Path::new(&args[3]);
        match reader::open(std::path::Path::new(&args[2])).and_then(|s| {
            verify::inspect(&s, out, args[1] == "--verify")?;
            if args[1] == "--verify" {
                verify::images(s, out)?;
            }
            Ok(())
        }) {
            Ok(()) => return,
            Err(e) => {
                let _ = std::fs::create_dir_all(out);
                let _ = std::fs::write(out.join("failure.txt"), &e);
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    if let Err(e) = native::run(
        args.into_iter()
            .skip(1)
            .map(std::path::PathBuf::from)
            .collect(),
    ) {
        native::failure(&e);
        std::process::exit(1);
    }
}
