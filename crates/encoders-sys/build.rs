use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let v = root.join("vendor");
    let bc7e = v.join("ispc-objs/bc7e");
    let tc = v.join("ispc-objs/ispctc");

    let header = std::fs::read_to_string(bc7e.join("bc7e_ispc.h"))
        .expect("vendor/ispc-objs/bc7e/bc7e_ispc.h");
    // Both fields are required (DECISIONS Note FM): `m_exact_opaque_alpha` (bc7e change 0001) and `m_endpoint_search`
    // (0002, the sdc_max level). A tree whose objects lack either marker does not build; regenerate with
    // tools/regen-ispc.ps1.
    for (marker, change) in [
        ("m_exact_opaque_alpha", "0001-exact-opaque-alpha"),
        ("m_endpoint_search", "0002-sdc-max-level"),
    ] {
        assert!(
            header.contains(marker),
            "vendor/ispc-objs/bc7e/bc7e_ispc.h lacks `{marker}`: the bc7e objects predate change {change} of vendor/bc7e/bc7e.ispc (tools/regen-ispc.ps1)"
        );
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
        .include(&bc7e)
        .include(&tc)
        .file(root.join("shim/sdc_shim.cpp"));
    for s in ["", "_sse2", "_avx2", "_avx512skx"] {
        b.object(bc7e.join(format!("bc7e{s}.obj")));
        b.object(tc.join(format!("kernel{s}.obj")));
    }
    b.compile("sdc_encoders");

    println!("cargo::rerun-if-changed=shim/sdc_shim.cpp");
    println!("cargo::rerun-if-changed=vendor");
}
