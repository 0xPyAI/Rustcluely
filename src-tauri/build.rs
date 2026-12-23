use std::{env, fs, path::PathBuf, process::Command};

fn gcc_file(name: &str) -> PathBuf {
    let output = Command::new("gcc")
        .arg(format!("-print-file-name={name}"))
        .output()
        .expect("MinGW gcc must be on PATH");
    PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
}

fn main() {
    if env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        // whisper-rs links stdc++ by name. A search path containing only the
        // archives keeps MinGW runtime DLLs out of the desktop app's imports.
        let libs = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("static-runtime");
        fs::create_dir_all(&libs).unwrap();
        for name in ["libstdc++.a", "libwinpthread.a", "libgcc_eh.a", "libgcc.a"] {
            let archive = gcc_file(name);
            println!("cargo:rerun-if-changed={}", archive.display());
            fs::copy(&archive, libs.join(name)).unwrap_or_else(|e| {
                panic!("missing MinGW runtime archive {}: {e}", archive.display())
            });
        }
        println!("cargo:rustc-link-search=native={}", libs.display());
        println!("cargo:rustc-link-arg=-static");

        // Keep Tauri's Common Controls v6 dependency (needed by TaskDialogIndirect).
        // WinLibs also injects an application manifest, which otherwise creates a
        // duplicate Windows resource. Override just the GCC endfile rule locally.
        let specs = Command::new("gcc").arg("-dumpspecs").output().unwrap();
        let specs = String::from_utf8_lossy(&specs.stdout);
        let mut lines = specs.lines();
        if let Some(rule) = lines
            .find(|line| *line == "*endfile:")
            .and_then(|_| lines.next())
            && rule.contains("default-manifest.o")
        {
            let rule = rule.replace("%:if-exists(default-manifest.o%s)", "");
            let path = libs.join("rustcluely.specs");
            fs::write(&path, format!("*endfile:\n{rule}\n\n")).unwrap();
            println!("cargo:rustc-link-arg=-specs={}", path.display());
        } else {
            println!(
                "cargo:warning=MinGW gcc specs did not match expected endfile manifest rule; leaving specs unchanged"
            );
        }
    }
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build();
}
