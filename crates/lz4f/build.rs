fn main() {
    let lib = "vendor/liblz4";
    let mut files: Vec<String> = ["lz4", "lz4hc", "lz4frame", "xxhash"]
        .iter()
        .map(|n| format!("{lib}/{n}.c"))
        .collect();
    files.push("shim/lz4f_shim.c".into());

    let mut b = cc::Build::new();
    b.files(&files)
        .include(lib)
        .include("shim")
        .define("XXH_NAMESPACE", "LZ4_")
        // Upstream's CMake flag for the JCC-erratum slowdown (build/cmake/CMakeLists.txt); code layout only, never output bytes.
        .flag_if_supported("/QIntel-jcc-erratum")
        .warnings(false)
        .compile("lz4f_c");

    for f in files
        .iter()
        .map(String::as_str)
        .chain(["shim/lz4f_shim.h", "build.rs"])
    {
        println!("cargo:rerun-if-changed={f}");
    }
    for h in [
        "lz4.h",
        "lz4hc.h",
        "lz4frame.h",
        "lz4frame_static.h",
        "xxhash.h",
    ] {
        println!("cargo:rerun-if-changed={lib}/{h}");
    }
}
