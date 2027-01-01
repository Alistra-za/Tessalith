//! An `sdc.toml` and a user preset for each older version (Note PV), with keys and values that its own reader took, by the
//! tags in git. The textures are `g/a.png` and `g/a_n.png`. The GUI's tests read this file too.

pub struct Old {
    pub version: &'static str,
    pub project: &'static str,
    pub preset: &'static str,
    /// The text of each setting that is skipped now, those of the preset first.
    pub skipped: &'static [&'static str],
}

// The retired spelling in the 1.1 project now names a file. Its rule matches neither input.
pub fn installation(root: &std::path::Path) -> std::path::PathBuf {
    let types = root.join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("rfaos.toml"),
        "schema_version=1\nname='RFAOS'\nlayout='values'\nformat='bc7'\n[r]\nkind='roughness'",
    )
    .unwrap();
    root.join("targets")
}

pub const OLD: [Old; 5] = [
    Old {
        version: "1.1.0",
        project: r#"schema_version = 1
preset = "old"
target = "cs"

[defaults]
encoder.effort = "veryslow"
drop_top_mip = false # retired
validation.min_mip_psnr_db = 30.0 # retired

[subtypes.normal]
encoder.backend = "bc7e" # retired
resize = "half"

[[rules]]
match = { glob = "**/g/**" }
overrides = { encoder = { rgbcx_level = 18 }, mips = { levels = 3 } }

[[rules]] # retired type
match = { subtypes = ["rfaos"] }
overrides = { resize = "half" }

[files."g/a.png"]
subtype = "diffuse"
format = "bc7"
color.tag = "unorm"
allow = ["DIM-NPOT", "ALPHA-254"]

[files."g/a_n.png"]
subtype = "normal"
rnm.enabled = false # retired

[export]
zip = true # retired
skip = []
"#,
        preset: r#"schema_version = 1
id = "old"
version = "1.0.0"
base = "cs-quality"
target = "cs"
description = "Armour"

[defaults]
encoder = { effort = "slowest", rgbcx_level = 18 }

[subtypes.diffuse]
mips = { filter = "kaiser" }
encoder = { backend = "nvtt" } # retired

[[rules]]
match = { glob = "**/cloth/**", subtypes = ["diffuse"] }
overrides = { alpha = { policy = "blend" } }
"#,
        skipped: &[
            r#"old.toml: skipped "encoder.rgbcx_level": unknown setting"#,
            r#"old.toml [subtypes.diffuse]: skipped "encoder.backend": unknown setting"#,
            r#"sdc.toml: skipped "drop_top_mip": unknown setting"#,
            r#"sdc.toml: skipped "validation.min_mip_psnr_db": unknown setting"#,
            r#"sdc.toml [export]: skipped "zip": unknown setting"#,
            r#"sdc.toml [files."g/a.png"]: skipped "allow = ALPHA-254": unknown code"#,
            r#"sdc.toml [files."g/a_n.png"]: skipped "rnm": unknown setting"#,
            r##"sdc.toml [[rules]] #0: skipped "overrides.encoder.rgbcx_level": unknown setting"##,
            r#"sdc.toml [subtypes.normal]: skipped "encoder.backend": unknown setting"#,
        ],
    },
    Old {
        version: "2.0.0",
        project: r#"schema_version = 1
preset = "old"

[defaults]
encoder.effort = "basic"
rnm.enabled = true # retired

[subtypes.cubemap]
cubemap.ground_fill = "gradient" # retired

[files."g/a.png"]
subtype = "diffuse"
mips.levels = 3

[files."g/a_n.png"]
subtype = "normal"
rnm.order = ["bump", "detail"] # retired
encoder.bc45_search_radius = "max"
"#,
        preset: r#"schema_version = 1
id = "old"
version = "2"
base = "cs-quality"

[subtypes.normal]
resize = "half"
rnm = { target = "both" } # retired
"#,
        skipped: &[
            r#"old.toml [subtypes.normal]: skipped "rnm": unknown setting"#,
            r#"sdc.toml: skipped "rnm": unknown setting"#,
            r#"sdc.toml [files."g/a_n.png"]: skipped "rnm": unknown setting"#,
            r#"sdc.toml [subtypes.cubemap]: skipped "cubemap.ground_fill": unknown setting"#,
        ],
    },
    Old {
        version: "3.0.0",
        project: r#"schema_version = 1
preset = "old"
target = "cs"

[subtypes.normal]
mips.normal = "renormalize_bake"
encoder.effort = "veryfast"

[files."g/a.png"]
subtype = "diffuse"
encoder.bc1_alpha = false

[files."g/a_n.png"]
subtype = "normal"
format = "bc7"
color.tag = "unorm"

[export.names]
vanilla = "Vanilla"
"#,
        preset: r#"schema_version = 1
id = "old"
version = "3"
base = "cs-quality"

[defaults]
encoder.effort = "veryslow"
mips.normal = "renormalize" # not for every type
"#,
        skipped: &[
            r#"old.toml: skipped "mips": a preset sets its mipmaps in [categories.color], [categories.normal] and [categories.data], not for every texture"#,
        ],
    },
    Old {
        version: "3.3.0",
        project: r#"schema_version = 1
preset = "old"
target = "cs"

[defaults]
encoder.bc45_search_radius = "slowest"
encoder.rdo = "light"
mips.anti_ringing = true

[files."g/a.png"]
subtype = "diffuse"
encoder.bc1_search = "fast"

[files."g/a_n.png"]
subtype = "normal"
mips.normal = "renormalize"
"#,
        preset: r#"schema_version = 1
id = "old"
version = "3.3"
base = "cs-quality"

[subtypes.normal]
encoder = { effort = "slowest" }

[[rules]]
match = { min_bit_depth = 16, subtypes = ["normal"] }
overrides = { format = "bc7" }
"#,
        skipped: &[],
    },
    Old {
        version: "3.6.0",
        project: r#"schema_version = 1
preset = "old"
target = "cs"

[defaults]
encoder.effort = "default"
mips.anti_ringing = true

[files."g/a.png"]
subtype = "diffuse"
encoder.rdo = "balanced"

[files."g/a_n.png"]
subtype = "normal"
mips.normal = "renormalize_bake"
mips.bake_clamp = 0.25
"#,
        preset: r#"schema_version = 1
id = "old"
version = "3.6"
base = "cs-quality"

[defaults]
encoder = { effort = "max" }
mips = { normal = "renormalize" } # not for every type
"#,
        skipped: &[
            r#"old.toml: skipped "mips": a preset sets its mipmaps in [categories.color], [categories.normal] and [categories.data], not for every texture"#,
        ],
    },
];
