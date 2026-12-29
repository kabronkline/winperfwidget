//! Runs one window: passes what the user does to egui, and draws when there is something new.

use super::painter::Painter;
use egui::epaint::{ClippedShape, ImageDelta};
use egui::{TextureId, TextureOptions, TexturesDelta, ViewportBuilder, ViewportId, ViewportInfo};
use std::time::Instant;
use windows::core::Result;
use windows::Win32::Foundation::{E_FAIL, HWND};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

pub trait Page {
    fn update(&mut self, ctx: &egui::Context);
}

/// Someone wants a new picture at this time.
struct Repaint(Instant);

type Create<'a> = Box<dyn FnOnce(&egui::Context) -> Box<dyn Page> + 'a>;

struct Host<'a> {
    ctx: egui::Context,
    builder: ViewportBuilder,
    create: Option<Create<'a>>,
    open: Option<Open>,
}

struct Open {
    window: Window,
    input: egui_winit::State,
    painter: Painter,
    info: ViewportInfo,
    page: Box<dyn Page>,
    next: Option<Instant>,
    visible: bool,
    /// Set from a failure until something could be drawn again.
    failed: bool,
}

/// Shows the window until it is closed.
pub fn run<'a>(builder: ViewportBuilder, create: impl FnOnce(&egui::Context) -> Box<dyn Page> + 'a) {
    let Ok(events) = EventLoop::<Repaint>::with_user_event().build() else {
        return;
    };
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    // Lets egui lay out a page again at once when sizes were not known the first time.
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN.saturating_add(1));
    let proxy = events.create_proxy();
    ctx.set_request_repaint_callback(move |wish| {
        if let Some(at) = Instant::now().checked_add(wish.delay) {
            let _ = proxy.send_event(Repaint(at));
        }
    });
    let mut host = Host { ctx, builder, create: Some(Box::new(create)), open: None };
    let _ = events.run_app(&mut host);
}

impl Host<'_> {
    fn open(&mut self, events: &ActiveEventLoop) -> Option<Open> {
        let create = self.create.take()?;
        // Hidden until there is a picture, or it would flash up empty.
        let builder = self.builder.clone().with_visible(false);
        let transparent = builder.transparent == Some(true);
        let attributes = egui_winit::create_winit_window_attributes(&self.ctx, events, builder.clone())
            .with_no_redirection_bitmap(transparent)
            .with_transparent(false);
        let window = events.create_window(attributes).ok()?;
        egui_winit::apply_viewport_builder_to_window(&self.ctx, &window, &builder);
        if let Some(icon) = &builder.icon {
            window.set_taskbar_icon(winit::window::Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height).ok());
        }
        let painter = new_painter(&window, transparent).ok()?;
        let scale = Some(window.scale_factor() as f32);
        let input = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &window, scale, window.theme(), Some(8192));
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        let page = create(&self.ctx);
        Some(Open { window, input, painter, info, page, next: None, visible: false, failed: false })
    }

    fn draw(&mut self, events: &ActiveEventLoop) {
        if let Some(open) = &mut self.open {
            let mut drawn = open.draw(&self.ctx);
            let failed = drawn.is_err();
            if failed && !open.failed {
                drawn = open.start_again(&self.ctx, self.builder.transparent == Some(true));
            }
            open.failed = failed;
            if drawn.is_err() || open.info.close_requested() {
                events.exit();
            }
        }
    }
}

impl Open {
    fn draw(&mut self, ctx: &egui::Context) -> Result<()> {
        self.next = None;
        egui_winit::update_viewport_info(&mut self.info, ctx, &self.window, false);
        let mut input = self.input.take_egui_input(&self.window);
        input.viewports = std::iter::once((ViewportId::ROOT, self.info.clone())).collect();
        let output = ctx.run(input, |ctx| self.page.update(ctx));
        self.info.events.clear();
        self.input.handle_platform_output(&self.window, output.platform_output);

        let drawn = self.show(ctx, output.shapes, &output.textures_delta, output.pixels_per_point);
        if !self.visible {
            self.visible = true;
            self.window.set_visible(true);
        }
        // Windows brings only a visible window to the front, so this comes last.
        for (_, viewport) in output.viewport_output {
            egui_winit::process_viewport_commands(ctx, &mut self.info, viewport.commands, &self.window, &mut Default::default());
        }
        drawn
    }

    fn show(&mut self, ctx: &egui::Context, shapes: Vec<ClippedShape>, textures: &TexturesDelta, pixels_per_point: f32) -> Result<()> {
        self.painter.update_textures(textures)?;
        let size = self.window.inner_size();
        // A minimized window has no size.
        if size.width > 0 && size.height > 0 {
            let primitives = ctx.tessellate(shapes, pixels_per_point);
            self.painter.paint(&primitives, size.into(), pixels_per_point)?;
            self.painter.present(textures)?;
        } else {
            self.painter.free_textures(textures);
        }
        Ok(())
    }

    /// The graphics driver was updated or has crashed, which takes everything away that was made with it.
    fn start_again(&mut self, ctx: &egui::Context, transparent: bool) -> Result<()> {
        self.painter.close();
        self.painter = new_painter(&self.window, transparent)?;
        // The letters are the only texture of the app.
        let letters = ImageDelta::full(ctx.fonts(|f| f.image()), TextureOptions::LINEAR);
        self.painter.update_textures(&TexturesDelta { set: vec![(TextureId::default(), letters)], free: Vec::new() })?;
        self.window.request_redraw();
        Ok(())
    }
}

fn new_painter(window: &Window, transparent: bool) -> Result<Painter> {
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => Painter::new(HWND(handle.hwnd.get() as *mut _), window.inner_size().into(), transparent),
        _ => Err(E_FAIL.into()),
    }
}

impl ApplicationHandler<Repaint> for Host<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        self.open = self.open(events);
        if self.open.is_none() {
            events.exit();
            return;
        }
        self.draw(events);
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            self.repaint_if_due(events);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, Repaint(at): Repaint) {
        if let Some(open) = &mut self.open {
            open.next = Some(open.next.map_or(at, |next| next.min(at)));
        }
        self.repaint_if_due(events);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(open) = &mut self.open else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => return self.draw(events),
            WindowEvent::CloseRequested => return events.exit(),
            _ => {}
        }
        let wants_repaint = open.input.on_window_event(&open.window, &event).repaint;
        if matches!(event, WindowEvent::Resized(_)) {
            // At once, or the edge that is dragged would show an old picture.
            self.draw(events);
        } else if wants_repaint {
            open.window.request_redraw();
        }
    }
}

impl Host<'_> {
    fn repaint_if_due(&mut self, events: &ActiveEventLoop) {
        let Some(open) = &mut self.open else {
            return;
        };
        match open.next {
            Some(at) if at <= Instant::now() => {
                open.next = None;
                events.set_control_flow(ControlFlow::Wait);
                // Windows does not ask a minimized window to draw, but it has to keep up with the data.
                if open.window.is_minimized() == Some(true) {
                    self.draw(events);
                } else {
                    open.window.request_redraw();
                }
            }
            Some(at) => events.set_control_flow(ControlFlow::WaitUntil(at)),
            None => events.set_control_flow(ControlFlow::Wait),
        }
    }
}
