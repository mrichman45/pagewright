mod doc;
mod home;
pub mod theme;

use crate::engine::*;
use crate::geom::*;
use crate::{cli, print, sign, tools};
use anyhow::Result;
use doc::{Act, Armed, DocView, Fit, Mode, Pens, Sel, Side};
use egui::{vec2, Color32, Key, KeyboardShortcut, Modifiers, RichText, Ui};
use egui_phosphor::regular as ic;
use home::{short, ToolPage};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub recent: Vec<PathBuf>,
    pub dark: Option<bool>,
}
fn cfg_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("pagewright")
}
impl Config {
    fn load() -> Config {
        std::fs::read(cfg_dir().join("settings.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(cfg_dir());
        let _ = std::fs::write(cfg_dir().join("settings.json"), serde_json::to_vec_pretty(self).unwrap_or_default());
    }
}

#[derive(Clone, PartialEq)]
pub enum Pick {
    Open,
    ToolFiles,
    ToolDir,
    Image,
    SignImage,
    InsertPdf,
    SaveAs(u64),
    Extract(u64),
}
#[derive(Clone, Copy, PartialEq)]
enum SignTab {
    Draw,
    Type,
    Photo,
}
enum Modal {
    Password { path: PathBuf, buf: String, wrong: bool },
    Close(u64),
    Quit,
    Redact { id: u64, save_as: bool },
    Note { page: usize, index: Option<usize>, at: Pt, text: String },
    Sign { tab: SignTab, strokes: Vec<Vec<(f32, f32)>>, name: String, photo: Option<Armed>, blue: bool },
    #[cfg_attr(windows, allow(dead_code))]
    Print { list: Vec<String>, which: usize, copies: u32, pages: String },
    About,
}
struct Toast {
    text: String,
    bad: bool,
    until: f64,
}

pub struct App {
    ctx: egui::Context,
    cfg: Config,
    dark: bool,
    docs: Vec<DocView>,
    active: Option<u64>,
    last_doc: usize,
    next_id: u64,
    tool: Option<ToolPage>,
    mode: Mode,
    pens: Pens,
    modal: Option<Modal>,
    toasts: Vec<Toast>,
    tx: mpsc::Sender<(Pick, Vec<PathBuf>)>,
    rx: mpsc::Receiver<(Pick, Vec<PathBuf>)>,
    after_open: Option<(Mode, bool)>,
    after_save: Option<u64>,
    quitting: bool,
}

fn to_tex(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let small = if img.width().max(img.height()) > 1500 { let z = 1500. / img.width().max(img.height()) as f32; image::imageops::thumbnail(img, ((img.width() as f32 * z) as u32).max(1), ((img.height() as f32 * z) as u32).max(1)) } else { img.clone() };
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw()), egui::TextureOptions::LINEAR)
}

#[cfg(windows)]
const RENDERER: &str = "PAGEWRIGHT_RENDERER";
#[cfg(windows)]
const DX_ERROR: &str = "PAGEWRIGHT_DX_ERROR";

pub fn run(files: Vec<PathBuf>) -> Result<(), String> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).map_err(|e| e.to_string())?;
    #[allow(unused_mut)]
    let mut opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Pagewright").with_app_id("pagewright").with_inner_size([1240., 840.]).with_min_inner_size([760., 520.]).with_icon(icon).with_drag_and_drop(true),
        ..Default::default()
    };
    #[cfg(windows)]
    let (gl, args) = (std::env::var(RENDERER).is_ok_and(|r| r == "opengl"), files.clone());
    #[cfg(windows)]
    {
        opts.renderer = if gl { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu };
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(s) = &mut opts.wgpu_options.wgpu_setup {
            s.instance_descriptor.backends = wgpu::Backends::DX12;
            // Skips a startup self-test for GPU features this app never uses.
            s.instance_descriptor.flags = wgpu::InstanceFlags::empty();
            s.power_preference = wgpu::PowerPreference::LowPower;
        }
    }
    let r = eframe::run_native("pagewright", opts, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, files)))));
    // No usable DirectX 12: start over with OpenGL, in a fresh process.
    #[cfg(windows)]
    if let (Err(e), false) = (&r, gl) {
        eprintln!("DirectX 12 is not usable ({e}); trying OpenGL");
        return match std::env::current_exe().and_then(|x| std::process::Command::new(x).args(args).env(RENDERER, "opengl").env(DX_ERROR, e.to_string().replace('\0', "")).spawn()) {
            Ok(_) => Ok(()),
            Err(_) => Err(format!("Could not open a window: {e}")),
        };
    }
    #[cfg(windows)]
    if let (Err(e), Ok(dx)) = (&r, std::env::var(DX_ERROR)) {
        return Err(format!("Could not open a window.\n\nDirectX 12: {dx}\n\nOpenGL: {e}"));
    }
    r.map_err(|e| format!("Could not open a window: {e}"))
}

impl App {
    fn new(ctx: &egui::Context, files: Vec<PathBuf>) -> App {
        theme::fonts(ctx);
        // Ctrl +/- zooms the page, not the whole interface.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let cfg = Config::load();
        let dark = cfg.dark.unwrap_or_else(|| ctx.system_theme() == Some(egui::Theme::Dark));
        theme::apply(ctx, dark);
        let (tx, rx) = mpsc::channel();
        let signature = image::open(cfg_dir().join("signature.png")).ok().map(|i| { let img = i.to_rgba8(); Armed { tex: to_tex(ctx, "sig", &img), img, jpeg: None } });
        let mut a = App {
            ctx: ctx.clone(), cfg, dark, docs: vec![], active: None, last_doc: 0, next_id: 1, tool: None, mode: Mode::Select,
            pens: Pens { ink: [0xC6, 0x28, 0x28], light: [0xFF, 0xE0, 0x4D], width: 2., fill: false, text: Style::default(), stamp: "APPROVED".into(), image: None, signature },
            modal: None, toasts: vec![], tx, rx, after_open: None, after_save: None, quitting: false,
        };
        if let Err(e) = crate::ffi::init() {
            a.fail(e);
        }
        files.into_iter().for_each(|f| a.open_path(f, None));
        a
    }
    fn say(&mut self, t: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 6.;
        self.toasts.push(Toast { text: t.into(), bad: false, until });
    }
    pub fn fail(&mut self, t: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 12.;
        self.toasts.push(Toast { text: t.into(), bad: true, until });
    }
    fn check<T>(&mut self, r: Result<T>) -> Option<T> {
        r.map_err(|e| self.fail(cli::explain(&e))).ok()
    }
    fn doc(&mut self) -> Option<&mut DocView> {
        let a = self.active?;
        self.docs.iter_mut().find(|d| d.id == a)
    }
    fn by_id(&mut self, id: u64) -> Option<&mut DocView> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// File dialogs run on their own thread so the window keeps responding.
    pub fn pick(&mut self, what: Pick) {
        let mut d = rfd::FileDialog::new();
        let cur = match &what { Pick::SaveAs(i) | Pick::Extract(i) => self.by_id(*i).map(|d| (d.path.clone(), d.title.clone())), _ => None };
        if let Some(dir) = cur.as_ref().and_then(|c| c.0.as_ref()).or(self.cfg.recent.first()).and_then(|p| p.parent()).filter(|p| p.is_dir()) {
            d = d.set_directory(dir);
        }
        d = match &what {
            Pick::Open | Pick::InsertPdf => d.add_filter("PDF", &["pdf", "PDF"]),
            Pick::ToolFiles => d.add_filter("Files", self.tool.as_ref().map(|t| t.exts()).unwrap_or(&["pdf"])),
            Pick::Image | Pick::SignImage => d.add_filter("Pictures", tools::IMG_EXT),
            Pick::ToolDir => d,
            Pick::SaveAs(_) | Pick::Extract(_) => {
                let t = cur.map(|c| c.1).unwrap_or_default();
                let t = if matches!(what, Pick::Extract(_)) { format!("{} pages.pdf", t.trim_end_matches(".pdf")) } else { t };
                d.add_filter("PDF", &["pdf"]).set_file_name(t)
            }
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = match what {
                Pick::Open | Pick::ToolFiles => d.pick_files(),
                Pick::ToolDir => d.pick_folder().map(|p| vec![p]),
                Pick::SaveAs(_) | Pick::Extract(_) => d.save_file().map(|p| vec![if p.extension().is_none() { p.with_extension("pdf") } else { p }]),
                _ => d.pick_file().map(|p| vec![p]),
            };
            let _ = tx.send((what, r.unwrap_or_default()));
            ctx.request_repaint();
        });
    }
    fn picked(&mut self, what: Pick, files: Vec<PathBuf>) {
        if files.is_empty() {
            match what {
                Pick::Open => self.after_open = None,
                Pick::SaveAs(_) => (self.after_save, self.quitting) = (None, false),
                _ => {}
            }
            return;
        }
        match what {
            Pick::Open => files.into_iter().for_each(|f| self.open_path(f, None)),
            Pick::ToolFiles => {
                if let Some(t) = &mut self.tool { t.add(files); }
            }
            Pick::ToolDir => {
                if let Some(t) = &mut self.tool { t.out = files.into_iter().next(); }
            }
            Pick::Image => {
                if let Some((img, jpeg)) = self.check(tools::load_image(&files[0])) {
                    self.pens.image = Some(Armed { tex: to_tex(&self.ctx, "img", &img), img, jpeg });
                    self.mode = Mode::Image;
                    self.say("Click the page where the picture should go.");
                }
            }
            Pick::SignImage => {
                if let Some((img, _)) = self.check(tools::load_image(&files[0])) {
                    let img = sign::from_photo(&img);
                    if let Some(Modal::Sign { photo, .. }) = &mut self.modal {
                        *photo = Some(Armed { tex: to_tex(&self.ctx, "sigphoto", &img), img, jpeg: None });
                    }
                }
            }
            Pick::InsertPdf => {
                let r = Pdf::open_rw(&files[0], None);
                if let Some(src) = self.check(r) {
                    let had_form = src.settle_form().unwrap_or(false);
                    let n = src.page_count();
                    if let Some(d) = self.doc() {
                        let at = d.target_pages().last().map(|p| p + 1).unwrap_or(0);
                        let r = d.pages_op(|p| p.import(&src, &(0..n).collect::<Vec<_>>(), at));
                        if r.is_ok() { d.picked = (at..at + n).collect(); }
                        if self.check(r).is_some() && had_form { self.say("That file was a form. Its answers were kept, but the fields can’t be filled here."); }
                    }
                }
            }
            Pick::SaveAs(id) => {
                let r = self.by_id(id).map(|d| d.bytes().and_then(|b| tools::write_atomic(&files[0], &b)));
                if let Some(r) = r {
                    if self.check(r).is_some() { self.saved(id, files[0].clone()); } else { (self.after_save, self.quitting) = (None, false); }
                }
            }
            Pick::Extract(id) => {
                let r = self.by_id(id).map(|d| {
                    d.settle();
                    if d.read_only { anyhow::bail!(ERR_RESTRICTED); }
                    let copy = Pdf::load(Arc::new(d.pdf.save()?), None)?;
                    copy.settle_form()?;
                    tools::write_atomic(&files[0], &copy.extract(&d.target_pages())?)
                });
                if let Some(Some(())) = r.map(|r| self.check(r)) { self.say(format!("Saved {}", files[0].display())); }
            }
        }
    }
    pub fn open_path(&mut self, path: PathBuf, password: Option<String>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(d) = self.docs.iter().find(|d| d.path.as_ref() == Some(&path)) {
            self.active = Some(d.id);
        } else {
            let r = std::fs::read(&path).map_err(|e| anyhow::anyhow!("Could not read {}: {e}", path.display())).and_then(|b| DocView::new(self.next_id, Arc::new(b), Some(path.clone()), password.clone()));
            match r {
                Ok(d) => {
                    if d.read_only { self.say("The author restricted changes to this PDF, so it opened for reading only."); }
                    self.active = Some(d.id);
                    self.next_id += 1;
                    self.docs.push(d);
                }
                Err(e) if e.to_string() == ERR_PASSWORD => {
                    self.modal = Some(Modal::Password { path, buf: String::new(), wrong: password.is_some() });
                    return;
                }
                Err(e) => return self.fail(format!("{}: {}", path.file_name().unwrap_or_default().to_string_lossy(), cli::explain(&e))),
            }
        }
        self.remember(&path);
        self.mode = Mode::Select;
        if let Some((m, grid)) = self.after_open.take() {
            self.set_mode(m);
            if let Some(d) = self.doc() { d.grid = grid; }
        }
    }
    fn remember(&mut self, p: &Path) {
        self.cfg.recent.retain(|r| r != p && r.exists());
        self.cfg.recent.insert(0, p.to_path_buf());
        self.cfg.recent.truncate(12);
        self.cfg.save();
    }
    fn saved(&mut self, id: u64, path: PathBuf) {
        if let Some(d) = self.by_id(id) {
            d.title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            d.path = Some(path.clone());
            d.dirty = false;
        }
        self.remember(&path);
        self.say(format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy()));
        if self.after_save.take() == Some(id) { self.drop_doc(id); }
        if std::mem::take(&mut self.quitting) { self.ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
    }
    fn save(&mut self, id: u64, save_as: bool) {
        let Some(d) = self.by_id(id) else { return };
        let typed = d.finish_typing();
        if self.check(typed).is_none() { return; }
        let d = self.by_id(id).unwrap();
        if d.redactions.values().any(|r| !r.is_empty()) {
            self.modal = Some(Modal::Redact { id, save_as });
            return;
        }
        match d.path.clone() {
            Some(p) if !save_as => {
                let r = d.bytes().and_then(|b| tools::write_atomic(&p, &b));
                if self.check(r).is_some() { self.saved(id, p); } else { (self.after_save, self.quitting) = (None, false); }
            }
            _ => self.pick(Pick::SaveAs(id)),
        }
    }
    fn drop_doc(&mut self, id: u64) {
        let i = self.docs.iter().position(|d| d.id == id);
        self.docs.retain(|d| d.id != id);
        if self.active == Some(id) {
            self.active = i.and_then(|i| self.docs.get(i.min(self.docs.len().saturating_sub(1)))).map(|d| d.id);
        }
    }
    fn close(&mut self, id: u64) {
        if let Some(d) = self.by_id(id) {
            d.settle();
            if d.dirty || d.typing.is_some() || !d.redactions.is_empty() { self.modal = Some(Modal::Close(id)); } else { self.drop_doc(id); }
        }
    }
    fn set_mode(&mut self, m: Mode) {
        if let Some(d) = self.doc() {
            let t = d.finish_typing();
            d.settle();
            d.sel = None;
            d.grid = false;
            // With text already selected, the markup buttons act on it straight away.
            let act = m.markup().filter(|_| d.text_sel.is_some_and(|s| s.2 > s.1));
            if let Some(Some(s)) = self.check(t) { self.say(s); }
            if let Some(k) = act {
                let c = if k == AN_HIGHLIGHT { self.pens.light } else { self.pens.ink };
                let r = self.doc().unwrap().markup(k, c);
                self.check(r);
                return;
            }
        }
        self.mode = m;
        if m == Mode::Sign && self.pens.signature.is_none() { self.open_sign(); }
        if m == Mode::Image { self.pick(Pick::Image); }
    }
    fn open_sign(&mut self) {
        self.modal = Some(Modal::Sign { tab: SignTab::Draw, strokes: vec![], name: String::new(), photo: None, blue: true });
    }
    fn print(&mut self) {
        let Some(d) = self.doc() else { return };
        d.settle();
        #[cfg(windows)]
        {
            let t = d.title.clone();
            let r = print::print_dialog(&mut d.pdf, &t);
            self.check(r);
        }
        #[cfg(not(windows))]
        {
            let list = print::printers();
            if list.is_empty() { self.fail("No printers found. Add one in your system’s printer settings (this uses CUPS), then try again."); } else { self.modal = Some(Modal::Print { list, which: 0, copies: 1, pages: String::new() }); }
        }
    }

    fn shortcuts(&mut self) {
        let c = Modifiers::COMMAND;
        let s = c | Modifiers::SHIFT;
        let hit = |m: Modifiers, k: Key| self.ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let (save_as, redo2) = (hit(s, Key::S), hit(s, Key::Z));
        let (open, save, undo, redo, find, prn, close) = (hit(c, Key::O), hit(c, Key::S), self.ctx.memory(|m| m.focused().is_none()) && hit(c, Key::Z), hit(c, Key::Y), hit(c, Key::F), hit(c, Key::P), hit(c, Key::W));
        let z = if hit(c, Key::Plus) || hit(c, Key::Equals) { 1.2 } else if hit(c, Key::Minus) { 1. / 1.2 } else { 1. };
        let reset = hit(c, Key::Num0);
        if open { self.pick(Pick::Open); }
        let Some(id) = self.active else { return };
        if save || save_as { self.save(id, save_as); }
        if prn { self.print(); }
        if close { self.close(id); }
        let t = self.ctx.input(|i| i.time);
        if let Some(d) = self.doc() {
            if undo { d.step(true); }
            if redo || redo2 { d.step(false); }
            if find { d.search.open = true; d.search.focus = true; }
            if z != 1. { d.set_zoom(d.zoom * z, t); }
            if reset { d.set_zoom(1., t); }
        }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if tab(ui, &format!("{}  Home", ic::HOUSE), self.active.is_none()).clicked() { self.active = None; }
            let mut close = None;
            let mut go = None;
            egui::ScrollArea::horizontal().max_width(ui.available_width() - 90.).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for d in &self.docs {
                        let r = tab(ui, &format!("{}{}", short(&d.title, 30), if d.dirty { " •" } else { "" }), self.active == Some(d.id)).on_hover_text(d.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                        if r.clicked() { go = Some(d.id); }
                        if r.middle_clicked() || ui.add(egui::Button::new(RichText::new(ic::X).size(12.)).frame(false).min_size(vec2(20., 24.))).on_hover_text("Close").clicked() { close = Some(d.id); }
                    }
                });
            });
            if let Some(i) = go { self.active = Some(i); }
            if let Some(i) = close { self.close(i); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(ic::LIST).frame(false)).on_hover_text("About and shortcuts").clicked() { self.modal = Some(Modal::About); }
                if ui.add(egui::Button::new(if self.dark { ic::SUN } else { ic::MOON }).frame(false)).on_hover_text("Light or dark").clicked() {
                    self.dark = !self.dark;
                    self.cfg.dark = Some(self.dark);
                    self.cfg.save();
                    theme::apply(&self.ctx, self.dark);
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let Some(id) = self.active else { return };
        let mode = self.mode;
        let Some(d) = self.doc() else { return };
        let (ro, grid, undo, redo, side, dirty) = (d.read_only, d.grid, d.can_undo(), d.can_redo(), d.side, d.dirty);
        let mut set = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2., 4.);
            if big(ui, ic::SIDEBAR_SIMPLE, "Pages", side == Side::Pages, true) { let d = self.doc().unwrap(); d.side = if side == Side::Pages { Side::None } else { Side::Pages }; }
            if big(ui, ic::FOLDER_OPEN, "Open", false, true) { self.pick(Pick::Open); }
            if big(ui, ic::FLOPPY_DISK, "Save", false, dirty) { self.save(id, false); }
            if big(ui, ic::EXPORT, "Save as", false, true) { self.save(id, true); }
            if big(ui, ic::PRINTER, "Print", false, true) { self.print(); }
            ui.separator();
            if big(ui, ic::ARROW_U_UP_LEFT, "Undo", false, undo) { self.doc().unwrap().step(true); }
            if big(ui, ic::ARROW_U_UP_RIGHT, "Redo", false, redo) { self.doc().unwrap().step(false); }
            ui.separator();
            let is = |m: Mode| mode == m && !grid;
            for (g, n, m, w) in [
                (ic::CURSOR, "Select", Mode::Select, true),
                (ic::PENCIL_SIMPLE, "Edit", Mode::Edit, !ro),
                (ic::TEXT_T, "Add text", Mode::AddText, !ro),
                (ic::IMAGE, "Picture", Mode::Image, !ro),
                (ic::SIGNATURE, "Sign", Mode::Sign, !ro),
                (ic::HIGHLIGHTER, "Highlight", Mode::Highlight, !ro),
            ] {
                if big(ui, g, n, is(m), w) { set = Some(m); }
            }
            let draw = mode.draws() && !grid;
            if big(ui, ic::SCRIBBLE, "Draw", draw, !ro) && !draw { set = Some(Mode::Pen); }
            for (g, n, m) in [(ic::CHAT_TEXT, "Note", Mode::Note), (ic::STAMP, "Stamp", Mode::Stamp), (ic::DETECTIVE, "Redact", Mode::Redact)] {
                if big(ui, g, n, is(m), !ro) { set = Some(m); }
            }
            ui.separator();
            if big(ui, ic::SQUARES_FOUR, "Organize", grid, true) { let d = self.doc().unwrap(); d.grid = !grid; }
            if big(ui, ic::MAGNIFYING_GLASS, "Find", false, true) { let d = self.doc().unwrap(); d.search.open = true; d.search.focus = true; }
        });
        if let Some(m) = set { self.set_mode(m); }
    }

    /// Options for the current tool, or for whatever is selected.
    fn context_bar(&mut self, ui: &mut Ui) {
        let mode = self.mode;
        let Some(a) = self.active else { return };
        let Some(d) = self.docs.iter_mut().find(|d| d.id == a) else { return };
        let mut msg: Option<Result<()>> = None;
        let mut want = None;
        let mut sign = false;
        let mut redact = false;
        let mut new_mode = None;
        ui.horizontal_wrapped(|ui| {
            ui.set_min_height(30.);
            let hint = |ui: &mut Ui, s: &str| { ui.label(RichText::new(s).color(theme::muted(ui))); };
            if d.read_only { hint(ui, "Read only: the author restricted changes. Use Unlock PDF on the Home tab with the owner password to edit it."); return; }
            if d.grid {
                let t = d.target_pages();
                let n = t.len();
                let b = |ui: &mut Ui, g: &str, s: &str| ui.button(format!("{g}  {s}")).clicked();
                if b(ui, ic::ARROW_COUNTER_CLOCKWISE, "Left") { msg = Some(d.op(None, |p| p.rotate(&t, -1))); }
                if b(ui, ic::ARROW_CLOCKWISE, "Right") { msg = Some(d.op(None, |p| p.rotate(&t, 1))); }
                if b(ui, ic::TRASH, "Delete") { msg = Some(d.delete_pages(&t)); }
                if b(ui, ic::EXPORT, "Extract to new PDF") { want = Some(Pick::Extract(d.id)); }
                if b(ui, ic::PLUS, "Blank page") { let s = d.sizes[t[n - 1]]; let at = t[n - 1] + 1; msg = Some(d.pages_op(|p| p.insert_blank(at, s.0, s.1))); }
                if b(ui, ic::FILE_PLUS, "Insert PDF") { want = Some(Pick::InsertPdf); }
                hint(ui, &format!("{n} selected. Drag to reorder; Ctrl or Shift click for several."));
                return;
            }
            let text_style = |ui: &mut Ui, s: &mut Style| {
                let name = |f| match f { Family::Sans => "Sans (Helvetica)", Family::Serif => "Serif (Times)", Family::Mono => "Mono (Courier)" };
                egui::ComboBox::from_id_salt("fam").selected_text(name(s.family)).width(140.).show_ui(ui, |ui| for f in [Family::Sans, Family::Serif, Family::Mono] { ui.selectable_value(&mut s.family, f, name(f)); });
                ui.add(egui::DragValue::new(&mut s.size).range(4.0..=300.0).speed(0.25).max_decimals(1).suffix(" pt"));
                ui.toggle_value(&mut s.bold, ic::TEXT_B);
                ui.toggle_value(&mut s.italic, ic::TEXT_ITALIC);
                ui.color_edit_button_srgb(&mut s.color);
            };
            if let Some(t) = &mut d.typing {
                text_style(ui, &mut t.style);
                if t.item.is_none() { self.pens.text = t.style; }
                if t.item.is_some() && ui.button(format!("{}  Delete", ic::TRASH)).clicked() { t.buf.clear(); msg = Some(d.finish_typing().map(|_| ())); return; }
                hint(ui, if t.item.is_some() { "Enter to apply, Esc to cancel" } else { "Click outside or Ctrl+Enter to place, Esc to cancel" });
                return;
            }
            if d.sel.is_some() {
                let what = match d.sel.as_ref().unwrap() { Sel::Item(_, i) if i.kind == ItemKind::Image => "Picture selected", Sel::Item(..) => "Text selected", Sel::Annot(..) => "Markup selected" };
                ui.label(what);
                if ui.button(format!("{}  Delete", ic::TRASH)).clicked() { msg = Some(d.delete_selected()); }
                hint(ui, "Drag to move. Pull a corner to resize (Shift stretches).");
                return;
            }
            let swatches = |ui: &mut Ui, c: &mut Rgb, list: &[Rgb]| {
                for s in list {
                    let (r, resp) = ui.allocate_exact_size(vec2(22., 22.), egui::Sense::click());
                    ui.painter().circle(r.center(), 9., Color32::from_rgb(s[0], s[1], s[2]), egui::Stroke::new(if s == c { 2.5_f32 } else { 1.0 }, if s == c { ui.visuals().text_color() } else { Color32::from_black_alpha(60) }));
                    if resp.clicked() { *c = *s; }
                }
                ui.color_edit_button_srgb(c);
            };
            const INK: [Rgb; 5] = [[0xC6, 0x28, 0x28], [0x1E, 0x55, 0xB3], [0x2E, 0x7D, 0x32], [0xE0, 0x7B, 0x00], [0x11, 0x11, 0x11]];
            const LIGHT: [Rgb; 5] = [[0xFF, 0xE0, 0x4D], [0xA5, 0xE8, 0x8B], [0x8F, 0xD6, 0xF5], [0xFF, 0xB0, 0xCB], [0xFF, 0xC3, 0x7A]];
            match mode {
                Mode::Select => hint(ui, "Select text to copy, fill in form fields, or click a mark-up to move it. Double-click a note to read it."),
                Mode::Edit => hint(ui, "Click text to change it. Drag text or pictures to move them."),
                Mode::AddText => { text_style(ui, &mut self.pens.text); hint(ui, "Click the page where the text should start."); }
                Mode::Image => { if ui.button("Choose picture").clicked() { want = Some(Pick::Image); } hint(ui, "Click the page to place it."); }
                Mode::Sign => { if ui.button("New signature").clicked() { sign = true; } hint(ui, "Click the page to place your signature. This adds a picture of it, not a certificate."); }
                Mode::Highlight | Mode::Underline | Mode::Strike => {
                    for (g, m) in [(ic::HIGHLIGHTER, Mode::Highlight), (ic::TEXT_UNDERLINE, Mode::Underline), (ic::TEXT_STRIKETHROUGH, Mode::Strike)] { if ui.selectable_label(mode == m, g).clicked() { new_mode = Some(m); } }
                    if mode == Mode::Highlight { swatches(ui, &mut self.pens.light, &LIGHT) } else { swatches(ui, &mut self.pens.ink, &INK) }
                    hint(ui, "Drag across text.");
                }
                m if m.draws() => {
                    for (g, t, x) in [(ic::SCRIBBLE, "Pen", Mode::Pen), (ic::MARKER_CIRCLE, "Marker (Shift for straight)", Mode::Marker), (ic::RECTANGLE, "Rectangle", Mode::Box), (ic::CIRCLE, "Ellipse", Mode::Ellipse), (ic::LINE_SEGMENT, "Line", Mode::Line), (ic::ARROW_UP_RIGHT, "Arrow", Mode::Arrow)] {
                        if ui.selectable_label(mode == x, RichText::new(g).size(18.)).on_hover_text(t).clicked() { new_mode = Some(x); }
                    }
                    if mode == Mode::Marker { swatches(ui, &mut self.pens.light, &LIGHT) } else { swatches(ui, &mut self.pens.ink, &INK) }
                    ui.add(egui::Slider::new(&mut self.pens.width, 0.5..=12.).show_value(false)).on_hover_text("Thickness");
                    if matches!(mode, Mode::Box | Mode::Ellipse) {
                        ui.checkbox(&mut self.pens.fill, "Fill");
                        if self.pens.fill { ui.color_edit_button_srgb(&mut self.pens.light); }
                    }
                }
                Mode::Note => hint(ui, "Click the page where the note should go."),
                Mode::Stamp => {
                    for s in ["APPROVED", "REJECTED", "DRAFT", "PAID", "RECEIVED", "COPY"] { if ui.selectable_label(self.pens.stamp == s, s).clicked() { self.pens.stamp = s.into(); } }
                    ui.add(egui::TextEdit::singleline(&mut self.pens.stamp).desired_width(130.));
                    swatches(ui, &mut self.pens.ink, &INK);
                }
                Mode::Redact => {
                    let n: usize = d.redactions.values().map(|r| r.len()).sum();
                    if ui.add_enabled(n > 0, theme::primary(format!("Apply {n} redaction{}", if n == 1 { "" } else { "s" }))).clicked() { redact = true; }
                    if ui.add_enabled(n > 0, egui::Button::new("Clear marks")).clicked() { d.redactions.clear(); }
                    hint(ui, "Drag a box over anything to remove. Marked pages become pictures, so nothing stays underneath.");
                }
                _ => {}
            }
        });
        if let Some(r) = msg { self.check(r); }
        if let Some(w) = want { self.pick(w); }
        if sign { self.open_sign(); }
        if let Some(m) = new_mode { self.set_mode(m); }
        if redact {
            let r = self.doc().unwrap().apply_redactions();
            if self.check(r).is_some() { self.say("Redacted. Save the file to keep the result. The document title and bookmarks are not changed."); }
        }
    }

    fn status(&mut self, ui: &mut Ui) {
        let t = ui.input(|i| i.time);
        let Some(d) = self.doc() else { return };
        ui.horizontal(|ui| {
            let mut p = d.page + 1;
            let n = d.sizes.len();
            ui.label("Page");
            if ui.add(egui::DragValue::new(&mut p).range(1..=n).speed(0.2)).changed() { d.go(p - 1); }
            ui.label(format!("of {n}"));
            if !d.outline.is_empty() && ui.selectable_label(d.side == Side::Outline, format!("{}  Contents", ic::BOOKMARK_SIMPLE)).clicked() { d.side = if d.side == Side::Outline { Side::None } else { Side::Outline }; }
            if d.password.is_some() { ui.label(RichText::new(ic::LOCK)).on_hover_text("Password protected. Saving keeps the password."); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.selectable_label(d.fit == Fit::Page, ic::FRAME_CORNERS).on_hover_text("Fit page").clicked() { d.fit = Fit::Page; let p = d.page; d.go(p); }
                if ui.selectable_label(d.fit == Fit::Width, ic::ARROWS_OUT_LINE_HORIZONTAL).on_hover_text("Fit width").clicked() { d.fit = Fit::Width; }
                if ui.button(ic::MAGNIFYING_GLASS_PLUS).clicked() { d.set_zoom(d.zoom * 1.2, t); }
                ui.label(format!("{:.0}%", d.zoom * 100.));
                if ui.button(ic::MAGNIFYING_GLASS_MINUS).clicked() { d.set_zoom(d.zoom / 1.2, t); }
            });
        });
    }
    fn find_bar(&mut self, ui: &mut Ui) {
        let ctx = self.ctx.clone();
        let Some(d) = self.doc() else { return };
        d.search_step(&ctx);
        ui.horizontal(|ui| {
            ui.label(ic::MAGNIFYING_GLASS);
            let r = ui.add(egui::TextEdit::singleline(&mut d.search.text).hint_text("Find in this PDF").desired_width(260.).margin(vec2(8., 6.)));
            if std::mem::take(&mut d.search.focus) { r.request_focus(); }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { d.next_hit(if ui.input(|i| i.modifiers.shift) { -1 } else { 1 }); r.request_focus(); }
            if ui.button(ic::CARET_UP).clicked() { d.next_hit(-1); }
            if ui.button(ic::CARET_DOWN).clicked() { d.next_hit(1); }
            let n = d.search.hits.len();
            ui.label(if d.search.text.is_empty() { String::new() } else if n > 0 { format!("{} of {n}{}", d.search.at + 1, if d.searching() { "…" } else { "" }) } else if d.searching() { "Searching…".into() } else { "Not found".into() });
            if ui.button(ic::X).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) { d.search.open = false; }
        });
    }

    fn modals(&mut self) {
        let Some(mut m) = self.modal.take() else { return };
        let ctx = self.ctx.clone();
        let mut keep = true;
        let r = egui::Modal::new("modal".into()).frame(egui::Frame::popup(&ctx.style()).inner_margin(20)).show(&ctx, |ui| {
            ui.set_width(if matches!(m, Modal::Sign { .. }) { 520. } else { 400. });
            match &mut m {
                Modal::Password { path, buf, wrong } => {
                    ui.heading("Password needed");
                    ui.label(format!("{} is locked.", path.file_name().unwrap_or_default().to_string_lossy()));
                    let r = ui.add(egui::TextEdit::singleline(buf).password(true).desired_width(f32::INFINITY).margin(vec2(8., 8.)));
                    if ui.memory(|m| m.focused().is_none()) { r.request_focus(); }
                    if *wrong { ui.label(RichText::new("That password didn’t work.").color(theme::GROUP[0])); }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Open")).clicked() || enter { keep = false; self.open_path(path.clone(), Some(buf.clone())); }
                        if ui.button("Cancel").clicked() { keep = false; self.after_open = None; }
                    });
                }
                Modal::Close(id) => {
                    let t = self.by_id(*id).map(|d| d.title.clone()).unwrap_or_default();
                    ui.heading("Save your changes?");
                    ui.label(format!("{t} has changes that aren’t saved."));
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Save")).clicked() { keep = false; self.after_save = Some(*id); self.save(*id, false); }
                        if ui.button("Don’t save").clicked() { keep = false; self.drop_doc(*id); }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Quit => {
                    let v: Vec<String> = self.docs.iter().filter(|d| d.dirty || !d.redactions.is_empty()).map(|d| d.title.clone()).collect();
                    ui.heading("Quit without saving?");
                    ui.label(format!("Not saved: {}", v.join(", ")));
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Go back")).clicked() { keep = false; }
                        if ui.button("Quit anyway").clicked() { keep = false; self.docs.clear(); self.active = None; ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
                    });
                }
                Modal::Redact { id, save_as } => {
                    ui.heading("Redactions aren’t applied yet");
                    ui.label("The marked areas are still readable in the file until you apply them.");
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Apply and save")).clicked() {
                            keep = false;
                            if let Some(r) = self.by_id(*id).map(|d| d.apply_redactions()) { if self.check(r).is_some() { self.save(*id, *save_as); } }
                        }
                        if ui.button("Save without redacting").clicked() { keep = false; if let Some(d) = self.by_id(*id) { d.redactions.clear(); } self.save(*id, *save_as); }
                        if ui.button("Cancel").clicked() { keep = false; self.after_save = None; }
                    });
                }
                Modal::Note { page, index, at, text } => {
                    ui.heading("Note");
                    let r = ui.add(egui::TextEdit::multiline(text).desired_rows(5).desired_width(f32::INFINITY).margin(vec2(8., 8.)));
                    if ui.memory(|m| m.focused().is_none()) { r.request_focus(); }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!text.trim().is_empty(), theme::primary("Save note")).clicked() {
                            keep = false;
                            let c = self.pens.light;
                            let (p, i, a, t) = (*page, *index, *at, text.clone());
                            if let Some(r) = self.doc().map(|d| d.op(Some(p), |x| match i { Some(i) => x.set_note(p, i, &t), None => x.add_note(p, a, &t, c) })) { self.check(r); }
                            self.mode = Mode::Select;
                        }
                        if let Some(i) = *index { if ui.button("Delete").clicked() { keep = false; let p = *page; if let Some(r) = self.doc().map(|d| d.op(Some(p), |x| x.delete_annot(p, i))) { self.check(r); } } }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Sign { tab: t, strokes, name, photo, blue } => {
                    ui.heading("Your signature");
                    ui.horizontal(|ui| {
                        ui.selectable_value(t, SignTab::Draw, "Draw");
                        ui.selectable_value(t, SignTab::Type, "Type");
                        ui.selectable_value(t, SignTab::Photo, "Use a photo");
                        if *t != SignTab::Photo { ui.separator(); ui.selectable_value(blue, true, "Blue"); ui.selectable_value(blue, false, "Black"); }
                    });
                    let ink: Rgb = if *blue { [0x14, 0x2F, 0x8C] } else { [0x11, 0x11, 0x11] };
                    let c = Color32::from_rgb(ink[0], ink[1], ink[2]);
                    let (r, resp) = ui.allocate_exact_size(vec2(520., 180.), egui::Sense::drag());
                    ui.painter().rect(r, 8., Color32::WHITE, egui::Stroke::new(1.0_f32, Color32::from_gray(190)), egui::StrokeKind::Inside);
                    let mut ready = false;
                    match t {
                        SignTab::Draw => {
                            ui.painter().hline(r.min.x + 30.0..=r.max.x - 30., r.max.y - 45., egui::Stroke::new(1.0_f32, Color32::from_gray(205)));
                            if resp.drag_started() { strokes.push(vec![]); }
                            if let (Some(p), true, Some(s)) = (resp.interact_pointer_pos(), resp.dragged(), strokes.last_mut()) { s.push(((p.x - r.min.x).clamp(0., 520.), (p.y - r.min.y).clamp(0., 180.))); }
                            for s in strokes.iter() { ui.painter().line(s.iter().map(|p| r.min + vec2(p.0, p.1)).collect(), egui::Stroke::new(2.7_f32, c)); }
                            ready = strokes.iter().any(|s| s.len() > 1);
                        }
                        SignTab::Type => {
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, if name.is_empty() { "Your name" } else { name.as_str() }, egui::FontId::new(54., egui::FontFamily::Name("script".into())), if name.is_empty() { Color32::from_gray(200) } else { c });
                            ui.add(egui::TextEdit::singleline(name).hint_text("Type your name").desired_width(f32::INFINITY).margin(vec2(8., 8.)));
                            ready = !name.trim().is_empty();
                        }
                        SignTab::Photo => {
                            if let Some(p) = photo {
                                let s = p.tex.size_vec2();
                                let z = (480. / s.x).min(150. / s.y);
                                ui.painter().image(p.tex.id(), egui::Rect::from_center_size(r.center(), s * z), egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)), Color32::WHITE);
                                ready = true;
                            }
                            if ui.button("Choose picture of your signature").clicked() { self.pick(Pick::SignImage); }
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(ready, theme::primary("Use signature")).clicked() {
                            keep = false;
                            let img = match t { SignTab::Draw => sign::from_strokes(strokes, 520, 180, ink), SignTab::Type => sign::from_text(name.trim(), ink), SignTab::Photo => photo.as_ref().unwrap().img.clone() };
                            let _ = std::fs::create_dir_all(cfg_dir());
                            let _ = img.save(cfg_dir().join("signature.png"));
                            self.pens.signature = Some(Armed { tex: to_tex(&ctx, "sig", &img), img, jpeg: None });
                            self.mode = Mode::Sign;
                        }
                        if *t == SignTab::Draw && ui.button("Clear").clicked() { strokes.clear(); }
                        if ui.button("Cancel").clicked() { keep = false; if self.pens.signature.is_none() { self.mode = Mode::Select; } }
                    });
                }
                Modal::Print { list, which, copies, pages } => {
                    ui.heading("Print");
                    egui::ComboBox::from_label("Printer").selected_text(&list[*which]).show_ui(ui, |ui| for (i, p) in list.iter().enumerate() { ui.selectable_value(which, i, p); });
                    ui.horizontal(|ui| { ui.add(egui::DragValue::new(copies).range(1..=99)); ui.label("copies"); });
                    ui.add(egui::TextEdit::singleline(pages).hint_text("All pages, or e.g. 1-3, 7"));
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Print")).clicked() {
                            keep = false;
                            #[cfg(not(windows))]
                            if let Some(r) = self.doc().map(|d| { tools::parse_pages(pages, d.sizes.len())?; print::print(&d.pdf.save()?, &list[*which], *copies, pages) }) { if self.check(r).is_some() { self.say("Sent to the printer."); } }
                        }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::About => {
                    ui.heading(format!("Pagewright {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Offline PDF editor and toolbox. Built on PDFium.");
                    ui.add_space(6.);
                    egui::Grid::new("keys").spacing([24., 6.]).show(ui, |ui| for (a, b) in [("Ctrl+O", "Open"), ("Ctrl+S, Ctrl+Shift+S", "Save, Save as"), ("Ctrl+Z, Ctrl+Y", "Undo, Redo"), ("Ctrl+F", "Find"), ("Ctrl+P", "Print"), ("Ctrl+wheel, Ctrl +/-", "Zoom"), ("Ctrl+W", "Close tab"), ("Delete", "Remove what’s selected"), ("Esc", "Back to Select")] { ui.label(RichText::new(a).font(theme::semibold(13.))); ui.label(b); ui.end_row(); });
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() { keep = false; }
                        if ui.button("Licenses").clicked() {
                            let p = cfg_dir().join("THIRD-PARTY.txt");
                            let _ = std::fs::create_dir_all(cfg_dir());
                            let _ = std::fs::write(&p, include_bytes!("../../THIRD-PARTY.txt"));
                            let _ = open::that_detached(p);
                        }
                    });
                }
            }
        });
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if r.should_close() && (esc || !matches!(m, Modal::Sign { .. } | Modal::Note { .. })) { keep = false; self.after_save = None; }
        // A step inside may have opened the next dialog.
        if keep { self.modal = Some(m); }
    }

    fn show_toasts(&mut self) {
        let now = self.ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        let mut close = None;
        for (n, t) in self.toasts.iter().enumerate() {
            egui::Area::new(egui::Id::new(("toast", n))).anchor(egui::Align2::CENTER_BOTTOM, vec2(0., -56. - 52. * n as f32)).order(egui::Order::Tooltip).show(&self.ctx, |ui| {
                egui::Frame::new().fill(if t.bad { Color32::from_rgb(0x8E, 0x2B, 0x1E) } else { Color32::from_rgb(0x24, 0x33, 0x30) }).corner_radius(8.).inner_margin(12).show(ui, |ui| {
                    ui.set_max_width(620.);
                    if ui.add(egui::Label::new(RichText::new(&t.text).color(Color32::WHITE)).sense(egui::Sense::click())).clicked() { close = Some(n); }
                });
            });
        }
        if let Some(n) = close { self.toasts.remove(n); }
        if !self.toasts.is_empty() { self.ctx.request_repaint_after(std::time::Duration::from_millis(500)); }
    }
}

fn tab(ui: &mut Ui, t: &str, on: bool) -> egui::Response {
    let f = if on { ui.visuals().widgets.active.bg_fill } else { Color32::TRANSPARENT };
    ui.add(egui::Button::new(RichText::new(t).font(if on { theme::semibold(13.5) } else { egui::FontId::proportional(13.5) })).fill(f))
}
fn big(ui: &mut Ui, glyph: &str, label: &str, on: bool, enabled: bool) -> bool {
    let w = ui.painter().layout_no_wrap(label.into(), egui::FontId::proportional(11.5), Color32::WHITE).size().x.max(34.) + 12.;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 48.), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let v = ui.visuals();
    let c = if !enabled { v.weak_text_color().gamma_multiply(0.6) } else if on { Color32::WHITE } else { v.text_color() };
    if on { ui.painter().rect_filled(r, 6., theme::ACCENT); } else if enabled && resp.hovered() { ui.painter().rect_filled(r, 6., v.widgets.hovered.bg_fill); }
    ui.painter().text(r.center() - vec2(0., 8.), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(20.), c);
    ui.painter().text(r.center() + vec2(0., 14.), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.5), c);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    enabled && resp.clicked()
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok((w, f)) = self.rx.try_recv() { self.picked(w, f); }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            match &mut self.tool {
                Some(t) if self.active.is_none() => t.add(dropped),
                _ => for p in dropped {
                    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                    if self.active.is_some() && tools::IMG_EXT.contains(&e.as_str()) { self.picked(Pick::Image, vec![p]); } else { self.open_path(p, None); }
                },
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.docs.iter_mut().for_each(|d| d.settle());
            if self.docs.iter().any(|d| d.dirty || d.typing.is_some() || !d.redactions.is_empty()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.modal = Some(Modal::Quit);
            } else if let Some(r) = self.tool.as_ref().and_then(|t| t.run.as_ref()).filter(|r| r.busy) { r.stop(); }
        }
        if self.modal.is_none() { self.shortcuts(); }
        if let Some(i) = self.docs.iter().position(|d| Some(d.id) == self.active) { self.last_doc = i; }
        let bar = |m: i8| egui::Frame::new().fill(ctx.style().visuals.panel_fill).inner_margin(egui::Margin::symmetric(8, m));
        egui::TopBottomPanel::top("tabs").frame(bar(5)).show(ctx, |ui| self.tabs(ui));
        if self.doc().is_none() {
            egui::CentralPanel::default().show(ctx, |ui| if self.tool.is_some() { self.tool_page(ui) } else { self.home(ui) });
        } else {
            egui::TopBottomPanel::top("tools").frame(bar(4)).show(ctx, |ui| self.toolbar(ui));
            egui::TopBottomPanel::top("context").frame(bar(4)).show(ctx, |ui| self.context_bar(ui));
            if self.doc().is_some_and(|d| d.search.open) { egui::TopBottomPanel::top("find").frame(bar(5)).show(ctx, |ui| self.find_bar(ui)); }
            egui::TopBottomPanel::bottom("status").frame(bar(3)).show(ctx, |ui| self.status(ui));
            let mut acts = vec![];
            let dark = self.dark;
            let a = self.active;
            let keys_on = self.modal.is_none();
            if let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == a) {
                d.keys_on = keys_on;
                if !d.grid && d.side != Side::None {
                    egui::SidePanel::left("side").frame(bar(6)).resizable(false).exact_width(if d.side == Side::Pages { 184. } else { 260. }).show(ctx, |ui| {
                        if d.side == Side::Pages { d.thumbnails(ui, false, &mut acts); } else {
                            let mut go = None;
                            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| for o in &d.outline {
                                ui.horizontal(|ui| { ui.add_space(o.depth as f32 * 14.); if ui.add(egui::Button::new(short(&o.title, 60)).frame(false).wrap_mode(egui::TextWrapMode::Extend)).clicked() { go = o.page; } });
                            });
                            if let Some(p) = go { d.go(p); }
                        }
                    });
                }
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::canvas(dark))).show(ctx, |ui| {
                    if d.grid { d.thumbnails(ui, true, &mut acts); } else { d.canvas(ui, &mut self.mode, &mut self.pens, &mut acts); }
                });
            }
            for x in acts {
                match x {
                    Act::Say(s) => self.say(s),
                    Act::Fail(s) => self.fail(s),
                    Act::Note { page, index, at, text } => self.modal = Some(Modal::Note { page, index, at, text }),
                    Act::NeedSignature => self.open_sign(),
                    Act::NeedImage => self.pick(Pick::Image),
                    Act::Url(u) => { let _ = open::that_detached(u); }
                    Act::Done => self.mode = Mode::Select,
                }
            }
        }
        self.modals();
        self.show_toasts();
    }
}
