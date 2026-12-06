use clap::Parser;
use netpng_core::{copy_to_clipboard, read_image, write_image, CompressionLevel, Image};
use softbuffer::{Context, Surface};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId};

/// Display an image in a window (reads from a pipe, a file, or the
/// clipboard). Transparent areas are shown over a checkerboard.
///
/// Controls: mouse wheel zooms (centered on the cursor); left-click-drag
/// pans; Space cycles zoom between --zoom, actual size (100%), and fit-to-
/// window; Enter re-centers the image; "0" or "=" resets zoom/pan; "s"
/// saves the image to a timestamped PNG in the current directory; "c"
/// copies it to the clipboard; "?" toggles an on-screen help overlay;
/// the window is resizable; Esc or "q" or closing the window exits.
///
/// "c" (or --copy-to-clipboard) puts the image on the clipboard without
/// blocking. On Linux the clipboard is served by the process that set it,
/// so a one-shot tool's `--output clipboard` has to stay running in the
/// foreground until something else is copied; pngview is already
/// long-lived (it runs until you close it, or --timeout elapses), so it
/// serves the image in the background for as long as the window is open.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(flatten)]
    input: netpng_core::InputArgs,
    #[command(flatten)]
    common: netpng_core::CommonArgs,
    /// Zoom level Space cycles to as its first step (2.0 = 200%).
    #[arg(long, default_value_t = 2.0)]
    zoom: f64,
    /// Copy the image to the clipboard on startup, as if "c" were pressed
    /// immediately. Handy for scripting: e.g. pipe a result in with this
    /// and --timeout so it flashes on screen, lands on the clipboard, and
    /// closes itself.
    #[arg(long)]
    copy_to_clipboard: bool,
    /// Close the window automatically after this many seconds.
    #[arg(long)]
    timeout: Option<f64>,
}

const MIN_ZOOM: f64 = 0.05;
const MAX_ZOOM: f64 = 32.0;
/// Zoom multiplier per unit of scroll-wheel delta; smaller = gentler.
/// winit reports one wheel notch as a delta of 1.0 on every platform, so
/// this is the per-notch zoom step.
const ZOOM_WHEEL_FACTOR: f64 = 1.1;
/// Small images (icons, sprites, our own test fixtures...) would otherwise
/// open in a window as tiny as the image itself; scale up so the window's
/// larger side is at least this many pixels.
const MIN_INITIAL_WINDOW: f64 = 400.0;
/// Color for area outside the image canvas (panned/zoomed past its edge),
/// distinct from the checkerboard used for transparent pixels *within* it.
const OUTSIDE_CANVAS: u32 = 0x00303030;

/// 8x8 bitmap font (U+0000..U+007F), embedded from a public-domain asset
/// (see assets/font8x8_basic.license) so the installed binary stays
/// self-contained. One glyph is 8 bytes, one per row, LSB = leftmost
/// pixel.
const FONT_8X8: &[u8] = include_bytes!("../assets/font8x8_basic.bin");

/// One-shot actions triggered by a key press.
#[derive(Debug)]
enum Action {
    Quit,
    Save,
    Copy,
    CycleZoom,
    Center,
    Reset,
    ToggleHelp,
}

/// Test hook: log every key event and focus change to stderr.
fn pv_debug() -> bool {
    std::env::var_os("PV_DEBUG").is_some()
}

/// Map a key to a pngview action, or None for keys we don't act on.
/// Letter keys are matched case-insensitively so they still work with
/// Shift held (or on layouts where the shifted symbol differs).
fn key_action(key: &Key) -> Option<Action> {
    match key {
        Key::Named(NamedKey::Escape) => Some(Action::Quit),
        Key::Named(NamedKey::Space) => Some(Action::CycleZoom),
        // Numpad Enter arrives as NamedKey::Enter on X11 (KP_Enter);
        // Numpad 0 with NumLock on arrives as the character "0".
        Key::Named(NamedKey::Enter) => Some(Action::Center),
        Key::Character(c) => match c.as_str() {
            "q" | "Q" => Some(Action::Quit),
            "s" | "S" => Some(Action::Save),
            "c" | "C" => Some(Action::Copy),
            "0" | "=" => Some(Action::Reset),
            "?" => Some(Action::ToggleHelp),
            _ => None,
        },
        _ => None,
    }
}

/// The application state, driven by winit's event loop. Input arrives as
/// events (a key press is an event, not a polled state), so a quick tap
/// can never be missed between frames, and auto-repeat is ignored via the
/// event's `repeat` flag. The frame is only re-rendered and re-presented
/// when something changed, so an idle window costs no CPU.
struct App {
    /// Owns the window (softbuffer keeps it alive) and the software
    /// framebuffer presented into it.
    surface: Option<Surface<OwnedDisplayHandle, Window>>,
    image: Image,
    checkerboarded: Vec<u32>,
    base_zoom: f64,
    win_w: u32,
    win_h: u32,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    last_cursor: Option<PhysicalPosition<f64>>,
    left_down: bool,
    zoom_cycle: u8,
    /// "?" toggles this: an on-screen help overlay is drawn.
    help: bool,
    deadline: Option<Instant>,
    /// --quiet: suppress informational messages (errors still print).
    quiet: bool,
}

impl ApplicationHandler for App {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::Init) {
            // Block on events instead of spinning; with --timeout, wake at
            // the deadline and exit in about_to_wait.
            event_loop.set_control_flow(match self.deadline {
                Some(deadline) => ControlFlow::WaitUntil(deadline),
                None => ControlFlow::Wait,
            });
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Redundant Resumed events are possible; only initialize once.
        if self.surface.is_some() {
            self.draw();
            return;
        }
        let context = match Context::new(event_loop.owned_display_handle()) {
            Ok(context) => context,
            Err(e) => {
                eprintln!("pngview: failed to initialize the drawing surface: {e}");
                event_loop.exit();
                return;
            }
        };
        let attrs = WindowAttributes::default()
            .with_title("pngview")
            .with_inner_size(PhysicalSize::new(self.win_w, self.win_h))
            .with_resizable(true);
        // WSLg's Wayland compositor closes the connection when
        // smithay-client-toolkit's client-side decorations (sctk-adwaita) try
        // to set up their border subsurfaces -- disable decorations under
        // WSL to avoid that code path. Everywhere else (native Linux X11 and
        // Wayland desktops, Windows, macOS) keeps its title bar and borders,
        // which are the only way to move, close or edge-resize the window.
        #[cfg(target_os = "linux")]
        let attrs = if running_under_wsl() {
            attrs.with_decorations(false)
        } else {
            attrs
        };
        let window = match event_loop.create_window(attrs) {
            Ok(window) => window,
            Err(e) => {
                eprintln!("pngview: failed to create the window: {e}");
                event_loop.exit();
                return;
            }
        };
        match Surface::new(&context, window) {
            Ok(surface) => self.surface = Some(surface),
            Err(e) => {
                eprintln!("pngview: failed to initialize the drawing surface: {e}");
                event_loop.exit();
                return;
            }
        }
        self.request_draw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested => self.draw(),

            WindowEvent::Resized(size) => {
                if let Some(surface) = self.surface.as_mut() {
                    if size.width > 0 && size.height > 0 {
                        if let (Some(w), Some(h)) =
                            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                        {
                            if let Err(e) = surface.resize(w, h) {
                                eprintln!("pngview: failed to resize the surface: {e}");
                            }
                        }
                    }
                }
                self.request_draw();
            }

            WindowEvent::KeyboardInput {
                event: key_event,
                is_synthetic,
                ..
            } => {
                // Only act on real first presses: ignore OS auto-repeat
                // (holding a key must not retrigger a one-shot action) and
                // the synthetic presses winit generates when a window
                // regains focus with keys still held.
                if is_synthetic || key_event.repeat || key_event.state != ElementState::Pressed {
                    if pv_debug() {
                        eprintln!(
                            "pv-debug: key {:?} ignored (state={:?}, repeat={}, synthetic={})",
                            key_event.logical_key, key_event.state, key_event.repeat,
                            is_synthetic
                        );
                    }
                    return;
                }
                let Some(action) = key_action(&key_event.logical_key) else {
                    if pv_debug() {
                        eprintln!(
                            "pv-debug: key {:?} pressed (no action)",
                            key_event.logical_key
                        );
                    }
                    return;
                };
                if pv_debug() {
                    eprintln!(
                        "pv-debug: key {:?} pressed -> {:?}",
                        key_event.logical_key, action
                    );
                }
                match action {
                    Action::Quit => event_loop.exit(),
                    Action::Save => {
                        let path = next_save_path();
                        match write_image(
                            &path.to_string_lossy(),
                            &self.image,
                            CompressionLevel::Default,
                        ) {
                            Ok(()) => self.info(&format!("saved to {}", path.display())),
                            Err(e) => eprintln!("pngview: failed to save: {e}"),
                        }
                    }
                    Action::Copy => match copy_to_clipboard(&self.image) {
                        Ok(()) => self.info("copied to clipboard"),
                        Err(e) => eprintln!("pngview: failed to copy to clipboard: {e}"),
                    },
                    Action::CycleZoom => {
                        let (win_w, win_h) = self.win_size();
                        self.zoom = match self.zoom_cycle {
                            0 => self.base_zoom,
                            1 => 1.0,
                            _ => fit_zoom(self.image.width, self.image.height, win_w, win_h),
                        }
                        .clamp(MIN_ZOOM, MAX_ZOOM);
                        self.zoom_cycle = (self.zoom_cycle + 1) % 3;
                        (self.pan_x, self.pan_y) = centered_pan(
                            self.image.width,
                            self.image.height,
                            win_w,
                            win_h,
                            self.zoom,
                        );
                        self.request_draw();
                    }
                    Action::Center => {
                        let (win_w, win_h) = self.win_size();
                        (self.pan_x, self.pan_y) = centered_pan(
                            self.image.width,
                            self.image.height,
                            win_w,
                            win_h,
                            self.zoom,
                        );
                        self.request_draw();
                    }
                    Action::Reset => {
                        self.zoom = 1.0;
                        self.pan_x = 0.0;
                        self.pan_y = 0.0;
                        self.zoom_cycle = 0;
                        self.request_draw();
                    }
                    Action::ToggleHelp => {
                        self.help = !self.help;
                        self.request_draw();
                    }
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                if self.left_down {
                    if let Some(last) = self.last_cursor {
                        // Keep the image point under the cursor fixed.
                        self.pan_x -= (position.x - last.x) / self.zoom;
                        self.pan_y -= (position.y - last.y) / self.zoom;
                    }
                }
                self.last_cursor = Some(position);
                if self.left_down {
                    self.request_draw();
                }
            }

            WindowEvent::MouseInput { button, state, .. } => {
                if button == MouseButton::Left {
                    self.left_down = state == ElementState::Pressed;
                    // Restart pan tracking so the first move after a press
                    // doesn't apply a stale delta.
                    if self.left_down {
                        self.last_cursor = None;
                    }
                }
            }

            WindowEvent::MouseWheel { delta, .. } => {
                // Normalize pixel-based deltas (Windows, some mice) to
                // line-based ones (~100px per notch) so one notch zooms by
                // the same factor regardless of platform.
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(pos) => pos.y / 100.0,
                };
                if dy.abs() > f64::EPSILON {
                    let old_zoom = self.zoom;
                    self.zoom = (self.zoom * ZOOM_WHEEL_FACTOR.powf(dy)).clamp(MIN_ZOOM, MAX_ZOOM);
                    if let Some(cursor) = self.last_cursor {
                        // Keep the image point under the cursor fixed.
                        let anchor_x = self.pan_x + cursor.x / old_zoom;
                        let anchor_y = self.pan_y + cursor.y / old_zoom;
                        self.pan_x = anchor_x - cursor.x / self.zoom;
                        self.pan_y = anchor_y - cursor.y / self.zoom;
                    }
                    self.request_draw();
                }
            }

            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),

            WindowEvent::Focused(has_focus) => {
                if pv_debug() {
                    eprintln!("pv-debug: Focused({has_focus})");
                }
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // ControlFlow::WaitUntil only wakes the loop once, at the deadline;
        // exit from here.
        if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            event_loop.exit();
        }
    }
}

impl App {
    /// Prints an informational (non-error) message unless --quiet.
    fn info(&self, message: &str) {
        if !self.quiet {
            eprintln!("pngview: {message}");
        }
    }

    /// Current window client size in physical pixels (never zero).
    fn win_size(&self) -> (usize, usize) {
        self.surface
            .as_ref()
            .map(|surface| surface.window().inner_size())
            .map(|s| (s.width.max(1) as usize, s.height.max(1) as usize))
            .unwrap_or((1, 1))
    }

    fn request_draw(&self) {
        if let Some(surface) = &self.surface {
            surface.window().request_redraw();
        }
    }

    /// Render the current view into the framebuffer and present it.
    fn draw(&mut self) {
        let Some(size) = self
            .surface
            .as_ref()
            .map(|surface| surface.window().inner_size())
        else {
            return;
        };
        let (w, h) = (size.width, size.height);
        if w == 0 || h == 0 {
            return;
        }
        // Build the frame (32-bit 0x00RRGGBB, the softbuffer/X11 pixel
        // format) before borrowing the surface mutably.
        let mut view = render_view(
            &self.checkerboarded,
            self.image.width,
            self.image.height,
            w as usize,
            h as usize,
            self.zoom,
            self.pan_x,
            self.pan_y,
        );
        // The help overlay is screen space, so it is applied after
        // render_view and ignores zoom/pan.
        if self.help {
            draw_help(&mut view, w as usize, h as usize);
        }
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        // Surface::new leaves the buffer unsized and present() panics on a
        // zero-sized buffer, so make sure the buffer matches the window
        // (resize is a no-op when the size is unchanged).
        if w > 0 && h > 0 {
            if let (Some(bw), Some(bh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) {
                if let Err(e) = surface.resize(bw, bh) {
                    eprintln!("pngview: failed to resize the surface: {e}");
                    return;
                }
            }
        }
        let mut buffer = match surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(e) => {
                eprintln!("pngview: failed to acquire the frame buffer: {e}");
                return;
            }
        };
        let pixels = &mut *buffer;
        if pixels.len() == view.len() {
            pixels.copy_from_slice(&view);
        }
        if let Err(e) = buffer.present() {
            eprintln!("pngview: failed to present the frame: {e}");
        }
    }
}

pub fn run<I, T>(args: I) -> anyhow::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args = Args::parse_from(args);
    let input = args.input.path();
    let img = read_image(input)?;
    let checkerboarded = composite_checkerboard(&img);

    if !args.common.quiet {
        eprintln!(
            "pngview: wheel = zoom, left-drag = pan, space = cycle zoom, enter = center, \
             0/= = reset, s = save, c = copy to clipboard, ? = help, Esc/q = quit"
        );
    }

    let larger_side = (img.width.max(img.height) as f64).max(1.0);
    let initial_zoom = (MIN_INITIAL_WINDOW / larger_side).max(1.0);
    let initial_win_w = ((img.width as f64) * initial_zoom).round() as u32;
    let initial_win_h = ((img.height as f64) * initial_zoom).round() as u32;

    if args.copy_to_clipboard {
        match copy_to_clipboard(&img) {
            Ok(()) => {
                if !args.common.quiet {
                    eprintln!("pngview: copied to clipboard");
                }
            }
            Err(e) => eprintln!("pngview: failed to copy to clipboard: {e}"),
        }
    }

    let start = Instant::now();
    let deadline = args.timeout.map(|t| start + Duration::from_secs_f64(t));

    let event_loop = EventLoop::new()
        .map_err(|e| anyhow::anyhow!("failed to create the event loop: {e}"))?;
    let mut app = App {
        surface: None,
        image: img,
        checkerboarded,
        base_zoom: args.zoom,
        win_w: initial_win_w,
        win_h: initial_win_h,
        zoom: initial_zoom,
        pan_x: 0.0,
        pan_y: 0.0,
        last_cursor: None,
        left_down: false,
        zoom_cycle: 0,
        help: false,
        deadline,
        quiet: args.common.quiet,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| anyhow::anyhow!("event loop error: {e}"))?;
    Ok(())
}

/// True inside WSL (where pngview's window is shown by WSLg); WSL sets
/// these variables in every process it starts.
#[cfg(target_os = "linux")]
fn running_under_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some()
}

/// The largest zoom that fits the whole image within `win_w` x `win_h`.
fn fit_zoom(img_w: u32, img_h: u32, win_w: usize, win_h: usize) -> f64 {
    (win_w as f64 / img_w as f64).min(win_h as f64 / img_h as f64)
}

/// Pan that centers the image within `win_w` x `win_h` at the given zoom.
fn centered_pan(img_w: u32, img_h: u32, win_w: usize, win_h: usize, zoom: f64) -> (f64, f64) {
    let pan_x = img_w as f64 / 2.0 - win_w as f64 / (2.0 * zoom);
    let pan_y = img_h as f64 / 2.0 - win_h as f64 / (2.0 * zoom);
    (pan_x, pan_y)
}

/// A fresh, never-yet-used "pngview-save-<unix seconds>[-N].png" path in
/// the current directory.
fn next_save_path() -> std::path::PathBuf {
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut n = 0u32;
    loop {
        let name = if n == 0 {
            format!("pngview-save-{epoch}.png")
        } else {
            format!("pngview-save-{epoch}-{n}.png")
        };
        let path = std::path::PathBuf::from(name);
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

/// Resamples (nearest-neighbor) the precomputed, checkerboard-composited
/// image into a `win_w` x `win_h` view at the given `zoom`/pan, so the
/// window can be any size independent of the image's own resolution.
fn render_view(
    image: &[u32],
    img_w: u32,
    img_h: u32,
    win_w: usize,
    win_h: usize,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
) -> Vec<u32> {
    let mut view = vec![OUTSIDE_CANVAS; win_w * win_h];
    for oy in 0..win_h {
        let src_y = pan_y + oy as f64 / zoom;
        if src_y < 0.0 || src_y >= img_h as f64 {
            continue;
        }
        let sy = src_y as u32;
        for ox in 0..win_w {
            let src_x = pan_x + ox as f64 / zoom;
            if src_x < 0.0 || src_x >= img_w as f64 {
                continue;
            }
            let sx = src_x as u32;
            view[oy * win_w + ox] = image[(sy * img_w + sx) as usize];
        }
    }
    view
}

fn composite_checkerboard(img: &Image) -> Vec<u32> {
    const TILE: u32 = 8;
    const LIGHT: f64 = 205.0;
    const DARK: f64 = 155.0;

    let mut buffer = Vec::with_capacity((img.width as usize) * (img.height as usize));
    for y in 0..img.height {
        for x in 0..img.width {
            let i = ((y * img.width + x) * 4) as usize;
            let (r, g, b, a) = (
                img.pixels[i] as f64,
                img.pixels[i + 1] as f64,
                img.pixels[i + 2] as f64,
                img.pixels[i + 3] as f64 / 255.0,
            );
            let checker = if ((x / TILE) + (y / TILE)) % 2 == 0 { LIGHT } else { DARK };
            let out_r = (r * a + checker * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            let out_g = (g * a + checker * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            let out_b = (b * a + checker * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
            buffer.push((out_r << 16) | (out_g << 8) | out_b);
        }
    }
    buffer
}

/// Lines shown by the on-screen help overlay (kept in sync with the
/// startup banner).
const HELP_LINES: &[&str] = &[
    "wheel    zoom (at cursor)",
    "drag     pan",
    "space    cycle zoom",
    "enter    center image",
    "0 or =   reset zoom/pan",
    "s        save pngview-save-*.png",
    "c        copy to clipboard",
    "?        toggle this help",
    "esc/q    quit",
];

/// Draw the help overlay in screen space (zoom and pan are ignored): a
/// translucent dark panel in the top-left corner with the key bindings in
/// the embedded 8x8 font at 2x scale. `view` is the frame just produced
/// by render_view (0x00RRGGBB, `win_w` x `win_h`).
fn draw_help(view: &mut [u32], win_w: usize, win_h: usize) {
    const SCALE: usize = 2;
    const LINE_H: usize = 18; // 2*8 glyph + 2px leading
    const PAD: usize = 14;
    const MARGIN: usize = 16;
    const COL_W: usize = 8 * SCALE;

    let text_w = HELP_LINES.iter().map(|l| l.len()).max().unwrap_or(0) * COL_W;
    let text_h = HELP_LINES.len() * LINE_H - (LINE_H - 8 * SCALE);
    let panel_w = (text_w + 2 * PAD).min(win_w.saturating_sub(MARGIN));
    let panel_h = (text_h + 2 * PAD).min(win_h.saturating_sub(MARGIN));
    if panel_w == 0 || panel_h == 0 {
        return;
    }
    let x0 = MARGIN;
    let y0 = MARGIN;

    // Translucent dark background: source-over blend with a = 217/255.
    const A: u32 = 217;
    const INV: u32 = 255 - A;
    const BR: u32 = 0x1e;
    const BG: u32 = 0x1e;
    const BB: u32 = 0x22;
    for y in y0..y0 + panel_h {
        for px in &mut view[y * win_w + x0..y * win_w + x0 + panel_w] {
            let (r, g, b) = ((*px >> 16) & 0xff, (*px >> 8) & 0xff, *px & 0xff);
            *px = (((BR * A + r * INV) / 255) << 16)
                | (((BG * A + g * INV) / 255) << 8)
                | ((BB * A + b * INV) / 255);
        }
    }

    // 1px border.
    const BORDER: u32 = 0x00505058;
    for x in x0..x0 + panel_w {
        view[y0 * win_w + x] = BORDER;
        view[(y0 + panel_h - 1) * win_w + x] = BORDER;
    }
    for y in y0..y0 + panel_h {
        view[y * win_w + x0] = BORDER;
        view[y * win_w + x0 + panel_w - 1] = BORDER;
    }

    // Text, clipped to the panel.
    const TEXT: u32 = 0x00f2f2f2;
    for (li, line) in HELP_LINES.iter().enumerate() {
        let ty = y0 + PAD + li * LINE_H;
        for (ci, ch) in line.chars().enumerate() {
            if !ch.is_ascii() {
                continue;
            }
            let tx = x0 + PAD + ci * COL_W;
            for (r, bits) in FONT_8X8[ch as usize * 8..ch as usize * 8 + 8].iter().enumerate() {
                if *bits == 0 {
                    continue;
                }
                let gy = ty + r * SCALE;
                if gy + SCALE > y0 + panel_h {
                    continue;
                }
                for c in 0..8u32 {
                    // font8x8_basic packs rows LSB-first: bit 0 is the
                    // leftmost pixel of the 8-wide glyph.
                    if bits & (1u8 << (c as u8)) == 0 {
                        continue;
                    }
                    let gx = tx + c as usize * SCALE;
                    if gx + SCALE > x0 + panel_w {
                        break; // further columns are to the right
                    }
                    for dy in 0..SCALE {
                        for dx in 0..SCALE {
                            view[(gy + dy) * win_w + gx + dx] = TEXT;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test for the mirrored-glyph bug: font8x8_basic rows are
    /// LSB-first, i.e. bit `c` of a row byte is column `c` of the glyph
    /// (not bit 7-`c`). Renders the overlay and checks the 'w' glyph
    /// (U+0077, first character of the first help line) column by column
    /// against an independent LSB-first decode. Under the old MSB-first
    /// read, rows like 0x63 lit the wrong columns and this test fails.
    #[test]
    fn help_overlay_glyphs_are_not_mirrored() {
        const WIN_W: usize = 400;
        const WIN_H: usize = 300;
        let mut view = vec![0u32; WIN_W * WIN_H];
        draw_help(&mut view, WIN_W, WIN_H);

        // Same text color draw_help paints with.
        const TEXT: u32 = 0x00f2f2f2;
        // 'w' = U+0077, first glyph of the first line: tx = ty =
        // MARGIN(16) + PAD(14) = 30, drawn at SCALE = 2.
        let (tx, ty, scale) = (30usize, 30usize, 2usize);
        for (r, &bits) in FONT_8X8[0x77 * 8..0x77 * 8 + 8].iter().enumerate() {
            for c in 0..8u32 {
                // Independent decode: bit c of the row byte = column c.
                let expected_on = bits >> c & 1 == 1;
                let px = &view[(ty + r * scale) * WIN_W + tx + c as usize * scale];
                assert_eq!(
                    *px == TEXT,
                    expected_on,
                    "'w' row {r} column {c} (row byte {bits:#04x})"
                );
            }
        }
    }
}
