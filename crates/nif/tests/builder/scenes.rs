//! Scene builders shared by tests. `all()` lists every scene builder so far.
#![allow(
    dead_code,
    reason = "not every test binary that includes this file uses every helper"
)]
use super::{Nif, W};
use nif::header::Header;

/// A NIF (BS 100) with a single block of `kind`.
pub fn one_block_nif(kind: &str, body: Vec<u8>) -> Vec<u8> {
    let mut n = Nif::new(100);
    n.block(kind, body);
    n.bytes()
}

/// BSLightingShaderProperty body: shader type, NiObjectNET (name -1), then a plain property tail
/// (flags, uv, texture set, emissive, ..., lighting effects) and `trailer` floats.
pub fn lsp_body(shader_type: u32, extra: &[i32], controller: i32, trailer: &[f32]) -> Vec<u8> {
    let mut w = W::default().u32(shader_type);
    w = w.raw(&nif::net::encode_net(-1, extra, controller));
    w.u32(0x8000_0000) // slsf1
        .u32(1) // slsf2
        .fs(&[0.0, 0.0, 1.0, 1.0]) // uv offset, scale
        .i32(-1) // texture set
        .fs(&[0.0, 0.0, 0.0, 1.0]) // emissive color, multiple
        .u32(3) // clamp
        .fs(&[1.0, 0.0, 80.0]) // alpha, refraction, glossiness
        .fs(&[1.0, 1.0, 1.0, 1.0]) // specular color, strength
        .fs(&[0.0, 0.0]) // lighting effects
        .fs(trailer)
        .0
}

/// Index of the first block of that type.
pub fn block_of(h: &Header, kind: &str) -> usize {
    (0..h.sizes.len())
        .find(|&i| h.kind(i) == kind.as_bytes())
        .unwrap_or_else(|| panic!("no {kind} block"))
}

pub fn net(name: i32) -> W {
    W::default().i32(name).u32(0).i32(-1)
}
pub fn avobj(w: W) -> W {
    w.u32(14)
        .fs(&[0.0; 3])
        .fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
        .f(1.0)
        .i32(-1)
}
pub fn texset(paths: &[&str]) -> Vec<u8> {
    let mut w = W::default().u32(paths.len() as u32);
    for p in paths {
        w = w.sized(p);
    }
    w.0
}
pub fn lsp(st: u32, ts: i32) -> Vec<u8> {
    W::default()
        .u32(st)
        .i32(-1)
        .u32(0)
        .i32(-1)
        .u32(0x8000_0000)
        .u32(0x21)
        .fs(&[0.0, 0.0])
        .fs(&[1.0, 1.0])
        .i32(ts)
        .fs(&[0.0; 3])
        .f(1.0)
        .u32(3)
        .f(1.0)
        .f(0.0)
        .f(80.0)
        .fs(&[1.0; 3])
        .f(1.0)
        .f(0.3)
        .f(2.0)
        .0
}

pub fn bstri(shader: i32, alpha: i32) -> Vec<u8> {
    bstri_named(-1, shader, alpha)
}

pub fn bstri_named(name: i32, shader: i32, alpha: i32) -> Vec<u8> {
    avobj(net(name))
        .fs(&[0.0; 4])
        .i32(-1)
        .i32(shader)
        .i32(alpha)
        .u64(0)
        .u16(0)
        .u16(0)
        .u32(0)
        // particle data size
        .u32(0)
        .0
}

/// NiTimeController base (next, flags, freq, phase, start, stop, target) plus `tail`.
pub fn ctrl_body(next: i32, flags: u16, target: i32, tail: W) -> Vec<u8> {
    W::default()
        .i32(next)
        .u16(flags)
        .fs(&[1.0, 0.0, 0.0, 1.0])
        .i32(target)
        .raw(&tail.0)
        .0
}

/// NiFloatData with two keys of the given KeyType (1 LINEAR, 2 QUADRATIC); raw, not decoded in Phase A.
fn float_data(key_type: u32) -> Vec<u8> {
    let mut w = W::default().u32(2).u32(key_type);
    for (t, v) in [(0.0, 0.0), (1.0, 1.0)] {
        w = w.fs(&[t, v]);
        if key_type == 2 {
            w = w.fs(&[0.0, 0.0]);
        }
        if key_type == 3 {
            w = w.fs(&[0.5, -0.25, 1.0]); // t, b, c
        }
    }
    w.0
}

/// BSLSP (block 0) -> Float ctrl var 11 (1) -> next Float ctrl var 20 (2); each has a NiFloatInterpolator
/// (3, 4) over NiFloatData LINEAR (5) / QUADRATIC (6).
pub fn free_chain() -> Vec<u8> {
    let mut n = Nif::new(100);
    n.block("BSLightingShaderProperty", lsp_body(1, &[], 1, &[1.0]));
    for (next, var, interp) in [(2, 11, 3), (-1, 20, 4)] {
        n.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(next, 0x48, 0, W::default().i32(interp).u32(var)),
        );
    }
    n.block("NiFloatInterpolator", W::default().f(0.5).i32(5).0);
    n.block("NiFloatInterpolator", W::default().f(0.25).i32(6).0);
    n.block("NiFloatData", float_data(1));
    n.block("NiFloatData", float_data(2));
    n.bytes()
}

/// NiAlphaProperty (0) with a BSNiAlphaPropertyTestRefController (1) -> NiFloatInterpolator (2) -> NiFloatData (3).
pub fn alpha_testref() -> Vec<u8> {
    let mut n = Nif::new(100);
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], 1))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    n.block(
        "BSNiAlphaPropertyTestRefController",
        ctrl_body(-1, 0x48, 0, W::default().i32(2)),
    );
    n.block("NiFloatInterpolator", W::default().f(1.0).i32(3).0);
    n.block("NiFloatData", float_data(1));
    n.bytes()
}

/// Root NiNode (0, controller -> manager) ; NiControllerManager (1, next -> MTTC) with sequences "A" (2) and "B" (3)
/// and palette (4); BSTriShape (5) -> BSLSP (6) -> Float ctrl var 11, flags 0x68 (Manager Controlled, 7) with a
/// NiBlendFloatInterpolator (8); NiMultiTargetTransformController (9); keyed NiFloatInterpolators (10, 11).
/// A has CBs with Controller ID "11" and null; B has one with the empty string.
/// Heel data (Meshes UI T5b). NiNode "Root" (0, extra SDTA 6, children 1-3); BSTriShapes "A" (1, extra HH_OFFSET 4
/// = 7.0), "B" (2, extra SDTA 5, NPC Z 5) and "C" (3, none), each with its own BSLSP (7, 8, 9).
pub fn heel_scene() -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = |n: &mut Nif, x: &str| n.string(x);
    let (root, a, b, c) = (
        s(&mut n, "Root"),
        s(&mut n, "A"),
        s(&mut n, "B"),
        s(&mut n, "C"),
    );
    let (hh, sdta) = (s(&mut n, "HH_OFFSET"), s(&mut n, "SDTA"));
    let npc5 = s(&mut n, r#"[{"name":"NPC","pos":[0,0,5]}]"#);
    let npc3 = s(&mut n, r#"[{"name":"NPC","pos":[0,0,3]}]"#);
    let with_extra = |name: i32, extra: Option<i32>| match extra {
        Some(e) => W::default().i32(name).u32(1).i32(e).i32(-1),
        None => net(name),
    };
    let shape = |name: i32, extra: Option<i32>, shader: i32| {
        avobj(with_extra(name, extra))
            .fs(&[0.0; 4])
            .i32(-1)
            .i32(shader)
            .i32(-1)
            .u64(0)
            .u16(0)
            .u16(0)
            .u32(0)
            .0
    };
    n.block(
        "NiNode",
        avobj(with_extra(root, Some(6)))
            .u32(3)
            .i32(1)
            .i32(2)
            .i32(3)
            .u32(0)
            .0,
    );
    n.block("BSTriShape", shape(a, Some(4), 7));
    n.block("BSTriShape", shape(b, Some(5), 8));
    n.block("BSTriShape", shape(c, None, 9));
    n.block("NiFloatExtraData", W::default().i32(hh).f(7.0).0);
    n.block("NiStringExtraData", W::default().i32(sdta).i32(npc5).0);
    n.block("NiStringExtraData", W::default().i32(sdta).i32(npc3).0);
    for _ in 0..3 {
        n.block("BSLightingShaderProperty", lsp(0, -1));
    }
    n.roots = vec![0];
    n.bytes()
}

/// Heel data off the scene (T5b review Minors 4 and 7): BSTriShape "Orphan" (0, no parent, extra HH_OFFSET 1 = 3.0);
/// NiNode "Root" (2, the root, child 3); BSTriShape "Worn" (3, extra HH_OFFSET 4 = 5.0); NiNode "Bone" (5, not
/// linked, extra SDTA 6). No shaders.
pub fn heel_orphan_scene() -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = |n: &mut Nif, x: &str| n.string(x);
    let (orphan, root, worn, bone) = (
        s(&mut n, "Orphan"),
        s(&mut n, "Root"),
        s(&mut n, "Worn"),
        s(&mut n, "Bone"),
    );
    let (hh, sdta) = (s(&mut n, "HH_OFFSET"), s(&mut n, "SDTA"));
    let npc = s(&mut n, r#"[{"name":"NPC","pos":[0,0,2]}]"#);
    let one = |name: i32, e: i32| W::default().i32(name).u32(1).i32(e).i32(-1);
    let shape = |name: i32, e: i32| {
        avobj(one(name, e))
            .fs(&[0.0; 4])
            .i32(-1)
            .i32(-1)
            .i32(-1)
            .u64(0)
            .u16(0)
            .u16(0)
            .u32(0)
            .0
    };
    n.block("BSTriShape", shape(orphan, 1));
    n.block("NiFloatExtraData", W::default().i32(hh).f(3.0).0);
    n.block("NiNode", avobj(net(root)).u32(1).i32(3).u32(0).0);
    n.block("BSTriShape", shape(worn, 4));
    n.block("NiFloatExtraData", W::default().i32(hh).f(5.0).0);
    n.block("NiNode", avobj(one(bone, 6)).u32(0).u32(0).0);
    n.block("NiStringExtraData", W::default().i32(sdta).i32(npc).0);
    n.roots = vec![2];
    n.bytes()
}

/// A lit BSTriShape (1) with one triangle whose vertex Z are `zs`, under NiNode "Root" (0) translated by `node_z`
/// (T5b review Minor 2: `heel_z_of`'s sign, rounding and node chain).
pub fn heel_tri(zs: [f32; 3], node_z: f32) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (root, shoe) = (n.string("Root"), n.string("Shoe"));
    n.block(
        "NiNode",
        net(root)
            .u32(14)
            .fs(&[0.0, 0.0, node_z])
            .fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
            .f(1.0)
            .i32(-1)
            .u32(1)
            .i32(1)
            .u32(0)
            .0,
    );
    n.block(
        "BSTriShape",
        avobj(net(shoe))
            .fs(&[0.0; 4])
            .i32(-1)
            .i32(2)
            .i32(-1)
            .u64((1 << 44) | 4) // Vertex, 16-byte records
            .u16(1)
            .u16(3)
            .u32(3 * 16 + 6)
            .fs(&[
                0.0, 0.0, zs[0], 0.0, 1.0, 0.0, zs[1], 0.0, 0.0, 1.0, zs[2], 0.0,
            ])
            .u16(0)
            .u16(1)
            .u16(2)
            .u32(0) // particle data
            .0,
    );
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.roots = vec![0];
    n.bytes()
}

pub fn managed_clip() -> Vec<u8> {
    managed_clip_with(false, "B")
}

/// `managed_clip` plus an unnamed BSTriShape (12) with no shader and no alpha.
pub fn managed_clip_and_bare_shape() -> Vec<u8> {
    managed_clip_with(true, "B")
}

/// `managed_clip` with the second sequence (block 3) named "SpecialIdle".
pub fn managed_clip_special_idle() -> Vec<u8> {
    managed_clip_with(false, "SpecialIdle")
}

/// NiNode "Root" (0; extra [1]; controller 14; children [2]) ; BSXFlags 1 (1) ; BSTriShape "S" (2) -> BSLSP (3) ->
/// manager-controlled LSCF var 11 (4, flags 0x68, NiBlendFloatInterpolator 6) -> LSCF var 20 (5, blend 7) ;
/// NiFloatInterpolator 0.0 (8, 9) over NiFloatData LINEAR (0, 0) (1, 1) (10, 11) ; NiTextKeyExtraData (12) ;
/// NiControllerSequence `name` (13; one CB per controller, bound by ref; Loop, 1, 0..1) ; NiControllerManager (14)
/// listing it, with NiMultiTargetTransformController (15, targets [2]) and NiDefaultAVObjectPalette (16, "S" -> 2).
pub fn idle_clip(name: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = |n: &mut Nif, x: &str| n.string(x);
    let (root, bsx, sh) = (s(&mut n, "Root"), s(&mut n, "BSX"), s(&mut n, "S"));
    let (seq_name, prop) = (s(&mut n, name), s(&mut n, "BSLightingShaderProperty"));
    let ct = s(&mut n, "BSLightingShaderPropertyFloatController");
    let (id11, id20) = (s(&mut n, "11"), s(&mut n, "20"));
    let (start, end) = (s(&mut n, "start"), s(&mut n, "end"));
    let w = W::default().i32(root).u32(1).i32(1).i32(14);
    n.block("NiNode", avobj(w).u32(1).i32(2).u32(0).0);
    n.block("BSXFlags", W::default().i32(bsx).u32(1).0);
    n.block("BSTriShape", bstri_named(sh, 3, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 4, &[]));
    for (next, blend, var) in [(5, 6, 11), (-1, 7, 20)] {
        n.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(next, 0x68, 3, W::default().i32(blend).u32(var)),
        );
    }
    for _ in 0..2 {
        n.block(
            "NiBlendFloatInterpolator",
            W::default().u8(1).u8(0).f(0.0).f(0.0).0,
        );
    }
    for d in [10, 11] {
        n.block("NiFloatInterpolator", W::default().f(0.0).i32(d).0);
    }
    for _ in 0..2 {
        n.block("NiFloatData", float_data(1));
    }
    n.block(
        "NiTextKeyExtraData",
        W::default()
            .i32(-1)
            .u32(2)
            .f(0.0)
            .i32(start)
            .f(1.0)
            .i32(end)
            .0,
    );
    let mut w = W::default().i32(seq_name).u32(2).u32(0);
    for (interp, ctrl, cid) in [(8, 4, id11), (9, 5, id20)] {
        w = w
            .i32(interp)
            .i32(ctrl)
            .u8(0)
            .i32(sh)
            .i32(prop)
            .i32(ct)
            .i32(cid)
            .i32(-1);
    }
    n.block(
        "NiControllerSequence",
        w.f(1.0) // weight
            .i32(12) // text keys
            .u32(0) // cycle
            .fs(&[1.0, 0.0, 1.0]) // freq, start, stop
            .i32(14) // manager
            .i32(root) // accum root name
            .u16(0)
            .0,
    );
    n.block(
        "NiControllerManager",
        ctrl_body(15, 0x48, 0, W::default().u8(0).u32(1).i32(13).i32(16)),
    );
    n.block(
        "NiMultiTargetTransformController",
        ctrl_body(-1, 0x48, 0, W::default().u16(1).i32(2)),
    );
    n.block(
        "NiDefaultAVObjectPalette",
        W::default().i32(0).u32(1).sized("S").i32(2).0,
    );
    n.bytes()
}

fn managed_clip_with(bare: bool, b_name: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = |n: &mut Nif, x: &str| n.string(x);
    let (root, a, bb, shape) = (
        s(&mut n, "Root"),
        s(&mut n, "A"),
        s(&mut n, b_name),
        s(&mut n, "shape"),
    );
    let prop = s(&mut n, "BSLightingShaderProperty");
    let ct = s(&mut n, "BSLightingShaderPropertyFloatController");
    let (id11, empty) = (s(&mut n, "11"), s(&mut n, ""));
    n.block(
        "NiNode",
        avobj(W::default().i32(root).u32(0).i32(1)).u32(0).u32(0).0,
    );
    n.block(
        "NiControllerManager",
        ctrl_body(9, 0x48, 0, W::default().u8(1).u32(2).i32(2).i32(3).i32(4)),
    );
    let seq = |name: i32, cbs: &[(i32, i32, i32)]| {
        let mut w = W::default().i32(name).u32(cbs.len() as u32).u32(0);
        for &(interp, cid, iid) in cbs {
            w = w
                .i32(interp)
                .i32(7)
                .u8(0)
                .i32(shape)
                .i32(prop)
                .i32(ct)
                .i32(cid)
                .i32(iid);
        }
        w.f(1.0) // weight
            .i32(-1) // text keys
            .u32(0) // cycle
            .fs(&[1.0, 0.0, 1.0]) // freq, start, stop
            .i32(1) // manager
            .i32(root) // accum root name
            .u16(0)
            .0
    };
    n.block(
        "NiControllerSequence",
        seq(a, &[(10, id11, -1), (10, -1, -1)]),
    );
    n.block("NiControllerSequence", seq(bb, &[(11, empty, -1)]));
    n.block(
        "NiDefaultAVObjectPalette",
        W::default().i32(0).u32(1).sized("shape").i32(5).0,
    );
    n.block("BSTriShape", bstri(6, -1));
    n.block("BSLightingShaderProperty", lsp_body(1, &[], 7, &[1.0]));
    n.block(
        "BSLightingShaderPropertyFloatController",
        ctrl_body(-1, 0x68, 6, W::default().i32(8).u32(11)),
    );
    // flags (manager controlled), array size, threshold, value
    n.block(
        "NiBlendFloatInterpolator",
        W::default().u8(1).u8(0).f(0.0).f(0.0).0,
    );
    n.block(
        "NiMultiTargetTransformController",
        ctrl_body(-1, 0x48, 0, W::default().u16(0)),
    );
    n.block("NiFloatInterpolator", W::default().f(0.0).i32(-1).0);
    n.block("NiFloatInterpolator", W::default().f(0.0).i32(-1).0);
    if bare {
        n.block("BSTriShape", bstri(-1, -1));
    }
    n.bytes()
}

/// Two clips over two manager-controlled controllers, everything bound by ref, each CB with its own keyed
/// interpolator. NiNode "Root" (0); NiControllerSequence "A" (1) and "B" (2); BSTriShape "S" (3) -> BSLSP (4,
/// controller 5) -> LSCF var 11 (5, flags 0x68, next 6, NiBlendFloatInterpolator 7) -> LSCF var 20 (6, 0x68, next -1,
/// blend 8). CB interpolators 9 (A, ctrl 5, ID "11"), 10 (A, ctrl 6, ID "20"), 11 (B, ctrl 5, ID "11"),
/// 12 (B, ctrl 6, ID "20"), NiFloatInterpolator 0.0 over NiFloatData LINEAR (0,0)(1,1) 13..16. Sequence B has a
/// third CB: controller -1, node "T" (no such shape), ID "11", interpolator 11: it binds nothing.
/// NiTextKeyExtraData (17) "start" at 0 and "end" at 1, named by A. No manager: the model reads every sequence.
pub fn managed_pair() -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = |n: &mut Nif, x: &str| n.string(x);
    let (root, a, bb, sh, t) = (
        s(&mut n, "Root"),
        s(&mut n, "A"),
        s(&mut n, "B"),
        s(&mut n, "S"),
        s(&mut n, "T"),
    );
    let prop = s(&mut n, "BSLightingShaderProperty");
    let ct = s(&mut n, "BSLightingShaderPropertyFloatController");
    let (id11, id20) = (s(&mut n, "11"), s(&mut n, "20"));
    let (start, end) = (s(&mut n, "start"), s(&mut n, "end"));
    n.block(
        "NiNode",
        avobj(W::default().i32(root).u32(0).i32(-1))
            .u32(1)
            .i32(3)
            .u32(0)
            .0,
    );
    // (interpolator, controller, node, controller ID)
    let seq = |name: i32, text_keys: i32, cbs: &[(i32, i32, i32, i32)]| {
        let mut w = W::default().i32(name).u32(cbs.len() as u32).u32(0);
        for &(interp, ctrl, node, cid) in cbs {
            w = w
                .i32(interp)
                .i32(ctrl)
                .u8(0)
                .i32(node)
                .i32(prop)
                .i32(ct)
                .i32(cid)
                .i32(-1);
        }
        w.f(1.0) // weight
            .i32(text_keys)
            .u32(0) // cycle
            .fs(&[1.0, 0.0, 1.0]) // freq, start, stop
            .i32(-1) // manager
            .i32(-1) // accum root name
            .u16(0)
            .0
    };
    n.block(
        "NiControllerSequence",
        seq(a, 17, &[(9, 5, sh, id11), (10, 6, sh, id20)]),
    );
    n.block(
        "NiControllerSequence",
        seq(
            bb,
            -1,
            &[(11, 5, sh, id11), (12, 6, sh, id20), (11, -1, t, id11)],
        ),
    );
    n.block("BSTriShape", bstri_named(sh, 4, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 5, &[]));
    for (next, var, blend) in [(6, 11, 7), (-1, 20, 8)] {
        n.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(next, 0x68, 4, W::default().i32(blend).u32(var)),
        );
    }
    for _ in 0..2 {
        n.block(
            "NiBlendFloatInterpolator",
            W::default().u8(1).u8(0).f(0.0).f(0.0).0,
        );
    }
    for d in 13..17 {
        n.block("NiFloatInterpolator", W::default().f(0.0).i32(d).0);
    }
    for _ in 0..4 {
        n.block("NiFloatData", float_data(1));
    }
    n.block(
        "NiTextKeyExtraData",
        W::default()
            .i32(-1)
            .u32(2)
            .f(0.0)
            .i32(start)
            .f(1.0)
            .i32(end)
            .0,
    );
    n.bytes()
}

/// NiControllerSequence body with one controlled block and every string null.
pub fn sequence_body() -> Vec<u8> {
    W::default()
        .i32(-1)
        .u32(1)
        .u32(0)
        .i32(-1)
        .i32(-1)
        .u8(0)
        .i32(-1)
        .i32(-1)
        .i32(-1)
        .i32(-1)
        .i32(-1)
        .f(1.0)
        .i32(-1)
        .u32(0)
        .fs(&[1.0, 0.0, 1.0])
        .i32(-1)
        .i32(-1)
        .u16(0)
        .0
}

/// Every scene builder that exists so far.
pub fn all() -> Vec<Vec<u8>> {
    vec![
        one_block_nif("BSLightingShaderProperty", lsp_body(1, &[], -1, &[1.0])),
        free_chain(),
        alpha_testref(),
        managed_clip(),
        all_extras(),
        root_extras(),
        shared_alpha_and_set(),
        quirks(),
        alpha_shape(0x12EC),
        reordered(false, "S"),
        reordered(true, "S"),
        dup_names(),
        shared_alpha_with_testref_chain(),
        shared_alpha_with_managed_ctrl(),
        shared_alpha_two_ctrl_chain(),
        one_shape_set(&["textures\\a.dds", "textures\\a_n.dds"]),
        two_shapes_one_shader(),
        emit_scene("BSX", 0x83, true),
        shader_ctrl(false),
        shader_ctrl(true),
        keyed_pair(Share::No, [1, 2]),
        keyed_pair(Share::Data, [1, 1]),
        keyed_pair(Share::Interp, [1, 1]),
        keyed_pair(Share::No, [3, 1]),
        keyed_with_sequence(Some(4)),
        keyed_with_sequence(None),
        animated(Some(1), 3),
        animated(None, 1),
        animated(Some(0x80), 0),
        two_props_one_ctrl(),
        managed_pair(),
        two_animated(),
    ]
}

/// One shape (0) -> BSLSP (2) -> texture set (1) with the given slot paths.
pub fn one_shape_set(paths: &[&str]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", bstri_named(s, 2, -1));
    n.block("BSShaderTextureSet", texset(paths));
    n.block("BSLightingShaderProperty", lsp(0, 1));
    n.bytes()
}

/// One of each editable extra (BSX 0x83 "BSX", BODYTRI "a\r\nb", int 7, bool 1 "PG_IGNORE", float -0.0, BSInvMarker
/// 4712/6283/0/1.0) plus a NiStringsExtraData (read-only row).
pub fn all_extras() -> Vec<u8> {
    let mut n = Nif::new(100);
    add_extras(&mut n);
    n.bytes()
}

fn add_extras(n: &mut Nif) {
    let (bsx, bodytri, val, nm, pg, f, inv, ss) = (
        n.string("BSX"),
        n.string("BODYTRI"),
        n.string("a\r\nb"),
        n.string("Count"),
        n.string("PG_IGNORE"),
        n.string("Scale"),
        n.string("INV"),
        n.string("Strs"),
    );
    n.block("BSXFlags", W::default().i32(bsx).u32(0x83).0);
    n.block("NiStringExtraData", W::default().i32(bodytri).i32(val).0);
    n.block("NiIntegerExtraData", W::default().i32(nm).u32(7).0);
    n.block("NiBooleanExtraData", W::default().i32(pg).u8(1).0);
    n.block("NiFloatExtraData", W::default().i32(f).f(-0.0).0);
    n.block(
        "BSInvMarker",
        W::default().i32(inv).u16(4712).u16(6283).u16(0).f(1.0).0,
    );
    n.block(
        "NiStringsExtraData",
        W::default().i32(ss).u32(1).sized("x").0,
    );
}

/// `all_extras` blocks (0-6) with a root NiNode (7, roots = [7]) listing them in order, a -1 entry after block 2.
pub fn root_extras() -> Vec<u8> {
    let mut n = Nif::new(100);
    add_extras(&mut n);
    let r = n.string("Root");
    let mut w = W::default().i32(r).u32(8);
    for e in [0, 1, 2, -1, 3, 4, 5, 6] {
        w = w.i32(e);
    }
    n.block("NiNode", avobj(w.i32(-1)).u32(0).u32(0).0);
    n.roots = vec![7];
    n.bytes()
}

/// Root NiNode (0) with BSTriShapes "A" (1) and "B" (2) whose BSLSPs (5, 6) share one BSShaderTextureSet (3) and
/// one NiAlphaProperty (4).
pub fn shared_alpha_and_set() -> Vec<u8> {
    let mut n = Nif::new(100);
    let (r, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block(
        "NiNode",
        avobj(W::default().i32(r).u32(0).i32(-1))
            .u32(2)
            .i32(1)
            .i32(2)
            .u32(0)
            .0,
    );
    n.block("BSTriShape", bstri_named(a, 5, 4));
    n.block("BSTriShape", bstri_named(b, 6, 4));
    n.block("BSShaderTextureSet", texset(&["textures\\a.dds"]));
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], -1))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    n.block("BSLightingShaderProperty", lsp(0, 3));
    n.block("BSLightingShaderProperty", lsp(0, 3));
    n.bytes()
}

/// Shapes "A" (0) and "B" (1) whose shaders are reversed against shape order (A -> 5, B -> 4), one texture set (2) with
/// slot 0 `path`, and an orphan BSLSP (3) on the set ahead of both shaders (4, 5).
pub fn reversed_owners(path: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    n.block("BSTriShape", bstri_named(a, 5, -1));
    n.block("BSTriShape", bstri_named(b, 4, -1));
    n.block("BSShaderTextureSet", texset(&[path]));
    for _ in 0..3 {
        n.block("BSLightingShaderProperty", lsp(0, 2));
    }
    n.bytes()
}

/// Real-file quirks in one scene: footer roots [2, 0]; an unused type entry; strings "Shape" x2 and ""; a null extra
/// entry on the root; the BSLSP (3) above its shape (1) and the alpha (0) below it; emissive multiple -0.0 and
/// glossiness 1e38; a controller (5) with interpolator -1; flags 0x20 with no manager; type-index top bit on block 4.
pub fn quirks() -> Vec<u8> {
    let mut n = Nif::new(100);
    n.add_type("NiPSysData"); // unused
    n.strings = ["Shape", "Shape", "", "Root"].map(String::from).to_vec();
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], -1))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    n.block("BSTriShape", bstri_named(0, 3, 0));
    n.block(
        "NiNode",
        avobj(W::default().i32(3).u32(2).i32(-1).i32(4).i32(-1))
            .u32(1)
            .i32(1)
            .u32(0)
            .0,
    );
    let mut lsp = lsp_body(0, &[], 5, &[]);
    lsp[56..60].copy_from_slice(&(-0.0f32).to_le_bytes()); // emissive multiple
    lsp[72..76].copy_from_slice(&1e38f32.to_le_bytes()); // glossiness
    n.block("BSLightingShaderProperty", lsp);
    n.block("BSXFlags", W::default().i32(2).u32(0x83).0);
    n.block(
        "BSLightingShaderPropertyFloatController",
        ctrl_body(-1, 0x68, 3, W::default().i32(-1).u32(11)),
    );
    n.type_flags = vec![0, 0, 0, 0, 0x8000];
    n.roots = vec![2, 0];
    n.bytes()
}

/// BSTriShape "S" (0) -> NiAlphaProperty (1) with the given flags and threshold 128.
pub fn alpha_shape(flags: u16) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", bstri_named(s, -1, 1));
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], -1))
            .u16(flags)
            .u8(128)
            .0,
    );
    n.bytes()
}

/// One shape and its BSLSP, in either order: shape (0) + BSLSP (1), or BSLSP (0) + shape (1) when `swap`.
pub fn reordered(swap: bool, name: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string(name);
    if swap {
        n.block("BSLightingShaderProperty", lsp(0, -1));
        n.block("BSTriShape", bstri_named(s, 0, -1));
    } else {
        n.block("BSTriShape", bstri_named(s, 1, -1));
        n.block("BSLightingShaderProperty", lsp(0, -1));
    }
    n.bytes()
}

/// Two BSTriShapes both named "A" (0, 1) with their own BSLSPs (2, 3).
pub fn dup_names() -> Vec<u8> {
    let mut n = Nif::new(100);
    let a = n.string("A");
    n.block("BSTriShape", bstri_named(a, 2, -1));
    n.block("BSTriShape", bstri_named(a, 3, -1));
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.bytes()
}

fn shared_alpha_chain(ctrl_flags: u16) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (r, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block(
        "NiNode",
        avobj(W::default().i32(r).u32(0).i32(-1))
            .u32(2)
            .i32(1)
            .i32(2)
            .u32(0)
            .0,
    );
    n.block("BSTriShape", bstri_named(a, 3, 4));
    n.block("BSTriShape", bstri_named(b, 3, 4));
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], 5))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    n.block(
        "BSNiAlphaPropertyTestRefController",
        ctrl_body(-1, ctrl_flags, 4, W::default().i32(6)),
    );
    n.block("NiFloatInterpolator", W::default().f(1.0).i32(7).0);
    n.block("NiFloatData", float_data(1));
    n.bytes()
}

/// Root (0), BSTriShapes "A" (1) and "B" (2) sharing BSLSP (3) and NiAlphaProperty (4), whose free
/// BSNiAlphaPropertyTestRefController (5) -> NiFloatInterpolator (6) -> NiFloatData (7).
pub fn shared_alpha_with_testref_chain() -> Vec<u8> {
    shared_alpha_chain(0x48)
}

/// Same as `shared_alpha_with_testref_chain` but the controller is Manager Controlled (flags 0x68).
pub fn shared_alpha_with_managed_ctrl() -> Vec<u8> {
    shared_alpha_chain(0x68)
}

/// Like `shared_alpha_with_testref_chain` but the chain is two controllers (5, 6) sharing one
/// NiFloatInterpolator (7) over NiFloatData (8).
pub fn shared_alpha_two_ctrl_chain() -> Vec<u8> {
    let mut n = Nif::new(100);
    let (r, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block(
        "NiNode",
        avobj(W::default().i32(r).u32(0).i32(-1))
            .u32(2)
            .i32(1)
            .i32(2)
            .u32(0)
            .0,
    );
    n.block("BSTriShape", bstri_named(a, 3, 4));
    n.block("BSTriShape", bstri_named(b, 3, 4));
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.block(
        "NiAlphaProperty",
        W::default()
            .raw(&nif::net::encode_net(-1, &[], 5))
            .u16(0x00ED)
            .u8(128)
            .0,
    );
    for next in [6, -1] {
        n.block(
            "BSNiAlphaPropertyTestRefController",
            ctrl_body(next, 0x48, 4, W::default().i32(7)),
        );
    }
    n.block("NiFloatInterpolator", W::default().f(1.0).i32(8).0);
    n.block("NiFloatData", float_data(1));
    n.bytes()
}

/// BSTriShape "S" (0) -> BSLSP (1) of `shader_type` with the given trailer floats.
pub fn lsp_shape(shader_type: u32, trailer: &[f32]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", bstri_named(s, 1, -1));
    n.block(
        "BSLightingShaderProperty",
        lsp_body(shader_type, &[], -1, trailer),
    );
    n.bytes()
}

/// Two shapes (0, 1) on one BSLSP (3) with a texture set (2).
pub fn two_shapes_one_shader() -> Vec<u8> {
    let mut n = Nif::new(100);
    let (a, b) = (n.string("A"), n.string("B"));
    n.block("BSTriShape", bstri_named(a, 3, -1));
    n.block("BSTriShape", bstri_named(b, 3, -1));
    n.block("BSShaderTextureSet", texset(&["textures\\a.dds"]));
    n.block("BSLightingShaderProperty", lsp(0, 2));
    n.bytes()
}

/// Root NiNode (3) with a BSXFlags (0, named `bsx_name`, value `bsx`) -> shape "S" (1) -> BSLSP (2); no texture set.
/// `roots = [3]`; `on_root = false` leaves the BSXFlags out of the root's extra list.
pub fn emit_scene(bsx_name: &str, bsx: u32, on_root: bool) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (b, s, r) = (n.string(bsx_name), n.string("S"), n.string("Root"));
    n.block("BSXFlags", W::default().i32(b).u32(bsx).0);
    n.block("BSTriShape", bstri_named(s, 2, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], -1, &[]));
    let w = W::default().i32(r);
    let w = if on_root { w.u32(1).i32(0) } else { w.u32(0) };
    n.block("NiNode", avobj(w.i32(-1)).u32(0).u32(0).0);
    n.roots = vec![3];
    n.bytes()
}

/// BSTriShape "S" (0) -> BSLSP (1) -> free LSCF var 11 (2) -> NiFloatInterpolator 0.5 (3). With `shared`, a second
/// controller var 20 (3) follows the first and both use one interpolator (4).
pub fn shader_ctrl(shared: bool) -> Vec<u8> {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", bstri_named(s, 1, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 2, &[]));
    let (interp, second) = if shared { (4, 3) } else { (3, -1) };
    n.block(
        "BSLightingShaderPropertyFloatController",
        ctrl_body(second, 0x48, 1, W::default().i32(interp).u32(11)),
    );
    if shared {
        n.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(-1, 0x48, 1, W::default().i32(interp).u32(20)),
        );
    }
    n.block("NiFloatInterpolator", W::default().f(0.5).i32(-1).0);
    n.bytes()
}

pub enum Share {
    No,
    Data,
    Interp,
}

/// BSTriShape "S" (0) -> BSLSP (1, controller 2) -> LSCF var 11 (2, next 3, interp 4) -> LSCF var 20 (3, next -1,
/// interp 5; 4 with Share::Interp). NiFloatInterpolator 0.5 (4, data 6) and 0.25 (5, data 7; 6 with Share::Data).
/// NiFloatData of `types[0]` (6) and `types[1]` (7). All 8 blocks always exist; unreferenced ones are orphans.
pub fn keyed_pair(share: Share, types: [u32; 2]) -> Vec<u8> {
    keyed_nif(share, types).bytes()
}

/// `keyed_pair(Share::No, [1, 2])` plus a NiControllerSequence (8) whose one controlled block names interpolator
/// `seq_interp`. `seq_interp: None` adds a sequence-only NiFloatInterpolator 0.75 (9) over ctrl 2's data 6 and names
/// that instead.
pub fn keyed_with_sequence(seq_interp: Option<i32>) -> Vec<u8> {
    let mut n = keyed_nif(Share::No, [1, 2]);
    let mut seq = sequence_body();
    seq[12..16].copy_from_slice(&seq_interp.unwrap_or(9).to_le_bytes()); // controlled block 0's interpolator
    n.block("NiControllerSequence", seq);
    if seq_interp.is_none() {
        n.block("NiFloatInterpolator", W::default().f(0.75).i32(6).0);
    }
    n.bytes()
}

/// `keyed_pair(Share::No, [1, 2])` plus a BSEffectShaderProperty (8), which no shape shows, with a `class` controller (9)
/// on interpolator 4 (`same_interp`), or on its own (10) over the same data 6.
pub fn keyed_with_glow(class: &str, same_interp: bool) -> Vec<u8> {
    let mut n = keyed_nif(Share::No, [1, 2]);
    n.block("BSEffectShaderProperty", nif::net::encode_net(-1, &[], 9));
    let interp = if same_interp { 4 } else { 10 };
    let tail = match class {
        // Morpher Flags, Data, Always Update, one MorphWeight
        "NiGeomMorpherController" => W::default().u16(0).i32(-1).u8(0).u32(1).i32(interp).f(1.0),
        // nine interpolators, three counts, five floats, three bools, Shader Property
        "BSProceduralLightningController" => {
            let w = (0..8).fold(W::default().i32(interp), |w, _| w.i32(-1));
            let w = w.u16(0).u16(0).u16(0).fs(&[0.0; 5]);
            w.u8(0).u8(0).u8(0).i32(-1)
        }
        _ => W::default().i32(interp).u32(0),
    };
    n.block(class, ctrl_body(-1, 0x48, 8, tail));
    if !same_interp {
        n.block("NiFloatInterpolator", W::default().f(0.5).i32(6).0);
    }
    n.bytes()
}

fn keyed_nif(share: Share, types: [u32; 2]) -> Nif {
    let mut n = Nif::new(100);
    let s = n.string("S");
    n.block("BSTriShape", bstri_named(s, 1, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 2, &[]));
    let second = if matches!(share, Share::Interp) { 4 } else { 5 };
    for (next, var, interp) in [(3, 11, 4), (-1, 20, second)] {
        n.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(next, 0x48, 1, W::default().i32(interp).u32(var)),
        );
    }
    let data = if matches!(share, Share::Data) { 6 } else { 7 };
    n.block("NiFloatInterpolator", W::default().f(0.5).i32(6).0);
    n.block("NiFloatInterpolator", W::default().f(0.25).i32(data).0);
    n.block("NiFloatData", float_data(types[0]));
    n.block("NiFloatData", float_data(types[1]));
    n
}

/// NiNode "Root" (0; roots [0]; extra list [1] when `bsx` is Some, else empty; children [2]) ; BSXFlags "BSX" (1,
/// value bsx.unwrap_or(0)) ; BSTriShape "S" (2) -> BSLSP (3, controller 4 when n > 0, else -1) ; n free LSCF
/// controllers 4.. (vars 11, 20, 21; flags 0x48; target 3; next = the following one, last -1), controller k ->
/// NiFloatInterpolator 0.0 (4+n+k) -> NiFloatData LINEAR (4+2n+k). n <= 3.
pub fn animated(bsx: Option<u32>, n: usize) -> Vec<u8> {
    assert!(n <= 3);
    let mut b = Nif::new(100);
    let (r, x, s) = (b.string("Root"), b.string("BSX"), b.string("S"));
    let extra: &[i32] = if bsx.is_some() { &[1] } else { &[] };
    let mut w = W::default().i32(r).u32(extra.len() as u32);
    for e in extra {
        w = w.i32(*e);
    }
    b.block("NiNode", avobj(w.i32(-1)).u32(1).i32(2).u32(0).0);
    b.block("BSXFlags", W::default().i32(x).u32(bsx.unwrap_or(0)).0);
    b.block("BSTriShape", bstri_named(s, 3, -1));
    let first = if n > 0 { 4 } else { -1 };
    b.block("BSLightingShaderProperty", lsp_body(0, &[], first, &[]));
    for (k, var) in [11, 20, 21].into_iter().take(n).enumerate() {
        let next = if k + 1 < n { 5 + k as i32 } else { -1 };
        let interp = (4 + n + k) as i32;
        b.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(next, 0x48, 3, W::default().i32(interp).u32(var)),
        );
    }
    for k in 0..n {
        let data = (4 + 2 * n + k) as i32;
        b.block("NiFloatInterpolator", W::default().f(0.0).i32(data).0);
    }
    for _ in 0..n {
        b.block("NiFloatData", float_data(1));
    }
    b.bytes()
}

/// BSTriShapes "S" (0) and "T" (1) on their own BSLSPs (2, 3), whose controller refs both name one free LSCF var 11
/// (4, target 2) -> NiFloatInterpolator 0.0 (5) -> NiFloatData LINEAR (6). Not something a tool writes.
pub fn two_props_one_ctrl() -> Vec<u8> {
    let mut n = Nif::new(100);
    let (s, t) = (n.string("S"), n.string("T"));
    n.block("BSTriShape", bstri_named(s, 2, -1));
    n.block("BSTriShape", bstri_named(t, 3, -1));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 4, &[]));
    n.block("BSLightingShaderProperty", lsp_body(0, &[], 4, &[]));
    n.block(
        "BSLightingShaderPropertyFloatController",
        ctrl_body(-1, 0x48, 2, W::default().i32(5).u32(11)),
    );
    n.block("NiFloatInterpolator", W::default().f(0.0).i32(6).0);
    n.block("NiFloatData", float_data(1));
    n.bytes()
}

/// NiNode "Root" (0; extra [1]; children [2, 3]) ; BSXFlags "BSX" 1 (1) ; BSTriShape "S" (2) -> BSLSP (4) and
/// BSTriShape "T" (3) -> BSLSP (5) ; each BSLSP has one free LSCF var 11 (6 on 4, 7 on 5; flags 0x48) ->
/// NiFloatInterpolator 0.0 (8, 9) -> NiFloatData LINEAR (10, 11).
pub fn two_animated() -> Vec<u8> {
    let mut b = Nif::new(100);
    let (r, x, s, t) = (
        b.string("Root"),
        b.string("BSX"),
        b.string("S"),
        b.string("T"),
    );
    let w = W::default().i32(r).u32(1).i32(1).i32(-1);
    b.block("NiNode", avobj(w).u32(2).i32(2).i32(3).u32(0).0);
    b.block("BSXFlags", W::default().i32(x).u32(1).0);
    b.block("BSTriShape", bstri_named(s, 4, -1));
    b.block("BSTriShape", bstri_named(t, 5, -1));
    b.block("BSLightingShaderProperty", lsp_body(0, &[], 6, &[]));
    b.block("BSLightingShaderProperty", lsp_body(0, &[], 7, &[]));
    for (target, interp) in [(4, 8), (5, 9)] {
        b.block(
            "BSLightingShaderPropertyFloatController",
            ctrl_body(-1, 0x48, target, W::default().i32(interp).u32(11)),
        );
    }
    for data in [10, 11] {
        b.block("NiFloatInterpolator", W::default().f(0.0).i32(data).0);
    }
    for _ in 0..2 {
        b.block("NiFloatData", float_data(1));
    }
    b.bytes()
}

/// A shape of LE or SE.
pub fn shape(bsver: u32, name: i32, shader: i32, alpha: i32) -> (&'static str, Vec<u8>) {
    match bsver {
        100 => ("BSTriShape", bstri_named(name, shader, alpha)),
        // data, skin, no materials, no active material, no update
        _ => {
            let w = avobj(net(name)).i32(-1).i32(-1).u32(0).i32(-1);
            ("NiTriShape", w.u8(0).i32(shader).i32(alpha).0)
        }
    }
}

pub fn node(name: i32, extra: &[i32], children: &[i32]) -> Vec<u8> {
    let mut w = W::default().i32(name).u32(extra.len() as u32);
    for e in extra {
        w = w.i32(*e);
    }
    w = avobj(w.i32(-1)).u32(children.len() as u32);
    for c in children {
        w = w.i32(*c);
    }
    w.u32(0).0
}

/// Root (0) with shapes "A" (1) and "B" (2); shaders 3 and 4 with texture sets 5 and 6; one alpha (7) for both.
pub fn two(bsver: u32) -> Vec<u8> {
    let mut n = Nif::new(bsver);
    let (r, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block("NiNode", node(r, &[], &[1, 2]));
    for (name, shader) in [(a, 3), (b, 4)] {
        let (kind, body) = shape(bsver, name, shader, 7);
        n.block(kind, body);
    }
    n.block("BSLightingShaderProperty", lsp(0, 5));
    n.block("BSLightingShaderProperty", lsp(0, 6));
    n.block("BSShaderTextureSet", texset(&["a.dds"]));
    n.block("BSShaderTextureSet", texset(&["b.dds"]));
    n.block("NiAlphaProperty", net(-1).u16(0xED).u8(128).0);
    n.bytes()
}

/// A `kind` block of zeros with no refs but `set`, and `list` refs in the array behind the count `count`.
pub fn blank(kind: &str, set: &[(&str, i32)], list: Option<(&str, i32)>) -> Vec<u8> {
    let one = |body: Vec<u8>| {
        let mut n = Nif::new(100);
        // For a name, which is 0.
        n.string("x");
        n.block(kind, body);
        n.bytes()
    };
    let fits = |n: &usize| {
        let b = one(vec![0; *n]);
        nif::schema::links(&Header::parse(&b).unwrap(), &b, 0).is_ok()
    };
    let mut d = vec![0; (0..2000).find(fits).unwrap()];
    if let Some((count, to)) = list {
        let b = one(d.clone());
        let v = nif::schema::read(&Header::parse(&b).unwrap(), &b, 0, 0).unwrap();
        let at = v.iter().find(|n| n.name == count).unwrap().at;
        d[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        d.splice(at + 4..at + 4, to.to_le_bytes());
        // The new ref is past the end of a file of one block.
        let b = one([&d[..at + 4], &[0; 4], &d[at + 8..]].concat());
        for r in nif::schema::links(&Header::parse(&b).unwrap(), &b, 0)
            .unwrap()
            .refs
        {
            if r.at != at + 4 {
                d[r.at..r.at + 4].copy_from_slice(&(-1i32).to_le_bytes());
            }
        }
        return d;
    }
    let b = one(d.clone());
    for r in nif::schema::links(&Header::parse(&b).unwrap(), &b, 0)
        .unwrap()
        .refs
    {
        let to = set.iter().find(|s| s.0 == r.path).map_or(-1, |s| s.1);
        d[r.at..r.at + 4].copy_from_slice(&to.to_le_bytes());
    }
    d
}

/// A `BSEffectShaderProperty` with the first string as its name.
pub fn effect(source: &str, greyscale: &str) -> Vec<u8> {
    // flags, offset and scale, source, clamp mode and its three bytes, falloff, colour, scale, depth, greyscale
    let w = W::default().raw(&net(0).0).u32(0x8000_0000).u32(0x21);
    let w = w.fs(&[0.0, 0.0, 1.0, 1.0]).sized(source);
    let w = w.u8(3).u8(255).u8(0).u8(0).fs(&[1.0, 1.0, 0.0, 0.0]);
    w.fs(&[1.0; 4]).f(1.0).f(100.0).sized(greyscale).0
}

/// One upright triangle (0), seen from the front and the back, with an effect shader (1) of `textures/white.dds`.
pub fn effect_tri() -> Vec<u8> {
    let mut n = Nif::new(100);
    let name = n.string("Haze");
    let w = avobj(net(name)).fs(&[3.0, 0.0, 3.0, 8.0]).i32(-1).i32(1);
    let w = w.i32(-1).u64((1 << 44) | 4); // Vertex, 16-byte records
    let w = w.u16(2).u16(3).u32(3 * 16 + 12);
    let w = w.fs(&[0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0]);
    let w = w.fs(&[0.0, 0.0, 10.0, 0.0]);
    let w = w.u16(0).u16(1).u16(2).u16(0).u16(2).u16(1).u32(0);
    n.block("BSTriShape", w.0);
    n.block("BSEffectShaderProperty", effect("textures\\white.dds", ""));
    n.roots = vec![0];
    n.bytes()
}

/// Root (0), 7 up, with a lit triangle for each of `skins`: shape (2 + 3 i), skin instance and skin data. Each skin data
/// has the transform "add x, y, z after scaling by the fourth number". `effect`: with an effect shader (1).
pub fn skinned_tris(skins: &[[f32; 4]], effect_shader: bool) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (root, name) = (n.string("Root"), n.string("Skin"));
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let w = net(root).u32(14).fs(&[0.0, 0.0, 7.0]).fs(&turn).f(1.0);
    let w = w.i32(-1).u32(skins.len() as u32);
    let w = (0..skins.len()).fold(w, |w, i| w.i32(2 + 3 * i as i32));
    n.block("NiNode", w.u32(0).0);
    match effect_shader {
        true => n.block("BSEffectShaderProperty", effect("textures\\white.dds", "")),
        false => n.block("BSLightingShaderProperty", lsp(0, -1)),
    };
    for (i, [x, y, z, scale]) in skins.iter().enumerate() {
        let skin = 3 + 3 * i as i32;
        let w = avobj(net(name)).fs(&[0.0; 4]).i32(skin).i32(1).i32(-1);
        let w = w.u64((1 << 44) | 4); // Vertex, 16-byte records
        let w = w.u16(1).u16(3).u32(3 * 16 + 6);
        let w = w.fs(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        let w = w.fs(&[0.0, 0.0, 1.0, 0.0]);
        n.block("BSTriShape", w.u16(0).u16(1).u16(2).u32(0).0);
        let w = W::default().i32(skin + 1).i32(-1).i32(0).u32(0);
        n.block("NiSkinInstance", w.0);
        let w = W::default().fs(&turn).fs(&[*x, *y, *z]).f(*scale);
        n.block("NiSkinData", w.u32(0).u8(0).0);
    }
    n.roots = vec![0];
    n.bytes()
}

/// Root (0) with "Door" (1), a node at (10, 0, 0), and "Post" (2), a green triangle from there to -X. The door's "Leaf"
/// (4), a red one, goes to +X; with `skin` it hangs on the door as its only bone. Each of `clips` lasts a second and
/// opens the door by 90 degrees about z; one named "Vanish" hides it at the half.
pub fn door(clips: &[&str], skin: bool) -> Vec<u8> {
    door_on(clips, usize::from(skin))
}

/// `door` whose skin has its bone as often as `bones` says; 0 for no skin.
pub fn door_on(clips: &[&str], bones: usize) -> Vec<u8> {
    let skin = bones > 0;
    use nif::keys::{encode_transform, encode_transform_interp};
    use nif::keys::{Key, KeyGroup, Rotation, TransformInterp, TransformKeys};
    let mut n = Nif::new(100);
    let names = ["Root", "Door", "Post", "Leaf"].map(|s| n.string(s));
    let turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let leaf: &[i32] = if skin { &[1, 2, 4] } else { &[1, 2] };
    n.block("NiNode", node(names[0], &[], leaf));
    let w = net(names[1]).u32(14).fs(&[10.0, 0.0, 0.0]).fs(&turn);
    let w = w.f(1.0).i32(-1).u32(u32::from(!skin));
    let w = if skin { w } else { w.i32(4) };
    n.block("NiNode", w.u32(0).0);
    let tri = |name: i32, x: [f32; 2], shader: i32, skin: i32| {
        let w = avobj(net(name)).fs(&[0.0; 4]).i32(skin).i32(shader).i32(-1);
        // Vertex, and four weights and four bones for a skin.
        let (flags, size) = if skin < 0 { (0x01, 16) } else { (0x41, 28) };
        let w = w.u64((flags << 44) | u64::from(size / 4u32));
        let w = w.u16(2).u16(3).u32(3 * size + 12);
        let at = [[x[0], 0.0, 0.0], [x[1], 0.0, 0.0], [x[0], 0.0, 10.0]];
        let w = at.iter().fold(w, |w, p| {
            let w = w.fs(p).f(0.0);
            // 1.0 as a half float, then the bones.
            if skin < 0 {
                w
            } else {
                w.u16(0x3C00).u16(0).u32(0).u32(0)
            }
        });
        w.u16(0).u16(1).u16(2).u16(0).u16(2).u16(1).u32(0).0
    };
    n.block("BSTriShape", tri(names[2], [10.0, 0.0], 3, -1));
    n.block("BSLightingShaderProperty", lsp(0, 6));
    let x = if skin { [10.0, 20.0] } else { [0.0, 10.0] };
    n.block("BSTriShape", tri(names[3], x, 5, if skin { 8 } else { -1 }));
    n.block("BSLightingShaderProperty", lsp(0, 7));
    n.block("BSShaderTextureSet", texset(&["textures\\green.dds"]));
    n.block("BSShaderTextureSet", texset(&["textures\\red.dds"]));
    if skin {
        let w = W::default().i32(9).i32(-1).i32(0).u32(bones as u32);
        n.block("NiSkinInstance", (0..bones).fold(w, |w, _| w.i32(1)).0);
        let w = W::default().fs(&turn).fs(&[0.0; 3]).f(1.0);
        let w = (0..bones).fold(w.u32(bones as u32).u8(0), |w, _| {
            let w = w.fs(&turn).fs(&[-10.0, 0.0, 0.0]).f(1.0);
            w.fs(&[0.0; 4]).u16(0)
        });
        n.block("NiSkinData", w.0);
    }
    let group = |keys: &[(f32, f32)]| KeyGroup {
        key_type: Some(1),
        keys: keys
            .iter()
            .map(|(time, value)| Key {
                time: *time,
                value: *value,
                forward: None,
                backward: None,
                tbc: None,
            })
            .collect(),
    };
    let mut sequences = vec![];
    for clip in clips {
        let (interp, kind) = match *clip {
            "Vanish" => {
                let w = W::default().u32(2).u32(5);
                let data = n.block("NiBoolData", w.f(0.0).u8(1).f(0.5).u8(0).0);
                let w = W::default().u8(2).i32(data);
                (n.block("NiBoolInterpolator", w.0), "NiVisController")
            }
            _ => {
                let quarter = std::f32::consts::FRAC_PI_2;
                let still = || group(&[(0.0, 0.0)]);
                let keys = TransformKeys {
                    rotation: Rotation::Xyz([
                        still(),
                        still(),
                        group(&[(0.0, 0.0), (1.0, quarter)]),
                    ]),
                    translation: KeyGroup::default(),
                    scale: KeyGroup::default(),
                };
                let own = TransformInterp {
                    translation: [f32::MIN; 3],
                    rotation: [f32::MIN; 4],
                    scale: f32::MIN,
                    data: n.block("NiTransformData", encode_transform(&keys)),
                };
                let own = encode_transform_interp(&own);
                let interp = n.block("NiTransformInterpolator", own);
                (interp, "NiTransformController")
            }
        };
        let (name, kind) = (n.string(clip), n.string(kind));
        let w = W::default().i32(name).u32(1).u32(1).i32(interp).i32(-1);
        let w = w.u8(0).i32(names[1]).i32(-1).i32(kind).i32(-1).i32(-1);
        let w = w.f(1.0).i32(-1).u32(2).f(1.0).f(0.0).f(1.0);
        let w = w.i32(-1).i32(-1).u16(0);
        sequences.push(n.block("NiControllerSequence", w.0));
    }
    if !clips.is_empty() {
        let w = W::default().u8(0).u32(sequences.len() as u32);
        let w = sequences.iter().fold(w, |w, s| w.i32(*s)).i32(-1);
        n.block("NiControllerManager", ctrl_body(-1, 0x4C, 0, w));
    }
    n.roots = vec![0];
    n.bytes()
}

/// Root (0) with "Flame" (1), a particle system: a red-hot flame of 2 x 2 atlas frames, 40 particles a second that live
/// 1 s, rise with 10 and are pushed up by 5. Its emitter is moved up by 3. With `clip`, only the sequence "Burn" (13)
/// makes it emit, from 0 to 1 s and not after; "Still" (11), listed before it, doesn't.
pub fn flame(clip: bool) -> Vec<u8> {
    flame_of(clip, false)
}

/// [`flame`] whose emitter (7) is a NiPSysMeshEmitter on the triangle of block 11, which hangs on node 10. Every
/// number of the emitter is its own.
pub fn flame_from_a_mesh() -> Vec<u8> {
    flame_of(false, true)
}

fn flame_of(clip: bool, mesh: bool) -> Vec<u8> {
    let mut n = Nif::new(100);
    let names = [
        "",
        "Root",
        "Flame",
        "Emitter:0",
        "Age",
        "Gravity",
        "Burn",
        "Still",
    ]
    .map(|s| n.string(s));
    n.block("NiNode", node(names[1], &[], &[1, 10]));
    let w = avobj(W::default().i32(names[2]).u32(0).i32(5))
        .fs(&[0.0; 4])
        .i32(-1)
        .i32(2);
    let w = w
        .i32(3)
        .u64((1026 << 44) | 0x51)
        .u16(0)
        .u16(0)
        .u16(0)
        .u16(0)
        .i32(4);
    n.block("NiParticleSystem", w.u8(1).u32(3).i32(7).i32(8).i32(9).0);
    n.block("BSEffectShaderProperty", effect("textures\\white.dds", ""));
    // Added to what is behind it: SRC_ALPHA, ONE.
    n.block(
        "NiAlphaProperty",
        W::default().raw(&net(0).0).u16(1 | 6 << 1).u8(0).0,
    );
    let w = W::default()
        .i32(0)
        .u16(200)
        .u8(0)
        .u8(0)
        .u8(1)
        .u16(0)
        .u32(0)
        .u8(0)
        .fs(&[0.0; 4]);
    let w = w
        .u8(1)
        .u16(0)
        .i32(-1)
        .u8(1)
        .u16(0)
        .u8(1)
        .u8(0)
        .u8(0)
        .u8(0)
        .u8(1)
        .u32(4);
    let w = [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5], [0.5, 0.5]]
        .iter()
        .fold(w, |w, [u, v]| w.fs(&[*u, 0.5, *v, 0.5]));
    n.block("NiPSysData", w.f(1.0).u16(0).fs(&[0.0; 3]).u8(0).0);
    let flags = 0x48 | if clip { 0x20 } else { 0 };
    let w = W::default()
        .i32(-1)
        .u16(flags)
        .fs(&[1.0, 0.0, 0.0, 1.0])
        .i32(1);
    n.block("NiPSysEmitterCtlr", w.i32(6).i32(names[3]).i32(-1).0);
    n.block("NiFloatInterpolator", W::default().f(40.0).i32(-1).0);
    let head = |name, order| W::default().i32(name).u32(order).i32(1).u8(1);
    let w = head(names[3], 1000);
    if mesh {
        // speed, declination, planar angle (each with its variation), colour, radius and life
        let w = w.fs(&[10.0, 1.0, 0.5, 0.25, 0.75, 0.125]);
        let w = w.fs(&[0.1, 0.2, 0.3, 0.4]).fs(&[2.0, 0.5, 1.5, 0.375]);
        let w = w.u32(1).i32(11).u32(0).u32(1).fs(&[1.0, 0.0, 0.0]);
        n.block("NiPSysMeshEmitter", w.0);
    } else {
        let w = w.fs(&[10.0, 0.0, 0.0, 0.0, 0.0, 0.0]).fs(&[1.0; 4]);
        n.block(
            "NiPSysSphereEmitter",
            w.fs(&[2.0, 0.0, 1.0, 0.0]).i32(10).f(0.5).0,
        );
    }
    n.block("NiPSysPositionModifier", head(names[4], 6000).0);
    let w = head(names[5], 4000)
        .i32(-1)
        .fs(&[0.0, 0.0, 1.0, 0.0, 5.0])
        .u32(0);
    n.block("NiPSysGravityModifier", w.fs(&[0.0, 1.0]).u8(0).0);
    let up = W::default().raw(&net(0).0).u32(14).fs(&[0.0, 0.0, 3.0]);
    let up = up
        .fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0])
        .i32(-1);
    let up = match mesh {
        true => up.u32(1).i32(11),
        false => up.u32(0),
    };
    n.block("NiNode", up.u32(0).0);
    if mesh {
        let w = avobj(net(0)).fs(&[0.0; 4]).i32(-1).i32(-1).i32(-1);
        let w = w.u64((1 << 44) | 4).u16(2).u16(3).u32(3 * 16 + 12);
        let w = w.fs(&[0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0]);
        let w = w.fs(&[0.0, 0.0, 10.0, 0.0]);
        let w = w.u16(0).u16(1).u16(2).u16(0).u16(2).u16(1).u32(0);
        n.block("BSTriShape", w.0);
    }
    if clip {
        let sequence = |name, interpolator: i32| {
            let w = W::default()
                .i32(name)
                .u32(1)
                .u32(1)
                .i32(interpolator)
                .i32(5)
                .u8(0);
            let w = w
                .i32(-1)
                .i32(-1)
                .i32(-1)
                .i32(-1)
                .i32(-1)
                .f(1.0)
                .i32(-1)
                .u32(2);
            w.fs(&[1.0, 0.0, 1.0]).i32(-1).i32(-1).u16(0).0
        };
        n.block("NiControllerSequence", sequence(names[7], 12));
        n.block("NiFloatInterpolator", W::default().f(0.0).i32(-1).0);
        n.block("NiControllerSequence", sequence(names[6], 14));
        n.block("NiFloatInterpolator", W::default().f(f32::MIN).i32(15).0);
        n.block(
            "NiFloatData",
            W::default().u32(2).u32(5).fs(&[0.0, 40.0, 0.9, 0.0]).0,
        );
    }
    n.bytes()
}

/// Root (0) with "A" (1) and "B" (2), which share one effect shader (3), and "C" (4) with a lighting shader (5).
pub fn effects(bsver: u32) -> Vec<u8> {
    let mut n = Nif::new(bsver);
    let names = ["", "Root", "A", "B", "C"].map(|s| n.string(s));
    n.block("NiNode", node(names[1], &[], &[1, 2, 4]));
    for name in [names[2], names[3]] {
        let (kind, body) = shape(bsver, name, 3, -1);
        n.block(kind, body);
    }
    let fx = effect("textures\\fx.dds", "textures\\grey.dds");
    n.block("BSEffectShaderProperty", fx);
    let (kind, body) = shape(bsver, names[4], 5, -1);
    n.block(kind, body);
    n.block("BSLightingShaderProperty", lsp(0, -1));
    n.bytes()
}

/// A rotation about (10, 20, 30) degrees.
pub const TILTED: [f32; 9] = [
    0.813_797_7,
    -0.469_846_3,
    0.342_020_1,
    0.543_838_1,
    0.823_172_9,
    -0.163_175_9,
    -0.204_874_1,
    0.318_795_8,
    0.925_416_6,
];

/// `b` with the transform of the shape or node `block` turned by `m`, row by row.
pub fn turned(b: &[u8], block: usize, m: [f32; 9]) -> Vec<u8> {
    let mut b = b.to_vec();
    let h = Header::parse(&b).unwrap();
    // name, no extra data, controller, flags, translation
    let at = h.offsets[block] + 16 + 12;
    assert_eq!(b[h.offsets[block] + 4..][..4], [0; 4]);
    for (i, v) in m.iter().enumerate() {
        b[at + 4 * i..][..4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

/// A node, its interpolator and its keys.
pub type Moved<'a> = (
    &'a str,
    nif::keys::TransformInterp,
    Option<nif::keys::TransformKeys>,
);

/// An interpolator that leaves everything alone.
pub const ALONE: nif::keys::TransformInterp = nif::keys::TransformInterp {
    translation: [f32::MIN; 3],
    rotation: [f32::MIN; 4],
    scale: f32::MIN,
    data: -1,
};

/// Root (0) with "Door" (1), which has the shape "Leaf" (2), and with "Post" (3). Each clip goes from 0 to 2 s and has
/// an interpolator for each track and a block for its keys; all are listed by a manager on the root.
pub fn moving(clips: &[(&str, Vec<Moved>)]) -> Vec<u8> {
    use nif::keys::{encode_transform, encode_transform_interp, TransformInterp};
    let mut n = Nif::new(100);
    let names = ["Root", "Door", "Leaf", "Post"].map(|s| n.string(s));
    let kind = n.string("NiTransformController");
    // The manager comes last.
    let blocks = |c: &(&str, Vec<Moved>)| {
        let of = |t: &Moved| 1 + usize::from(t.2.is_some());
        1 + c.1.iter().map(of).sum::<usize>()
    };
    let manager = match clips.len() {
        0 => -1,
        _ => 4 + clips.iter().map(blocks).sum::<usize>() as i32,
    };
    let av = |w: W| {
        let w = w.u32(14).fs(&[0.0; 3]);
        w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).f(1.0)
    };
    let kids = |w: W, kids: &[i32]| {
        let w = w.i32(-1).u32(kids.len() as u32);
        kids.iter().fold(w, |w, k| w.i32(*k)).u32(0).0
    };
    let root = W::default().i32(names[0]).u32(0).i32(manager);
    n.block("NiNode", kids(av(root), &[1, 3]));
    n.block("NiNode", kids(av(net(names[1])), &[2]));
    n.block("BSTriShape", bstri_named(names[2], -1, -1));
    n.block("NiNode", kids(av(net(names[3])), &[]));
    let mut list = vec![];
    for (name, tracks) in clips {
        let name = n.string(name);
        let mut w = W::default().i32(name).u32(tracks.len() as u32).u32(1);
        for (node, own, keys) in tracks {
            let keys = keys.as_ref().map(encode_transform);
            let data = keys.map_or(own.data, |k| n.block("NiTransformData", k));
            let own = encode_transform_interp(&TransformInterp { data, ..*own });
            let interp = n.block("NiTransformInterpolator", own);
            w = w.i32(interp).i32(-1).u8(0).i32(n.string(node)).i32(-1);
            w = w.i32(kind).i32(-1).i32(-1);
        }
        let w = w.f(1.0).i32(-1).u32(2).f(1.0).f(0.0).f(2.0);
        let w = w.i32(manager).i32(names[0]).u16(0);
        list.push(n.block("NiControllerSequence", w.0));
    }
    if manager != -1 {
        let w = W::default().u8(0).u32(list.len() as u32);
        let w = list.iter().fold(w, |w, s| w.i32(*s)).i32(-1);
        let at = n.block("NiControllerManager", ctrl_body(-1, 0x4C, 0, w));
        assert_eq!(at, manager);
    }
    n.roots = vec![0];
    n.bytes()
}
