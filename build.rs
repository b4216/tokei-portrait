use std::process::Command;

fn main() {
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR unset"));
    let src = std::path::Path::new("src").join("seh_guard.c");
    let obj = out_dir.join("seh_guard.obj");
    let lib = out_dir.join("seh_guard.lib");
    println!("cargo:rerun-if-changed={}", src.display());

    let cl_status = Command::new("cl.exe")
        .args(["/nologo", "/c", "/O2", "/MD"])
        .arg(format!("/Fo{}", obj.display()))
        .arg(&src)
        .status()
        .expect("failed to invoke cl.exe for seh_guard.c");
    assert!(cl_status.success(), "cl.exe failed compiling seh_guard.c");

    let lib_status = Command::new("lib.exe")
        .arg("/nologo")
        .arg(format!("/OUT:{}", lib.display()))
        .arg(&obj)
        .status()
        .expect("failed to invoke lib.exe for seh_guard.lib");
    assert!(lib_status.success(), "lib.exe failed archiving seh_guard.lib");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=seh_guard");
}
