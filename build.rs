use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};
fn main() {
    for path in [
        "TuYue.ico",
        "tuyue.rc",
        "tuyue.manifest",
        "tuyue-cli.rc",
        "tuyue-cli.manifest",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(kits)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|d| d.path().join(r"x64\rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| candidates.pop())
        .unwrap_or_else(|| "rc.exe".into());
    for bin in ["tuyue", "tuyue-cli"] {
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(format!("{bin}.res"));
        let status = Command::new(&rc)
            .args(["/nologo", "/c65001", "/fo"])
            .arg(&out)
            .arg(format!("{bin}.rc"))
            .status()
            .expect("Install the Windows 10/11 SDK (rc.exe)");
        assert!(status.success(), "Resource compilation failed for {bin}");
        println!("cargo:rustc-link-arg-bin={bin}={}", out.display());
        println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:NO");
    }
}
