//! Window and layout memory (item 3, DECISIONS AG3, AG17-AG20): what is saved in `gui.toml` `[layout]`, how the saved
//! window is fitted to the monitors, and the debounce that keeps the file from being written every frame.
use crate::model::sets_filter::SetsFilter;
use crate::model::texture_view::{ColumnPrefs, SetFilter, SortKey};
use crate::model::view::{Channel, ViewState};
use crate::model::viewport3d::Look;
use crate::model::Filter;
use crate::settings::{
    LayoutSettings, LookSettings, WindowSettings, DETAILS_NAMES, HIDE_HELPERS, WIDTH_IDS,
    WIDTH_RANGE,
};
use crate::ui::panel_ids;
use eframe::egui::{self, pos2, vec2, Rect};
use std::time::{Duration, Instant};

/// The window size of a first start, and of a `gui.toml` without a usable window.
pub const DEFAULT_SIZE: [f32; 2] = [1400.0, 900.0];

/// Note RJ8: the smallest window, in points. Half of a 1920 px screen is 960, so a window still snaps there.
pub const MIN_SIZE: [f32; 2] = [960.0, 600.0];

/// `MIN_SIZE`, or less where the smallest monitor (its work area, at its scale) has no room for it: the window
/// manager would keep part of such a window off the screen.
pub fn min_size(monitors: &[(Rect, Option<f32>)]) -> [f32; 2] {
    monitors.iter().fold(MIN_SIZE, |[w, h], (area, scale)| {
        let ppp = scale.unwrap_or(1.0);
        [w.min(area.width() / ppp), h.min(area.height() / ppp)]
    })
}

/// The largest window in whole egui points that fits the device's surface.
pub fn surface_cap(max_dim: u32, ppp: f32) -> egui::Vec2 {
    egui::Vec2::splat((max_dim as f32 / ppp).floor())
}

/// Before the device exists, use wgpu's default 8192-pixel limit.
pub fn cap_to_surface(size: [f32; 2], ppp: f32) -> [f32; 2] {
    egui::Vec2::from(size).min(surface_cap(8192, ppp)).into()
}

/// A saved window must show at least this many pixels (both ways) on some monitor.
const MIN_VISIBLE: f32 = 64.0;
/// The top of the window that must be on a monitor so it can be dragged.
const TITLE_BAR: f32 = 32.0;

/// The saved rectangle (pixels) fitted to the monitors (pixels, the primary first), AG18. With no monitor info it is
/// returned as it is. A rectangle that shows less than 64 x 64 px on every monitor is centred on the primary monitor
/// at its saved size, at most 90% of the monitor. One that shows enough stays where it is, except that a side bigger
/// than all the monitors together shrinks to them and a title bar off every monitor moves onto one.
pub fn fit_window(saved: Rect, monitors: &[Rect]) -> Rect {
    fit_window_over(saved, monitors, egui::Vec2::ZERO)
}

/// `fit_window` where the centred window is no smaller than `min` (Note RJ8). One that then has more than the monitor
/// starts at its top left, so the title bar is on it.
fn fit_window_over(saved: Rect, monitors: &[Rect], min: egui::Vec2) -> Rect {
    let Some(primary) = monitors.first() else {
        return saved;
    };
    let shown = monitors.iter().any(|m| {
        let i = m.intersect(saved);
        i.width() >= MIN_VISIBLE && i.height() >= MIN_VISIBLE
    });
    if !shown {
        let size = vec2(
            saved.width().min(primary.width() * 0.9),
            saved.height().min(primary.height() * 0.9),
        )
        .max(min);
        return Rect::from_min_size((primary.center() - size / 2.0).max(primary.min), size);
    }
    let all = monitors.iter().fold(*primary, |a, m| a.union(*m));
    let (mut min, mut size) = (saved.min, saved.size());
    if size.x > all.width() {
        (size.x, min.x) = (all.width(), all.min.x);
    }
    if size.y > all.height() {
        (size.y, min.y) = (all.height(), all.min.y);
    }
    let r = Rect::from_min_size(min, size);
    // The title bar must be on a monitor, or the window cannot be dragged: else it comes down (or up) onto the monitor
    // that shows the most of the window.
    let bar = Rect::from_min_size(min, vec2(size.x, TITLE_BAR));
    let bar_shown = monitors.iter().any(|m| {
        let i = m.intersect(bar);
        i.width() >= MIN_VISIBLE && i.height() >= TITLE_BAR
    });
    if !bar_shown {
        let shown = |m: &&Rect| {
            let i = m.intersect(r);
            i.width().max(0.0) * i.height().max(0.0)
        };
        if let Some(m) = monitors.iter().max_by(|a, b| shown(a).total_cmp(&shown(b))) {
            min.y = min.y.clamp(m.min.y, (m.max.y - TITLE_BAR).max(m.min.y));
        }
    }
    Rect::from_min_size(min, size)
}

/// What `ViewportBuilder` is given at start, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InitialWindow {
    pub size: [f32; 2],
    /// `None`: the OS places the window.
    pub pos: Option<[f32; 2]>,
    pub maximized: bool,
}

/// Fit the saved window at its saved scale, then cap it using the saved and reported monitor scales.
pub fn initial_window(layout: &LayoutSettings, monitors: &[(Rect, Option<f32>)]) -> InitialWindow {
    let ppp = layout.window.map_or(1.0, |w| w.ppp);
    let min = min_size(monitors);
    let (size, pos) = match layout.window.map(|w| WindowSettings {
        w: w.w.max(min[0]),
        h: w.h.max(min[1]),
        ..w
    }) {
        None => (DEFAULT_SIZE, None),
        Some(w) if monitors.is_empty() => ([w.w, w.h], None),
        Some(w) => {
            let px = Rect::from_min_size(pos2(w.x, w.y) * ppp, vec2(w.w, w.h) * ppp);
            let areas: Vec<_> = monitors.iter().map(|(area, _)| *area).collect();
            let r = fit_window_over(px, &areas, egui::Vec2::from(min) * ppp);
            (
                [r.width() / ppp, r.height() / ppp],
                Some([r.min.x / ppp, r.min.y / ppp]),
            )
        }
    };
    let largest_ppp = monitors
        .iter()
        .filter_map(|(_, scale)| *scale)
        .fold(ppp, f32::max);
    InitialWindow {
        size: cap_to_surface(size, largest_ppp),
        pos,
        // shortcut: on a monitor wider than 8192 px, maximized restore can oversize the first frame.
        // Cap maximized startup natively if the first-frame MaxInnerSize/InnerSize correction is too late there.
        maximized: layout.window.is_some_and(|w| w.maximized),
    }
}

/// The monitors' work areas in pixels and native pixels per point, primary first. Empty when Windows cannot say.
/// AG18 uses `windows-sys` because winit has no monitor list before the window exists.
#[cfg(windows)]
pub fn monitors() -> Vec<(Rect, Option<f32>)> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        // SAFETY: `out` is the `&mut Vec` passed below, alive for the whole enumeration.
        let list = unsafe { &mut *(out as *mut Vec<(bool, Rect, Option<f32>)>) };
        // SAFETY: `MONITORINFO` is a `repr(C)` struct of `u32`s and `RECT`s (four `i32`s), so all-zero bytes are a
        // valid value.
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        // SAFETY: `m` is the monitor handle `EnumDisplayMonitors` passes to this callback, valid while it runs; `info`
        // is a live local whose `cbSize` names `MONITORINFO`, so Windows writes one `MONITORINFO` through the pointer.
        if unsafe { GetMonitorInfoW(m, &mut info) } != 0 {
            let r = info.rcWork;
            list.push((
                info.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
                Rect::from_min_max(
                    pos2(r.left as f32, r.top as f32),
                    pos2(r.right as f32, r.bottom as f32),
                ),
                monitor_scale(m),
            ));
        }
        1
    }
    let mut list: Vec<(bool, Rect, Option<f32>)> = vec![];
    // SAFETY: plain Win32 calls. The process is made per-monitor DPI aware first (winit does the same a moment later and
    // then finds it done), so the rectangles are real pixels and not scaled ones.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            &mut list as *mut _ as LPARAM,
        );
    }
    list.sort_by_key(|(primary, _, _)| !primary);
    list.into_iter().map(|(_, r, scale)| (r, scale)).collect()
}

#[cfg(windows)]
fn monitor_scale(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<f32> {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::USER_DEFAULT_SCREEN_DPI;

    let (mut dpi_x, mut dpi_y) = (0, 0);
    // SAFETY: both outputs are live locals. Windows returns an error for an invalid monitor handle.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } == 0 {
        Some(dpi_x as f32 / USER_DEFAULT_SCREEN_DPI as f32)
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn monitors() -> Vec<(Rect, Option<f32>)> {
    vec![]
}

/// Writes at most once per [`SaveDebounce::DELAY`] (AG19): the first change starts the wait, later changes inside it
/// ride along, and `due` is true once when it is over.
#[derive(Debug, Default)]
pub struct SaveDebounce {
    since: Option<Instant>,
}

impl SaveDebounce {
    pub const DELAY: Duration = Duration::from_secs(2);
    pub fn changed(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }
    pub fn pending(&self) -> bool {
        self.since.is_some()
    }
    /// True once per wait, when it has run out.
    pub fn due(&mut self, now: Instant) -> bool {
        match self.since {
            Some(t) if now.saturating_duration_since(t) >= Self::DELAY => {
                self.since = None;
                true
            }
            _ => false,
        }
    }
}

/// The panels that keep the width the user dragged to apart from egui's own (see `ui::chosen_width_panel`).
fn keeps_chosen_width(name: &str) -> bool {
    matches!(name, "textures" | "sets" | "meshes-tree")
}

/// The width of panel `name` as egui has it, else the restored size not yet applied; the chosen width where the panel
/// keeps one.
pub fn panel_width(ctx: &egui::Context, name: &str) -> Option<f32> {
    if keeps_chosen_width(name) {
        return ctx.data_mut(|d| d.get_persisted::<f32>(panel_ids::chosen_width_id(name)));
    }
    // Review round 1 (Critical): a panel not built this session keeps the width restored for it.
    panel_ids::panel_rect(ctx, name)
        .map(|r| r.width())
        .or_else(|| panel_ids::pending_size(ctx, name))
}

/// Everything [`capture`] reads, in a form that is cheap to build and compare: the app captures (which allocates) only
/// on a frame where this changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    rects: [Option<Rect>; 2],
    states: [Option<bool>; 3],
    ppp: Option<f32>,
    widths: [Option<f32>; WIDTH_IDS.len()],
    bottom_height: Option<f32>,
    meshes_view: bool,
    filter: Filter,
    prefs: ColumnPrefs,
    /// The Sets filter without its search, which is not saved (R17).
    sets: SetsFilter,
    channel: Channel,
    looks: (Look, Look),
    settings_window: Option<Rect>,
    details: [bool; DETAILS_NAMES.len()],
}

/// The 3D settings window's rectangle this frame, if it has been shown and its size has settled (AG132), as
/// `default_rect` takes it back (Note FM31).
pub fn settings_window_now(ctx: &egui::Context) -> Option<Rect> {
    crate::ui::set_preview::settings_window_saved_rect(ctx)
}

pub fn probe(
    ctx: &egui::Context,
    filter: &Filter,
    prefs: &ColumnPrefs,
    sets: &SetsFilter,
    view: &ViewState,
    looks: (&Look, &Look),
) -> Probe {
    let (rects, states, ppp) = ctx.input(|i| {
        let v = i.viewport();
        (
            [v.inner_rect, v.outer_rect],
            [v.maximized, v.minimized, v.fullscreen],
            v.native_pixels_per_point,
        )
    });
    Probe {
        rects,
        states,
        ppp,
        widths: WIDTH_IDS.map(|n| panel_width(ctx, n)),
        bottom_height: crate::ui::bottom::chosen_height(ctx),
        meshes_view: crate::ui::header::meshes_view_active(ctx),
        filter: filter.clone(),
        prefs: *prefs,
        sets: SetsFilter {
            search: String::new(),
            ..sets.clone()
        },
        channel: view.channel,
        looks: (*looks.0, *looks.1),
        settings_window: settings_window_now(ctx),
        details: DETAILS_NAMES.map(|n| crate::ui::viewport3d::details_open(ctx, n)),
    }
}

/// What the app shows now, as `[layout]`. A part that cannot be read this frame (no viewport info yet, a panel not
/// shown yet) keeps its value in `prev`, and a change under half a point is noise and keeps `prev` too.
pub fn capture(
    ctx: &egui::Context,
    prev: &LayoutSettings,
    filter: &Filter,
    prefs: &ColumnPrefs,
    sets: &SetsFilter,
    view: &ViewState,
    looks: (&Look, &Look),
) -> LayoutSettings {
    let mut l = prev.clone();
    l.window = window_now(ctx, prev.window);
    for name in WIDTH_IDS {
        let Some(w) =
            panel_width(ctx, name).filter(|w| (WIDTH_RANGE.0..=WIDTH_RANGE.1).contains(w))
        else {
            continue;
        };
        if prev.widths.get(name).is_none_or(|p| (p - w).abs() >= 0.5) {
            l.widths.insert(name.to_string(), w);
        }
    }
    l.bottom_height = crate::ui::bottom::chosen_height(ctx).or(prev.bottom_height);
    l.meshes_view = crate::ui::header::meshes_view_active(ctx);
    // Only hide-helpers is kept; the status pills start off after a restart (review E19).
    l.filters = if filter.hide_helpers {
        vec![HIDE_HELPERS.to_string()]
    } else {
        vec![]
    };
    l.filter_subtype.clone_from(&filter.subtype);
    l.filter_format.clone_from(&filter.format);
    l.filter_set = filter.set.name().to_string();
    l.sort = prefs.sort.name().to_string();
    l.tile = prefs.tile;
    l.sets_filters = vec![];
    l.sets_shader = sets.shader.map(|s| s.id().to_string());
    l.preview_channel = view.channel.shader_id() as u8;
    l.look = look_now(looks.0, &prev.look);
    l.set_look = look_now(looks.1, &prev.set_look);
    let content = ctx.content_rect();
    // The 3D settings window is constrained to the window.
    if let Some(r) = settings_window_now(ctx) {
        if let Some(now) = window_rect(r, prev.settings_window, content) {
            l.settings_window = Some(now);
        }
    }
    l.details = DETAILS_NAMES
        .iter()
        .filter(|n| crate::ui::viewport3d::details_open(ctx, n))
        .map(|n| n.to_string())
        .collect();
    l
}

/// A floating window's rect `r` to save over `prev`, or None to keep `prev`. A width or height at the clamp to `area`
/// is egui's, not the user's: it keeps `prev`'s, and with nothing saved yet nothing is written (I3). The position is
/// always taken; a change under half a point is noise.
/// shortcut: a user who drags a window to the full width or height of `area` keeps their previous size on that axis;
/// read the resize drag (`ctx.read_response`) if that ever matters.
fn window_rect(r: Rect, prev: Option<[f32; 4]>, area: Rect) -> Option<[f32; 4]> {
    let (wide, tall) = (
        r.width() >= area.width() - 1.0,
        r.height() >= area.height() - 1.0,
    );
    let now = match prev {
        None if wide || tall => return None,
        None => [r.min.x, r.min.y, r.width(), r.height()],
        Some(p) => [
            r.min.x,
            r.min.y,
            if wide { p[2] } else { r.width() },
            if tall { p[3] } else { r.height() },
        ],
    };
    prev.is_none_or(|p| p.iter().zip(now).any(|(a, b)| (a - b).abs() >= 0.5))
        .then_some(now)
}

/// The saved look when it still means `look` (a default look saves as nothing).
fn look_now(look: &Look, prev: &Option<LookSettings>) -> Option<LookSettings> {
    if Look::from_settings(prev.as_ref()) == *look {
        return prev.clone();
    }
    Some(LookSettings::of(look))
}

/// A viewport rectangle in zoomed points (points of native x egui zoom) as points of the native scale, which is what
/// `WindowSettings` and `ViewportBuilder` use.
pub fn native_points(r: Rect, zoom: f32) -> Rect {
    Rect::from_min_max(r.min * zoom, r.max * zoom)
}

/// The window from the viewport info (points). Maximised keeps the last normal rectangle, so leaving the maximised
/// state at the next start gives that rectangle back; minimised and fullscreen change nothing.
fn window_now(ctx: &egui::Context, prev: Option<WindowSettings>) -> Option<WindowSettings> {
    let zoom = ctx.zoom_factor();
    let (inner, outer, maximized, minimized, fullscreen, ppp) = ctx.input(|i| {
        let v = i.viewport();
        (
            v.inner_rect,
            v.outer_rect,
            v.maximized.unwrap_or(false),
            v.minimized.unwrap_or(false),
            v.fullscreen.unwrap_or(false),
            v.native_pixels_per_point,
        )
    });
    if minimized || fullscreen {
        return prev;
    }
    if maximized {
        return prev.map(|w| WindowSettings {
            maximized: true,
            ..w
        });
    }
    let (Some(inner), Some(outer)) = (inner, outer) else {
        return prev;
    };
    let (inner, outer) = (native_points(inner, zoom), native_points(outer, zoom));
    let now = WindowSettings {
        x: outer.min.x,
        y: outer.min.y,
        w: inner.width(),
        h: inner.height(),
        ppp: ppp.unwrap_or(1.0),
        maximized: false,
    };
    // A minimised window reports far-off coordinates; a window too small to use is not worth remembering.
    let usable = now.x > -30000.0 && now.y > -30000.0 && now.w >= 200.0 && now.h >= 200.0;
    match prev {
        _ if !usable => prev,
        Some(p)
            if !p.maximized
                && p.ppp == now.ppp
                && [p.x - now.x, p.y - now.y, p.w - now.w, p.h - now.h]
                    .iter()
                    .all(|d| d.abs() < 0.5) =>
        {
            prev
        }
        _ => Some(now),
    }
}

/// Puts the saved arrangement into egui before the first frame: the panel sizes and the Textures | Meshes view.
pub fn restore_ctx(ctx: &egui::Context, l: &LayoutSettings, project_open: bool) {
    for (name, w) in &l.widths {
        if keeps_chosen_width(name) {
            ctx.data_mut(|d| d.insert_persisted(panel_ids::chosen_width_id(name), *w));
        } else {
            panel_ids::restore_size(ctx, name.as_str(), *w);
        }
    }
    if let Some(h) = l.bottom_height {
        crate::ui::bottom::restore_height(ctx, h);
    }
    crate::ui::header::set_meshes_view(ctx, project_open && l.meshes_view);
    for n in DETAILS_NAMES {
        crate::ui::viewport3d::set_details_open(ctx, n, l.details.iter().any(|d| d == n));
    }
}

/// The Textures and Sets filters and the preview channel the file names; an unknown one is skipped. The
/// Sets search is left as it is (not saved, R17).
pub fn restore_model(
    l: &LayoutSettings,
    filter: &mut Filter,
    prefs: &mut ColumnPrefs,
    sets: &mut SetsFilter,
    view: &mut ViewState,
) {
    let has = |n: &str| l.filters.iter().any(|f| f == n);
    *filter = Filter {
        subtype: l.filter_subtype.clone(),
        format: l.filter_format.clone(),
        set: SetFilter::from_name(&l.filter_set).unwrap_or_default(),
        hide_helpers: has(HIDE_HELPERS),
        ..Filter::default()
    };
    *prefs = ColumnPrefs {
        sort: SortKey::from_name(&l.sort).unwrap_or_default(),
        tile: l.tile,
    };
    *sets = SetsFilter {
        search: std::mem::take(&mut sets.search),
        shader: l.sets_shader.as_deref().and_then(|id| {
            engine::shader::Shader::ALL
                .into_iter()
                .find(|s| s.id() == id)
        }),
        ..SetsFilter::default()
    };
    view.channel = Channel::from_id(u32::from(l.preview_channel)).unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_cap_divides_by_the_scale() {
        assert_eq!(surface_cap(16384, 1.0), egui::vec2(16384.0, 16384.0));
        assert_eq!(surface_cap(8192, 1.5), egui::vec2(5461.0, 5461.0));
    }

    #[test]
    fn the_initial_window_never_exceeds_the_default_surface_limit() {
        assert_eq!(cap_to_surface([12000.0, 9000.0], 1.0), [8192.0, 8192.0]);
        assert_eq!(cap_to_surface([6000.0, 900.0], 2.0), [4096.0, 900.0]);
        assert_eq!(cap_to_surface([1600.0, 900.0], 1.25), [1600.0, 900.0]);
    }

    fn restored_size(monitors: &[(Rect, Option<f32>)]) -> [f32; 2] {
        let layout = LayoutSettings {
            window: Some(WindowSettings {
                x: 10.0,
                y: 20.0,
                w: 6000.0,
                h: 900.0,
                ppp: 2.0,
                maximized: false,
            }),
            ..Default::default()
        };
        initial_window(&layout, monitors).size
    }

    #[test]
    fn the_initial_window_caps_the_monitor_fitted_size() {
        let monitor = Rect::from_min_size(egui::Pos2::ZERO, vec2(10000.0, 1600.0));
        assert_eq!(restored_size(&[(monitor, Some(1.0))]), [4096.0, 800.0]);
    }

    #[test]
    fn the_initial_window_caps_the_saved_size_without_monitors() {
        assert_eq!(restored_size(&[]), [4096.0, 900.0]);
    }

    #[test]
    fn the_initial_window_caps_a_saved_window_at_the_largest_monitor_scale() {
        let primary = Rect::from_min_size(egui::Pos2::ZERO, vec2(1920.0, 1080.0));
        let launch = Rect::from_min_size(pos2(1920.0, 0.0), vec2(5120.0, 2880.0));
        let layout = LayoutSettings {
            window: Some(WindowSettings {
                x: 1920.0,
                y: 0.0,
                w: 5000.0,
                h: 900.0,
                ppp: 1.0,
                maximized: false,
            }),
            ..Default::default()
        };
        let window = initial_window(&layout, &[(primary, Some(1.0)), (launch, Some(2.0))]);
        assert_eq!(window.size, [4096.0, 900.0]);
    }

    #[cfg(windows)]
    #[test]
    fn an_unavailable_monitor_dpi_preserves_a_fitting_window() {
        let primary = Rect::from_min_size(egui::Pos2::ZERO, vec2(1920.0, 1080.0));
        let secondary = primary.translate(vec2(1920.0, 0.0));
        let layout = LayoutSettings {
            window: Some(WindowSettings {
                x: 0.0,
                y: 0.0,
                w: 1800.0,
                h: 900.0,
                ppp: 1.0,
                maximized: false,
            }),
            ..Default::default()
        };
        let unknown = monitor_scale(std::ptr::null_mut());
        let window = initial_window(&layout, &[(primary, Some(1.0)), (secondary, unknown)]);
        assert_eq!(window.size, [1800.0, 900.0]);
    }
}
