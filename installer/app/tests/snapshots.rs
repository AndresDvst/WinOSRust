use std::cell::Cell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::language::ColorScheme;
use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{Platform, Renderer, WindowAdapter, WindowProperties};
use slint::{ComponentHandle, LogicalSize, PhysicalSize, PlatformError, Rgb8Pixel, Window};
use winosrust_app::ui::{self, Options};
use winosrust_app::{AppWindow, Palette, Wizard};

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

struct Headless {
    window: Rc<HeadlessWindow>,
    clock: Rc<Cell<Duration>>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

struct Harness {
    window: Rc<HeadlessWindow>,
    clock: Rc<Cell<Duration>>,
    dir: PathBuf,
}

impl Harness {
    fn new() -> Self {
        let window = Rc::new_cyclic(|weak| HeadlessWindow {
            window: Window::new(weak.clone()),
            renderer: SoftwareRenderer::new(),
            size: Cell::default(),
        });
        let clock = Rc::new(Cell::new(Duration::ZERO));
        slint::platform::set_platform(Box::new(Headless {
            window: window.clone(),
            clock: clock.clone(),
        }))
        .unwrap();
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .unwrap()
            .join("snapshots");
        fs::create_dir_all(&dir).unwrap();
        Self { window, clock, dir }
    }

    fn advance(&self, by: Duration) {
        self.clock.set(self.clock.get() + by);
        slint::platform::update_timers_and_animations();
    }

    fn render(&self) -> Vec<Rgb8Pixel> {
        slint::platform::update_timers_and_animations();
        let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (WIDTH * HEIGHT) as usize];
        self.window.renderer.render(&mut pixels, WIDTH as usize);
        pixels
    }

    fn snapshot(&self, name: &str) {
        let pixels = self.render();
        let file = File::create(self.dir.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(BufWriter::new(file), WIDTH, HEIGHT);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&bytes)
            .unwrap();
    }

    fn open(&self, options: Options) -> AppWindow {
        let app = ui::build(options).unwrap();
        app.show().unwrap();
        assert_eq!(
            app.window().size().to_logical(app.window().scale_factor()),
            LogicalSize::new(WIDTH as f32, HEIGHT as f32)
        );
        self.window
            .window
            .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
        app
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn screens() {
    let h = Harness::new();

    let app = h.open(Options::default());
    let wizard = app.global::<Wizard>();
    h.snapshot("s00-start");
    h.advance(ms(50));
    assert!(wizard.get_splash_started());
    h.advance(ms(300));
    h.snapshot("s00-anim");
    h.advance(ms(1450));
    assert_eq!(wizard.get_screen(), 0);
    h.snapshot("s00");

    h.advance(ms(300));
    assert_eq!(wizard.get_screen(), 1);
    h.advance(ms(400));
    h.snapshot("s01");

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 2);
    assert_eq!(wizard.get_notices(), 2);
    h.snapshot("s02");

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 3);
    h.snapshot("s03");

    assert_eq!(wizard.get_appx_checked(), 0);
    wizard.invoke_appx_set_all(true);
    assert_eq!(wizard.get_appx_checked(), 7);
    wizard.invoke_appx_toggled(5);
    wizard.invoke_appx_toggled(6);
    assert_eq!(wizard.get_appx_checked(), 5);
    wizard.invoke_appx_toggled(99);
    assert_eq!(wizard.get_appx_checked(), 5);
    wizard.set_appx_expanded(true);
    h.render();
    wizard.set_scroll(-2000.0);
    h.snapshot("s03-bottom");

    wizard.invoke_next();
    assert_eq!(wizard.get_screen(), 3);
    wizard.invoke_back();
    wizard.invoke_back();
    wizard.invoke_back();
    assert_eq!(wizard.get_screen(), 1);

    app.global::<Palette>().set_color_scheme(ColorScheme::Dark);
    wizard.invoke_next();
    h.snapshot("s02-dark");
    wizard.invoke_next();
    h.snapshot("s03-dark");
    drop(app);

    let app = h.open(Options {
        startup: true,
        reduce_motion: true,
    });
    let wizard = app.global::<Wizard>();
    app.global::<Palette>().set_color_scheme(ColorScheme::Light);
    h.snapshot("s00-static");
    h.advance(ui::SPLASH);
    assert_eq!(wizard.get_screen(), 1);
    h.snapshot("s01-startup");
}
