use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let v = root.join("vendor");
    // bc7e and the Intel BC6H kernel are one ISPC compile unit: a dispatcher object, one object per target and one
    // header (tools/regen-ispc.ps1).
    let objs = v.join("ispc-objs/combined");

    let header = std::fs::read_to_string(objs.join("encoders_ispc.h"))
        .expect("vendor/ispc-objs/combined/encoders_ispc.h");
    // Four markers are required: the fields `m_exact_opaque_alpha` (bc7e change 0001) and `m_endpoint_search` (0002,
    // the sdc_max level; DECISIONS Note FM), the per-block weight export `bc7e_compress_blocks_weighted` (bc7e-r1) and the
    // field `m_signed_partitions` (bc7e-r2).
    // A tree whose objects lack any marker does not build; regenerate with tools/regen-ispc.ps1.
    for (marker, change) in [
        ("m_exact_opaque_alpha", "0001-exact-opaque-alpha"),
        ("m_endpoint_search", "0002-sdc-max-level"),
        ("bc7e_compress_blocks_weighted", "bc7e-r1"),
        ("m_signed_partitions", "bc7e-r2"),
    ] {
        assert!(
            header.contains(marker),
            "vendor/ispc-objs/combined/encoders_ispc.h lacks `{marker}`: the objects predate change {change} of vendor/bc7e/bc7e.ispc (tools/regen-ispc.ps1)"
        );
    }

    // The shim calls the dispatcher's exports and, for a forced target, the sse2 and avx2 entry points by name; the
    // dispatcher reaches the avx512skx ones. Naming a missing one here beats an unresolved symbol at link time.
    let per_target = [
        "bc7e_compress_block_init",
        "bc7e_compress_blocks",
        "bc7e_compress_blocks_weighted",
        "CompressBlocksBC6H_ispc",
        "ProbeMetricBC6H_ispc",
        "RefineBlocksBC6H_ispc",
    ];
    for (file, suffix) in [
        ("encoders.obj", ""),
        ("encoders_sse2.obj", "_sse2"),
        ("encoders_avx2.obj", "_avx2"),
        ("encoders_avx512skx.obj", "_avx512skx"),
    ] {
        let bytes = std::fs::read(objs.join(file))
            .unwrap_or_else(|e| panic!("vendor/ispc-objs/combined/{file}: {e}"));
        for name in per_target {
            // A COFF string-table entry: the name, then a NUL.
            let entry = format!("{name}{suffix}\0");
            assert!(
                bytes.windows(entry.len()).any(|w| w == entry.as_bytes()),
                "vendor/ispc-objs/combined/{file} lacks the symbol `{name}{suffix}` (tools/regen-ispc.ps1)"
            );
        }
    }

    let mut b = cc::Build::new();
    b.cpp(true)
        .std("c++17")
        .flag("/EHsc")
        // No FP contraction or reassociation. Set for rgbcx's BC4 search, which left the build after commit e2423519;
        // kept so the code generated for the units below (and so the BC6H bytes) does not change.
        .flag("/fp:precise")
        .define("NOMINMAX", None)
        .define("NDEBUG", None)
        .include(v.join("ispctc"))
        .include(&objs)
        .file(root.join("shim/sdc_shim.cpp"));
    for s in ["", "_sse2", "_avx2", "_avx512skx"] {
        b.object(objs.join(format!("encoders{s}.obj")));
    }
    b.compile("sdc_encoders");

    println!("cargo::rerun-if-changed=shim/sdc_shim.cpp");
    println!("cargo::rerun-if-changed=vendor");
}
