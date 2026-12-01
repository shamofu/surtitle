use super::*;
use windows::{
    Win32::{System::Com::*, UI::WindowsAndMessaging::*},
    core::w,
};

#[::core::prelude::v1::test]
fn native_aperture_preserves_alpha_clip_and_later_overlay_on_both_gpu_paths() {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
    }
    struct NativeWindow(HWND);
    impl Drop for NativeWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
                CoUninitialize();
            }
        }
    }
    let hwnd = NativeWindow(unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("aperture GPU regression"),
            WS_POPUP,
            0,
            0,
            64,
            64,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    });
    let devices = DirectXDevices::new().unwrap();
    let mut renderer = DirectXRenderer::new(hwnd.0, &devices, false).unwrap();
    renderer
        .resize(size(DevicePixels(64), DevicePixels(64)))
        .unwrap();
    let rect = |x, y, width, height| {
        Bounds::new(
            point(ScaledPixels(x), ScaledPixels(y)),
            size(ScaledPixels(width), ScaledPixels(height)),
        )
    };
    let full = rect(0., 0., 64., 64.);
    let mut scene = Scene::default();
    scene.insert_primitive(Quad {
        bounds: full,
        content_mask: ContentMask { bounds: full },
        background: hsla(0., 1., 0.5, 1.).into(),
        ..Default::default()
    });
    scene.insert_primitive(PaintNativeView {
        id: NativeViewId::for_test(1),
        hitbox_id: HitboxId::placeholder(),
        background: Hsla::transparent_black(),
        order: 0,
        bounds: rect(8., 8., 48., 48.),
        content_mask: ContentMask {
            bounds: rect(16., 12., 32., 36.),
        },
    });
    scene.insert_primitive(Quad {
        bounds: rect(28., 24., 12., 12.),
        content_mask: ContentMask { bounds: full },
        background: hsla(1. / 3., 1., 0.5, 1.).into(),
        ..Default::default()
    });
    scene.finish();
    let supported = renderer
        .devices
        .as_ref()
        .unwrap()
        .clear_view_context
        .is_some();
    eprintln!("native ClearView supported: {supported}; overwrite fallback always exercised");
    let hardware = renderer
        .render_to_image(&scene, WindowBackgroundAppearance::Opaque)
        .unwrap();
    renderer.devices.as_mut().unwrap().clear_view_context = None;
    let fallback = renderer
        .render_to_image(&scene, WindowBackgroundAppearance::Opaque)
        .unwrap();
    for pixels in [&hardware, &fallback] {
        assert_eq!(
            pixels.get_pixel(20, 20).0,
            [0, 0, 0, 0],
            "aperture erases existing opaque pixels"
        );
        assert_eq!(
            pixels.get_pixel(10, 20).0,
            [255, 0, 0, 255],
            "content mask clips aperture"
        );
        assert_eq!(
            pixels.get_pixel(32, 28).0,
            [0, 255, 0, 255],
            "later overlay remains opaque"
        );
    }
    assert_eq!(
        hardware, fallback,
        "ClearView and overwrite fallback must match"
    );
    assert!(
        renderer
            .direct_composition
            .as_ref()
            .unwrap()
            .native_backing
            .is_some()
    );
}

#[::core::prelude::v1::test]
fn composition_view_submits_its_actual_clipped_geometry_at_three_dpi_scales() {
    use gpui::prelude::*;
    use std::{cell::RefCell, rc::Rc};

    struct Viewport(NativeView);
    impl Render for Viewport {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().relative().size_full().child(
                div()
                    .absolute()
                    .left(px(16.))
                    .top(px(24.))
                    .w(px(88.))
                    .h(px(60.))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left(px(-6.))
                            .top(px(-4.))
                            .w(px(100.))
                            .h(px(80.))
                            .child(self.0.clone()),
                    ),
            )
        }
    }
    #[derive(Clone, Default)]
    struct Capture(Rc<RefCell<Vec<PaintNativeView>>>);
    impl PlatformHeadlessRenderer for Capture {
        fn render_scene(&mut self, scene: &Scene, _: Size<DevicePixels>) -> Result<()> {
            self.0.borrow_mut().clone_from(&scene.native_views);
            Ok(())
        }
        fn render_scene_to_image(
            &mut self,
            scene: &Scene,
            size: Size<DevicePixels>,
        ) -> Result<image::RgbaImage> {
            self.render_scene(scene, size)?;
            Ok(image::RgbaImage::default())
        }
        fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
            Arc::new(HeadlessAtlas::default())
        }
    }
    let capture = Capture::default();
    let recorder = capture.clone();
    let mut cx =
        HeadlessAppContext::with_platform(Arc::new(NoopTextSystem), Arc::new(()), move || {
            Ok(Some(Box::new(recorder.clone())))
        });
    let window = cx
        .open_window(size(px(180.), px(140.)), |window, cx| {
            // SAFETY: HeadlessAppContext creates a stock GPUI test window.
            let viewport = unsafe { crate::composition_video_view(window, cx) }.unwrap();
            cx.new(|_| Viewport(viewport))
        })
        .unwrap();
    for (scale, expected_x, expected_right) in
        [(1., 10., 110.), (1.25, 13., 138.), (1.5, 15., 165.)]
    {
        cx.simulate_window_scale_factor_change(window.into(), scale);
        cx.update_window(window.into(), |_, window, cx| {
            let arena = window.draw(cx);
            window.render_to_image().unwrap();
            arena.clear(cx);
        })
        .unwrap();
        let views = capture.0.borrow();
        assert_eq!(views.len(), 1);
        let view = views[0];
        assert_eq!(view.bounds.left().0, expected_x);
        assert_eq!(view.bounds.right().0, expected_right);
        assert_eq!(view.bounds.top().0, 20. * scale);
        assert_eq!(view.bounds.bottom().0, 100. * scale);
        assert_eq!(
            view.content_mask.bounds.origin,
            point(ScaledPixels(16. * scale), ScaledPixels(24. * scale))
        );
        assert_eq!(
            view.content_mask.bounds.size,
            size(ScaledPixels(88. * scale), ScaledPixels(60. * scale))
        );
    }
}
