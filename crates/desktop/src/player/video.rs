//! Keep one GPUI texture per visible viewport. Video, clipping and overlays
//! are submitted in the same scene, including during animated layout changes.
use anyhow::Result;
use gpui_kit::{
    App, Bounds, ContentMask, DevicePixels, DynamicTexture, Task, Window, point, px, size,
};
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct Pixels {
    pub size: [u32; 2],
    pub bytes: Vec<u8>,
}

pub(crate) struct Frame {
    pub surface: Arc<Pixels>,
    pub viewport: [i32; 4],
    pub content_aspect: f64,
    pub active: Arc<AtomicBool>,
    pub ready: Arc<tokio::sync::Notify>,
}

struct Texture {
    handle: Option<DynamicTexture>,
    size: [u32; 2],
    uploaded: Weak<Pixels>,
    _watch: Task<()>,
}
impl Drop for Texture {
    fn drop(&mut self) {
        if let Some(texture) = self.handle.take() {
            texture.remove();
        }
    }
}

impl Frame {
    fn paint(
        self,
        rect: Bounds<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<()> {
        if !self.active.load(Ordering::Acquire) {
            return Ok(());
        }
        let [width, height] = self.surface.size;
        let (scale, x, y) = fit_video(self.viewport, self.surface.size, self.content_aspect)?;
        let dpi = window.scale_factor();
        let destination = Bounds::new(
            point(px(x / dpi), px(y / dpi)),
            size(
                px(width as f32 * scale / dpi),
                px(height as f32 * scale / dpi),
            ),
        );
        let dimensions = size(DevicePixels(width as i32), DevicePixels(height as i32));
        // Notify coalesces frames when the window is busy. The watcher and
        // texture are released together when the canvas leaves the scene.
        let key = ("video-texture", Arc::as_ptr(&self.ready) as usize);
        let state = window.use_keyed_state(key, cx, |_, cx| {
            let ready = self.ready.clone();
            let watch = cx.spawn(async move |this, cx| {
                loop {
                    ready.notified().await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            });
            Texture {
                handle: None,
                size: self.surface.size,
                uploaded: Weak::new(),
                _watch: watch,
            }
        });
        let handle = state.update(cx, |texture, _| -> Result<DynamicTexture> {
            let handle = if let Some(handle) = texture.handle
                && texture.size == self.surface.size
            {
                if !texture.uploaded.ptr_eq(&Arc::downgrade(&self.surface)) {
                    window.update_dynamic_texture(
                        handle,
                        Bounds::new(point(DevicePixels(0), DevicePixels(0)), dimensions),
                        &self.surface.bytes,
                        width * 4,
                    )?;
                }
                handle
            } else {
                let handle =
                    window.create_dynamic_texture(dimensions, &self.surface.bytes, width * 4)?;
                if let Some(old) = texture.handle.replace(handle) {
                    old.remove();
                }
                texture.size = self.surface.size;
                handle
            };
            texture.uploaded = Arc::downgrade(&self.surface);
            Ok(handle)
        })?;
        window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
            window.paint_dynamic_texture(destination, handle)
        })
    }
}

pub(crate) fn paint(
    rect: Bounds<gpui_kit::Pixels>,
    frame: Option<Frame>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(frame) = frame
        && let Err(error) = frame.paint(rect, window, cx)
    {
        eprintln!("Video texture upload failed: {error:#}");
    }
}

fn fit_video(viewport: [i32; 4], backing: [u32; 2], aspect: f64) -> Result<(f32, f32, f32)> {
    let [left, top, width, height] = viewport;
    anyhow::ensure!(
        width > 0
            && height > 0
            && backing[0] > 0
            && backing[1] > 0
            && aspect.is_finite()
            && aspect > 0.,
        "invalid composition video geometry"
    );
    let (bw, bh) = (backing[0] as f64, backing[1] as f64);
    let content = if bw / bh > aspect {
        [bh * aspect, bh]
    } else {
        [bw, bw / aspect]
    };
    let scale = (width as f64 / content[0]).min(height as f64 / content[1]);
    Ok((
        scale as f32,
        (left as f64 + width as f64 * 0.5 - bw * scale * 0.5) as f32,
        (top as f64 + height as f64 * 0.5 - bh * scale * 0.5) as f32,
    ))
}
