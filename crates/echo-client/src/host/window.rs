//! Das Fenster (wie `UiHost.cs`, gebaut wie in echo-pbx): winit fuer
//! Fenster und Eingabe, vello auf wgpu fuer das Bild. Gezeichnet wird nur
//! bei Eingabe, einem Ereignis der Session, einem laufenden Uebergang oder
//! zum Weckzeitpunkt der Oberflaeche; sonst schlaeft die Schleife.
//!
//! Braucht eine GPU und ein Fenster; Tests decken die Uebersetzung der
//! Eingabe ab (`input`), das Bild pruefen die Aufnahmen aus `--shot`.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;

use echo_ui::gfx::gpu::{self, vello};
use echo_ui::tokens::Theme;
use kurbo::{Affine, Size};
use vello::util::{RenderContext, RenderSurface};
use vello::wgpu;
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use super::input::{Clipboard, WinitInput, cursor_icon, paste_if_requested};
use crate::app::ClientApp;

const TITLE: &str = "echo";
const DEFAULT_SIZE: Size = Size::new(1280.0, 800.0);
/// Seitenleiste und ein schmaler Chat; schmaler stapelt der C#-Client,
/// das kommt mit echo-252.
const MIN_SIZE: Size = Size::new(720.0, 480.0);

#[derive(Debug, thiserror::Error)]
pub enum WindowError {
    #[error("Ereignisschleife: {0}")]
    EventLoop(#[from] winit::error::EventLoopError),
    #[error("Fenster: {0}")]
    Os(#[from] winit::error::OsError),
    #[error("GPU: {0}")]
    Gpu(#[from] vello::Error),
}

/// Weckt die Schleife aus einem anderen Thread (Netz, Audio).
pub type Waker = Box<dyn Fn() + Send + Sync>;

/// Neuer Stand von aussen.
#[derive(Debug, Clone, Copy)]
struct Wake;

/// Oeffnet das Hauptfenster und kehrt zurueck, wenn es geschlossen wird.
/// `register` bekommt den Wecker, bevor die Schleife laeuft.
pub fn run(app: &mut ClientApp, register: impl FnOnce(Waker)) -> Result<(), WindowError> {
    let event_loop = EventLoop::<Wake>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    register(Box::new(move || {
        // Ist die Schleife schon zu, gibt es nichts mehr zu wecken.
        let _ = proxy.send_event(Wake);
    }));
    app.ui.text.fonts_mut().load_system_fallbacks();
    let mut host = Host {
        app,
        gpu: None,
        scene: Scene::new(),
        start: Instant::now(),
        input: WinitInput::default(),
        clipboard: SystemClipboard::default(),
        wake: None,
        error: None,
    };
    event_loop.run_app(&mut host)?;
    host.error.map_or(Ok(()), Err)
}

/// Die Ablage des Systems, erst beim ersten Gebrauch geoeffnet. Ist sie
/// belegt oder fehlt sie, gilt sie als leer.
#[derive(Default)]
struct SystemClipboard(Option<arboard::Clipboard>);

impl SystemClipboard {
    fn board(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.0.is_none() {
            self.0 = arboard::Clipboard::new().ok();
        }
        self.0.as_mut()
    }
}

impl Clipboard for SystemClipboard {
    fn get(&mut self) -> String {
        self.board()
            .and_then(|b| b.get_text().ok())
            .unwrap_or_default()
    }

    fn set(&mut self, text: &str) {
        if let Some(b) = self.board() {
            // Scheitert das Kopieren, bleibt die alte Ablage; nichts geht verloren.
            let _ = b.set_text(text);
        }
    }
}

struct Gpu {
    window: Arc<Window>,
    ctx: RenderContext,
    surface: RenderSurface<'static>,
    renderer: Renderer,
}

struct Host<'a> {
    app: &'a mut ClientApp,
    gpu: Option<Gpu>,
    scene: Scene,
    start: Instant,
    input: WinitInput,
    clipboard: SystemClipboard,
    wake: Option<Instant>,
    error: Option<WindowError>,
}

impl Host<'_> {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<Gpu, WindowError> {
        let attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(LogicalSize::new(DEFAULT_SIZE.width, DEFAULT_SIZE.height))
            .with_min_inner_size(LogicalSize::new(MIN_SIZE.width, MIN_SIZE.height));
        let window = Arc::new(el.create_window(attrs)?);
        self.follow_theme(window.theme());
        self.input.set_scale(window.scale_factor());
        let PhysicalSize { width, height } = window.inner_size();
        let mut ctx = RenderContext::new();
        let surface = pollster::block_on(ctx.create_surface(
            window.clone(),
            width.max(1),
            height.max(1),
            wgpu::PresentMode::AutoVsync,
        ))?;
        let renderer = Renderer::new(
            &ctx.devices[surface.dev_id].device,
            RendererOptions {
                use_cpu: false,
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: NonZeroUsize::new(1),
                pipeline_cache: None,
            },
        )?;
        Ok(Gpu {
            window,
            ctx,
            surface,
            renderer,
        })
    }

    /// Hell oder dunkel nach Einstellung, sonst wie das System.
    fn follow_theme(&mut self, system: Option<winit::window::Theme>) {
        let system_dark = system == Some(winit::window::Theme::Dark);
        let dark = self.app.settings().appearance.is_dark(system_dark);
        self.app.ui.theme = Theme::pick(dark);
    }

    fn redraw(&mut self) -> Result<(), WindowError> {
        let Some(g) = &mut self.gpu else {
            return Ok(());
        };
        let PhysicalSize { width, height } = g.window.inner_size();
        if width == 0 || height == 0 {
            return Ok(());
        }
        if (g.surface.config.width, g.surface.config.height) != (width, height) {
            g.ctx.resize_surface(&mut g.surface, width, height);
        }
        let scale = g.window.scale_factor();
        let size = Size::new(f64::from(width) / scale, f64::from(height) / scale);
        paste_if_requested(&mut self.app.ui.input, &mut self.clipboard);
        let out = self.app.frame(size, self.start.elapsed());
        g.window.set_cursor(cursor_icon(out.cursor));
        if let Some(text) = &out.copied {
            self.clipboard.set(text);
        }
        self.scene.reset();
        gpu::encode(&self.app.ui.draw, &mut self.scene, Affine::scale(scale));
        let dev = &g.ctx.devices[g.surface.dev_id];
        g.renderer.render_to_texture(
            &dev.device,
            &dev.queue,
            &self.scene,
            &g.surface.target_view,
            &RenderParams {
                base_color: self.app.ui.theme.neutral_bg2,
                width,
                height,
                antialiasing_method: AaConfig::Area,
            },
        )?;
        let frame = match g.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            // Nach Groessenwechsel oder Sperrbildschirm: neu einrichten und
            // im naechsten Frame noch einmal.
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                g.ctx.configure_surface(&g.surface);
                g.window.request_redraw();
                return Ok(());
            }
            // Verdeckt oder zu langsam: diesen Frame auslassen.
            _ => return Ok(()),
        };
        let target = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = dev
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        g.surface
            .blitter
            .copy(&dev.device, &mut encoder, &g.surface.target_view, &target);
        dev.queue.submit([encoder.finish()]);
        g.window.pre_present_notify();
        frame.present();

        self.wake = None;
        if out.animating {
            g.window.request_redraw();
        } else if let Some(d) = out.wake_in {
            self.wake = Some(Instant::now() + d);
        }
        Ok(())
    }

    fn request_redraw(&self) {
        if let Some(g) = &self.gpu {
            g.window.request_redraw();
        }
    }
}

impl ApplicationHandler<Wake> for Host<'_> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        match self.open(el) {
            Ok(g) => {
                g.window.request_redraw();
                self.gpu = Some(g);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _wake: Wake) {
        self.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw() {
                    self.error = Some(e);
                    el.exit();
                }
                return;
            }
            WindowEvent::ThemeChanged(theme) => self.follow_theme(Some(*theme)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.input.set_scale(*scale_factor);
            }
            _ => {}
        }
        self.input.handle(&mut self.app.ui.input, &event);
        self.request_redraw();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        match self.wake {
            Some(at) if at <= Instant::now() => {
                self.wake = None;
                self.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => el.set_control_flow(ControlFlow::WaitUntil(at)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}
