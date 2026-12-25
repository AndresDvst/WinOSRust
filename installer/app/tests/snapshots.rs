use std::cell::Cell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;

use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{Platform, Renderer, WindowAdapter, WindowProperties};
use slint::{ComponentHandle, LogicalSize, PhysicalSize, PlatformError, Rgb8Pixel, Window};

slint::include_modules!();

const WIDTH: u32 = 1000;
const HEIGHT: u32 = 680;

struct HeadlessWindow {
    window: Window,
    renderer: SoftwareRenderer,
    size: Cell<PhysicalSize>,
}

impl WindowAdapter for HeadlessWindow {
    fn window(&self) -> &Window {
        &self.window
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn update_window_properties(&self, properties: WindowProperties<'_>) {
        let preferred = properties.layout_constraints().preferred;
        self.size
            .set(preferred.to_physical(self.window.scale_factor()));
    }
}

struct Headless(Rc<HeadlessWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn empty_window() {
    let window = Rc::new_cyclic(|weak| HeadlessWindow {
        window: Window::new(weak.clone()),
        renderer: SoftwareRenderer::new(),
        size: Cell::default(),
    });
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();

    let app = AppWindow::new().unwrap();
    app.show().unwrap();

    assert_eq!(
        app.window().size().to_logical(app.window().scale_factor()),
        LogicalSize::new(WIDTH as f32, HEIGHT as f32)
    );

    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (WIDTH * HEIGHT) as usize];
    window.renderer.render(&mut pixels, WIDTH as usize);

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .unwrap()
        .join("snapshots");
    fs::create_dir_all(&dir).unwrap();
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(dir.join("empty.png")).unwrap()),
        WIDTH,
        HEIGHT,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}
