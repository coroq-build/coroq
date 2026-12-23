use std::path::PathBuf;

fn main() {
    let root = std::env::var_os("COROQ_DEFLATE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("third-party")
                .join("libdeflate-1.27")
        });
    println!("cargo:rerun-if-env-changed=COROQ_DEFLATE_SRC");
    println!("cargo:rerun-if-changed={}", root.display());
    if !root.join("libdeflate.h").exists() {
        panic!(
            "libdeflate: no sources at {} (set COROQ_DEFLATE_SRC)",
            root.display()
        );
    }
    let lib = root.join("lib");
    cc::Build::new()
        .include(&root)
        .std("c11")
        .files([
            lib.join("utils.c"),
            lib.join("x86").join("cpu_features.c"),
            lib.join("arm").join("cpu_features.c"),
            lib.join("deflate_decompress.c"),
            lib.join("zlib_decompress.c"),
            lib.join("adler32.c"),
        ])
        .warnings(false)
        .opt_level(2)
        .compile("coroq_deflate");
}
