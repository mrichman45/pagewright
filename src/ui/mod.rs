mod doc;
mod home;
mod soft;
pub mod theme;

use crate::engine::*;
use crate::geom::*;
use crate::structure::{self, Field};
use crate::{ai, cli, print, sign, speech, tools};
use anyhow::Result;
use doc::{Act, Armed, DocView, Fit, Mode, Paper, Pens, Sel, Side};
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
    ToolOpt(&'static str),
    Attach,
    SaveAttachment(u64, usize),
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
    Link { page: usize, rect: Rect, url: String, to: usize, web: bool },
    Crop { page: usize, rect: Rect },
    Field { page: usize, rect: Rect, kind: Field, name: String, options: String },
    Bookmark { index: Option<usize>, title: String },
    Info { v: [String; 4], facts: String },
    Files(Vec<(String, usize)>),
}
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Edit,
    Comment,
    Forms,
    Pages,
    Protect,
    View,
}
#[derive(Default)]
struct Ask {
    open: bool,
    models: Vec<String>,
    model: String,
    problem: String,
    q: String,
    lang: String,
    log: Vec<(bool, String)>,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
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
    tab: Tab,
    ask: Ask,
    voice: Option<speech::Voice>,
    match_case: bool,
}

fn to_tex(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let small = if img.width().max(img.height()) > 1500 { let z = 1500. / img.width().max(img.height()) as f32; image::imageops::thumbnail(img, ((img.width() as f32 * z) as u32).max(1), ((img.height() as f32 * z) as u32).max(1)) } else { img.clone() };
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw()), egui::TextureOptions::LINEAR)
}


fn viewport() -> Result<egui::ViewportBuilder, String> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).map_err(|e| e.to_string())?;
    Ok(egui::ViewportBuilder::default().with_title("Pagewright").with_app_id("pagewright").with_inner_size([1240., 840.]).with_min_inner_size([760., 520.]).with_icon(icon).with_drag_and_drop(true))
}

pub fn run(files: Vec<PathBuf>) -> Result<(), String> {
    let opts = eframe::NativeOptions { viewport: viewport()?, ..Default::default() };
    eframe::run_native("pagewright", opts, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, files))))).map_err(|e| format!("Could not open a window: {e}"))
}
/// Same window without any graphics driver.
pub fn run_software(files: Vec<PathBuf>) -> Result<(), String> {
    soft::run(files).map_err(|e| format!("Could not open a window: {e}"))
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
            pens: Pens { ink: [0xC6, 0x28, 0x28], light: [0xFF, 0xE0, 0x4D], width: 2., fill: false, paragraphs: true, text: Style::default(), stamp: "APPROVED".into(), image: None, signature },
            modal: None, toasts: vec![], tx, rx, after_open: None, after_save: None, quitting: false, tab: Tab::Edit, ask: Ask { lang: "English".into(), ..Default::default() }, voice: None, match_case: false,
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
            Pick::ToolDir | Pick::Attach => d,
            Pick::ToolOpt(_) => d.add_filter("Digital ID", &["p12", "pfx"]),
            Pick::SaveAttachment(id, n) => {
                let name = self.by_id(*id).and_then(|d| d.read_struct(|x| structure::attachments(x)).ok()).and_then(|v| v.into_iter().nth(*n)).map(|f| f.0).unwrap_or_default();
                // A file name from inside a PDF must not choose a folder.
                d.set_file_name(Path::new(&name.replace('\\', "/")).file_name().unwrap_or_default().to_string_lossy())
            }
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
                Pick::SaveAttachment(..) => d.save_file().map(|p| vec![p]),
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
            Pick::ToolOpt(k) => {
                if let Some(t) = &mut self.tool { t.opts.insert(k.into(), files[0].to_string_lossy().into_owned()); }
            }
            Pick::Attach => {
                let name = files[0].file_name().unwrap_or_default().to_string_lossy().into_owned();
                let r = std::fs::read(&files[0]).map_err(anyhow::Error::from).and_then(|b| self.doc().map_or(Ok(()), |d| d.op(None, |p| p.restructure(|x| structure::attach(x, &name, b)))));
                if self.check(r).is_some() { self.show_files(); }
            }
            Pick::SaveAttachment(id, n) => {
                let r = self.by_id(id).map(|d| d.read_struct(|x| structure::attachments(x)).and_then(|v| match v.into_iter().nth(n) { Some(f) => tools::write_atomic(&files[0], &f.1), None => anyhow::bail!("That attachment is gone.") }));
                if let Some(Some(())) = r.map(|r| self.check(r)) { self.say(format!("Saved {}", files[0].display())); }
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
                    if d.signed && !d.read_only { self.say("This PDF is digitally signed. Saving changes to it will make the signature show as broken."); }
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
            self.tab = match m { _ if grid => Tab::Pages, Mode::Sign => Tab::Forms, Mode::Highlight => Tab::Comment, Mode::Redact => Tab::Protect, _ => Tab::Edit };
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
        if !d.pdf.allows(4) { return self.fail("The author of this PDF doesn’t allow printing."); }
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
        let (reset, f5) = (hit(c, Key::Num0), hit(Modifiers::NONE, Key::F5));
        if open { self.pick(Pick::Open); }
        let Some(id) = self.active else { return };
        if f5 { let on = self.doc().is_some_and(|d| d.present); self.present(!on); }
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

    fn show_files(&mut self) {
        let r = self.doc().map(|d| d.read_struct(|x| structure::attachments(x)));
        if let Some(Some(v)) = r.map(|r| self.check(r)) { self.modal = Some(Modal::Files(v.into_iter().map(|f| (f.0, f.1.len())).collect())); }
    }
    fn show_info(&mut self) {
        let Some(d) = self.doc() else { return };
        let (w, h) = d.sizes[d.page];
        let facts = format!("{} pages, this one {:.2} × {:.2} in. {}{}", d.sizes.len(), w / 72., h / 72., tools::human(d.pdf.raw().len()), if d.signed { ". Digitally signed" } else { "" });
        let r = d.read_struct(|x| structure::info(x));
        if let Some(v) = self.check(r) { self.modal = Some(Modal::Info { v, facts }); }
    }
    /// Open a batch tool with the current document already in it.
    fn open_tool(&mut self, id: &str) {
        let Some(d) = self.doc() else { return };
        if d.dirty || d.path.is_none() { return self.fail("Save your changes first, then run this tool."); }
        let p = d.path.clone().unwrap();
        let mut t = ToolPage::new(tools::find(id).unwrap());
        t.add(vec![p]);
        self.tool = Some(t);
        self.active = None;
    }
    fn present(&mut self, on: bool) {
        let Some(d) = self.doc() else { return };
        let p = d.page;
        d.present = on;
        d.fit = if on { Fit::Page } else { Fit::Width };
        d.set_paper(d.paper);
        d.go(p);
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }
    fn read_aloud(&mut self) {
        if self.voice.take().is_some() { return; }
        let Some(d) = self.doc() else { return };
        let mut t = d.selected_text();
        if t.trim().is_empty() { t = d.pdf.text(d.page).unwrap_or_default(); }
        if t.trim().is_empty() { return self.fail("There is no text on this page to read. If it is a scan, run OCR PDF first."); }
        // Lines break mid-sentence in a PDF; only blank lines are real pauses.
        match speech::start(&t.replace("\n\n", "\u{1}").replace('\n', " ").replace('\u{1}', "\n\n")) { Ok(v) => self.voice = Some(v), Err(e) => self.fail(e) }
    }

    /// File actions and tabs, then the buttons for the chosen tab.
    fn toolbar(&mut self, ui: &mut Ui) {
        let Some(id) = self.active else { return };
        let mode = self.mode;
        if self.voice.as_mut().is_some_and(|v| !v.speaking()) { self.voice = None; }
        if self.voice.is_some() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(500)); }
        let Some(d) = self.doc() else { return };
        let (ro, grid, undo, redo, side, dirty, two, paper, fit) = (d.read_only, d.grid, d.can_undo(), d.can_redo(), d.side, d.dirty, d.two_up, d.paper, d.fit);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let small = |ui: &mut Ui, g: &str, tip: &str, on: bool| ui.add_enabled(on, egui::Button::new(RichText::new(g).size(17.)).frame(false).min_size(vec2(30., 28.))).on_hover_text(tip).clicked();
            if small(ui, ic::FOLDER_OPEN, "Open (Ctrl+O)", true) { self.pick(Pick::Open); }
            if small(ui, ic::FLOPPY_DISK, "Save (Ctrl+S)", dirty) { self.save(id, false); }
            if small(ui, ic::EXPORT, "Save as (Ctrl+Shift+S)", true) { self.save(id, true); }
            if small(ui, ic::PRINTER, "Print (Ctrl+P)", true) { self.print(); }
            if small(ui, ic::ARROW_U_UP_LEFT, "Undo (Ctrl+Z)", undo) { self.doc().unwrap().step(true); }
            if small(ui, ic::ARROW_U_UP_RIGHT, "Redo (Ctrl+Y)", redo) { self.doc().unwrap().step(false); }
            ui.add_space(4.);
            ui.separator();
            ui.add_space(4.);
            for (t, n) in [(Tab::Edit, "Edit"), (Tab::Comment, "Comment"), (Tab::Forms, "Forms and sign"), (Tab::Pages, "Pages"), (Tab::Protect, "Protect"), (Tab::View, "View")] {
                let on = self.tab == t;
                let r = ui.add(egui::Button::new(RichText::new(n).font(if on { theme::semibold(14.) } else { egui::FontId::proportional(14.) })).fill(Color32::TRANSPARENT).stroke(egui::Stroke::NONE));
                if on { ui.painter().hline(r.rect.x_range().shrink(10.), r.rect.max.y, egui::Stroke::new(2.5_f32, theme::ACCENT)); }
                if r.clicked() {
                    self.tab = t;
                    if let Some(d) = self.doc() { d.grid = t == Tab::Pages; }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.selectable_label(self.ask.open, format!("{}  Ask", ic::SPARKLE)).on_hover_text("Ask questions about this PDF, privately on this computer").clicked() { self.ask.open = !self.ask.open; }
                if ui.add(egui::Button::new(format!("{}  Find", ic::MAGNIFYING_GLASS)).frame(false)).clicked() { let d = self.doc().unwrap(); d.search.open = true; d.search.focus = true; }
            });
        });
        let mut set = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2., 4.);
            if big(ui, ic::SIDEBAR_SIMPLE, "Pages", side == Side::Pages && !grid, !grid) { let d = self.doc().unwrap(); d.side = if side == Side::Pages { Side::None } else { Side::Pages }; }
            ui.separator();
            let is = |m: Mode| mode == m && !grid;
            let mut m = |ui: &mut Ui, list: &[(&str, &str, Mode)]| for (g, n, x) in list { if big(ui, g, n, is(*x), !ro || *x == Mode::Select || *x == Mode::Snapshot || *x == Mode::Measure) { set = Some(*x); } };
            match self.tab {
                Tab::Edit => {
                    m(ui, &[(ic::CURSOR, "Select", Mode::Select), (ic::PENCIL_SIMPLE, "Edit text", Mode::Edit), (ic::TEXT_T, "Add text", Mode::AddText), (ic::IMAGE, "Picture", Mode::Image), (ic::LINK, "Link", Mode::Link), (ic::CROP, "Crop", Mode::Crop)]);
                    if big(ui, ic::SWAP, "Replace", false, !ro) { let d = self.doc().unwrap(); d.search.open = true; d.search.focus = true; }
                    ui.separator();
                    for (g, n, t) in [(ic::NOTE, "Header, footer", "header"), (ic::HASH, "Numbers", "number"), (ic::DROP_HALF, "Watermark", "watermark"), (ic::SCAN, "OCR", "ocr")] { if big(ui, g, n, false, !ro) { self.open_tool(t); } }
                }
                Tab::Comment => {
                    m(ui, &[(ic::CURSOR, "Select", Mode::Select), (ic::HIGHLIGHTER, "Highlight", Mode::Highlight), (ic::TEXT_UNDERLINE, "Underline", Mode::Underline), (ic::TEXT_STRIKETHROUGH, "Strike out", Mode::Strike)]);
                    let draw = mode.draws() && !grid;
                    if big(ui, ic::SCRIBBLE, "Draw", draw, !ro) && !draw { set = Some(Mode::Pen); }
                    let mut m = |ui: &mut Ui, list: &[(&str, &str, Mode)]| for (g, n, x) in list { if big(ui, g, n, is(*x), !ro || *x == Mode::Measure) { set = Some(*x); } };
                    m(ui, &[(ic::CHAT_TEXT, "Note", Mode::Note), (ic::STAMP, "Stamp", Mode::Stamp), (ic::RULER, "Measure", Mode::Measure)]);
                    ui.separator();
                    if big(ui, ic::CHATS, "All comments", side == Side::Comments, true) { let d = self.doc().unwrap(); d.side = if side == Side::Comments { Side::None } else { Side::Comments }; }
                }
                Tab::Forms => {
                    m(ui, &[(ic::CURSOR, "Fill in", Mode::Select), (ic::SIGNATURE, "Sign", Mode::Sign)]);
                    if big(ui, ic::SEAL_CHECK, "Certificate", false, true) { self.open_tool("certsign"); }
                    ui.separator();
                    let mut m = |ui: &mut Ui, list: &[(&str, &str, Mode)]| for (g, n, x) in list { if big(ui, g, n, is(*x), !ro) { set = Some(*x); } };
                    m(ui, &[(ic::TEXTBOX, "Text field", Mode::Field(Field::Text)), (ic::ARTICLE, "Text area", Mode::Field(Field::Multiline)), (ic::CHECK_SQUARE, "Checkbox", Mode::Field(Field::Check)), (ic::CARET_CIRCLE_DOWN, "Dropdown", Mode::Field(Field::Choice))]);
                }
                Tab::Pages => {
                    if big(ui, ic::SQUARES_FOUR, "Organize", grid, true) { let d = self.doc().unwrap(); d.grid = !grid; }
                    ui.separator();
                    for (g, n, t) in [(ic::SCISSORS, "Split", "split"), (ic::GRID_FOUR, "Per sheet", "nup"), (ic::FRAME_CORNERS, "Resize", "resize"), (ic::ARROWS_IN, "Compress", "compress")] { if big(ui, g, n, false, !ro) { self.open_tool(t); } }
                }
                Tab::Protect => {
                    m(ui, &[(ic::CURSOR, "Select", Mode::Select), (ic::DETECTIVE, "Redact", Mode::Redact)]);
                    ui.separator();
                    if big(ui, ic::LOCK, "Password", false, !ro) { self.open_tool("protect"); }
                    if big(ui, ic::INFO, "Properties", false, true) { self.show_info(); }
                    if big(ui, ic::PAPERCLIP, "Attachments", false, true) { self.show_files(); }
                }
                Tab::View => {
                    if big(ui, ic::ARROWS_OUT_LINE_HORIZONTAL, "Fit width", fit == Fit::Width, true) { self.doc().unwrap().fit = Fit::Width; }
                    if big(ui, ic::FRAME_CORNERS, "Fit page", fit == Fit::Page, true) { let d = self.doc().unwrap(); d.fit = Fit::Page; let p = d.page; d.go(p); }
                    if big(ui, ic::BOOK_OPEN, "Two pages", two, true) { let d = self.doc().unwrap(); d.two_up = !two; let p = d.page; d.go(p); }
                    ui.separator();
                    if big(ui, ic::PALETTE, "Sepia", paper == Paper::Sepia, true) { self.doc().unwrap().set_paper(if paper == Paper::Sepia { Paper::White } else { Paper::Sepia }); }
                    if big(ui, ic::MOON, "Night", paper == Paper::Night, true) { self.doc().unwrap().set_paper(if paper == Paper::Night { Paper::White } else { Paper::Night }); }
                    if big(ui, ic::MONITOR_PLAY, "Present", false, true) { self.present(true); }
                    ui.separator();
                    if big(ui, ic::BOOKMARK_SIMPLE, "Bookmarks", side == Side::Outline, true) { let d = self.doc().unwrap(); d.side = if side == Side::Outline { Side::None } else { Side::Outline }; }
                    if big(ui, if self.voice.is_some() { ic::STOP } else { ic::SPEAKER_HIGH }, if self.voice.is_some() { "Stop" } else { "Read aloud" }, self.voice.is_some(), true) { self.read_aloud(); }
                    m(ui, &[(ic::CAMERA, "Snapshot", Mode::Snapshot)]);
                }
            }
        });
        if let Some(m) = set { self.set_mode(m); }
    }

    fn ask_panel(&mut self, ui: &mut Ui) {
        while let Some(m) = self.ask.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match m {
                Ok(t) if t.is_empty() => self.ask.rx = None,
                Ok(t) => if let Some(l) = self.ask.log.last_mut() { l.1 += &t },
                Err(e) => { self.ask.rx = None; if let Some(l) = self.ask.log.last_mut() { l.1 += &format!("\n{e}") } }
            }
        }
        let muted = theme::muted(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ask this PDF").font(theme::semibold(16.)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if ui.add(egui::Button::new(ic::X).frame(false)).clicked() { self.ask.open = false; });
        });
        if self.ask.models.is_empty() && self.ask.problem.is_empty() {
            match ai::models() {
                Ok(m) if m.is_empty() => self.ask.problem = "Ollama is running but has no model yet. In a terminal:\n\nollama pull llama3.2".into(),
                Ok(m) => { self.ask.model = m[0].clone(); self.ask.models = m; }
                Err(_) => self.ask.problem = if cfg!(windows) { "This uses Ollama, a free program that runs AI on your own computer. Install it from ollama.com, then in a terminal:\n\nollama pull llama3.2".into() } else { "This uses Ollama, which runs AI on your own computer. On CachyOS or Arch, in a terminal:\n\nsudo pacman -S ollama\nsudo systemctl enable --now ollama\nollama pull llama3.2\n\nWith an NVIDIA card, install ollama-cuda instead for speed.".into() },
            }
        }
        if !self.ask.problem.is_empty() {
            ui.add(egui::Label::new(&self.ask.problem).selectable(true).wrap());
            if ui.button("Check again").clicked() { self.ask.problem.clear(); }
            return;
        }
        ui.label(RichText::new("Runs on this computer; nothing is uploaded. It can be wrong, so check the page it names.").color(muted).size(12.));
        let mut q = None;
        let busy = self.ask.rx.is_some();
        egui::ComboBox::from_id_salt("model").selected_text(short(&self.ask.model, 28)).width(230.).show_ui(ui, |ui| for m in self.ask.models.clone() { ui.selectable_value(&mut self.ask.model, m.clone(), m); });
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Summarize").clicked() { q = Some(("Summarize this document".to_string(), "Summarize this document in one short paragraph, then list the key points.".to_string(), false)); }
                if ui.button("Translate page to").clicked() { let l = self.ask.lang.clone(); q = Some((format!("Translate this page to {l}"), format!("Translate the document text into {l}. Reply with the translation only."), true)); }
                ui.add(egui::TextEdit::singleline(&mut self.ask.lang).desired_width(80.));
            });
            let r = ui.add(egui::TextEdit::multiline(&mut self.ask.q).hint_text("Ask a question").desired_rows(2).desired_width(f32::INFINITY).margin(vec2(8., 6.)));
            let enter = r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
            if (ui.add(theme::primary("Ask")).clicked() || enter) && !self.ask.q.trim().is_empty() { let t = std::mem::take(&mut self.ask.q).trim().to_string(); q = Some((t.clone(), t, false)); }
        });
        if busy && ui.button("Stop").clicked() { self.ask.stop.store(true, std::sync::atomic::Ordering::Relaxed); self.ask.rx = None; }
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| for (me, t) in &self.ask.log {
            if *me { ui.label(RichText::new(t).font(theme::semibold(14.))); } else { ui.add(egui::Label::new(if t.is_empty() && busy { "Thinking…" } else { t }).selectable(true).wrap()); }
            ui.add_space(4.);
        });
        let Some((shown, question, one)) = q else { return };
        let Some(d) = self.doc() else { return };
        if !d.pdf.allows(16) { return self.fail("The author of this PDF doesn’t allow copying its text."); }
        let pages: Vec<String> = if one { vec![d.pdf.text(d.page).unwrap_or_default()] } else { (0..d.sizes.len()).map(|i| d.pdf.text(i).unwrap_or_default()).collect() };
        if pages.iter().all(|p| p.trim().is_empty()) { return self.fail("There is no text to work with. If this is a scan, run OCR PDF first."); }
        let (text, used) = ai::context(&pages, &question);
        let note = if used < pages.len() { format!("{shown} (using the {used} most relevant of {} pages)", pages.len()) } else { shown };
        self.ask.log.extend([(true, note), (false, String::new())]);
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        (self.ask.rx, self.ask.stop) = (Some(rx), stop.clone());
        let (model, ctx) = (self.ask.model.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = ai::ask(&model, &text, &question, |t| {
                if !t.is_empty() { let _ = tx.send(Ok(t.into())); ctx.request_repaint(); }
                !stop.load(std::sync::atomic::Ordering::Relaxed)
            });
            let _ = tx.send(r.map(|_| String::new()));
            ctx.request_repaint();
        });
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
                hint(ui, if t.para.as_ref().is_some_and(|q| q.line_count() > 1) { "Click outside or Ctrl+Enter to apply, Esc to cancel" } else if t.item.is_some() { "Enter to apply, Esc to cancel" } else { "Click outside or Ctrl+Enter to place, Esc to cancel" });
                return;
            }
            if d.sel.is_some() {
                let what = match d.sel.as_ref().unwrap() { Sel::Item(_, i) if i.kind == ItemKind::Image => "Picture selected", Sel::Item(..) => "Text selected", Sel::Annot(_, a) if a.subtype == AN_WIDGET => "Field selected", Sel::Annot(..) => "Markup selected" };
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
                Mode::Edit => {
                    if ui.selectable_label(self.pens.paragraphs, "Paragraphs").clicked() { self.pens.paragraphs = true; }
                    if ui.selectable_label(!self.pens.paragraphs, "Single lines").clicked() { self.pens.paragraphs = false; }
                    hint(ui, "Click text to change it. Drag text or pictures to move them.");
                }
                Mode::Link => hint(ui, "Drag a box over what should be clickable."),
                Mode::Crop => hint(ui, "Drag a box around the part to keep."),
                Mode::Measure => hint(ui, "Drag between two points. Shows real size on paper."),
                Mode::Snapshot => hint(ui, "Drag a box to copy that part as a picture."),
                Mode::Field(_) => hint(ui, "Drag a box where the field should go. Click a field to move or delete it. Choose Fill in to try it."),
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
                    if ui.button("Find private info").on_hover_text("Marks emails, phone numbers, Social Security numbers and card numbers").clicked() {
                        let k = d.redact_private();
                        self.toasts.push(Toast { text: if k == 0 { "Nothing found. Scanned pages need OCR first.".into() } else { format!("Marked {k}. Check every page yourself: automatic search can miss things.") }, bad: false, until: ui.input(|i| i.time) + 8. });
                    }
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
        let mut case = self.match_case;
        let Some(d) = self.doc() else { return };
        d.search_step(&ctx);
        let (mut all, mut mark) = (false, false);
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
            if !d.read_only {
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut d.search.with).hint_text("Replace with").desired_width(180.).margin(vec2(8., 6.)));
                all = ui.add_enabled(n > 0 && !d.searching(), egui::Button::new("Replace all")).clicked();
                ui.checkbox(&mut case, "Match case");
                mark = ui.add_enabled(n > 0 && !d.searching(), egui::Button::new("Mark to redact")).clicked();
            }
        });
        if all || mark {
            let t = d.finish_typing();
            if self.check(t).is_none() { return; }
        }
        let d = self.doc().unwrap();
        if all {
            let (a, b, n) = (d.search.text.clone(), d.search.with.clone(), d.sizes.len());
            let r = d.op(None, |p| p.replace_all(0..n, &a, &b, case));
            if let Some((k, sub)) = self.check(r) { self.say(format!("Replaced {k}.{}", if sub { " Some words needed a similar font." } else { "" })); }
        } else if mark {
            let k = d.redact_hits();
            self.tab = Tab::Protect;
            self.set_mode(Mode::Redact);
            self.say(format!("Marked {k}. Press Apply to remove them for good."));
        }
        self.match_case = case;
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
                Modal::Link { page, rect, url, to, web } => {
                    ui.heading("Add a link");
                    ui.horizontal(|ui| { ui.selectable_value(web, true, "Web address"); ui.selectable_value(web, false, "Page in this PDF"); });
                    let n = self.doc().map(|d| d.sizes.len()).unwrap_or(1);
                    if *web { ui.add(egui::TextEdit::singleline(url).hint_text("https://").desired_width(f32::INFINITY).margin(vec2(8., 8.))); } else { ui.add(egui::DragValue::new(to).range(1..=n)); }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!*web || !url.trim().is_empty(), theme::primary("Add link")).clicked() {
                            keep = false;
                            let u = url.trim();
                            let u = if u.contains("://") || u.starts_with("mailto:") { u.to_string() } else if u.contains('@') { format!("mailto:{u}") } else { format!("https://{u}") };
                            let t = if *web { structure::Target::Url(u) } else { structure::Target::Page(*to - 1) };
                            let (p, r) = (*page, *rect);
                            if let Some(r) = self.doc().map(|d| d.op(Some(p), |x| { let m = x.view_matrix(p)?.inv(); x.restructure(|y| structure::add_link(y, p, &m.rect(&r), &t)) })) { if self.check(r).is_some() { self.say("Link added. Use Select to try it."); } }
                        }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Crop { page, rect } => {
                    ui.heading("Crop to this box?");
                    ui.label("Cropping hides what’s outside, but it stays in the file. Use Redact to remove something for good.");
                    ui.horizontal(|ui| {
                        let one = ui.add(theme::primary("This page")).clicked();
                        let all = ui.button("All pages").clicked();
                        if one || all {
                            keep = false;
                            let (p, r) = (*page, *rect);
                            if let Some(r) = self.doc().map(|d| { let s = d.sizes.clone(); let (w, h) = s[p]; d.pages_op(|x| { for i in if all { 0..s.len() } else { p..p + 1 } { x.crop(i, r.x0, r.y0, w - r.x1, h - r.y1)?; } x.close_pages(); Ok(()) }) }) { self.check(r); }
                            self.mode = Mode::Select;
                        }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Field { page, rect, kind, name, options } => {
                    ui.heading("New field");
                    ui.add(egui::TextEdit::singleline(name).hint_text("Name (optional)").desired_width(f32::INFINITY).margin(vec2(8., 8.)));
                    if *kind == Field::Choice { ui.add(egui::TextEdit::multiline(options).hint_text("Choices, one per line").desired_rows(4).desired_width(f32::INFINITY).margin(vec2(8., 8.))); }
                    let list: Vec<String> = options.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
                    ui.horizontal(|ui| {
                        if ui.add_enabled(*kind != Field::Choice || !list.is_empty(), theme::primary("Add field")).clicked() {
                            keep = false;
                            let (p, r, k, n) = (*page, *rect, *kind, name.clone());
                            if let Some(r) = self.doc().map(|d| d.op(Some(p), |x| { let m = x.view_matrix(p)?.inv(); x.restructure(|y| structure::add_field(y, p, &m.rect(&r), k, &n, &list))?; x.enable_form(); Ok(()) })) { self.check(r); }
                        }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Bookmark { index, title } => {
                    ui.heading(if index.is_some() { "Rename bookmark" } else { "Bookmark this page" });
                    let r = ui.add(egui::TextEdit::singleline(title).desired_width(f32::INFINITY).margin(vec2(8., 8.)));
                    if ui.memory(|m| m.focused().is_none()) { r.request_focus(); }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if (ui.add_enabled(!title.trim().is_empty(), theme::primary("Save")).clicked() || enter) && !title.trim().is_empty() {
                            keep = false;
                            let (i, t) = (*index, title.trim().to_string());
                            if let Some(r) = self.doc().map(|d| { let p = d.page; d.op(None, |x| x.restructure(|y| match i { Some(i) => structure::rename_bookmark(y, i, &t), None => structure::add_bookmark(y, None, &t, p) })) }) { self.check(r); }
                        }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Info { v, facts } => {
                    ui.heading("Properties");
                    ui.label(RichText::new(facts.as_str()).color(theme::muted(ui)));
                    let ro = self.doc().is_some_and(|d| d.read_only);
                    egui::Grid::new("info").spacing([12., 8.]).show(ui, |ui| for (n, l) in ["Title", "Author", "Subject", "Keywords"].iter().enumerate() { ui.label(*l); ui.add_enabled(!ro, egui::TextEdit::singleline(&mut v[n]).desired_width(290.).margin(vec2(8., 6.))); ui.end_row(); });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!ro, theme::primary("Save")).clicked() { keep = false; let v = v.clone(); if let Some(r) = self.doc().map(|d| d.op(None, |x| x.restructure(|y| structure::set_info(y, &v)))) { self.check(r); } }
                        if ui.button("Cancel").clicked() { keep = false; }
                    });
                }
                Modal::Files(list) => {
                    ui.heading("Attachments");
                    if list.is_empty() { ui.label("No files are attached to this PDF."); }
                    let (id, ro) = self.doc().map(|d| (d.id, d.read_only)).unwrap_or((0, true));
                    for (n, (name, size)) in list.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(short(name, 30));
                            ui.label(RichText::new(tools::human(*size)).color(theme::muted(ui)));
                            if ui.button("Save a copy").clicked() { self.pick(Pick::SaveAttachment(id, n)); }
                            if ui.add_enabled(!ro, egui::Button::new(ic::TRASH)).clicked() { keep = false; if let Some(r) = self.doc().map(|d| d.op(None, |x| x.restructure(|y| structure::detach(y, n)))) { self.check(r); } }
                        });
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!ro, theme::primary("Attach a file")).clicked() { keep = false; self.pick(Pick::Attach); }
                        if ui.button("Close").clicked() { keep = false; }
                    });
                }
                Modal::About => {
                    ui.heading(format!("Pagewright {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Offline PDF editor and toolbox. Built on PDFium.");
                    ui.add_space(6.);
                    egui::Grid::new("keys").spacing([24., 6.]).show(ui, |ui| for (a, b) in [("Ctrl+O", "Open"), ("Ctrl+S, Ctrl+Shift+S", "Save, Save as"), ("Ctrl+Z, Ctrl+Y", "Undo, Redo"), ("Ctrl+F", "Find"), ("Ctrl+P", "Print"), ("Ctrl+wheel, Ctrl +/-", "Zoom"), ("Ctrl+W", "Close tab"), ("F5", "Present full screen"), ("Delete", "Remove what’s selected"), ("Esc", "Back to Select")] { ui.label(RichText::new(a).font(theme::semibold(13.))); ui.label(b); ui.end_row(); });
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
        if r.should_close() && (esc || !matches!(m, Modal::Sign { .. } | Modal::Note { .. } | Modal::Field { .. } | Modal::Info { .. })) { keep = false; self.after_save = None; }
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
        self.frame(ctx);
    }
}
impl App {
    fn frame(&mut self, ctx: &egui::Context) {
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
        if self.doc().is_some_and(|d| d.present) {
            if ctx.input(|i| i.key_pressed(Key::Escape)) { self.present(false); }
            let (a, keys) = (self.active, self.modal.is_none());
            if let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == a) {
                d.keys_on = keys;
                egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ctx, |ui| d.canvas(ui, &mut self.mode, &mut self.pens, &mut vec![]));
            }
            self.modals();
            return;
        }
        egui::TopBottomPanel::top("tabs").frame(bar(5)).show(ctx, |ui| self.tabs(ui));
        if self.doc().is_none() {
            egui::CentralPanel::default().show(ctx, |ui| if self.tool.is_some() { self.tool_page(ui) } else { self.home(ui) });
        } else {
            egui::TopBottomPanel::top("tools").frame(bar(4)).show(ctx, |ui| self.toolbar(ui));
            egui::TopBottomPanel::top("context").frame(bar(4)).show(ctx, |ui| self.context_bar(ui));
            if self.doc().is_some_and(|d| d.search.open) { egui::TopBottomPanel::top("find").frame(bar(5)).show(ctx, |ui| self.find_bar(ui)); }
            egui::TopBottomPanel::bottom("status").frame(bar(3)).show(ctx, |ui| self.status(ui));
            if self.ask.open { egui::SidePanel::right("ask").frame(bar(8)).resizable(false).exact_width(320.).show(ctx, |ui| self.ask_panel(ui)); }
            let mut acts = vec![];
            let dark = self.dark;
            let a = self.active;
            let keys_on = self.modal.is_none();
            let mut mark = None;
            if let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == a) {
                d.keys_on = keys_on;
                if !d.grid && d.side != Side::None {
                    egui::SidePanel::left("side").frame(bar(6)).resizable(false).exact_width(if d.side == Side::Pages { 184. } else { 260. }).show(ctx, |ui| {
                        match d.side {
                            Side::Pages => d.thumbnails(ui, false, &mut acts),
                            Side::Comments => {
                                d.comments_step(ctx);
                                ui.label(RichText::new("Comments and markups").font(theme::semibold(14.)));
                                let mut go = None;
                                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                                    if d.comments.is_empty() { ui.label(RichText::new("None yet.").color(theme::muted(ui))); }
                                    for (p, a) in &d.comments {
                                        let kind = match a.subtype { AN_TEXT => "Note", AN_HIGHLIGHT => "Highlight", AN_UNDERLINE => "Underline", AN_STRIKE => "Strikeout", AN_STAMP => "Drawing or stamp", _ => "Markup" };
                                        let t = format!("Page {}  ·  {kind}{}{}", p + 1, if a.contents.is_empty() { "" } else { "\n" }, short(a.contents.trim(), 120));
                                        if ui.add(egui::Button::new(t).wrap().min_size(vec2(ui.available_width(), 0.))).clicked() { go = Some((*p, a.rect.y0)); }
                                    }
                                });
                                if let Some((p, y)) = go { d.show(p, y); }
                            }
                            _ => {
                                if ui.add_enabled(!d.read_only, egui::Button::new(format!("{}  Bookmark this page", ic::PLUS))).clicked() { mark = Some(Modal::Bookmark { index: None, title: format!("Page {}", d.page + 1) }); }
                                let (mut go, mut del) = (None, None);
                                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| for (n, o) in d.outline.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.add_space(o.depth as f32 * 14.);
                                        let r = ui.add(egui::Button::new(short(&o.title, 60)).frame(false).wrap_mode(egui::TextWrapMode::Extend));
                                        if r.clicked() { go = o.page; }
                                        if !d.read_only { r.context_menu(|ui| {
                                            if ui.button("Rename").clicked() { mark = Some(Modal::Bookmark { index: Some(n), title: o.title.clone() }); ui.close_menu(); }
                                            if ui.button("Delete").clicked() { del = Some(n); ui.close_menu(); }
                                        }); }
                                    });
                                });
                                if d.outline.is_empty() { ui.label(RichText::new("No bookmarks yet.").color(theme::muted(ui))); }
                                if let Some(p) = go { d.go(p); }
                                if let Some(n) = del { if let Err(e) = d.op(None, |x| x.restructure(|y| structure::delete_bookmark(y, n))) { acts.push(Act::Fail(cli::explain(&e))); } }
                            }
                        }
                    });
                }
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::canvas(dark))).show(ctx, |ui| {
                    if d.grid { d.thumbnails(ui, true, &mut acts); } else { d.canvas(ui, &mut self.mode, &mut self.pens, &mut acts); }
                });
            }
            if mark.is_some() { self.modal = mark; }
            for x in acts {
                match x {
                    Act::Link(page, rect) => self.modal = Some(Modal::Link { page, rect, url: String::new(), to: 1, web: true }),
                    Act::Crop(page, rect) => self.modal = Some(Modal::Crop { page, rect }),
                    Act::Field(page, rect, kind) => self.modal = Some(Modal::Field { page, rect, kind, name: String::new(), options: String::new() }),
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
