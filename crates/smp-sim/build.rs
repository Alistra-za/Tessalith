//! Bullet, the plugin's files and the shim, with the compiler settings of the plugin's release (read from its .pdb): AVX2 and
//! /O2 in every profile, or the numbers change. One differs: the release has Bullet's files with /fp:fast, but built so by
//! MSVC 14.52 points fall through plates (Note QF2).
//!
//! Nothing at all without the feature `native`.
#[cfg(feature = "native")]
mod native {
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        all.sort();
        for p in all {
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|e| e == "cpp") {
                out.push(p);
            }
        }
    }

    fn compiler() -> cc::Build {
        let mut b = cc::Build::new();
        b.cpp(true).opt_level(2).debug(false).warnings(false);
        b.include("vendor/bullet3/src");
        for f in ["/arch:AVX2", "/Oi", "/Gy", "/GF", "/GR-", "/EHsc"] {
            b.flag(f);
        }
        for d in ["NDEBUG", "BT_USE_SSE_IN_API"] {
            b.define(d, None);
        }
        b.define("BT_THREADSAFE", "1");
        b
    }

    pub fn build() {
        println!("cargo:rerun-if-changed=vendor/bullet3/src");
        println!("cargo:rerun-if-changed=vendor/fsmp");
        println!("cargo:rerun-if-changed=cpp");
        let mut own = vec![PathBuf::from("cpp/shim.cpp")];
        sources(Path::new("vendor/fsmp"), &mut own);
        let mut b = compiler();
        b.flag("/fp:precise").flag("/std:c++20").flag("/FIgame.h");
        b.include("cpp/stand-ins")
            .include("vendor/fsmp")
            .files(own)
            .compile("smshim");
        let mut files = vec![];
        for d in ["LinearMath", "BulletCollision", "BulletDynamics"] {
            sources(&Path::new("vendor/bullet3/src").join(d), &mut files);
        }
        compiler()
            .flag("/fp:precise")
            .files(files)
            .compile("smbullet");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "native")]
    native::build();
}
