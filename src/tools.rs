//! The toolbox: each tool takes files and options and writes new files. Originals are never changed.
use crate::engine::*;
use crate::geom::*;
use crate::{export, surgery};
use anyhow::{anyhow, bail, Context, Result};
use image::{DynamicImage, ImageDecoder, RgbImage};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, PartialEq)]
pub enum Opt {
    /// key, label, default, choices (value, label)
    Choice(&'static str, &'static str, &'static [(&'static str, &'static str)]),
    Text(&'static str, &'static str, &'static str, &'static str),
    Num(&'static str, &'static str, f64, f64, f64),
    Pass(&'static str, &'static str),
    /// key, label, extension
    File(&'static str, &'static str, &'static [&'static str]),
    Font(&'static str, &'static str),
    Color(&'static str, &'static str, &'static str),
}
#[derive(Clone, Copy, PartialEq)]
pub enum Takes {
    /// Any number of PDFs, combined into one result
    Pdfs,
    /// Any number of PDFs, each handled separately
    EachPdf,
    TwoPdfs,
    Images,
    Office,
    Nothing,
}
#[derive(Clone, Copy, PartialEq)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub group: usize,
    pub takes: Takes,
    pub opts: &'static [Opt],
}
pub const GROUPS: [&str; 5] = ["Organize", "Optimize", "Convert to PDF", "Convert from PDF", "Finish and protect"];
pub const IMG_EXT: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff"];
pub const OFFICE_EXT: &[&str] = &["doc", "docx", "odt", "rtf", "txt", "ppt", "pptx", "odp", "xls", "xlsx", "ods", "csv", "html", "htm"];

const FONT: Opt = Opt::Font("font", "Font");
const LOOK: Opt = Opt::Choice("look", "Font style", &[("regular", "Regular"), ("bold", "Bold"), ("italic", "Italic"), ("bolditalic", "Bold italic")]);
const LOOK_BOLD: Opt = Opt::Choice("look", "Font style", &[("bold", "Bold"), ("regular", "Regular"), ("italic", "Italic"), ("bolditalic", "Bold italic")]);
pub const PAGES: Opt = Opt::Text("pages", "Page range", "", "All pages, or e.g. 1-3, 7, 10-");
const SHEET: Opt = Opt::Choice("sheet", "Paper", &[("letter", "Letter"), ("a4", "A4"), ("legal", "Legal"), ("a3", "A3"), ("a5", "A5")]);
pub const TOOLS: &[Tool] = &[
    Tool { id: "merge", name: "Merge PDF", about: "Join files in any order", group: 0, takes: Takes::Pdfs, opts: &[] },
    Tool { id: "split", name: "Split PDF", about: "One file into several", group: 0, takes: Takes::EachPdf, opts: &[
        Opt::Choice("mode", "Split", &[("every", "Every so many pages"), ("ranges", "By page ranges")]),
        Opt::Num("every", "Pages per file", 1., 1., 5000.),
        Opt::Text("ranges", "Ranges", "", "One file per range, e.g. 1-3, 4-10") ] },
    Tool { id: "extract", name: "Extract pages", about: "Keep the pages you pick", group: 0, takes: Takes::EachPdf, opts: &[Opt::Text("pages", "Pages to keep", "", "e.g. 1-3, 7, 10-")] },
    Tool { id: "remove", name: "Remove pages", about: "Delete pages you pick", group: 0, takes: Takes::EachPdf, opts: &[Opt::Text("pages", "Pages to remove", "", "e.g. 2, 5-6")] },
    Tool { id: "rotate", name: "Rotate PDF", about: "Turn pages upright", group: 0, takes: Takes::EachPdf, opts: &[
        Opt::Choice("angle", "Turn", &[("90", "90° right"), ("180", "180°"), ("270", "90° left")]), PAGES] },
    Tool { id: "nup", name: "Pages per sheet", about: "Or a fold-over booklet", group: 0, takes: Takes::EachPdf, opts: &[
        Opt::Choice("layout", "Layout", &[("2", "2 per sheet"), ("4", "4 per sheet"), ("6", "6 per sheet"), ("9", "9 per sheet"), ("booklet", "Booklet (print both sides, fold)")]), SHEET] },
    Tool { id: "resize", name: "Resize pages", about: "Letter, A4, A3 and more", group: 0, takes: Takes::EachPdf, opts: &[SHEET] },
    Tool { id: "compress", name: "Compress PDF", about: "Make the file smaller", group: 1, takes: Takes::EachPdf, opts: &[
        Opt::Choice("level", "Strength", &[("balanced", "Balanced (150 dpi)"), ("light", "Light (200 dpi, best quality)"), ("strong", "Strong (96 dpi, smallest)")])] },
    Tool { id: "repair", name: "Repair PDF", about: "Rebuild a damaged file", group: 1, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "ocr", name: "OCR PDF", about: "Make scans searchable", group: 1, takes: Takes::EachPdf, opts: &[
        Opt::Text("lang", "Language", "eng", "Tesseract code, e.g. eng, spa, eng+fra"),
        Opt::Choice("which", "Pages", &[("scans", "Only pages without text"), ("all", "Every page")])] },
    Tool { id: "img2pdf", name: "Images to PDF", about: "JPG, PNG, WebP, TIFF", group: 2, takes: Takes::Images, opts: &[
        Opt::Choice("size", "Page size", &[("fit", "Same as picture"), ("letter", "Letter"), ("a4", "A4")]),
        Opt::Num("margin", "Margin (points)", 0., 0., 144.)] },
    Tool { id: "office2pdf", name: "Office to PDF", about: "Word, Excel and more", group: 2, takes: Takes::Office, opts: &[] },
    Tool { id: "pdf2img", name: "PDF to images", about: "Pages as JPG or PNG", group: 3, takes: Takes::EachPdf, opts: &[
        Opt::Choice("format", "Format", &[("jpg", "JPG"), ("png", "PNG")]), Opt::Num("dpi", "Resolution (dpi)", 150., 36., 600.), PAGES] },
    Tool { id: "pdf2word", name: "PDF to Word", about: "Editable text, pictures", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "pdf2excel", name: "PDF to Excel", about: "Tables into cells", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "pdf2ppt", name: "PDF to PowerPoint", about: "One picture per slide", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "pdf2text", name: "PDF to text", about: "Plain text, nothing else", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "pdf2html", name: "PDF to HTML", about: "A simple web page", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "pdf2csv", name: "PDF to CSV", about: "Tables as plain data", group: 3, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "protect", name: "Protect PDF", about: "Lock with a password", group: 4, takes: Takes::EachPdf, opts: &[
        Opt::Pass("new_password", "Password to open"), Opt::Pass("confirm", "Type it again"),
        Opt::Choice("limit", "Without the owner password", &[("none", "No limits"), ("edit", "No changes"), ("copy", "No changes or copying"), ("all", "No changes, copying or printing")]),
        Opt::Pass("owner", "Owner password (for limits)")] },
    Tool { id: "certsign", name: "Certificate sign", about: "Sign with a digital ID", group: 4, takes: Takes::EachPdf, opts: &[
        Opt::File("id", "Digital ID", &["p12", "pfx"]), Opt::Pass("id_password", "ID password"),
        Opt::Text("reason", "Reason", "", "Optional, e.g. I approve this"), Opt::Text("place", "Location", "", "Optional"),
        Opt::Choice("show", "Signature box", &[("yes", "On the last page"), ("no", "Invisible")])] },
    Tool { id: "makeid", name: "Create digital ID", about: "For certificate signing", group: 4, takes: Takes::Nothing, opts: &[
        Opt::Text("name", "Your name", "", ""), Opt::Text("email", "Email", "", "Optional"), Opt::Pass("new_password", "New password"), Opt::Pass("confirm", "Type it again")] },
    Tool { id: "unlock", name: "Unlock PDF", about: "Remove its password", group: 4, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "watermark", name: "Watermark", about: "Text across every page", group: 4, takes: Takes::EachPdf, opts: &[
        Opt::Text("text", "Text", "CONFIDENTIAL", ""), FONT, LOOK_BOLD, Opt::Color("color", "Font color", "#B03030"),
        Opt::Num("opacity", "Opacity (%)", 20., 5., 100.),
        Opt::Choice("angle", "Direction", &[("45", "Diagonal"), ("0", "Straight")]),
        Opt::Choice("layer", "Place", &[("over", "Over the page"), ("under", "Behind the page")]), PAGES] },
    Tool { id: "number", name: "Page numbers", about: "Numbers on every page", group: 4, takes: Takes::EachPdf, opts: &[
        Opt::Choice("pos", "Position", &[("bc", "Bottom center"), ("br", "Bottom right"), ("bl", "Bottom left"), ("tc", "Top center"), ("tr", "Top right"), ("tl", "Top left")]),
        Opt::Choice("format", "Format", &[("{n}", "1"), ("{n} / {t}", "1 / 10"), ("Page {n} of {t}", "Page 1 of 10")]),
        FONT, LOOK, Opt::Num("size", "Font size", 11., 4., 144.), Opt::Color("color", "Font color", "#141414"), PAGES, Opt::Num("start", "First number", 1., 0., 99999.)] },
    Tool { id: "header", name: "Header and footer", about: "Also Bates numbering", group: 4, takes: Takes::EachPdf, opts: &[
        PAGES, FONT, LOOK, Opt::Num("size", "Font size", 10., 4., 144.), Opt::Color("color", "Font color", "#141414"),
        Opt::Text("tl", "Top left", "", ""), Opt::Text("tc", "Top center", "", ""), Opt::Text("tr", "Top right", "", ""),
        Opt::Text("bl", "Bottom left", "", ""), Opt::Text("bc", "Bottom center", "", ""), Opt::Text("br", "Bottom right", "", ""),
        Opt::Num("first", "First page number", 1., 0., 99999.), Opt::Num("start", "Bates start", 1., 0., 99999999.), Opt::Num("digits", "Bates digits", 6., 1., 12.)] },
    Tool { id: "crop", name: "Crop PDF", about: "Trim the page margins", group: 4, takes: Takes::EachPdf, opts: &[
        Opt::Num("left", "Left (points)", 36., 0., 2000.), Opt::Num("top", "Top (points)", 36., 0., 2000.),
        Opt::Num("right", "Right (points)", 36., 0., 2000.), Opt::Num("bottom", "Bottom (points)", 36., 0., 2000.), PAGES] },
    Tool { id: "flatten", name: "Flatten PDF", about: "Lock in form answers", group: 4, takes: Takes::EachPdf, opts: &[] },
    Tool { id: "compare", name: "Compare PDFs", about: "See changes in red", group: 1, takes: Takes::TwoPdfs, opts: &[] },
    Tool { id: "clean", name: "Remove metadata", about: "Strip author, app info", group: 4, takes: Takes::EachPdf, opts: &[] },
];
pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}
/// Starting value for every option.
pub fn defaults(t: &Tool) -> BTreeMap<String, String> {
    t.opts.iter().map(|o| match o {
        Opt::Choice(k, _, c) => (k.to_string(), c[0].0.to_string()),
        Opt::Text(k, _, d, _) | Opt::Color(k, _, d) => (k.to_string(), d.to_string()),
        Opt::Num(k, _, d, _, _) => (k.to_string(), d.to_string()),
        Opt::Pass(k, _) | Opt::File(k, ..) => (k.to_string(), String::new()),
        Opt::Font(k, _) => (k.to_string(), "Helvetica".into()),
    }).collect()
}

/// "1-3, 7, 10-" to zero-based indexes, in the order written. Empty means every page.
/// A final "even" or "odd" keeps only those page numbers.
pub fn parse_pages(s: &str, n: usize) -> Result<Vec<usize>> {
    Ok(parse_subset(s, n)?.0.into_iter().map(|p| p.1).collect())
}
/// Split "2-10 even" into the range and its subset word.
pub fn split_subset(s: &str) -> (&str, &'static str) {
    let t = s.trim();
    for k in ["even", "odd"] {
        if t.len() >= k.len() && t.is_char_boundary(t.len() - k.len()) && t[t.len() - k.len()..].eq_ignore_ascii_case(k) {
            return (t[..t.len() - k.len()].trim(), k);
        }
    }
    (t, "")
}
/// Kept pages as (place in the whole range, page), and the range's length. Page numbering uses
/// the place, so even-only numbers run 2, 4, 6 and not 1, 2, 3.
pub fn parse_subset(s: &str, n: usize) -> Result<(Vec<(usize, usize)>, usize)> {
    let (range, sub) = split_subset(s);
    let all: Vec<usize> = if range.is_empty() { (0..n).collect() } else { parse_ranges(range, n)?.concat() };
    let len = all.len();
    let v: Vec<(usize, usize)> = all.into_iter().enumerate().filter(|(_, p)| match sub { "even" => p % 2 == 1, "odd" => p % 2 == 0, _ => true }).collect();
    if v.is_empty() && n > 0 {
        bail!("There are no {sub} pages in that range.");
    }
    Ok((v, len))
}
pub fn parse_ranges(s: &str, n: usize) -> Result<Vec<Vec<usize>>> {
    let mut out = vec![];
    for part in s.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let num = |t: &str, d: usize| -> Result<usize> {
            let t = t.trim();
            if t.is_empty() { Ok(d) } else { t.parse().map_err(|_| anyhow!("“{part}” is not a page or range. Try something like 1-3, 7.")) }
        };
        let (a, b) = match part.split_once(['-', '–']) {
            Some((a, b)) => (num(a, 1)?, num(b, n)?),
            None => { let a = num(part, 1)?; (a, a) }
        };
        if a < 1 || b < 1 || a > n || b > n {
            bail!("“{part}” is outside this PDF, which has {n} page{}.", if n == 1 { "" } else { "s" });
        }
        out.push(if a <= b { (a - 1..b).collect() } else { (b - 1..a).rev().collect() });
    }
    if out.is_empty() {
        bail!("Enter which pages you want.");
    }
    Ok(out)
}
pub fn parse_color(s: &str) -> Rgb {
    let h = s.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0);
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// A path that does not exist yet, so nothing is ever overwritten.
pub fn fresh(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let dot = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    (1..).map(|k| dir.join(if k == 1 { format!("{stem}{dot}") } else { format!("{stem} ({k}){dot}") })).find(|p| !p.exists()).unwrap()
}
/// Write to a temporary file first so a failure cannot leave a half-written PDF behind.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    // Follow symlinks so saving does not replace the link itself.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.{}.part", path.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let r = std::fs::write(&tmp, data).and_then(|_| {
        if let Ok(m) = std::fs::metadata(&path) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        std::fs::rename(&tmp, &path)
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.with_context(|| format!("Could not save {}", path.display()))
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Scratch> {
        let d = std::env::temp_dir().join(format!("pagewright-{}-{:08x}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir(&d)?;
        Ok(Scratch(d))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.stdin(std::process::Stdio::null())
}
fn locate(names: &[&str], windows: &[&str]) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".com"] } else { &[""] };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut v = vec![];
    for d in std::env::split_paths(&path) {
        for n in names {
            v.extend(exts.iter().map(|e| d.join(format!("{n}{e}"))));
        }
    }
    if cfg!(windows) {
        v.extend(windows.iter().map(PathBuf::from));
    }
    v.into_iter().find(|p| p.is_file())
}
pub fn tesseract() -> Option<PathBuf> {
    locate(&["tesseract"], &[r"C:\Program Files\Tesseract-OCR\tesseract.exe"])
}
pub fn libreoffice() -> Option<PathBuf> {
    locate(&["soffice", "libreoffice"], &[r"C:\Program Files\LibreOffice\program\soffice.com", r"C:\Program Files (x86)\LibreOffice\program\soffice.com"])
}
/// Shown up front when a tool needs a program that is not installed.
pub fn missing(id: &str) -> Option<&'static str> {
    match id {
        "ocr" if tesseract().is_none() => Some(if cfg!(windows) { "OCR needs the free Tesseract program. In a terminal: winget install UB-Mannheim.TesseractOCR" } else { "OCR needs Tesseract. On CachyOS or Arch: sudo pacman -S tesseract tesseract-data-eng" }),
        "office2pdf" if libreoffice().is_none() => Some(if cfg!(windows) { "This needs LibreOffice. In a terminal: winget install TheDocumentFoundation.LibreOffice" } else { "This needs LibreOffice. On CachyOS or Arch: sudo pacman -S libreoffice-fresh" }),
        _ => None,
    }
}

pub enum Event {
    Progress(f64, String),
    Output(PathBuf),
    Note(String),
}

pub fn run(id: &str, inputs: &[PathBuf], out: Option<&Path>, o: &BTreeMap<String, String>, emit: &mut dyn FnMut(Event)) -> Result<()> {
    let tool = find(id).ok_or_else(|| anyhow!("There is no tool called “{id}”."))?;
    let mut opts = defaults(tool);
    opts.extend(o.clone());
    let get = |k: &str| opts.get(k).map(String::as_str).unwrap_or("");
    let num = |k: &str| get(k).parse::<f64>().map_err(|_| anyhow!("“{}” is not a number.", get(k)));
    let pw = Some(get("password")).filter(|p| !p.is_empty());
    if tool.takes == Takes::Nothing {
        if o.contains_key("confirm") && get("confirm") != get("new_password") { bail!("The two passwords do not match."); }
        let id = crate::cert::create(get("name"), get("email"), get("new_password"))?;
        let dir = out.map(Path::to_path_buf).or_else(dirs::document_dir).or_else(dirs::home_dir).unwrap_or_default();
        std::fs::create_dir_all(&dir)?;
        let safe: String = get("name").trim().chars().filter(|c| c.is_alphanumeric() || " -_.".contains(*c)).collect();
        let p = fresh(&dir, &format!("{safe} digital ID"), "p12");
        write_atomic(&p, &id)?;
        emit(Event::Output(p));
        emit(Event::Note("Keep this file and its password safe. Because you made it yourself, other people’s PDF apps will show your name as “not verified” until they choose to trust it.".into()));
        return Ok(());
    }
    if inputs.is_empty() {
        bail!("Add a file first.");
    }
    if let Some(m) = missing(id) {
        bail!(m);
    }
    let dir_for = |p: &Path| out.map(Path::to_path_buf).unwrap_or_else(|| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf());
    if let Some(d) = out {
        std::fs::create_dir_all(d)?;
    }
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let count = inputs.len() as f64;
    let face = || -> Result<Style> {
        Ok(Style { family: crate::fonts::by_name(get("font"))?, bold: get("look").starts_with("bold"), italic: get("look").ends_with("italic"), size: get("size").parse().unwrap_or(100.), color: parse_color(get("color")) })
    };
    let mut bates = get("start").parse::<f64>().unwrap_or(1.) as u64;
    let sheet = match get("sheet") { "a4" => (595.28, 841.89), "legal" => (612., 1008.), "a3" => (841.89, 1190.55), "a5" => (419.53, 595.28), _ => (612., 792.) };

    match tool.takes {
        Takes::Pdfs => {
            let d = Pdf::new()?;
            for (k, f) in inputs.iter().enumerate() {
                emit(Event::Progress(k as f64 / count, format!("Adding {}", stem(f))));
                let s = Pdf::open_rw(f, pw).with_context(|| f.display().to_string())?;
                let had_form = s.settle_form()?;
                d.import(&s, &(0..s.page_count()).collect::<Vec<_>>(), d.page_count())?;
                if had_form {
                    emit(Event::Note(format!("{} is a fillable form. Its answers were kept, but the fields can no longer be filled in the result.", stem(f))));
                }
            }
            let p = fresh(&dir_for(&inputs[0]), &format!("{} merged", stem(&inputs[0])), "pdf");
            write_atomic(&p, &d.save()?)?;
            emit(Event::Output(p));
            return Ok(());
        }
        Takes::TwoPdfs => {
            if inputs.len() != 2 {
                bail!("Choose exactly two PDFs: the old version, then the new one.");
            }
            return compare(&inputs[0], &inputs[1], pw, &fresh(&dir_for(&inputs[1]), &format!("{} compared", stem(&inputs[1])), "pdf"), emit);
        }
        Takes::Images => {
            let d = Pdf::new()?;
            for (k, f) in inputs.iter().enumerate() {
                emit(Event::Progress(k as f64 / count, format!("Adding {}", stem(f))));
                let (img, jpg) = load_image(f)?;
                let m = num("margin")?;
                let (iw, ih) = (img.width() as f64, img.height() as f64);
                let (w, h) = match get("size") {
                    "fit" => { let z = 0.75f64.min(1400. / iw.max(ih)); (iw * z + 2. * m, ih * z + 2. * m) }
                    s => { let (a, b) = if s == "a4" { (595.28, 841.89) } else { (612., 792.) }; if iw > ih { (b, a) } else { (a, b) } }
                };
                let z = ((w - 2. * m) / iw).min((h - 2. * m) / ih);
                let (dw, dh) = (iw * z, ih * z);
                let n = d.page_count();
                d.insert_blank(n, w, h)?;
                d.add_image_new_page(n, &img, jpg.as_deref(), &Rect::new((w - dw) / 2., (h - dh) / 2., (w + dw) / 2., (h + dh) / 2.))?;
                d.close_pages();
            }
            let p = fresh(&dir_for(&inputs[0]), &stem(&inputs[0]), "pdf");
            let data = d.save()?;
            let data = surgery::compress(&data, surgery::Preset { dpi: 1e6, quality: 92 }, 1400., &mut |_| {}).ok().flatten().unwrap_or(data);
            write_atomic(&p, &data)?;
            emit(Event::Output(p));
            return Ok(());
        }
        Takes::Office => {
            for (k, f) in inputs.iter().enumerate() {
                emit(Event::Progress(k as f64 / count, format!("Converting {}", stem(f))));
                let t = Scratch::new()?;
                let prof = t.0.join("profile").to_string_lossy().replace('\\', "/");
                let slash = if prof.starts_with('/') { "" } else { "/" };
                let r = quiet(Command::new(libreoffice().unwrap()).arg(format!("-env:UserInstallation=file://{slash}{prof}")).args(["--headless", "--convert-to", "pdf", "--outdir"]).arg(&t.0).arg(std::path::absolute(f)?)).output()?;
                let made = t.0.join(format!("{}.pdf", stem(f)));
                if !made.exists() {
                    bail!("LibreOffice could not convert {}. {}", f.display(), String::from_utf8_lossy(&r.stderr).trim());
                }
                let p = fresh(&dir_for(f), &stem(f), "pdf");
                write_atomic(&p, &std::fs::read(made)?)?;
                emit(Event::Output(p));
            }
            return Ok(());
        }
        Takes::EachPdf | Takes::Nothing => {}
    }

    for (k, f) in inputs.iter().enumerate() {
        let name = stem(f);
        let dir = dir_for(f);
        emit(Event::Progress(k as f64 / count, name.clone()));
        let mut step = |x: f64| emit(Event::Progress((k as f64 + x) / count, name.clone()));
        let ctx = || f.display().to_string();
        let mut done: Vec<(String, &str, Vec<u8>)> = vec![];
        let mut notes: Vec<String> = vec![];

        if id == "repair" {
            let data = std::fs::read(f).with_context(ctx)?;
            let mut tried = Pdf::load(std::sync::Arc::new(data.clone()), pw);
            if tried.as_ref().is_err_and(|e| e.to_string() != ERR_PASSWORD) {
                // The index at the end is gone: point PDFium at the catalog and let it rebuild.
                if let Some(r) = catalog_ref(&data) {
                    let mut v = data.clone();
                    v.extend(format!("\ntrailer\n<< /Root {r} 0 R >>\nstartxref\n0\n%%EOF\n").bytes());
                    tried = Pdf::load(std::sync::Arc::new(v), pw);
                }
            }
            let fixed = match tried {
                Ok(p) if p.restricted() => bail!(ERR_RESTRICTED),
                Ok(p) if p.page_count() > 0 => p.save()?,
                Err(e) if e.to_string() == ERR_PASSWORD => return Err(e),
                _ => {
                    let mut d = lopdf::Document::load_mem(&data).map_err(|_| anyhow!("{name} is too damaged to repair."))?;
                    let mut v = vec![];
                    d.save_to(&mut v)?;
                    v
                }
            };
            let pages = Pdf::load(std::sync::Arc::new(fixed.clone()), None).map(|p| p.page_count()).unwrap_or(0);
            if pages == 0 {
                bail!("{name} is too damaged to repair.");
            }
            notes.push(format!("Recovered {pages} page{}.", if pages == 1 { "" } else { "s" }));
            done.push((format!("{name} repaired"), "pdf", fixed));
        } else {
            let mut d = Pdf::open_rw(f, pw).with_context(ctx)?;
            let n = d.page_count();
            let pages = || parse_pages(get("pages"), n);
            if matches!(id, "split" | "extract") && d.settle_form()? {
                notes.push(format!("{name} is a fillable form. Its answers were kept, but the fields can no longer be filled in the result."));
            }
            match id {
                "split" => {
                    let sets = if get("mode") == "ranges" { parse_ranges(get("ranges"), n)? } else {
                        (0..n).collect::<Vec<_>>().chunks(num("every")?.max(1.) as usize).map(|c| c.to_vec()).collect()
                    };
                    let total = sets.len() as f64;
                    for (j, s) in sets.iter().enumerate() {
                        step(j as f64 / total);
                        let label = if s.len() == 1 { format!("page {}", s[0] + 1) } else { format!("pages {}-{}", s[0] + 1, s[s.len() - 1] + 1) };
                        done.push((format!("{name} {label}"), "pdf", d.extract(s)?));
                    }
                }
                "extract" => {
                    if get("pages").trim().is_empty() { bail!("Enter which pages to keep."); }
                    done.push((format!("{name} extracted"), "pdf", d.extract(&pages()?)?));
                }
                "remove" => {
                    if get("pages").trim().is_empty() { bail!("Enter which pages to remove."); }
                    d.delete_pages(&pages()?)?;
                    done.push((format!("{name} trimmed"), "pdf", surgery::purge_deleted(&d.save()?)?));
                }
                "rotate" => {
                    d.rotate(&pages()?, num("angle")? as i32 / 90)?;
                    done.push((format!("{name} rotated"), "pdf", d.save()?));
                }
                "compress" => {
                    let p = match get("level") { "light" => (200., 85), "strong" => (96., 55), _ => (150., 75) };
                    let side = (0..n).map(|i| { let s = d.page_size(i); s.0.max(s.1) }).fold(0., f64::max);
                    let orig = if d.is_encrypted() { d.save()? } else { d.raw().to_vec() };
                    match surgery::compress(&orig, surgery::Preset { dpi: p.0, quality: p.1 }, side, &mut step)? {
                        Some(v) => {
                            notes.push(format!("{}: {} → {} ({}% smaller)", name, human(orig.len()), human(v.len()), 100 - v.len() * 100 / orig.len().max(1)));
                            done.push((format!("{name} compressed"), "pdf", v));
                        }
                        None => notes.push(format!("{name} is already as small as this tool can make it, so no new file was saved.")),
                    }
                }
                "ocr" => {
                    let t = Scratch::new()?;
                    let mut layers = vec![];
                    for i in 0..n {
                        step(i as f64 / n as f64);
                        if get("which") != "all" && d.text(i)?.trim().chars().count() > 8 { continue; }
                        let (png, base) = (t.0.join("p.png"), t.0.join("o"));
                        d.render_rgb(i, 300.)?.save(&png)?;
                        let lang = get("lang");
                        if !lang.chars().all(|c| c.is_ascii_alphanumeric() || "+_".contains(c)) || lang.is_empty() { bail!("“{lang}” is not a language code."); }
                        let r = quiet(Command::new(tesseract().unwrap()).arg(&png).arg(&base).args(["-l", lang, "--dpi", "300", "-c", "textonly_pdf=1", "pdf"])).output()?;
                        if !r.status.success() { bail!("OCR failed: {}", String::from_utf8_lossy(&r.stderr).trim()); }
                        layers.push((i, Pdf::open(&t.0.join("o.pdf"), None)?));
                        d.trim_pages(4);
                    }
                    let hit = layers.len();
                    if hit == 0 { notes.push(format!("{name} already has text on every page, so no new file was saved.")); } else {
                        d.overlay(&layers)?;
                        notes.push(format!("Added searchable text to {hit} of {n} pages."));
                        done.push((format!("{name} searchable"), "pdf", d.save()?));
                    }
                }
                "pdf2img" => {
                    d.enable_form();
                    let list = pages()?;
                    let target = if list.len() > 1 { let t = fresh(&dir, &format!("{name} images"), ""); std::fs::create_dir(&t)?; t } else { dir.clone() };
                    let png = get("format") == "png";
                    for (j, i) in list.iter().enumerate() {
                        step(j as f64 / list.len() as f64);
                        let img = DynamicImage::ImageRgb8(d.render_rgb(*i, num("dpi")?.clamp(10., 1200.))?);
                        let v = if png { let mut v = vec![]; img.write_to(&mut std::io::Cursor::new(&mut v), image::ImageFormat::Png)?; v } else { surgery::jpeg(&img, 90)? };
                        write_atomic(&fresh(&target, &format!("{name} page {}", i + 1), get("format")), &v)?;
                    }
                    let o = if list.len() > 1 { target } else { fresh_last(&dir, &format!("{name} page {}", list[0] + 1), get("format")) };
                    emit(Event::Output(o));
                }
                "pdf2word" => { let v = export::docx(&d, &mut step)?; done.push((name.clone(), "docx", v)); }
                "pdf2excel" => { let v = export::xlsx(&d, &mut step)?; done.push((name.clone(), "xlsx", v)); }
                "pdf2ppt" => { d.enable_form(); let v = export::pptx(&d, &mut step)?; done.push((name.clone(), "pptx", v)); }
                "pdf2text" => {
                    let mut s = String::new();
                    for i in 0..n { s += &d.text(i)?; s += "\n\n"; }
                    if s.trim().is_empty() { notes.push(format!("{name} has no text. If it is a scan, run OCR PDF first.")); } else { done.push((name.clone(), "txt", s.into_bytes())); }
                }
                "protect" => {
                    if opts.contains_key("confirm") && o.contains_key("confirm") && get("confirm") != get("new_password") { bail!("The two passwords do not match."); }
                    let (user, owner, all) = (get("new_password"), get("owner"), lopdf::Permissions::all());
                    let (edit, copy) = (lopdf::Permissions::MODIFIABLE | lopdf::Permissions::ANNOTABLE | lopdf::Permissions::FILLABLE | lopdf::Permissions::ASSEMBLABLE, lopdf::Permissions::COPYABLE | lopdf::Permissions::COPYABLE_FOR_ACCESSIBILITY);
                    let allow = match get("limit") {
                        "edit" => all - edit,
                        "copy" => all - edit - copy,
                        "all" => all - edit - copy - lopdf::Permissions::PRINTABLE - lopdf::Permissions::PRINTABLE_IN_HIGH_QUALITY,
                        _ => all,
                    };
                    let data = if get("limit") == "none" { surgery::encrypt(&d.save()?, user)? } else {
                        if owner.is_empty() { bail!("Limits need an owner password, which is what lifts them again."); }
                        if owner == user { bail!("Use a different owner password, or the limits would not apply to anyone."); }
                        notes.push("Well-behaved PDF apps respect these limits, but they are not a hard lock. Only the password to open truly protects the content.".into());
                        surgery::lock(&d.save()?, user, owner, allow)?
                    };
                    done.push((format!("{name} protected"), "pdf", data));
                }
                "unlock" => {
                    if !d.is_encrypted() { notes.push(format!("{name} is not locked.")); } else { done.push((format!("{name} unlocked"), "pdf", d.save()?)); }
                }
                "watermark" => {
                    let t = get("text").trim().to_string();
                    if t.is_empty() { bail!("Enter the watermark text."); }
                    let deg = num("angle")?;
                    let mut labels = vec![];
                    for i in pages()? {
                        let (w, h) = d.page_size(i);
                        let deg = if deg == 0. { 0. } else { h.atan2(w).to_degrees() };
                        let mut st = Style { size: 100., ..face()? };
                        let span = if deg == 0. { w * 0.8 } else { w.hypot(h) * 0.68 };
                        st.size = (100. * span / d.text_width(&t, &st).max(1.)).min(w.min(h) / 4.);
                        labels.push((i, Label { at: pt(w / 2., h / 2.), text: t.clone(), style: st, deg, alpha: (num("opacity")? * 2.55) as u8 }));
                    }
                    d.add_labels(&labels, get("layer") == "under")?;
                    done.push((format!("{name} watermarked"), "pdf", d.save()?));
                }
                "number" => {
                    let (list, len) = parse_subset(get("pages"), n)?;
                    let (start, st, pos) = (num("start")? as usize, face()?, get("pos"));
                    let last = start + len - 1;
                    let mut labels = vec![];
                    for (j, i) in &list {
                        let t = get("format").replace("{n}", &(start + j).to_string()).replace("{t}", &last.to_string());
                        let (w, h) = d.page_size(*i);
                        let half = d.text_width(&t, &st) / 2.;
                        let x = match pos.chars().nth(1) { Some('l') => 36. + half, Some('r') => w - 36. - half, _ => w / 2. };
                        let y = if pos.starts_with('t') { 22.5 + st.size / 2. } else { h - 22.5 - st.size / 2. };
                        labels.push((*i, Label { at: pt(x, y), text: t, style: st, deg: 0., alpha: 255 }));
                    }
                    d.add_labels(&labels, false)?;
                    done.push((format!("{name} numbered"), "pdf", d.save()?));
                }
                "certsign" => {
                    if get("id").is_empty() { bail!("Choose your digital ID (a .p12 or .pfx file). You can make one with Create digital ID."); }
                    let id = std::fs::read(get("id")).with_context(|| get("id").to_string())?;
                    // Earlier signatures stay valid only if their bytes are left alone.
                    let raw = d.raw().to_vec();
                    let (v, who) = crate::cert::sign(&raw, &id, get("id_password"), get("reason"), get("place"), get("show") == "yes")?;
                    notes.push(format!("Signed as {who}. Any later change to the file will show the signature as broken."));
                    done.push((format!("{name} signed"), "pdf", v));
                }
                "header" => {
                    let (list, len) = parse_subset(get("pages"), n)?;
                    let (st, first) = (face()?, num("first")? as usize);
                    let (y, mo, da, ..) = crate::cert::civil(crate::cert::now());
                    let mut labels = vec![];
                    for (j, i) in &list {
                        let (w, h) = d.page_size(*i);
                        for pos in ["tl", "tc", "tr", "bl", "bc", "br"] {
                            let text = fill_codes(get(pos), first + j, first + len - 1, (y, mo, da), &name, &format!("{bates:0w$}", w = num("digits")? as usize));
                            if text.trim().is_empty() { continue; }
                            let half = d.text_width(&text, &st) / 2.;
                            let x = match &pos[1..] { "l" => 36. + half, "r" => w - 36. - half, _ => w / 2. };
                            labels.push((*i, Label { at: pt(x, if pos.starts_with('t') { 21. + st.size / 2. } else { h - 21. - st.size / 2. }), text, style: st, deg: 0., alpha: 255 }));
                        }
                        bates += 1;
                    }
                    if labels.is_empty() { bail!("Fill in at least one of the six positions."); }
                    d.add_labels(&labels, false)?;
                    done.push((format!("{name} headed"), "pdf", d.save()?));
                }
                "resize" => { d.flatten()?; done.push((format!("{name} resized"), "pdf", d.resized(sheet.0, sheet.1)?)); }
                "nup" => {
                    d.flatten()?;
                    let wide = (sheet.1, sheet.0);
                    let v = match get("layout") {
                        "booklet" => {
                            let (w, h) = d.page_size(0);
                            while d.page_count() % 4 != 0 { d.insert_blank(d.page_count(), w, h)?; }
                            let n = d.page_count();
                            let order: Vec<usize> = (0..n / 4).flat_map(|s| [n - 1 - 2 * s, 2 * s, 2 * s + 1, n - 2 - 2 * s]).collect();
                            let b = Pdf::new()?;
                            b.import(&d, &order, 0)?;
                            notes.push("Print on both sides, flipping on the short edge, then fold the stack in half.".into());
                            b.n_up(2, 1, wide)?
                        }
                        "4" => d.n_up(2, 2, sheet)?,
                        "6" => d.n_up(3, 2, wide)?,
                        "9" => d.n_up(3, 3, sheet)?,
                        _ => d.n_up(2, 1, wide)?,
                    };
                    done.push((format!("{name} sheets"), "pdf", v));
                }
                "pdf2html" => { let v = export::html(&d, &name, &mut step)?; done.push((name.clone(), "html", v)); }
                "pdf2csv" => { let v = export::csv(&d)?; done.push((name.clone(), "csv", v)); }
                "crop" => {
                    for i in pages()? { d.crop(i, num("left")?, num("top")?, num("right")?, num("bottom")?)?; }
                    notes.push("Cropping hides the margins; the content there is still in the file. Use Redact to remove something for good.".into());
                    done.push((format!("{name} cropped"), "pdf", d.save()?));
                }
                "flatten" => { d.flatten()?; done.push((format!("{name} flattened"), "pdf", d.save()?)); }
                "clean" => done.push((format!("{name} clean"), "pdf", surgery::strip_metadata(&d.save()?)?)),
                _ => bail!("There is no tool called “{id}”."),
            }
        }
        let many = done.len() > 3;
        let target = if many { let t = fresh(&dir, &format!("{name} split"), ""); std::fs::create_dir(&t)?; t } else { dir };
        for (s, ext, data) in done {
            let p = fresh(&target, &s, ext);
            write_atomic(&p, &data)?;
            if !many { emit(Event::Output(p)); }
        }
        if many { emit(Event::Output(target)); }
        notes.into_iter().for_each(|n| emit(Event::Note(n)));
    }
    Ok(())
}
fn catalog_ref(d: &[u8]) -> Option<u32> {
    let s = String::from_utf8_lossy(d);
    let at = ["/Type /Catalog", "/Type/Catalog"].iter().filter_map(|k| s.rfind(k)).max()?;
    let head = &s[..at];
    let obj = head.rfind(" obj")?;
    let mut w = head[..obj].split_whitespace().rev();
    w.next()?;
    w.next()?.parse().ok()
}
/// Replace {n}-style codes and Acrobat's <<1>>, <<Page 1 of n>>, <<mm/dd/yyyy>>.
pub fn fill_codes(t: &str, n: usize, last: usize, (y, m, d): (i64, u64, u64), file: &str, bates: &str) -> String {
    let words = |s: &str, f: &dyn Fn(&str) -> Option<String>| {
        let (mut out, mut w) = (String::new(), String::new());
        for c in s.chars().chain(['\0']) {
            if c.is_alphanumeric() {
                w.push(c);
            } else {
                out += &f(&w).unwrap_or_else(|| w.clone());
                w.clear();
                if c != '\0' {
                    out.push(c);
                }
            }
        }
        out
    };
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let month = MONTHS[(m as usize).clamp(1, 12) - 1];
    let date = |w: &str| Some(match w {
        "d" => d.to_string(),
        "dd" => format!("{d:02}"),
        "m" => m.to_string(),
        "mm" => format!("{m:02}"),
        "mmm" => month[..3].to_string(),
        "mmmm" => month.to_string(),
        "yy" => format!("{:02}", y % 100),
        "yyyy" => y.to_string(),
        _ => return None,
    });
    let one = |code: &str| -> Option<String> {
        if code.to_lowercase().starts_with("bates number") {
            return Some(bates.into());
        }
        let parts: Vec<&str> = code.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        if parts.iter().any(|w| *w == "1" || *w == "n") {
            return Some(words(code, &|w| match w { "1" => Some(n.to_string()), "n" => Some(last.to_string()), _ => None }));
        }
        (!parts.is_empty() && parts.iter().all(|w| date(&w.to_lowercase()).is_some())).then(|| words(&code.to_lowercase(), &date))
    };
    let (mut out, mut rest) = (String::new(), t);
    while let Some(c) = rest.chars().next() {
        if let Some(inner) = rest.strip_prefix("<<") {
            if let Some((code, v)) = inner.find(">>").and_then(|e| one(&inner[..e]).map(|v| (e, v))) {
                out += &v;
                rest = &inner[code + 2..];
                continue;
            }
        }
        let simple = [("{n}", n.to_string()), ("{t}", last.to_string()), ("{date}", format!("{y}-{m:02}-{d:02}")), ("{file}", file.to_string()), ("{bates}", bates.to_string())];
        if let Some((k, v)) = simple.iter().find(|s| rest.starts_with(s.0)) {
            out += v;
            rest = &rest[k.len()..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}
/// The most recent name `fresh` would have produced.
fn fresh_last(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut last = dir.join(format!("{stem}.{ext}"));
    for k in 2.. {
        let p = dir.join(format!("{stem} ({k}).{ext}"));
        if !p.exists() { break; }
        last = p;
    }
    last
}
pub fn human(n: usize) -> String {
    match n { 0..=1023 => format!("{n} B"), 1024..=1048575 => format!("{:.0} KB", n as f64 / 1024.), _ => format!("{:.1} MB", n as f64 / 1048576.) }
}

/// Decoded picture turned upright, plus the original JPEG bytes when they can be used as they are.
pub fn load_image(f: &Path) -> Result<(image::RgbaImage, Option<Vec<u8>>)> {
    let data = std::fs::read(f).with_context(|| f.display().to_string())?;
    let bad = || format!("{} is not a picture this app can read.", f.display());
    let r = image::ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format()?;
    let is_jpg = r.format() == Some(image::ImageFormat::Jpeg);
    let mut dec = r.into_decoder().with_context(bad)?;
    let rot = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let rgb = dec.original_color_type() == image::ExtendedColorType::Rgb8;
    let mut img = DynamicImage::from_decoder(dec).with_context(bad)?;
    img.apply_orientation(rot);
    let keep = is_jpg && rgb && rot == image::metadata::Orientation::NoTransforms;
    Ok((img.to_rgba8(), keep.then_some(data)))
}

fn compare(a: &Path, b: &Path, pw: Option<&str>, out: &Path, emit: &mut dyn FnMut(Event)) -> Result<()> {
    let (mut x, mut y) = (Pdf::open_rw(a, pw)?, Pdf::open_rw(b, pw)?);
    x.enable_form();
    y.enable_form();
    const DPI: f64 = 110.;
    let d = Pdf::new()?;
    let n = x.page_count().max(y.page_count());
    let mut changed = vec![];
    for i in 0..n {
        emit(Event::Progress(i as f64 / n as f64, format!("Page {}", i + 1)));
        let get = |p: &Pdf| if i < p.page_count() { p.render_rgb(i, DPI).map(Some) } else { Ok(None) };
        let (l, r) = (get(&x)?, get(&y)?);
        let (w, h) = [&l, &r].iter().filter_map(|i| i.as_ref()).fold((1, 1), |m, i| (m.0.max(i.width()), m.1.max(i.height())));
        let white = image::Rgb([255u8; 3]);
        let at = |i: &Option<RgbImage>, x: u32, y: u32| i.as_ref().and_then(|i| i.get_pixel_checked(x, y).copied()).unwrap_or(white);
        // Mark 8-pixel tiles that differ, so single changed letters stay readable.
        const T: u32 = 8;
        let mut tiles = std::collections::HashSet::new();
        for yy in 0..h { for xx in 0..w {
            let (p, q) = (at(&l, xx, yy), at(&r, xx, yy));
            if (0..3).any(|c| p[c].abs_diff(q[c]) > 60) { tiles.insert((xx / T, yy / T)); }
        } }
        if !tiles.is_empty() { changed.push((i + 1).to_string()); }
        let mut both = RgbImage::from_pixel(w * 2 + 20, h, image::Rgb([120, 120, 125]));
        for (side, src) in [(0, &l), (w + 20, &r)] { for yy in 0..h { for xx in 0..w {
            let mut p = at(src, xx, yy);
            if src.is_none() { p = image::Rgb([225; 3]); } else if tiles.contains(&(xx / T, yy / T)) { p[1] = (p[1] as u32 * 70 / 100) as u8; p[2] = (p[2] as u32 * 70 / 100) as u8; p[0] = p[0].max(150); }
            both.put_pixel(side + xx, yy, p);
        } } }
        let k = 72. / DPI;
        let (pw, ph) = (both.width() as f64 * k, h as f64 * k);
        d.insert_blank(i, pw, ph)?;
        let j = surgery::jpeg(&DynamicImage::ImageRgb8(both), 85)?;
        d.add_image_new_page(i, &image::RgbaImage::new(1, 1), Some(&j), &Rect::new(0., 0., pw, ph))?;
        d.close_pages();
    }
    write_atomic(out, &d.save()?)?;
    emit(Event::Output(out.to_path_buf()));
    emit(Event::Note(if changed.is_empty() { "The two files look identical.".into() } else { format!("Differences on page {}. Old version on the left, new on the right.", changed.join(", ")) }));
    Ok(())
}
