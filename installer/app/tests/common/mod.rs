#![allow(dead_code)]

use std::cell::Cell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{
    EventLoopProxy, Key, Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent,
    WindowProperties,
};
use slint::{
    ComponentHandle, EventLoopError, LogicalPosition, LogicalSize, Model, ModelRc, PhysicalSize,
    PlatformError, Rgb8Pixel, Window,
};
use winosrust_app::live::Host;
use winosrust_app::ui::{self, Options};
use winosrust_app::{AppWindow, Card, Wizard};

pub const WIDTH: f32 = 1000.0;
pub const HEIGHT: f32 = 680.0;
pub const MIN_WIDTH: f32 = 800.0;
pub const MIN_HEIGHT: f32 = 500.0;

pub struct HeadlessWindow {
    window: Window,
    renderer: SoftwareRenderer,
    size: Cell<PhysicalSize>,
    resized: Cell<bool>,
    min: Cell<Option<LogicalSize>>,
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
        let constraints = properties.layout_constraints();
        self.min.set(constraints.min);
        if !self.resized.get() {
            self.size.set(
                constraints
                    .preferred
                    .to_physical(self.window.scale_factor()),
            );
        }
    }
}

pub static WAKE: AtomicBool = AtomicBool::new(false);

type Job = Box<dyn FnOnce() + Send>;

static WAKES: Mutex<Vec<Job>> = Mutex::new(Vec::new());

struct Queue;

impl EventLoopProxy for Queue {
    fn quit_event_loop(&self) -> Result<(), EventLoopError> {
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Job) -> Result<(), EventLoopError> {
        WAKES.lock().unwrap().push(event);
        Ok(())
    }
}

pub struct Headless {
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

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        WAKE.load(Ordering::SeqCst)
            .then(|| Box::new(Queue) as Box<dyn EventLoopProxy>)
    }
}

pub struct Harness {
    pub window: Rc<HeadlessWindow>,
    clock: Rc<Cell<Duration>>,
    dir: PathBuf,
}

thread_local! {
    static HARNESS: Rc<Harness> = Rc::new(Harness::new());
}

pub fn harness() -> Rc<Harness> {
    HARNESS.with(Rc::clone)
}

impl Harness {
    fn new() -> Self {
        let window = Rc::new_cyclic(|weak| HeadlessWindow {
            window: Window::new(weak.clone()),
            renderer: SoftwareRenderer::new(),
            size: Cell::default(),
            resized: Cell::new(false),
            min: Cell::new(None),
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

    pub fn wake(&self) -> usize {
        let jobs = std::mem::take(&mut *WAKES.lock().unwrap());
        let count = jobs.len();
        for job in jobs {
            job();
        }
        count
    }

    pub fn advance(&self, by: Duration) {
        self.clock.set(self.clock.get() + by);
        slint::platform::update_timers_and_animations();
    }

    pub fn dispatch(&self, event: WindowEvent) {
        self.window.window.dispatch_event(event);
        slint::platform::update_timers_and_animations();
    }

    pub fn key(&self, key: Key) {
        self.dispatch(WindowEvent::KeyPressed { text: key.into() });
        self.dispatch(WindowEvent::KeyReleased { text: key.into() });
    }

    pub fn type_text(&self, text: &str) {
        for c in text.chars() {
            let text: slint::SharedString = c.to_string().into();
            self.dispatch(WindowEvent::KeyPressed { text: text.clone() });
            self.dispatch(WindowEvent::KeyReleased { text });
        }
    }

    pub fn key_repeat(&self, key: Key) {
        self.dispatch(WindowEvent::KeyPressRepeated { text: key.into() });
    }

    pub fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.dispatch(WindowEvent::PointerMoved { position });
        self.dispatch(WindowEvent::PointerPressed { position, button });
        self.dispatch(WindowEvent::PointerReleased { position, button });
    }

    pub fn resize(&self, width: f32, height: f32) {
        let size = LogicalSize::new(width, height);
        self.window.resized.set(true);
        self.window
            .size
            .set(size.to_physical(self.window.window.scale_factor()));
        self.dispatch(WindowEvent::Resized { size });
    }

    pub fn render(&self) -> (PhysicalSize, Vec<Rgb8Pixel>) {
        slint::platform::update_timers_and_animations();
        let size = self.window.size.get();
        let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (size.width * size.height) as usize];
        self.window
            .renderer
            .render(&mut pixels, size.width as usize);
        (size, pixels)
    }

    pub fn snapshot(&self, name: &str) {
        let (size, pixels) = self.render();
        let file = File::create(self.dir.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(BufWriter::new(file), size.width, size.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&bytes)
            .unwrap();
    }

    pub fn open(&self, options: Options) -> AppWindow {
        self.show(ui::build_with(options, None).unwrap())
    }

    pub fn open_with(&self, options: Options, host: Arc<dyn Host>) -> AppWindow {
        self.show(ui::build_with(options, Some(host)).unwrap())
    }

    fn show(&self, app: AppWindow) -> AppWindow {
        self.window.resized.set(false);
        app.show().unwrap();
        assert_eq!(
            app.window().size().to_logical(app.window().scale_factor()),
            LogicalSize::new(WIDTH, HEIGHT)
        );
        assert_eq!(
            self.window.min.get(),
            Some(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT))
        );
        self.dispatch(WindowEvent::WindowActiveChanged(true));
        app
    }

    pub fn open_past_splash(&self, options: Options) -> AppWindow {
        let app = self.open(options);
        self.advance(ms(50));
        self.advance(ui::SPLASH);
        self.advance(ms(400));
        assert_eq!(app.global::<Wizard>().get_screen(), 1);
        app
    }
}

pub fn quiet() -> Options {
    Options {
        startup: false,
        reduce_motion: true,
        resume: false,
        undo: false,
    }
}

pub fn card(model: ModelRc<Card>, id: &str) -> Card {
    model
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no card {id}"))
}

pub fn ids(model: ModelRc<Card>) -> Vec<String> {
    model.iter().map(|c| c.id.to_string()).collect()
}

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub fn flag() -> Rc<Cell<bool>> {
    Rc::new(Cell::new(false))
}

pub fn region(
    size: PhysicalSize,
    pixels: &[Rgb8Pixel],
    x: u32,
    y0: u32,
    y1: u32,
) -> Vec<Rgb8Pixel> {
    area(size, pixels, x..size.width, y0..y1)
}

pub fn area(
    size: PhysicalSize,
    pixels: &[Rgb8Pixel],
    x: std::ops::Range<u32>,
    y: std::ops::Range<u32>,
) -> Vec<Rgb8Pixel> {
    y.flat_map(|y| {
        let row = (y * size.width) as usize;
        pixels[row + x.start as usize..row + x.end as usize].to_vec()
    })
    .collect()
}
