use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/taskbarkit.ico");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let mut compilers = vec![PathBuf::from("rc.exe")];
    let sdk = env::var_os("WindowsSdkDir").map(PathBuf::from).or_else(|| {
        env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Windows Kits/10"))
    });
    if let Some(bin) = sdk.and_then(|sdk| fs::read_dir(sdk.join("bin")).ok()) {
        let host = env::var("HOST").unwrap();
        let arch = if host.starts_with("aarch64") {
            "arm64"
        } else if host.starts_with("i686") {
            "x86"
        } else {
            "x64"
        };
        let mut tools: Vec<_> = bin
            .flatten()
            .map(|d| d.path().join(arch).join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        tools.sort();
        compilers.extend(tools.into_iter().rev());
    }
    for rc in compilers {
        match Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&output)
            .arg("assets/app.rc")
            .status()
        {
            Ok(status) => {
                assert!(status.success(), "Windows resource compilation failed");
                println!("cargo:rustc-link-arg-bins={}", output.display());
                return;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => panic!("Cannot start Windows resource compiler: {e}"),
        }
    }
    panic!("Install the Windows SDK or add its rc.exe to PATH");
}
