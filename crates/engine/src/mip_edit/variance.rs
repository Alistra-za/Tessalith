//! Variance is relative to the last retained mip, never to a previously baked level.
use super::{
    prepare_base, profile, Bake, Content, Effort, Format, MipKeyword, MipLevels, NormalBase,
    Refused, Source,
};
use crate::{
    bake::{bake_shift, baked_roughness, LengthPyramid, NormalVariance},
    config::BakeRule,
    mips,
    ops::Domain,
};
use texcore::{
    dds::{read_dds_header, DdsPixelFormat},
    decode::decode_input_level_rgba,
    image::Rgba32F,
    mip_edit::check_shape,
};

pub(super) struct Variance {
    pub rule: BakeRule,
    normal: NormalVariance,
}

impl Variance {
    pub fn new(
        bake: Bake<'_>,
        member: (u32, u32),
        resume: bool,
        clamp: f64,
    ) -> Result<Self, Refused> {
        let (rule, bytes) = match bake {
            Bake::Roughness(n) => (BakeRule::Roughness, n),
            Bake::Gloss(n) => (BakeRule::Gloss, n),
        };
        let lengths = lengths(bytes, member, resume).map_err(|e| Refused::Normal(e.to_string()))?;
        let normal = NormalVariance::new(lengths, member, clamp).map_err(Refused::Normal)?;
        Ok(Self { rule, normal })
    }

    pub fn apply(
        &self,
        level: &mut Rgba32F,
        index: usize,
        smallest: bool,
        gloss: &mut Option<Rgba32F>,
    ) {
        match self.rule {
            BakeRule::Roughness => {
                let w = level.width;
                for (i, q) in level.px.iter_mut().enumerate() {
                    q[0] = baked_roughness(
                        q[0],
                        self.normal.add_at(index, i as u32 % w, i as u32 / w),
                    );
                }
            }
            BakeRule::Gloss => {
                let mean = gloss.take().expect("gloss has a separate squared chain");
                let alpha = |i: usize| mean.px[i][1];
                if smallest {
                    mips::bake_smallest_gloss(level, index, &self.normal, 1, alpha);
                } else {
                    mips::write_gloss(level, 1, alpha, |x, y| self.normal.add_at(index, x, y));
                    *gloss = Some(mips::box_down(&mean));
                }
            }
        }
    }
}

fn lengths(bytes: &[u8], member: (u32, u32), resume: bool) -> Result<LengthPyramid, Refused> {
    let dds = read_dds_header(bytes, bytes.len() as u64)?;
    check_shape(&dds)?;
    if dds.is_cubemap {
        return Err(Refused::Cube);
    }
    let (width, height, ref r) = dds.levels[0];
    let size = (width, height);
    let data = &bytes[dds.payload_offset()..][r.clone()];
    let mut p = profile(Content::Normal, Format::Rgba8, Effort::Default);
    p.channels.reconstruct_z = matches!(dds.format, DdsPixelFormat::Rg8 | DdsPixelFormat::Bc5);
    p.format = Format::Rgba8;
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    let shift = bake_shift(size, member);
    if size == member
        || (size != (1, 1) && ((!resume && shift.is_ok()) || (resume && reaches(size, member))))
    {
        let src = Source {
            width,
            height,
            data,
            format: dds.format,
            check: false,
            threshold: None,
            signed: false,
        };
        let mut mean = src.first(&mut p, false, None)?.img;
        if !resume || size == member {
            return Ok(LengthPyramid::from_first(size, mean));
        }
        // Only the direction surviving at the start of the extension counts (Note XH).
        while (mean.width, mean.height) != member {
            mean = mips::box_down(&mean);
        }
        mips::normalize_base(&mut mean, Domain::Normal, NormalBase::Renormalize);
        return Ok(LengthPyramid::build(&mean));
    }
    let px = decode_input_level_rgba(dds.format, width, height, data)?;
    let base = prepare_base(Rgba32F { width, height, px }, &p, false, false).img;
    if resume && size != member {
        let mut mean = mips::area_resample(&base, member, false);
        mips::normalize_base(&mut mean, Domain::Normal, NormalBase::Renormalize);
        Ok(LengthPyramid::build(&mean))
    } else if !resume && shift.is_err() {
        Ok(LengthPyramid::fitted(&base, member))
    } else {
        Ok(LengthPyramid::build(&base))
    }
}

fn reaches((mut w, mut h): (u32, u32), member: (u32, u32)) -> bool {
    while w > member.0 || h > member.1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        if (w, h) == member {
            return true;
        }
    }
    false
}
