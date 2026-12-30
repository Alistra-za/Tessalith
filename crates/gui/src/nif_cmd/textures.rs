//! `check --textures`: the textures that `render` would ask for and not get (Note OY).
use super::files::Input;
use super::rows::Finding;
use super::sources::Sources;
use nif::material::SLSF2_TRUE_PBR;
use nif::scan::{scan, Shader};
use render3d::textures::register_for_slot;
use std::cell::RefCell;
use std::collections::HashMap;

/// A warning for each shape and slot whose texture isn't found, and one for each archive or file that can't be read.
pub(super) fn missing(file: &Input, b: &[u8], sources: &Sources) -> Vec<Finding> {
    let Ok(s) = scan(b) else {
        return vec![];
    };
    let problems = RefCell::new(vec![]);
    let of = sources.of(std::slice::from_ref(file), &problems);
    let mut there = HashMap::new();
    let mut out = vec![];
    for row in &s.shapes {
        let slots = match &row.shader {
            Shader::Lighting(l, slots) => {
                let pbr = l.slsf2 & SLSF2_TRUE_PBR != 0;
                let msn = l.slsf1 & (1 << 12) != 0;
                let read = |i| register_for_slot(l.shader_type, pbr, msn, i).is_some();
                let read = slots.iter().enumerate().filter(|(i, _)| read(*i));
                read.map(|(i, t)| (format!("slot {}", i + 1), t)).collect()
            }
            Shader::Effect(e) => {
                let mut all = vec![("source".to_string(), &e.source)];
                // Greyscale to colour and to alpha are what read the palette.
                if e.slsf1 & (1 << 4 | 1 << 5) != 0 {
                    all.push(("greyscale".to_string(), &e.greyscale));
                }
                all
            }
            _ => vec![],
        };
        for (slot, t) in slots {
            if t.norm.is_empty()
                || *there.entry(&t.norm[..]).or_insert_with(|| {
                    let before = problems.borrow().len();
                    // One that is there and can't be read is told by that problem alone.
                    let named = |p: &String| p.to_lowercase().replace('\\', "/").contains(&t.norm);
                    of(&t.norm).is_some() || problems.borrow()[before..].iter().any(named)
                })
            {
                continue;
            }
            out.push(Finding {
                error: false,
                block: Some(row.block),
                shape: row.head.name.as_deref().map(str::to_string),
                text: format!("Texture not found, {slot}: {}", nif::text::label(&t.norm)),
                fix: None,
            });
        }
    }
    drop(of);
    out.extend(problems.into_inner().into_iter().map(|text| Finding {
        error: false,
        block: None,
        shape: None,
        text,
        fix: None,
    }));
    out
}
