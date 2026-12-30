//! Screen-only viewport rasters. PageView still owns page geometry, input and accessibility.

use craft::behavior::kurbo::Size;
use craft::pages::ui::{PageBody, PageSource};
use craft::ui::primitives::textures::{
    Priority, Revision, TextureBudget, TextureStoreOptions, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails, texture_side,
};
use egui::{Color32, Id, Rect, Ui, pos2, vec2};
use wordcraft_render::PixelRegion;

use super::source::WordPages;

const OFFSCREEN_BYTES: usize = 16 * 1024 * 1024;
const OFFSCREEN_ENTRIES: usize = 8;
const PREVIEW_SIDE: u32 = 384;
const OVERSCAN: u32 = 192;
const CROP_QUANTUM: u32 = 128;
const RASTER_LANES: usize = 2;

/// Suppress the framework's whole-page pictures without changing its layout or text tree.
pub(super) struct GeometryPages<'a>(pub(super) &'a WordPages);

impl ThumbSource<usize> for GeometryPages<'_> {
    fn revision(&self, _: &usize, _: &ThumbRequest) -> Revision {
        Revision::new(0)
    }

    fn render(&self, _: &usize, _: &ThumbRequest) -> ThumbRender {
        ThumbRender::Blank
    }
}

impl PageSource for GeometryPages<'_> {
    fn page_count(&self) -> usize {
        self.0.page_count()
    }

    fn page_size(&self, page: usize) -> Size {
        self.0.page_size(page)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CropKey {
    document: u64,
    display: u64,
    content: u64,
    page: usize,
    scale: u32,
    density: u32,
    region: PixelRegion,
    kind: RasterKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum RasterKind {
    Detail,
    Preview,
}

impl CropKey {
    fn bytes(&self) -> usize {
        (self.region.size[0] as usize).saturating_mul(self.region.size[1] as usize).saturating_mul(4)
    }
}

#[derive(Clone, Default)]
struct CropCache {
    keys: Vec<CropKey>,
    visible: Vec<CropKey>,
    fallbacks: Vec<CropKey>,
}

/// Keep every visible raster, then the nearest offscreen rasters within the byte budget.
fn retain_nearest(keys: &mut Vec<CropKey>, visible: &[CropKey], budget: usize) {
    let distance = |key: &CropKey| visible.iter().map(|v| key.page.abs_diff(v.page)).min().unwrap_or(usize::MAX);
    keys.sort_by_key(|key| (distance(key), key.page));
    let mut bytes = 0usize;
    let mut entries = 0usize;
    keys.retain(|key| {
        if visible.contains(key) {
            return true;
        }
        let next = bytes.saturating_add(key.bytes());
        if next > budget || entries >= OFFSCREEN_ENTRIES {
            return false;
        }
        bytes = next;
        entries += 1;
        true
    });
}

fn retire_scales(keys: &mut Vec<CropKey>, visible: &[CropKey], fallbacks: &[CropKey]) {
    keys.retain(|key| {
        key.kind == RasterKind::Preview
            || fallbacks.contains(key)
            || visible.iter().any(|shown| key.scale == shown.scale && key.density == shown.density)
    });
}

fn contains(outer: PixelRegion, inner: PixelRegion) -> bool {
    (0..2).all(|axis| {
        outer.origin[axis] <= inner.origin[axis]
            && outer.origin[axis].saturating_add(outer.size[axis]) >= inner.origin[axis].saturating_add(inner.size[axis])
    })
}

fn can_reuse(region: PixelRegion, seen: PixelRegion, side: u32) -> bool {
    contains(region, seen) && (0..2).all(|axis| region.size[axis] <= seen.size[axis].saturating_add(2 * (OVERSCAN + CROP_QUANTUM)).min(side))
}

/// Integer crop origins preserve the full-page grid. Overscan absorbs small scrolls.
fn crop_regions(bounds: [u32; 2], seen: PixelRegion, side: u32) -> Vec<PixelRegion> {
    let side = side.max(1);
    let lo = seen.origin.map(|n| n.saturating_sub(OVERSCAN) / CROP_QUANTUM * CROP_QUANTUM);
    let hi: [u32; 2] = std::array::from_fn(|axis| {
        seen.origin[axis]
            .saturating_add(seen.size[axis])
            .saturating_add(OVERSCAN)
            .div_ceil(CROP_QUANTUM)
            .saturating_mul(CROP_QUANTUM)
            .min(bounds[axis])
    });
    let mut regions = Vec::new();
    // Very large windows use several native-resolution textures, never a downscaled visible page.
    for y in (lo[1]..hi[1]).step_by(side as usize) {
        for x in (lo[0]..hi[0]).step_by(side as usize) {
            regions.push(PixelRegion { origin: [x, y], size: [(hi[0] - x).min(side), (hi[1] - y).min(side)] });
        }
    }
    regions
}

struct RasterView {
    page: usize,
    display: u64,
    content: u64,
    seen: Rect,
    origin: egui::Pos2,
    scale: f32,
    ppp: f32,
}

impl RasterView {
    fn target(&self, key: &CropKey) -> Rect {
        let points_per_pixel = self.scale / f32::from_bits(key.scale) / self.ppp;
        Rect::from_min_size(
            self.origin + vec2(key.region.origin[0] as f32, key.region.origin[1] as f32) * points_per_pixel,
            vec2(key.region.size[0] as f32, key.region.size[1] as f32) * points_per_pixel,
        )
    }
}

/// Remove covered pixels without stretching cached crops over their missing edges.
fn uncover(rects: Vec<Rect>, cover: Rect) -> Vec<Rect> {
    let mut left = Vec::new();
    for rect in rects {
        let hit = rect.intersect(cover);
        if !hit.is_positive() {
            left.push(rect);
            continue;
        }
        let strips = [
            Rect::from_min_max(rect.min, pos2(rect.max.x, hit.min.y)),
            Rect::from_min_max(pos2(rect.min.x, hit.max.y), rect.max),
            Rect::from_min_max(pos2(rect.min.x, hit.min.y), pos2(hit.min.x, hit.max.y)),
            Rect::from_min_max(pos2(hit.max.x, hit.min.y), pos2(rect.max.x, hit.max.y)),
        ];
        left.extend(strips.into_iter().filter(Rect::is_positive));
    }
    left
}

fn paint_fallbacks(ui: &Ui, thumbnails: &Thumbnails<CropKey>, keys: &[CropKey], view: &RasterView, mut holes: Vec<Rect>) -> Vec<CropKey> {
    let mut candidates: Vec<_> = keys
        .iter()
        .filter(|key| key.page == view.page && key.display == view.display && key.content == view.content && key.density == view.ppp.to_bits())
        .collect();
    let distance = |key: &CropKey| (f32::from_bits(key.scale) / view.scale).ln().abs();
    candidates.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    let mut shown = Vec::new();
    for key in candidates {
        if holes.is_empty() {
            break;
        }
        let target = view.target(key);
        let clips: Vec<_> = holes.iter().map(|hole| hole.intersect(target)).filter(Rect::is_positive).collect();
        if clips.is_empty() {
            continue;
        }
        // The key includes the display revision. Read existing pixels without queueing an obsolete scale.
        let Some(texture) = thumbnails.cache().state(ui.ctx(), key, Revision::new(0)).shown() else { continue };
        for clip in clips {
            ui.painter_at(clip).image(texture.id, target, texture.uv(), Color32::WHITE);
        }
        holes = uncover(holes, target);
        shown.push(key.clone());
    }
    shown
}

struct CropSource<'a>(&'a WordPages, Priority);

impl ThumbSource<CropKey> for CropSource<'_> {
    fn revision(&self, key: &CropKey, _: &ThumbRequest) -> Revision {
        self.0.crop_revision(key.page, f32::from_bits(key.scale), key.region, f32::from_bits(key.density))
    }

    fn render(&self, key: &CropKey, request: &ThumbRequest) -> ThumbRender {
        self.0.render_crop(key.page, f32::from_bits(key.scale), key.region, request.pixels_per_point, self.1)
    }
}

fn store(ui: &Ui, id: Id) -> Thumbnails<CropKey> {
    // App retention below applies a separate offscreen budget. Visible pixels may exceed it.
    let budget = TextureBudget::new(usize::MAX, usize::MAX);
    let options = ThumbnailOptions::new().max_side(texture_side(ui.ctx())).lanes(RASTER_LANES).store(TextureStoreOptions::pages().budget(budget));
    Thumbnails::in_context(ui.ctx(), id, options)
}

fn preview_key(pages: &WordPages, page: usize, ppp: f32) -> CropKey {
    let size = pages.page_size(page);
    let scale = PREVIEW_SIDE as f64 / size.width.max(size.height);
    let extent = |side: f64| ((side * scale).ceil() as u32).clamp(1, PREVIEW_SIDE);
    CropKey {
        document: pages.document_id(),
        display: pages.crop_display(),
        content: pages.crop_content(page),
        page,
        scale: (scale as f32).to_bits(),
        density: ppp.to_bits(),
        region: PixelRegion { origin: [0, 0], size: [extent(size.width), extent(size.height)] },
        kind: RasterKind::Preview,
    }
}

fn prefetch(ui: &Ui, body: &PageBody<'_>, pages: &WordPages, thumbnails: &Thumbnails<CropKey>, cache: &mut CropCache) -> Vec<CropKey> {
    let (Some(first), Some(last)) = (body.pages.first(), body.pages.last()) else { return Vec::new() };
    let before = first.page.checked_sub(1);
    let after = last.page.checked_add(1).filter(|page| *page < pages.page_count());
    let ppp = ui.ctx().pixels_per_point();
    let source = CropSource(pages, Priority::NEAR);
    let mut near = Vec::new();
    for page in before.into_iter().chain(after) {
        let key = preview_key(pages, page, ppp);
        let request = ThumbRequest::exact(key.region.size[0].max(key.region.size[1]) as f32 / ppp, ppp);
        thumbnails.state(ui.ctx(), &source, &key, &request, Priority::NEAR);
        if !cache.keys.contains(&key) {
            cache.keys.push(key.clone());
        }
        near.push(key);
    }
    near
}

pub(super) struct RasterLease {
    ctx: egui::Context,
    id: Id,
    thumbnails: Thumbnails<CropKey>,
}

impl Drop for RasterLease {
    fn drop(&mut self) {
        self.thumbnails.retain(&self.ctx, |_| false);
        self.ctx.data_mut(|data| data.remove_temp::<CropCache>(self.id));
    }
}

pub(super) fn inspect(lease: &RasterLease) -> serde_json::Value {
    let stats = lease.thumbnails.cache().statistics(&lease.ctx);
    let cache = lease.ctx.data_mut(|data| data.get_temp::<CropCache>(lease.id).unwrap_or_default());
    let bytes = |keys: &[CropKey]| -> usize {
        keys.iter()
            .filter_map(|key| lease.thumbnails.cache().state(&lease.ctx, key, Revision::new(0)).shown())
            .map(|texture| texture.size.width as usize * texture.size.height as usize * 4)
            .sum()
    };
    let visible_bytes = bytes(&cache.visible);
    let fallback_bytes = bytes(&cache.fallbacks);
    let regions: Vec<_> = cache
        .keys
        .iter()
        .map(|key| {
            serde_json::json!({"page": key.page, "origin": key.region.origin, "size": key.region.size, "scale": f32::from_bits(key.scale),
            "kind": key.kind, "visible": cache.visible.contains(key), "fallback": cache.fallbacks.contains(key)})
        })
        .collect();
    serde_json::json!({"entries": stats.entries, "bytes": stats.bytes, "visibleBytes": visible_bytes, "fallbackBytes": fallback_bytes,
        "offscreenBytes": stats.bytes.saturating_sub(visible_bytes).saturating_sub(fallback_bytes), "offscreenBudgetBytes": OFFSCREEN_BYTES, "regions": regions})
}

pub(super) fn show(ui: &mut Ui, body: &PageBody<'_>, pages: &WordPages, id: Id, lease: &mut Option<RasterLease>) -> usize {
    if ui.is_sizing_pass() {
        return 0;
    }
    let ppp = ui.ctx().pixels_per_point();
    if !ppp.is_finite() || ppp <= 0.0 {
        return 0;
    }
    let mut cache = ui.ctx().data_mut(|data| data.get_temp::<CropCache>(id).unwrap_or_default());
    if lease.as_ref().is_some_and(|lease| lease.id != id) {
        *lease = None;
    }
    let lease = lease.get_or_insert_with(|| RasterLease { ctx: ui.ctx().clone(), id, thumbnails: store(ui, id) });
    let thumbnails = &lease.thumbnails;
    let source = CropSource(pages, Priority::VISIBLE);
    let document = pages.document_id();
    let display = pages.crop_display();
    cache.keys.retain(|key| key.document == document && key.display == display);
    thumbnails.retain(ui.ctx(), |key| cache.keys.contains(key));
    let mut visible = Vec::new();
    let mut fallbacks = Vec::new();
    for placed in body.pages {
        let scale = placed.scale as f32 * ppp;
        if !scale.is_finite() || scale <= 0.0 {
            continue;
        }
        let (top, bottom) = placed.band;
        let band = Rect::from_min_max(pos2(placed.rect.min.x, placed.rect.min.y + top), pos2(placed.rect.max.x, placed.rect.min.y + bottom));
        let shown = placed.rect.intersect(band).intersect(body.rect).intersect(ui.clip_rect());
        let pixel = |n: f32| (n * ppp).round() / ppp;
        let seen = Rect::from_min_max(pos2(pixel(shown.min.x), pixel(shown.min.y)), pos2(pixel(shown.max.x), pixel(shown.max.y)));
        if !seen.is_positive() {
            continue;
        }
        let size = pages.page_size(placed.page);
        let bounds = [(size.width * f64::from(scale)).ceil() as u32, (size.height * f64::from(scale)).ceil() as u32];
        let origin =
            [((seen.min.x - placed.rect.min.x) * ppp).floor().max(0.0) as u32, ((seen.min.y - placed.rect.min.y) * ppp).floor().max(0.0) as u32];
        let end = [((seen.max.x - placed.rect.min.x) * ppp).ceil() as u32, ((seen.max.y - placed.rect.min.y) * ppp).ceil() as u32];
        let seen_pixels = PixelRegion { origin, size: std::array::from_fn(|axis| end[axis].min(bounds[axis]).saturating_sub(origin[axis])) };
        let content = pages.crop_content(placed.page);
        let reused = cache.keys.iter().find(|key| {
            key.page == placed.page
                && key.kind == RasterKind::Detail
                && key.content == content
                && key.scale == scale.to_bits()
                && key.density == ppp.to_bits()
                && can_reuse(key.region, seen_pixels, texture_side(ui.ctx()))
        });
        let regions = reused.map_or_else(|| crop_regions(bounds, seen_pixels, texture_side(ui.ctx())), |key| vec![key.region]);
        let page_origin = pos2((placed.rect.min.x * ppp).round() / ppp, (placed.rect.min.y * ppp).round() / ppp);
        let view = RasterView { page: placed.page, display, content, seen, origin: page_origin, scale, ppp };
        let mut pictures = Vec::new();
        let mut holes = vec![view.seen];
        for region in regions {
            let key = CropKey {
                document,
                display,
                content,
                page: placed.page,
                scale: scale.to_bits(),
                density: ppp.to_bits(),
                region,
                kind: RasterKind::Detail,
            };
            let request = ThumbRequest::exact(region.size[0].max(region.size[1]) as f32 / ppp, ppp);
            let state = thumbnails.state(ui.ctx(), &source, &key, &request, Priority::VISIBLE);
            if let Some(texture) = state.shown() {
                holes = uncover(holes, view.target(&key));
                pictures.push((key.clone(), texture));
            }
            if !cache.keys.contains(&key) {
                cache.keys.push(key.clone());
            }
            visible.push(key);
        }
        fallbacks.extend(paint_fallbacks(ui, thumbnails, &cache.keys, &view, holes));
        for (key, texture) in pictures {
            ui.painter_at(view.seen).image(texture.id, view.target(&key), texture.uv(), Color32::WHITE);
        }
    }
    let near = prefetch(ui, body, pages, thumbnails, &mut cache);
    retire_scales(&mut cache.keys, &visible, &fallbacks);
    // Cancel obsolete pending scales rather than let a zoom build a queue of old renders.
    cache.keys.retain(|key| {
        visible.contains(key)
            || fallbacks.contains(key)
            || near.contains(key)
            || thumbnails.cache().state(ui.ctx(), key, Revision::new(0)).shown().is_some()
    });
    // Only pixels painted in this view bypass the offscreen budget. Near work never does.
    let protected: Vec<_> = visible.iter().chain(&fallbacks).cloned().collect();
    retain_nearest(&mut cache.keys, &protected, OFFSCREEN_BYTES);
    thumbnails.retain(ui.ctx(), |key| cache.keys.contains(key));
    let resident = thumbnails.cache().statistics(ui.ctx()).entries;
    cache.visible = visible;
    cache.fallbacks = fallbacks;
    ui.ctx().data_mut(|data| data.insert_temp(id, cache));
    resident
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_previews_stay_small() {
        let mut app = crate::WordApp::new(wordcraft_engine::Session::new(wordcraft_doc::Document::from_text("Preview content")), Default::default());
        let layout = app.session.layout();
        let pages = WordPages::new(&mut app, &layout, false, None, Some(6.0), Some(0));
        let key = preview_key(&pages, 0, 2.0);
        assert!(key.region.size.iter().all(|&side| side <= PREVIEW_SIDE));
        assert!(key.bytes() <= (PREVIEW_SIDE * PREVIEW_SIDE * 4) as usize);
        assert!(f32::from_bits(key.scale) < 6.0 * 2.0, "near pages never allocate a native-resolution screen");
        let render = pages.render_crop(key.page, f32::from_bits(key.scale), key.region, 2.0, Priority::NEAR);
        assert!(matches!(render, ThumbRender::Later(_)), "near work stays on the host queue even for the caret page");
        app.canvas.page_keys = pages.into_keys();
    }

    #[test]
    fn resize_drops_large_crops() {
        let large = PixelRegion { origin: [0, 0], size: [4000, 3500] };
        let small = PixelRegion { origin: [500, 500], size: [800, 700] };
        assert!(contains(large, small));
        assert!(!can_reuse(large, small, 4096), "resizing down must not pin a former large viewport as visible");
        let local = crop_regions([8000, 10000], small, 4096)[0];
        assert!(can_reuse(local, small, 4096), "normal overscan remains reusable");
    }

    #[test]
    fn old_zoom_retires_when_unused() {
        let current = CropKey {
            document: 1,
            display: 2,
            content: 3,
            page: 0,
            scale: 5.0f32.to_bits(),
            density: 2.0f32.to_bits(),
            region: PixelRegion { origin: [0, 0], size: [3000, 1800] },
            kind: RasterKind::Detail,
        };
        let old_zoom = CropKey { scale: 1.0f32.to_bits(), ..current.clone() };
        let mut keys = vec![current.clone(), old_zoom.clone()];
        retire_scales(&mut keys, std::slice::from_ref(&current), std::slice::from_ref(&old_zoom));
        assert!(keys.contains(&old_zoom), "a painted fallback survives while native pixels are pending");
        retire_scales(&mut keys, std::slice::from_ref(&current), &[]);
        assert_eq!(keys, vec![current], "a ready native view releases obsolete zoom textures");
    }

    #[test]
    fn near_shares_offscreen_budget() {
        let current = CropKey {
            document: 1,
            display: 2,
            content: 3,
            page: 0,
            scale: 5.0f32.to_bits(),
            density: 2.0f32.to_bits(),
            region: PixelRegion { origin: [0, 0], size: [3000, 1800] },
            kind: RasterKind::Detail,
        };
        let near = CropKey {
            page: 1,
            scale: 0.5f32.to_bits(),
            region: PixelRegion { origin: [0, 0], size: [300, 384] },
            kind: RasterKind::Preview,
            ..current.clone()
        };
        let mut keys = vec![current.clone(), near.clone()];
        retain_nearest(&mut keys, std::slice::from_ref(&current), near.bytes() - 1);
        assert_eq!(keys, vec![current], "near work cannot bypass the budget even while its job is pending");
    }

    #[test]
    fn fallbacks_keep_current_pixels() {
        let ctx = crate::test_harness::context();
        let options = ThumbnailOptions::new();
        let thumbnails = Thumbnails::in_context(&ctx, "fallback-test", options);
        let key = CropKey {
            document: 1,
            display: 2,
            content: 3,
            page: 0,
            scale: 1.0f32.to_bits(),
            density: 1.0f32.to_bits(),
            region: PixelRegion { origin: [0, 0], size: [100, 100] },
            kind: RasterKind::Detail,
        };
        let closer = CropKey { scale: 2.0f32.to_bits(), ..key.clone() };
        let stale = CropKey { display: 99, scale: 3.0f32.to_bits(), ..key.clone() };
        let preview = CropKey { content: 99, scale: 3.0f32.to_bits(), ..key.clone() };
        let keys = vec![key, stale, preview, closer.clone()];
        for key in &keys {
            thumbnails.cache().put(&ctx, key.clone(), Revision::new(0), egui::ColorImage::filled([100, 100], Color32::WHITE));
        }
        let seen = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let view = RasterView { page: 0, display: 2, content: 3, seen, origin: pos2(0.0, 0.0), scale: 3.0, ppp: 1.0 };
        let mut shown = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            shown = paint_fallbacks(ui, &thumbnails, &keys, &view, vec![seen]);
        });
        output.textures_delta.clear();
        assert_eq!(shown, vec![closer], "only the nearest current-content zoom fills this view");
    }

    #[test]
    fn partial_crops_leave_missing_span() {
        let key = CropKey {
            document: 1,
            display: 2,
            content: 3,
            page: 0,
            scale: 2.0f32.to_bits(),
            density: 1.0f32.to_bits(),
            region: PixelRegion { origin: [10, 20], size: [30, 40] },
            kind: RasterKind::Detail,
        };
        let seen = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0));
        let view = RasterView { page: 0, display: 2, content: 3, seen, origin: pos2(0.0, 0.0), scale: 4.0, ppp: 1.0 };
        let target = view.target(&key);
        assert_eq!(target.min, pos2(20.0, 40.0), "the crop keeps its page position at another zoom");
        assert_eq!(target.size(), vec2(60.0, 80.0), "only the cached span scales, not the entire viewport");
        let holes = uncover(vec![seen], target);
        assert!(holes.iter().all(|r| seen.contains_rect(*r) && !r.intersect(target).is_positive()));
        let area: f32 = holes.iter().map(Rect::area).sum();
        assert!((area + target.area() - seen.area()).abs() < 0.01, "every uncovered pixel remains available to another cached crop");
    }

    #[test]
    fn dropping_canvas_retires_jobs() {
        use craft::host::ManualJobs;
        use craft::ui::primitives::textures::{LoadedPicture, TextureState};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Deferred(Arc<AtomicUsize>);
        impl ThumbSource<CropKey> for Deferred {
            fn revision(&self, _: &CropKey, _: &ThumbRequest) -> Revision {
                Revision::new(1)
            }

            fn render(&self, _: &CropKey, _: &ThumbRequest) -> ThumbRender {
                let runs = Arc::clone(&self.0);
                ThumbRender::Later(Box::new(move |_| {
                    runs.fetch_add(1, Ordering::Relaxed);
                    Ok(LoadedPicture::Image(egui::ColorImage::filled([1, 1], Color32::WHITE)))
                }))
            }
        }

        for complete_first in [false, true] {
            let ctx = crate::test_harness::context();
            let jobs = Arc::new(ManualJobs::new());
            let options = ThumbnailOptions::new().lanes(1).jobs(jobs.clone());
            let id = Id::unique("retired-canvas");
            let thumbnails = Thumbnails::in_context(&ctx, id, options);
            let lease = RasterLease { ctx: ctx.clone(), id, thumbnails: thumbnails.clone() };
            let runs = Arc::new(AtomicUsize::new(0));
            let source = Deferred(Arc::clone(&runs));
            let key = CropKey {
                document: 1,
                display: 1,
                content: 1,
                page: 0,
                scale: 1.0f32.to_bits(),
                density: 1.0f32.to_bits(),
                region: PixelRegion { origin: [0, 0], size: [1, 1] },
                kind: RasterKind::Detail,
            };
            let request = ThumbRequest::exact(1.0, 1.0);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                thumbnails.state(ui.ctx(), &source, &key, &request, Priority::VISIBLE);
            });
            output.textures_delta.clear();
            if complete_first {
                jobs.run_all();
            }
            drop(lease);
            jobs.run_all();
            assert_eq!(runs.load(Ordering::Relaxed), usize::from(complete_first), "a retired queue does no new raster work");
            assert_eq!(thumbnails.cache().statistics(&ctx).entries, 0, "completed work cannot repopulate a retired canvas");
            assert!(matches!(thumbnails.cache().state(&ctx, &key, Revision::new(1)), TextureState::Missing));
        }
    }

    #[test]
    fn crop_revisions_follow_display() {
        let mut app = crate::WordApp::new(wordcraft_engine::Session::new(wordcraft_doc::Document::from_text("Viewport content")), Default::default());
        let region = PixelRegion { origin: [0, 0], size: [320, 240] };
        let revision = |app: &mut crate::WordApp, dim_body, hidden| {
            let layout = app.session.layout();
            let pages = WordPages::new(app, &layout, dim_body, hidden, Some(2.0), Some(0));
            let result = pages.crop_revision(0, 2.0, region, 1.0);
            app.canvas.page_keys = pages.into_keys();
            result
        };
        let normal = revision(&mut app, false, None);
        assert_eq!(normal, revision(&mut app, false, None), "idle frames reuse pixels");
        assert_ne!(normal, revision(&mut app, true, None), "header editing dims the body");
        assert_ne!(normal, revision(&mut app, false, Some((0, wordcraft_doc::Pos::body(0, 0)))), "dragged objects change the page");
        app.session.view.marks = true;
        assert_ne!(normal, revision(&mut app, false, None), "formatting marks change pixels");
        app.session.view.marks = false;
        app.session.view.dark_mode = true;
        assert_ne!(normal, revision(&mut app, false, None), "page colours change pixels");
        app.session.view.dark_mode = false;
        let layout = app.session.layout();
        let pages = WordPages::new(&mut app, &layout, false, None, Some(2.0), Some(0));
        assert_ne!(normal, pages.crop_revision(0, 2.0, region, 2.0), "a new density can change LCD text at the same raster scale");
        app.canvas.page_keys = pages.into_keys();
        app.run("text.insert", serde_json::json!({"text": "changed "})).unwrap();
        assert_ne!(normal, revision(&mut app, false, None), "document edits retire old pixels");
    }

    #[test]
    fn crop_bounds_and_native_tiles() {
        let bounds = [9000, 12000];
        let seen = PixelRegion { origin: [601, 1103], size: [5000, 5200] };
        let regions = crop_regions(bounds, seen, 2048);
        assert!(regions.len() > 1, "a large viewport needs native-resolution tiles");
        assert!(regions.iter().all(|r| r.size.iter().all(|&n| n <= 2048)));
        for r in &regions {
            assert!((0..2).all(|axis| r.origin[axis] + r.size[axis] <= bounds[axis]));
        }
        for y in seen.origin[1]..seen.origin[1] + seen.size[1] {
            for x in (seen.origin[0]..seen.origin[0] + seen.size[0]).step_by(97) {
                assert!(regions.iter().any(|r| contains(*r, PixelRegion { origin: [x, y], size: [1, 1] })));
            }
        }
    }

    #[test]
    fn overscan_reuses_small_scrolls() {
        let seen = PixelRegion { origin: [700, 1100], size: [900, 1200] };
        let regions = crop_regions([5000, 7000], seen, 4096);
        assert_eq!(regions.len(), 1);
        let moved = PixelRegion { origin: [730, 1160], ..seen };
        assert!(contains(regions[0], moved));
        assert!(regions[0].size[0] < 5000 && regions[0].size[1] < 7000);
    }

    #[test]
    fn cache_keeps_visible_and_nearest() {
        let key = |page| CropKey {
            document: 1,
            display: 1,
            content: 1,
            page,
            scale: 1.0f32.to_bits(),
            density: 1.0f32.to_bits(),
            region: PixelRegion { origin: [0, 0], size: [100, 100] },
            kind: RasterKind::Detail,
        };
        let visible = vec![key(10)];
        let mut keys = vec![key(1), key(9), key(10), key(11), key(30)];
        retain_nearest(&mut keys, &visible, key(0).bytes() * 2);
        assert!(keys.contains(&key(10)));
        assert!(keys.contains(&key(9)) && keys.contains(&key(11)));
        assert!(!keys.contains(&key(1)) && !keys.contains(&key(30)));
        retain_nearest(&mut keys, &visible, 0);
        assert_eq!(keys, visible, "visible pixels survive even when no cache budget remains");
    }
}
