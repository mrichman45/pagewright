//! Window drawn entirely by the CPU, for virtual machines and remote desktops where the
//! graphics driver is missing or too old for OpenGL 2.
use super::brain::{Brain, Step};
use egui::epaint::{ImageDelta, Primitive, Vertex, WHITE_UV};
use egui::{ClippedPrimitive, TextureId, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle};
use winit::window::{Window, WindowId};

/// Pixels are premultiplied RGBA.
struct Tex {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}
#[derive(Default)]
pub struct Painter {
    tex: HashMap<TextureId, Tex>,
}

#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

#[inline]
fn mul(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}
#[inline]
fn blend(dst: &mut u32, c: [u32; 4]) {
    if c[3] == 255 {
        *dst = c[0] << 16 | c[1] << 8 | c[2];
    } else if c != [0; 4] {
        let (d, k) = (*dst, 255 - c[3]);
        let f = |s: u32, v: u32| (s + mul(v, k)).min(255);
        *dst = f(c[0], d >> 16 & 255) << 16 | f(c[1], d >> 8 & 255) << 8 | f(c[2], d & 255);
    }
}

impl Tex {
    #[inline]
    fn at(&self, x: i32, y: i32) -> [u8; 4] {
        self.px[y.clamp(0, self.h as i32 - 1) as usize * self.w + x.clamp(0, self.w as i32 - 1) as usize]
    }
    /// Bilinear; `u` and `v` are in texels.
    #[inline]
    fn sample(&self, u: f32, v: f32) -> [u32; 4] {
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor(), v.floor());
        let (fx, fy) = (((u - x) * 256.) as u32, ((v - y) * 256.) as u32);
        let (x, y) = (x as i32, y as i32);
        let a = self.at(x, y);
        // Text and pages are normally drawn 1:1.
        if (fx < 3 || fx > 253) && (fy < 3 || fy > 253) {
            return self.at(x + (fx > 253) as i32, y + (fy > 253) as i32).map(|c| c as u32);
        }
        let (b, c, d) = (self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1));
        std::array::from_fn(|i| {
            let top = a[i] as u32 * (256 - fx) + b[i] as u32 * fx;
            let bot = c[i] as u32 * (256 - fx) + d[i] as u32 * fx;
            (top * (256 - fy) + bot * fy + 32768) >> 16
        })
    }
}

impl Painter {
    pub fn update(&mut self, id: TextureId, d: &ImageDelta) {
        let (w, h) = (d.image.width(), d.image.height());
        let px: Vec<[u8; 4]> = match &d.image {
            egui::ImageData::Color(c) => c.pixels.iter().map(|p| p.to_array()).collect(),
            egui::ImageData::Font(f) => f.srgba_pixels(None).map(|p| p.to_array()).collect(),
        };
        match (d.pos, self.tex.get_mut(&id)) {
            (Some([x, y]), Some(t)) => {
                for (r, row) in px.chunks_exact(w).enumerate() {
                    let at = (y + r) * t.w + x;
                    t.px[at..at + w].copy_from_slice(row);
                }
            }
            _ => {
                self.tex.insert(id, Tex { w, h, px });
            }
        }
    }
    pub fn free(&mut self, id: TextureId) {
        self.tex.remove(&id);
    }

    pub fn paint(&self, buf: &mut [u32], w: usize, h: usize, ppp: f32, prims: &[ClippedPrimitive]) {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8);
        let rows = h.div_ceil(n).max(1);
        std::thread::scope(|s| {
            for (k, band) in buf.chunks_mut(rows * w).enumerate() {
                s.spawn(move || self.band(band, w, (k * rows) as i32, ppp, prims));
            }
        });
    }
    fn band(&self, buf: &mut [u32], w: usize, top: i32, ppp: f32, prims: &[ClippedPrimitive]) {
        let bottom = top + (buf.len() / w) as i32;
        for p in prims {
            let Primitive::Mesh(m) = &p.primitive else { continue };
            let r = p.clip_rect;
            let c = Clip {
                x0: ((r.min.x * ppp).round() as i32).max(0),
                y0: ((r.min.y * ppp).round() as i32).max(top),
                x1: ((r.max.x * ppp).round() as i32).min(w as i32),
                y1: ((r.max.y * ppp).round() as i32).min(bottom),
            };
            let Some(tex) = self.tex.get(&m.texture_id) else { continue };
            if c.x0 >= c.x1 || c.y0 >= c.y1 {
                continue;
            }
            let mut t = m.indices.chunks_exact(3).peekable();
            while let Some(a) = t.next() {
                let v = [0, 1, 2].map(|i| m.vertices[a[i] as usize]);
                if let Some(b) = t.peek() {
                    if let Some((lo, hi)) = quad(&v, &[0, 1, 2].map(|i| m.vertices[b[i] as usize])) {
                        t.next();
                        rect(buf, w, top, c, ppp, tex, &lo, &hi);
                        continue;
                    }
                }
                triangle(buf, w, top, c, ppp, tex, &v);
            }
        }
    }
}

/// Two triangles that form an upright rectangle of one colour: text, pictures, plain boxes.
fn quad(a: &[Vertex; 3], b: &[Vertex; 3]) -> Option<(Vertex, Vertex)> {
    let col = a[0].color;
    let all = || a.iter().chain(b);
    if all().any(|v| v.color != col) {
        return None;
    }
    let lo = *all().min_by(|p, q| (p.pos.x + p.pos.y).total_cmp(&(q.pos.x + q.pos.y)))?;
    let hi = *all().max_by(|p, q| (p.pos.x + p.pos.y).total_cmp(&(q.pos.x + q.pos.y)))?;
    if hi.pos.x <= lo.pos.x || hi.pos.y <= lo.pos.y {
        return None;
    }
    let mut seen = [0; 4];
    for v in all() {
        let (r, d) = (v.pos.x == hi.pos.x, v.pos.y == hi.pos.y);
        let fits = (r || v.pos.x == lo.pos.x) && (d || v.pos.y == lo.pos.y) && v.uv.x == if r { hi.uv.x } else { lo.uv.x } && v.uv.y == if d { hi.uv.y } else { lo.uv.y };
        if !fits {
            return None;
        }
        seen[r as usize + 2 * d as usize] += 1;
    }
    // Opposite triangles share exactly one diagonal.
    (seen == [2, 1, 1, 2] || seen == [1, 2, 2, 1]).then_some((lo, hi))
}

#[allow(clippy::too_many_arguments)]
fn rect(buf: &mut [u32], w: usize, top: i32, c: Clip, ppp: f32, tex: &Tex, lo: &Vertex, hi: &Vertex) {
    let (ax, ay, bx, by) = (lo.pos.x * ppp, lo.pos.y * ppp, hi.pos.x * ppp, hi.pos.y * ppp);
    // A pixel is covered when its centre is.
    let (x0, x1) = (((ax - 0.5).ceil() as i32).max(c.x0), ((bx - 0.5).ceil() as i32).min(c.x1));
    let (y0, y1) = (((ay - 0.5).ceil() as i32).max(c.y0), ((by - 0.5).ceil() as i32).min(c.y1));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let col = lo.color.to_array().map(|v| v as u32);
    let flat = lo.uv == WHITE_UV && hi.uv == WHITE_UV;
    let (tw, th) = (tex.w as f32, tex.h as f32);
    let (du, dv) = ((hi.uv.x - lo.uv.x) * tw / (bx - ax), (hi.uv.y - lo.uv.y) * th / (by - ay));
    for y in y0..y1 {
        let row = (y - top) as usize * w;
        let line = &mut buf[row + x0 as usize..row + x1 as usize];
        if flat {
            line.iter_mut().for_each(|d| blend(d, col));
            continue;
        }
        let v = lo.uv.y * th + (y as f32 + 0.5 - ay) * dv;
        for (i, d) in line.iter_mut().enumerate() {
            let t = tex.sample(lo.uv.x * tw + ((x0 + i as i32) as f32 + 0.5 - ax) * du, v);
            if col == [255; 4] {
                blend(d, t);
            } else if t[3] != 0 || t[0] != 0 {
                blend(d, std::array::from_fn(|i| mul(t[i], col[i])));
            }
        }
    }
}

fn triangle(buf: &mut [u32], w: usize, top: i32, c: Clip, ppp: f32, tex: &Tex, v: &[Vertex; 3]) {
    let mut p = v.map(|v| (v.pos.x * ppp, v.pos.y * ppp));
    let mut v = *v;
    let mut area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if !area.is_finite() || area == 0. {
        return;
    }
    if area < 0. {
        p.swap(1, 2);
        v.swap(1, 2);
        area = -area;
    }
    let min = |f: fn(&(f32, f32)) -> f32| p.iter().map(f).fold(f32::MAX, f32::min);
    let max = |f: fn(&(f32, f32)) -> f32| p.iter().map(f).fold(f32::MIN, f32::max);
    let (y0, y1) = (((min(|q| q.1) - 0.5).ceil() as i32).max(c.y0), ((max(|q| q.1) + 0.5).ceil() as i32).min(c.y1));
    let (bx0, bx1) = (((min(|q| q.0) - 0.5).ceil() as i32).max(c.x0), ((max(|q| q.0) + 0.5).ceil() as i32).min(c.x1));
    let edges = [(1, 2), (2, 0), (0, 1)].map(|(a, b): (usize, usize)| {
        let (dx, dy) = (p[b].0 - p[a].0, p[b].1 - p[a].1);
        // Shared edges belong to one triangle only, so seams are not drawn twice.
        (p[a], dx, dy, dy < 0. || (dy == 0. && dx > 0.))
    });
    let col = v.map(|v| v.color.to_array().map(|c| c as f32));
    let flat = v.iter().all(|v| v.uv == WHITE_UV);
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        // Narrow the row to where all three edges agree, then test exactly.
        let (mut lo, mut hi) = (bx0 as f32, bx1 as f32);
        for (a, dx, dy, _) in edges {
            if dy != 0. {
                let x = a.0 + (py - a.1) * dx / dy;
                if dy > 0. { hi = hi.min(x + 1.) } else { lo = lo.max(x - 2.) }
            }
        }
        let row = (y - top) as usize * w;
        for x in (lo as i32).max(bx0)..(hi.ceil() as i32).min(bx1) {
            let px = x as f32 + 0.5;
            let mut e = [0f32; 3];
            let mut inside = true;
            for (k, (a, dx, dy, own)) in edges.iter().enumerate() {
                e[k] = dx * (py - a.1) - dy * (px - a.0);
                inside &= e[k] > 0. || (e[k] == 0. && *own);
            }
            if !inside {
                continue;
            }
            let b = e.map(|e| e / area);
            let mut o: [u32; 4] = std::array::from_fn(|i| (col[0][i] * b[0] + col[1][i] * b[1] + col[2][i] * b[2] + 0.5) as u32);
            if !flat {
                let (u, t) = (v[0].uv.x * b[0] + v[1].uv.x * b[1] + v[2].uv.x * b[2], v[0].uv.y * b[0] + v[1].uv.y * b[1] + v[2].uv.y * b[2]);
                let s = tex.sample(u * tex.w as f32, t * tex.h as f32);
                o = std::array::from_fn(|i| mul(o[i], s[i]));
            }
            blend(&mut buf[row + x as usize], o.map(|c| c.min(255)));
        }
    }
}

/// At most about 40 frames a second, which keeps remote displays from falling behind.
const FRAME: Duration = Duration::from_millis(25);

/// "Please repaint at this time", sent from any thread.
struct Wake(Instant);

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<OwnedDisplayHandle, Rc<Window>>,
    state: egui_winit::State,
    info: ViewportInfo,
}
struct Runner {
    ctx: egui::Context,
    files: Vec<PathBuf>,
    brain: Option<Brain>,
    /// The progress bar is drawn on its own, over the last picture
    over: egui::Context,
    over_paint: Painter,
    last: (Vec<ClippedPrimitive>, f32),
    dark: bool,
    asked: bool,
    win: Option<Win>,
    painter: Painter,
    next: Option<Instant>,
    drawn: Option<Instant>,
    proxy: EventLoopProxy<Wake>,
    error: Option<String>,
}

pub fn run(files: Vec<PathBuf>) -> Result<(), String> {
    let el = EventLoop::<Wake>::with_user_event().build().map_err(|e| e.to_string())?;
    let mut r = Runner { ctx: egui::Context::default(), files, brain: None, over: egui::Context::default(), over_paint: Painter::default(), last: (vec![], 1.), dark: false, asked: false, win: None, painter: Painter::default(), next: None, drawn: None, proxy: el.create_proxy(), error: None };
    el.run_app(&mut r).map_err(|e| e.to_string())?;
    if let Some(b) = &mut r.brain { b.finish(); }
    r.error.map_or(Ok(()), Err)
}

impl Runner {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let b = super::viewport()?;
        let window = Rc::new(egui_winit::create_window(&self.ctx, el, &b).map_err(|e| e.to_string())?);
        let sc = softbuffer::Context::new(el.owned_display_handle()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&sc, window.clone()).map_err(|e| e.to_string())?;
        let state = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), window.theme(), Some(16384));
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        let proxy = std::sync::Mutex::new(self.proxy.clone());
        self.ctx.set_request_repaint_callback(move |r| {
            let at = Instant::now() + r.delay.min(Duration::from_secs(3600));
            let _ = proxy.lock().unwrap().send_event(Wake(at));
        });
        self.ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap());
        // Fading and sliding would only cost frames here.
        self.dark = window.theme() == Some(winit::window::Theme::Dark);
        super::theme::fonts(&self.over);
        super::theme::apply(&self.over, self.dark);
        self.over.all_styles_mut(|s| s.animation_time = 0.0);
        self.brain = Some(Brain::new(self.ctx.clone(), std::mem::take(&mut self.files), super::drops::Drops::new(&self.ctx, &*window), self.dark, true));
        self.win = Some(Win { window, surface, state, info });
        Ok(())
    }
    fn draw(&mut self, el: &ActiveEventLoop) {
        let (Some(w), Some(brain)) = (&mut self.win, &mut self.brain) else { return };
        self.drawn = Some(Instant::now());
        self.next = None;
        egui_winit::update_viewport_info(&mut w.info, &self.ctx, &w.window, false);
        let mut input = w.state.take_egui_input(&w.window);
        input.viewports = std::iter::once((ViewportId::ROOT, w.info.clone())).collect();
        let closing = w.info.close_requested();
        w.info.events.clear();
        self.asked |= closing;
        let (screen, time, views) = (input.screen_rect, input.time, input.viewports.clone());
        let mut free = vec![];
        let mut commands = vec![];
        let mut top = None;
        let mut leave = false;
        match brain.step(input) {
            Step::Ready(p) => {
                w.state.handle_platform_output(&w.window, p.platform);
                for (id, d) in &p.textures.set { self.painter.update(*id, d); }
                free = p.textures.free;
                self.last = (p.prims, p.ppp);
                if let Some(t) = Instant::now().checked_add(p.again).filter(|_| p.again < Duration::from_secs(3600)) { self.next = Some(self.next.map_or(t, |n| n.min(t))); }
                if p.dark != self.dark { self.dark = p.dark; super::theme::apply(&self.over, p.dark); }
                commands = p.commands;
                if brain.more() { self.next = Some(Instant::now()); } else { leave = std::mem::take(&mut self.asked) && !commands.contains(&ViewportCommand::CancelClose); }
            }
            Step::Busy => {
                let out = self.over.run(egui::RawInput { screen_rect: screen, time, viewports: views, ..Default::default() }, |c| brain.bar(c));
                for (id, d) in &out.textures_delta.set { self.over_paint.update(*id, d); }
                for id in &out.textures_delta.free { self.over_paint.free(*id); }
                top = Some((self.over.tessellate(out.shapes, out.pixels_per_point), out.pixels_per_point));
                self.next = Some(Instant::now() + Duration::from_millis(40));
            }
            Step::Gone => leave = true,
        }
        let size = w.window.inner_size();
        if let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            let shown = w.surface.resize(nw, nh).map_err(|e| e.to_string()).and_then(|_| {
                let mut b = w.surface.buffer_mut().map_err(|e| e.to_string())?;
                b.fill(0);
                self.painter.paint(&mut b, size.width as usize, size.height as usize, self.last.1, &self.last.0);
                if let Some((p, ppp)) = &top { self.over_paint.paint(&mut b, size.width as usize, size.height as usize, *ppp, p); }
                w.window.pre_present_notify();
                b.present().map_err(|e| e.to_string())
            });
            if let Err(e) = shown {
                self.error = Some(e);
                return el.exit();
            }
        }
        for id in &free {
            self.painter.free(*id);
        }
        egui_winit::process_viewport_commands(&self.ctx, &mut w.info, commands, &w.window, &mut Default::default());
        if leave {
            return el.exit();
        }
        if w.info.close_requested() {
            w.window.request_redraw();
        }
        w.window.set_visible(true);
    }
}

impl ApplicationHandler<Wake> for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            if let Err(e) = self.open(el) {
                self.error = Some(e);
                el.exit();
            }
        }
        if let Some(w) = &self.win {
            w.window.request_redraw();
        }
    }
    fn user_event(&mut self, _: &ActiveEventLoop, e: Wake) {
        self.next = Some(self.next.map_or(e.0, |n| n.min(e.0)));
    }
    fn new_events(&mut self, _: &ActiveEventLoop, _: StartCause) {}
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let due = self.next.map(|t| self.drawn.map_or(t, |d| t.max(d + FRAME)));
        match (due, &self.win) {
            (Some(t), Some(w)) if t <= Instant::now() => {
                self.next = None;
                w.window.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            (Some(t), _) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            _ => el.set_control_flow(ControlFlow::Wait),
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        if matches!(e, WindowEvent::RedrawRequested) {
            return self.draw(el);
        }
        let Some(w) = &mut self.win else { return };
        if matches!(e, WindowEvent::CloseRequested) {
            w.info.events.push(ViewportEvent::Close);
            w.window.request_redraw();
        }
        if w.state.on_window_event(&w.window, &e).repaint {
            self.next = Some(Instant::now());
        }
        if matches!(e, WindowEvent::Resized(_)) {
            w.window.request_redraw();
        }
    }
}
