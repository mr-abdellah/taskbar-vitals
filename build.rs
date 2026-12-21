use std::{env, process::Command};

// Embeds the icon and manifest with mingw's windres.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    let out = format!("{}/app.res.o", env::var("OUT_DIR").unwrap());
    let ok = Command::new("x86_64-w64-mingw32-windres")
        .args(["assets/app.rc", "-O", "coff", "-o", &out])
        .status()
        .expect("windres not found (package gcc-mingw-w64-x86-64)")
        .success();
    assert!(ok, "windres failed");
    println!("cargo:rustc-link-arg-bins={out}");
}
