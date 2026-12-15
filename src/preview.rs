//! Deterministic framebuffer capture in demo mode only.
use eframe::egui::*;
use std::fs::File;
use std::io::BufWriter;

const START: u32 = 5;
const END: u32 = 109;
pub fn menu(id: u64) -> bool {
    static MENU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    id == 2
        && *MENU.get_or_init(|| {
            std::env::args().any(|a| a == "--smoke") && std::env::args().any(|a| a == "--menu")
        })
}
#[derive(Default)]
pub struct Capture {
    pub motion: bool,
    frames: u32,
    writer: Option<png::Writer<BufWriter<File>>>,
}
impl Capture {
    pub fn new(motion: bool) -> Self {
        Self {
            motion,
            ..Self::default()
        }
    }
    pub fn input(&self, frame: u32, input: &mut RawInput) {
        input
            .events
            .retain(|e| matches!(e, Event::Screenshot { .. }));
        input.events.push(Event::PointerGone);
        if !self.motion {
            return;
        }
        input.time = Some(1. + frame as f64 / 30.);
        input.predicted_dt = 1. / 30.;
        for (start, x, y) in [
            (5, 536., 40.),
            (23, 387., 40.),
            (40, 765., 420.),
            (54, 600., 458.),
            (75, 875., 40.),
            (92, 875., 40.),
        ] {
            if (start..=start + 2).contains(&frame) {
                let pos = pos2(x, y);
                input.events.pop();
                input.events.push(Event::PointerMoved(pos));
                if frame > start {
                    input.events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: frame == start + 1,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
        }
    }

    fn image(&mut self, data: &ColorImage, total: u32) -> Result<(), png::EncodingError> {
        if self.writer.is_none() {
            let stream = BufWriter::new(File::create("preview.png")?);
            let mut enc = png::Encoder::new(stream, data.width() as u32, data.height() as u32);
            enc.set_color(png::ColorType::Rgba);
            if self.motion {
                enc.set_animated(total, 0)?;
                enc.set_compression(png::Compression::Fast);
            }
            self.writer = Some(enc.write_header()?);
        }
        let writer = self.writer.as_mut().unwrap();
        if self.motion {
            let delay = match self.frames + START {
                5 | 22 | 39 | 53 | 74 | 91 | END => 24,
                _ => 1,
            };
            writer.set_frame_delay(delay, 30)?;
        }
        let pixels: Vec<_> = data.pixels.iter().flat_map(|p| p.to_array()).collect();
        writer.write_image_data(&pixels)?;
        self.frames += 1;
        if self.frames == total {
            self.writer.take().unwrap().finish()?;
        }
        Ok(())
    }
    pub fn update(&mut self, c: &Context, frame: u32) {
        let end = if self.motion { END } else { START };
        if (START..=end).contains(&frame) {
            c.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let total = end - START + 1;
        for event in c.input(|i| i.events.clone()) {
            if let Event::Screenshot { image, .. } = event {
                if self.image(&image, total).is_err() {
                    std::process::exit(2);
                }
            }
        }
        if self.frames == total {
            c.send_viewport_cmd(ViewportCommand::Close);
        } else if frame > end + 40 {
            std::process::exit(3);
        } else {
            c.request_repaint();
        }
    }
}
