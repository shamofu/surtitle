// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::{
    ContentMask, HitboxId, Hsla, NativeViewId, PaintNativeView, PrimitiveBatch, Quad, ScaledPixels,
    Scene, rgb,
};

const BEFORE: u32 = 0x132435;
const AFTER: u32 = 0x465768;
const OUTSIDE_LAYER: u32 = 0x798a9b;

fn scaled_bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
    Bounds::new(
        point(ScaledPixels(x), ScaledPixels(y)),
        size(ScaledPixels(width), ScaledPixels(height)),
    )
}

fn quad(bounds: Bounds<ScaledPixels>, color: u32) -> Quad {
    Quad {
        bounds,
        content_mask: ContentMask { bounds },
        background: rgb(color).into(),
        ..Default::default()
    }
}

fn aperture(bounds: Bounds<ScaledPixels>) -> PaintNativeView {
    PaintNativeView {
        id: NativeViewId::for_test(1),
        hitbox_id: HitboxId::placeholder(),
        background: Hsla::transparent_black(),
        order: 0,
        bounds,
        content_mask: ContentMask { bounds },
    }
}

fn assert_scene_order(scene: &Scene) {
    assert_eq!(scene.native_views.len(), 1);
    // The renderer processes batches in order. GPUI can place multiple
    // overlapping quads in one batch and preserves their insertion order.
    let mut markers = Vec::new();
    for batch in scene.batches() {
        match batch {
            PrimitiveBatch::Quads(range) => {
                for quad in &scene.quads[range] {
                    if let Some(color) = [BEFORE, AFTER, OUTSIDE_LAYER]
                        .into_iter()
                        .find(|&color| quad.background.as_solid() == Some(rgb(color).into()))
                    {
                        markers.push(Some(color));
                    }
                }
            }
            PrimitiveBatch::NativeViews(range) => markers.extend(range.map(|_| None)),
            _ => {}
        }
    }
    assert_eq!(
        markers,
        [Some(BEFORE), None, Some(AFTER), Some(OUTSIDE_LAYER)]
    );
}

#[test]
fn native_aperture_cached_scene_replays_barriers_and_clear_resets_them() {
    let bounds = scaled_bounds(10., 20., 100., 80.);
    let mut source = Scene::default();
    source.push_layer();
    source.insert_primitive(quad(bounds, BEFORE));
    source.insert_primitive(aperture(bounds));
    source.insert_primitive(quad(bounds, AFTER));
    source.pop_layer();
    source.insert_primitive(quad(bounds, OUTSIDE_LAYER));
    source.finish();
    assert_scene_order(&source);

    let mut replay = Scene::default();
    replay.replay(0..source.len(), &source);
    replay.finish();
    assert_scene_order(&replay);
    assert_eq!(replay.len(), source.len());
    assert_eq!(replay.native_views[0].bounds, bounds);
    assert_eq!(replay.native_views[0].content_mask.bounds, bounds);

    replay.clear();
    assert_eq!(replay.len(), 0);
    assert!(replay.native_views.is_empty());
    replay.replay(0..source.len(), &source);
    replay.finish();
    assert_scene_order(&replay);
    assert_eq!(replay.native_views[0].order, source.native_views[0].order);
}

#[test]
fn native_aperture_barrier_preserves_later_relative_orders_and_ignores_empty_clip() {
    let bounds = scaled_bounds(10., 20., 100., 80.);
    let mut scene = Scene::default();
    scene.push_layer();
    scene.insert_primitive(quad(bounds, BEFORE));
    scene.insert_primitive(aperture(bounds));
    scene.pop_layer();
    scene.insert_primitive(quad(bounds, AFTER));
    scene.insert_primitive(quad(bounds, OUTSIDE_LAYER));
    scene.finish();
    assert_scene_order(&scene);

    scene.clear();
    scene.insert_primitive(quad(bounds, BEFORE));
    let mut empty = aperture(bounds);
    empty.content_mask.bounds = scaled_bounds(200., 200., 10., 10.);
    scene.insert_primitive(empty);
    scene.insert_primitive(quad(bounds, AFTER));
    scene.finish();
    let mut baseline = Scene::default();
    baseline.insert_primitive(quad(bounds, BEFORE));
    baseline.insert_primitive(quad(bounds, AFTER));
    baseline.finish();
    assert!(scene.native_views.is_empty());
    assert_eq!(scene.len(), baseline.len());
    assert_eq!(
        scene
            .quads
            .iter()
            .map(|quad| quad.order)
            .collect::<Vec<_>>(),
        baseline
            .quads
            .iter()
            .map(|quad| quad.order)
            .collect::<Vec<_>>()
    );
}
