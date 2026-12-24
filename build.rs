fn main() {
    println!("cargo:rerun-if-changed=Panel.ico");
    println!("cargo:rerun-if-changed=cue.rc");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("cue.res");
    let rc = std::env::var_os("CUE_RC").unwrap_or_else(|| "rc.exe".into());
    let status = std::process::Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&out)
        .arg("cue.rc")
        .status()
        .expect("set CUE_RC to the Windows SDK rc.exe path");
    assert!(status.success());
    println!("cargo:rustc-link-arg={}", out.display());
}
