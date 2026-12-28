//! The error heatmap off the UI thread (item 15, DECISIONS AG58): one job at a time on the worker pattern, keyed by
//! (result, mip, channel, full scale). The result `Arc` stands for the texture and its encode revision. The heatmap
//! on show stays until the one for the current key lands, but only for the same mip (a heatmap of another mip is
//! never stretched over this one: the plain image shows instead, DECISIONS AG62). A result that differs from the
//! current key only in its full scale is shown at once, so a slider drag never leaves the heatmap blank (AG63);
//! any other result for an older key is dropped.
use crate::model::preview::PreviewOut;
use crate::model::view::{heatmap_of, Channel};
use crate::model::AppModel;
use crate::worker::{or_send, spawn_or_send, WorkerMsg};
use std::sync::Arc;

/// A heatmap ready to upload: `width * height * 4` RGBA bytes.
#[derive(Debug)]
pub struct HeatImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
pub(crate) struct HeatKey {
    out: Arc<PreviewOut>,
    mip: usize,
    channel: Channel,
    full_scale: f32,
}

impl HeatKey {
    /// Same picture, only the full scale may differ.
    fn same_view(&self, o: &HeatKey) -> bool {
        Arc::ptr_eq(&self.out, &o.out) && self.mip == o.mip && self.channel == o.channel
    }
}

impl PartialEq for HeatKey {
    fn eq(&self, o: &HeatKey) -> bool {
        self.same_view(o) && self.full_scale == o.full_scale
    }
}

#[derive(Default)]
pub(crate) struct HeatJob {
    next_id: u64,
    /// The job in flight: its id and key.
    running: Option<(u64, HeatKey)>,
    /// The heatmap on show and its key (`None` image: that key has no heatmap, e.g. a DDS input).
    shown: Option<(HeatKey, Option<Arc<HeatImage>>)>,
}

impl HeatJob {
    /// Nothing in flight or on show; the ids go on, so a late result of a dropped job can never match a new one.
    pub(crate) fn cleared(&self) -> HeatJob {
        HeatJob {
            next_id: self.next_id,
            ..HeatJob::default()
        }
    }
}

impl AppModel {
    fn heat_wanted(&self) -> Option<HeatKey> {
        if !self.view.heatmap {
            return None;
        }
        Some(HeatKey {
            out: self.preview.encoded.shown()?.clone(),
            mip: self.view.mip,
            channel: self.view.channel,
            full_scale: self.view.full_scale,
        })
    }

    /// Once a frame: starts the heatmap for the current view when it differs from the one on show and nothing is in
    /// flight. Returns at once; the image lands through `poll`.
    pub fn heatmap_frame(&mut self) {
        // Off, the one on show would keep its whole result alive (source, decoded mip and image).
        if !self.view.heatmap {
            self.preview.heat.shown = None;
        }
        let Some(want) = self.heat_wanted() else {
            return;
        };
        let h = &mut self.preview.heat;
        if h.running.is_some() || h.shown.as_ref().is_some_and(|(k, _)| *k == want) {
            return;
        }
        h.next_id += 1;
        let id = h.next_id;
        h.running = Some((id, want.clone()));
        let refused = move |_| WorkerMsg::Heatmap { id, image: None };
        spawn_or_send(self.tx.clone(), "heatmap", refused, move |tx| {
            // A panic is this job's "no heatmap" (trace-debug #26), so its key is not retried every frame.
            let made = or_send(
                tx,
                || heatmap_of(&want.out, want.mip, want.channel, want.full_scale),
                |_| WorkerMsg::Heatmap { id, image: None },
            );
            let image = made.map(|(width, height, rgba)| {
                Arc::new(HeatImage {
                    width,
                    height,
                    rgba,
                })
            });
            let _ = tx.send(WorkerMsg::Heatmap { id, image });
        });
    }

    pub(super) fn heatmap_landed(&mut self, id: u64, image: Option<Arc<HeatImage>>) {
        let want = self.heat_wanted();
        let h = &mut self.preview.heat;
        let Some((_, key)) = h.running.take_if(|(rid, _)| *rid == id) else {
            return;
        };
        if want.as_ref().is_some_and(|w| key.same_view(w)) {
            h.shown = Some((key, image));
        }
    }

    /// A heatmap job is in flight: the app keeps frames coming until it lands. Not part of `busy()`, which locks
    /// edits; the heatmap is view-only.
    pub fn heatmap_pending(&self) -> bool {
        self.preview.heat.running.is_some()
    }

    /// The heatmap on show: the one made for the mip on view (an older full scale is fine), else none.
    pub fn heatmap_image(&self) -> Option<Arc<HeatImage>> {
        let (key, image) = self.preview.heat.shown.as_ref()?;
        let want = self.heat_wanted()?;
        // Another mip is not this picture; only the scale may lag.
        (key.mip == want.mip).then(|| image.clone()).flatten()
    }

    /// The heatmap is on but the one for the current key has not landed (the legend says "updating…").
    pub fn heatmap_updating(&self) -> bool {
        self.heat_wanted().is_some_and(|w| {
            self.preview
                .heat
                .shown
                .as_ref()
                .is_none_or(|(k, _)| *k != w)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{bare_model, panicked};
    use crate::model::{preview, Dialog};

    /// Trace-debug #26: job A's panic lands after job B started; B keeps running and its result is shown.
    #[test]
    fn a_stale_heatmap_panic_does_not_blank_the_current_job() {
        let mut m = bare_model();
        let out = Arc::new(preview::PreviewOut {
            note: None,
            subtype: None,
            result: engine::session::PreviewResult {
                rdo_skipped: false,
                source: engine::session::SourcePreview {
                    first_level: 0,
                    dims: vec![(1, 1)],
                    levels: vec![],
                    display: None,
                },
                format: engine::config::Format::Rgba8,
                srgb: false,
                display: None,
                faces: 1,
                levels: vec![],
                validation: Default::default(),
                warnings: vec![],
                normal_len: vec![],
            },
            decoded: Default::default(),
        });
        m.preview.encoded = preview::EncodedState::Done(out);
        m.view.heatmap = true;
        let key = m.heat_wanted().unwrap();
        m.preview.heat.running = Some((2, key));
        // Job 1 panicked: its own tagged result, then the dialog.
        m.handle(WorkerMsg::Heatmap { id: 1, image: None });
        m.handle(panicked("heatmap"));
        assert!(m.heatmap_pending(), "job 2 is still in flight");
        assert!(matches!(m.dialog, Some(Dialog::Error(_))));
    }
}
