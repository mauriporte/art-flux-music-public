// Links libprojectM 4 from PROJECTM_DIR (its cmake install prefix: lib\projectM-4.lib + bin\projectM-4.dll, or
// lib/libprojectM-4.so), or from the system's library path when unset.
fn main() {
    println!("cargo:rerun-if-env-changed=PROJECTM_DIR");
    if let Ok(dir) = std::env::var("PROJECTM_DIR") {
        println!("cargo:rustc-link-search=native={dir}/lib");
    }
    println!("cargo:rustc-link-lib=dylib=projectM-4");
    // Windows: libprojectM reaches OpenGL through GLEW, which the app must initialise (glew32.lib next to it).
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        println!("cargo:rustc-link-lib=dylib=glew32");
    }
}
