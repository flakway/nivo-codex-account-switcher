//! Single-window winit integration and Direct3D 11 painter for the Nivo UI.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use std::{ffi::c_void, ptr};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

// native/renderer.cpp consumes a packed position, UV and premultiplied RGBA.
const _: () = assert!(size_of::<epaint::Vertex>() == 20 && size_of::<Color32>() == 4);

type Handle = *mut c_void;
unsafe extern "C" {
    fn renderer_new(hwnd: isize, warp: i32, out: *mut Handle) -> i32;
    fn renderer_drop(h: Handle);
    fn renderer_begin(h: Handle, w: u32, height: u32, scale: f32) -> i32;
    fn renderer_update(
        h: Handle,
        data: *const Color32,
        x: u32,
        y: u32,
        w: u32,
        height: u32,
        full: i32,
    ) -> i32;
    fn renderer_draw(
        h: Handle,
        v: *const epaint::Vertex,
        nv: u32,
        idx: *const u32,
        ni: u32,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    ) -> i32;
    fn renderer_present(h: Handle, readback: *mut u8) -> i32;
}
struct Painter(Handle);
impl Drop for Painter {
    fn drop(&mut self) {
        unsafe { renderer_drop(self.0) }
    }
}
#[derive(Debug)]
enum PaintError {
    Driver(i32),
    Invalid(&'static str),
}
impl PaintError {
    fn device_lost(&self) -> bool {
        // DXGI_ERROR_DEVICE_REMOVED, DEVICE_HUNG, DEVICE_RESET, DRIVER_INTERNAL_ERROR.
        matches!(self, Self::Driver(hr) if matches!(*hr as u32, 0x887a0005..=0x887a0007 | 0x887a0020))
    }
}
impl From<PaintError> for String {
    fn from(error: PaintError) -> Self {
        match error {
            PaintError::Driver(hr) => format!("Direct3D 11 HRESULT {hr:#x}"),
            PaintError::Invalid(msg) => msg.to_owned(),
        }
    }
}
fn check(hr: i32) -> Result<(), PaintError> {
    if hr < 0 {
        Err(PaintError::Driver(hr))
    } else {
        Ok(())
    }
}
impl Painter {
    fn create(hwnd: isize) -> Result<Self, PaintError> {
        Self::open(hwnd, false).or_else(|_| Self::open(hwnd, true))
    }

    fn open(hwnd: isize, warp: bool) -> Result<Self, PaintError> {
        let mut h = ptr::null_mut();
        unsafe {
            check(renderer_new(hwnd, warp.into(), &mut h))?;
        }
        Ok(Self(h))
    }

    // A flip-model swap chain must be released before attaching a new one
    // to this HWND. Rebuild the atlas from egui only on device loss.
    fn recover(&mut self, hwnd: isize, ctx: &Context) -> Result<(), PaintError> {
        unsafe { renderer_drop(std::mem::replace(&mut self.0, ptr::null_mut())) };
        *self = Self::create(hwnd)?;
        let atlas = ctx.fonts(|fonts| fonts.image());
        self.update(&TexturesDelta {
            set: vec![(
                TextureId::default(),
                epaint::ImageDelta::full(atlas, TextureOptions::LINEAR),
            )],
            ..Default::default()
        })
    }

    fn update(&self, delta: &TexturesDelta) -> Result<(), PaintError> {
        for (id, image) in &delta.set {
            if *id != TextureId::default() {
                return Err(PaintError::Invalid("Unsupported additional texture"));
            }
            let [x, y] = image.pos.unwrap_or([0, 0]);
            let [w, h] = image.image.size();
            let font;
            let data = match &image.image {
                ImageData::Font(img) => {
                    font = img.srgba_pixels(None).collect::<Vec<_>>();
                    font.as_slice()
                }
                ImageData::Color(img) => img.pixels.as_slice(),
            };
            // Native upload consumes the full contiguous RGBA buffer before returning.
            unsafe {
                check(renderer_update(
                    self.0,
                    data.as_ptr(),
                    x as _,
                    y as _,
                    w as _,
                    h as _,
                    image.pos.is_none() as i32,
                ))?;
            }
        }
        Ok(())
    }
    fn paint(
        &self,
        size: [u32; 2],
        prims: &[ClippedPrimitive],
        scale: f32,
        screenshot: bool,
    ) -> Result<Option<ColorImage>, PaintError> {
        let [w, h] = size;
        if w == 0 || h == 0 {
            return Ok(None);
        }
        unsafe {
            check(renderer_begin(self.0, w, h, scale))?;
        }
        for item in prims {
            let epaint::Primitive::Mesh(m) = &item.primitive else {
                return Err(PaintError::Invalid("Unsupported callback"));
            };
            if m.indices.is_empty() {
                continue;
            }
            if !m.is_valid() || m.texture_id != TextureId::default() {
                return Err(PaintError::Invalid("Unsupported mesh"));
            }
            let rect = item.clip_rect;
            let x = |p: f32| (p * scale).round().clamp(0., w as f32) as i32;
            let y = |p: f32| (p * scale).round().clamp(0., h as f32) as i32;
            let (l, t, r, b) = (
                x(rect.left()),
                y(rect.top()),
                x(rect.right()),
                y(rect.bottom()),
            );
            if r <= l || b <= t {
                continue;
            }
            // epaint::Vertex is repr(C); indices were checked above. No pointer is retained.
            unsafe {
                check(renderer_draw(
                    self.0,
                    m.vertices.as_ptr(),
                    m.vertices.len() as u32,
                    m.indices.as_ptr(),
                    m.indices.len() as u32,
                    l,
                    t,
                    r,
                    b,
                ))?;
            }
        }
        let mut buf = if screenshot {
            vec![0u8; w as usize * h as usize * 4]
        } else {
            Vec::new()
        };
        unsafe {
            check(renderer_present(
                self.0,
                if screenshot {
                    buf.as_mut_ptr()
                } else {
                    ptr::null_mut()
                },
            ))?;
        }
        if !screenshot {
            return Ok(None);
        }
        for p in buf.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Ok(Some(ColorImage::from_rgba_premultiplied(
            [w as usize, h as usize],
            &buf,
        )))
    }
}

struct UiWindow {
    hwnd: isize,
    app: App,
    painter: Painter,
    state: egui_winit::State,
    win: Window,
    show_on_start: bool,
    first: bool,
    close: bool,
    next: Option<Instant>,
}
impl UiWindow {
    fn redraw(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        self.next = None;
        let ctx = self.state.egui_ctx().clone();
        let mut input = self.state.take_egui_input(&self.win);
        let info = input.viewports.entry(ViewportId::ROOT).or_default();
        egui_winit::update_viewport_info(info, &ctx, &self.win, self.first);
        if self.close {
            info.events.push(ViewportEvent::Close);
        }
        self.app.raw_input_hook(&ctx, &mut input);
        let out = ctx.run(input, |c| self.app.tick(c));
        let mut viewport = out
            .viewport_output
            .into_iter()
            .find(|(id, _)| *id == ViewportId::ROOT)
            .unwrap()
            .1;
        let cancel = viewport
            .commands
            .iter()
            .any(|c| matches!(c, ViewportCommand::CancelClose));
        if self.app.quit
            || (self.close && !cancel)
            || viewport
                .commands
                .iter()
                .any(|c| matches!(c, ViewportCommand::Close))
        {
            el.exit();
            return Ok(());
        }
        self.close = false;
        self.state
            .handle_platform_output(&self.win, out.platform_output);
        let shot = viewport
            .commands
            .iter()
            .any(|c| matches!(c, ViewportCommand::Screenshot(_)));
        let primitives = self
            .app
            .visible
            .then(|| ctx.tessellate(out.shapes, out.pixels_per_point));
        let size = self.win.inner_size();
        let draw = |p: &Painter| match &primitives {
            Some(meshes) => p.paint(
                [size.width, size.height],
                meshes,
                out.pixels_per_point,
                shot,
            ),
            None => Ok(None),
        };
        let frame = match self
            .painter
            .update(&out.textures_delta)
            .and_then(|()| draw(&self.painter))
        {
            Err(error) if error.device_lost() => {
                self.painter.recover(self.hwnd, &ctx)?;
                draw(&self.painter)?
            }
            result => result?,
        };
        if self.app.visible {
            if let Some(img) = frame {
                self.state.egui_input_mut().events.push(Event::Screenshot {
                    viewport_id: ViewportId::ROOT,
                    user_data: Default::default(),
                    image: Arc::new(img),
                });
            }
            if self.first {
                self.first = false;
                self.win.set_visible(self.show_on_start);
            }
        }
        let mut info = ViewportInfo::default();
        egui_winit::process_viewport_commands(
            &ctx,
            &mut info,
            viewport.commands.drain(..),
            &self.win,
            &mut Default::default(),
        );
        if self.app.visible {
            if viewport.repaint_delay.is_zero() {
                self.win.request_redraw();
            } else {
                self.next = Instant::now().checked_add(viewport.repaint_delay);
            }
        }
        Ok(())
    }
}

type Create = Box<dyn FnOnce(&Context) -> App>;
struct Runner {
    make: Option<Create>,
    viewport: ViewportBuilder,
    ui: Option<UiWindow>,
    err: Option<String>,
}
impl ApplicationHandler for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.ui.is_some() {
            return;
        }
        let ctx = Context::default();
        let setup = (|| -> Result<UiWindow, String> {
            let win =
                egui_winit::create_window(&ctx, el, &self.viewport.clone().with_visible(false))
                    .map_err(|e| e.to_string())?;
            let RawWindowHandle::Win32(raw) =
                win.window_handle().map_err(|e| e.to_string())?.as_raw()
            else {
                return Err("Win32 expected".into());
            };
            let hwnd = raw.hwnd.get();
            let painter = Painter::create(hwnd)?;
            let state = egui_winit::State::new(
                ctx.clone(),
                ViewportId::ROOT,
                &win,
                Some(win.scale_factor() as f32),
                win.theme(),
                Some(4096),
            );
            let app = self.make.take().unwrap()(&ctx);
            Ok(UiWindow {
                hwnd,
                show_on_start: self.viewport.visible.unwrap_or(true),
                app,
                painter,
                state,
                win,
                first: true,
                close: false,
                next: None,
            })
        })();
        match setup {
            Ok(mut ui) => {
                if let Err(e) = ui.redraw(el) {
                    self.err = Some(e);
                    el.exit();
                }
                self.ui = Some(ui);
            }
            Err(e) => {
                self.err = Some(e);
                el.exit();
            }
        }
    }
    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        // IPC must work even when Windows suppresses redraw requests.
        if let Some(ui) = &mut self.ui
            && let Err(e) = ui.redraw(el)
        {
            self.err = Some(e);
            el.exit();
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(ui) = &mut self.ui else {
            return;
        };
        match event {
            WindowEvent::Destroyed => el.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = ui.redraw(el) {
                    self.err = Some(e);
                    el.exit();
                }
            }
            WindowEvent::CloseRequested => {
                ui.close = true;
                self.user_event(el, ());
            }
            _ => {
                let resp = ui.state.on_window_event(&ui.win, &event);
                if resp.repaint && ui.app.visible {
                    ui.win.request_redraw();
                }
            }
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        el.set_control_flow(ControlFlow::Wait);
        if let Some(ui) = &mut self.ui
            && let Some(deadline) = ui.next
        {
            if deadline <= Instant::now() {
                ui.next = None;
                ui.win.request_redraw();
            } else {
                el.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        }
    }
}
pub(super) fn run(el: EventLoop<()>, viewport: ViewportBuilder, make: Create) {
    let mut runner = Runner {
        make: Some(make),
        viewport,
        ui: None,
        err: None,
    };
    let result = el.run_app(&mut runner);
    if let Some(error) = runner.err.or_else(|| result.err().map(|e| e.to_string())) {
        if std::env::args().any(|a| a == "--smoke") {
            let _ = std::fs::write("renderer-error.log", error);
            std::process::exit(4);
        }
        fail(&error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_device_loss_retries() {
        for code in [0x887a0005u32, 0x887a0006, 0x887a0007, 0x887a0020] {
            assert!(check(code as i32).unwrap_err().device_lost());
        }
        assert!(!check(0x80070057u32 as i32).unwrap_err().device_lost());
        assert!(check(0x087a0001).is_ok());
    }

    #[test]
    fn warp_resize_and_restore_font_atlas_on_same_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };
        unsafe {
            let window = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                256,
                160,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            assert!(!window.is_null());
            let hwnd = window as isize;
            let ctx = Context::default();
            let output = ctx.run(RawInput::default(), |c| {
                c.debug_painter().text(
                    pos2(10., 10.),
                    Align2::LEFT_TOP,
                    "Nivo 123",
                    FontId::proportional(18.),
                    Color32::WHITE,
                );
            });
            let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
            let mut painter = Painter::open(hwnd, true).unwrap();
            painter.update(&output.textures_delta).unwrap();
            let render = |p: &Painter| {
                let image = p.paint([256, 160], &shapes, 1., true).unwrap().unwrap();
                assert!(image.pixels.iter().filter(|p| p.r() > 128).count() > 20);
            };
            render(&painter);
            painter.paint([320, 200], &shapes, 1., false).unwrap();
            painter.recover(hwnd, &ctx).unwrap();
            render(&painter);
            drop(painter);
            DestroyWindow(window);
        }
    }
}
