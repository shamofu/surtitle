// SPDX-License-Identifier: GPL-3.0-or-later
use crate::player::video::{self, Frame, Pixels};
use gpui_kit::{
    AppContext, Bounds, Context, DevicePixels, DynamicTextureId, DynamicTexturePlatform,
    IntoElement, PrimitiveBatch, Render, Scene, Size, Styled, TestAppContext, Window, canvas, fill,
    px, rgb, test::TestWindowExt,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Notify;

// The test platform has no GPU. Only the upload is a stub. Painting, clipping
// and scene replay use the same code as the desktop player.
struct Upload;
impl DynamicTexturePlatform for Upload {
    fn create_texture(
        &self,
        _: DynamicTextureId,
        _: Size<DevicePixels>,
        _: &[u8],
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn update_texture(
        &self,
        _: DynamicTextureId,
        _: Bounds<DevicePixels>,
        _: &[u8],
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn remove_texture(&self, _: DynamicTextureId) {}
}

struct Viewport {
    active: Arc<AtomicBool>,
    ready: Arc<Notify>,
    pixels: Arc<Pixels>,
}

impl Render for Viewport {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let active = self.active.clone();
        let ready = self.ready.clone();
        let surface = self.pixels.clone();
        canvas(
            move |bounds, window, _| {
                let scale = window.scale_factor();
                Frame {
                    surface,
                    viewport: [
                        0,
                        0,
                        (f32::from(bounds.size.width) * scale) as i32,
                        (f32::from(bounds.size.height) * scale) as i32,
                    ],
                    content_aspect: 1.,
                    active,
                    ready,
                }
            },
            |bounds, frame, window, cx| {
                window.paint_quad(fill(bounds, rgb(0x223344)));
                video::paint(bounds, Some(frame), window, cx);
                window.paint_quad(fill(bounds, rgb(0x005533)));
            },
        )
        .w(px(100.))
        .h(px(100.))
    }
}

fn assert_video(scene: &Scene, scale: f32) {
    let [sprite] = scene.polychrome_sprites.as_slice() else {
        panic!("expected exactly one video texture")
    };
    // A square picture in a 2:1 backing fills its square viewport. Neither
    // the left nor the right padding of the texture may cover adjacent UI.
    assert_eq!(sprite.bounds.left().0, -50. * scale);
    assert_eq!(sprite.bounds.size.width.0, 200. * scale);
    assert_eq!(sprite.content_mask.bounds.left().0, 0.);
    assert_eq!(sprite.content_mask.bounds.size.width.0, 100. * scale);
    let mut batches = scene.batches();
    assert!(matches!(batches.next(), Some(PrimitiveBatch::Quads(_))));
    assert!(matches!(
        batches.next(),
        Some(PrimitiveBatch::PolychromeSprites { .. })
    ));
    assert!(matches!(batches.next(), Some(PrimitiveBatch::Quads(_))));
}

#[gpui_kit::test]
fn video_stays_between_background_and_overlay_on_replay_and_disappears_on_retirement(
    cx: &mut TestAppContext,
) {
    gpui_kit::set_dynamic_texture_platform(Arc::new(Upload));
    let active = Arc::new(AtomicBool::new(true));
    let handle = cx.add_window(|_, _| Viewport {
        active: active.clone(),
        ready: Arc::default(),
        pixels: Arc::new(Pixels {
            size: [4, 2],
            bytes: vec![0; 32],
        }),
    });
    cx.update_window(handle.into(), |_, window, app| {
        window.render_frame(app);
        let source = window.painted_scene();
        assert_video(source, window.scale_factor());
        let mut replay = Scene::default();
        replay.replay(0..source.len(), source);
        replay.finish();
        assert_video(&replay, window.scale_factor());

        active.store(false, Ordering::Release);
        window.refresh();
        window.render_frame(app);
        assert!(window.painted_scene().polychrome_sprites.is_empty());
    })
    .unwrap();
}
