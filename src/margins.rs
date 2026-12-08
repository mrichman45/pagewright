//! Headers and footers that another program put in a PDF: finding them and taking them off.
//!
//! Word, Acrobat and LibreOffice label theirs. For the rest, whatever stands in the same place near
//! the top or bottom edge on several pages counts, with page numbers read as "some number".
use super::*;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Text(usize),
    Image(usize),
    Path(usize),
    Form(usize),
}
#[derive(Clone, Debug)]
struct Bit {
    page: usize,
    top: bool,
    marked: bool,
    area: Rect,
    /// Words, or None for a picture or line
    text: Option<String>,
    key: String,
    /// Distance from its edge of the page
    off: f64,
    parts: Vec<Part>,
}
/// One header or footer entry, the same on all its pages apart from numbers
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Found {
    pub top: bool,
    /// Labeled as header or footer by the program that made it
    pub marked: bool,
    pub key: String,
    /// How it reads on one page
    pub text: Option<String>,
    pub pages: usize,
    /// l, c or r
    pub side: char,
    /// With {n} and {t} for the page numbers, and the number on the first page
    pub code: String,
    pub first: i64,
    /// Font, size, color, bold, italic
    pub style: Option<(String, f64, Rgb, bool, bool)>,
}

fn normal(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|c| !c.is_whitespace()) {
        if !c.is_ascii_digit() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}
fn numbers(s: &str) -> Vec<(Range<usize>, i64)> {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let a = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i > a {
            if let Ok(n) = s[a..i].parse() {
                out.push((a..i, n));
            }
        } else {
            i += 1;
        }
    }
    out
}

impl Pdf {
    /// What stands in the margins of page `i`, or nothing if the page can't be taken apart safely.
    fn margin_bits(&self, doc: &lopdf::Document, id: lopdf::ObjectId, i: usize) -> Result<(content::Page, Vec<Mat>, Vec<Bit>)> {
        let page = content::Page::read(doc, id)?;
        let (view, (w, h)) = (self.view_matrix(i)?, self.page_size(i));
        let p = self.page(i)?;
        let mut kinds: [Vec<(Rect, Mat)>; 4] = Default::default();
        unsafe {
            for k in 0..FPDFPage_CountObjects(p) {
                let o = FPDFPage_GetObject(p, k);
                let slot = match FPDFPageObj_GetType(o) { 1 => 0, 3 => 1, 2 => 2, 5 => 3, _ => continue };
                let (mut l, mut b, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
                FPDFPageObj_GetBounds(o, &mut l, &mut b, &mut r, &mut t);
                kinds[slot].push((view.rect(&Rect::new(l as f64, b as f64, r as f64, t as f64)), obj_matrix(o)));
            }
        }
        let [text, pics, paths, forms] = kinds;
        content::check(page.shows.len() == text.len())?;
        let at: Vec<Mat> = text.iter().map(|t| t.1).collect();
        let band = (h * 0.13).min(100.);
        let chars = self.chars(i)?;
        let words = |r: &Rect| -> String {
            let mut out = String::new();
            let mut end: Option<Rect> = None;
            for c in chars.iter().filter(|c| !c.c.is_control() && c.c != ' ' && r.grow(0.6).contains(pt((c.r.x0 + c.r.x1) / 2., (c.r.y0 + c.r.y1) / 2.))) {
                if end.is_some_and(|e| c.r.x0 - e.x1 > e.h() * 0.12 || c.r.x1 < e.x0 || c.r.y0 > e.y1 || c.r.y1 < e.y0) {
                    out.push(' ');
                }
                out.push(c.c);
                end = Some(c.r);
            }
            out
        };
        let mut bits: Vec<Bit> = vec![];
        let mut add = |part: Part, r: &Rect, mark: content::Mark| {
            let (marked, top) = match mark {
                content::Mark::Ours => return,
                content::Mark::Header => (true, true),
                content::Mark::Footer => (true, false),
                content::Mark::Other if r.y0 > -1. && r.y1 < band && r.x1 > 0. && r.x0 < w => (false, true),
                content::Mark::Other if r.y1 < h + 1. && r.y0 > h - band && r.x1 > 0. && r.x0 < w => (false, false),
                content::Mark::Other => return,
            };
            let wordy = matches!(part, Part::Text(_) | Part::Form(_));
            // Runs on one line belong together.
            if let (Part::Text(_), Some(b)) = (part, bits.iter_mut().rev().find(|b| b.marked == marked && b.top == top && matches!(b.parts[0], Part::Text(_)) && (b.area.y0 + b.area.y1 - r.y0 - r.y1).abs() < b.area.h().max(r.h()) && r.x0 - b.area.x1 < 14. && b.area.x0 - r.x1 < 14.)) {
                b.area = b.area.union(r);
                b.parts.push(part);
                return;
            }
            bits.push(Bit { page: i, top, marked, area: *r, text: wordy.then(String::new), key: String::new(), off: 0., parts: vec![part] });
        };
        for (n, (r, _)) in text.iter().enumerate() { add(Part::Text(n), r, page.mark(&page.show_span(n))); }
        if page.images.len() == pics.len() { for (n, (r, _)) in pics.iter().enumerate() { add(Part::Image(n), r, page.mark(&page.images[n])); } }
        if page.paths.len() == paths.len() { for (n, (r, _)) in paths.iter().enumerate() { add(Part::Path(n), r, page.mark(&page.paths[n])); } }
        if page.forms.len() == forms.len() { for (n, (r, _)) in forms.iter().enumerate() { add(Part::Form(n), r, page.mark(&page.forms[n])); } }
        for b in &mut bits {
            b.off = if b.top { b.area.y1 } else { h - b.area.y0 };
            let t = b.text.take().map(|_| words(&b.area)).filter(|t| !t.trim().is_empty());
            b.key = match &t {
                Some(t) => normal(t),
                // Invisible blanks go along with whatever else goes.
                None if matches!(b.parts[0], Part::Text(_)) => " ".into(),
                None => format!(" {:.0}x{:.0}", b.area.w() / 4., b.area.h() / 4.),
            };
            b.text = t;
        }
        bits.retain(|b| b.key != " " || b.marked);
        Ok((page, at, bits))
    }
    /// Only those that count as header or footer: labeled as such, or repeated in the same place.
    fn margin_scan(&self, doc: &lopdf::Document, pages: &[usize], step: &mut dyn FnMut(f64)) -> Vec<Bit> {
        let ids = doc.get_pages();
        let mut all: Vec<Bit> = vec![];
        for (k, i) in pages.iter().enumerate() {
            step(k as f64 / pages.len() as f64);
            if let Some(id) = ids.get(&(*i as u32 + 1)) {
                if let Ok((_, _, b)) = self.margin_bits(doc, *id, *i) { all.extend(b); }
            }
            self.trim_pages(16);
        }
        let mut where_: HashMap<(bool, &str), Vec<(usize, f64)>> = HashMap::new();
        for b in &all { where_.entry((b.top, &b.key)).or_default().push((b.page, b.off)); }
        let keep: Vec<bool> = all.iter().map(|b| b.marked || {
            let n = where_[&(b.top, b.key.as_str())].iter().filter(|o| (o.1 - b.off).abs() < 5.).map(|o| o.0).collect::<HashSet<_>>().len();
            n >= 3 || (n == 2 && pages.len() <= 4)
        }).collect();
        all.into_iter().zip(keep).filter(|x| x.1).map(|x| x.0).collect()
    }
    /// Headers and footers from other programs. Looks at no more than the first 40 pages.
    pub fn margins(&self) -> Result<Vec<Found>> {
        let doc = lopdf::Document::load_mem(&self.save()?)?;
        let total = self.page_count();
        let pages: Vec<usize> = (0..total.min(40)).collect();
        let mut groups: Vec<Vec<Bit>> = vec![];
        for b in self.margin_scan(&doc, &pages, &mut |_| {}) {
            match groups.iter_mut().find(|g| g[0].top == b.top && g[0].key == b.key) { Some(g) => g.push(b), None => groups.push(vec![b]) }
        }
        groups.retain(|g| g[0].key != " ");
        groups.sort_by(|a, b| (!a[0].top, a[0].text.is_none()).cmp(&(!b[0].top, b[0].text.is_none())).then(a[0].area.y0.total_cmp(&b[0].area.y0)).then(a[0].area.x0.total_cmp(&b[0].area.x0)));
        Ok(groups.into_iter().map(|g| {
            let b = g.last().unwrap();
            let w = self.page_size(b.page).0;
            let mid = (b.area.x0 + b.area.x1) / 2. / w;
            let side = if b.area.w() > w * 0.6 { if b.area.x0 < w * 0.15 { 'l' } else { 'c' } } else if mid < 0.38 { 'l' } else if mid > 0.62 { 'r' } else { 'c' };
            let mut code = b.text.clone().unwrap_or_default();
            let mut first = 1;
            // A number that climbs by one per page is the page number.
            let lists: Vec<(usize, Vec<(Range<usize>, i64)>)> = g.iter().filter_map(|b| Some((b.page, numbers(b.text.as_ref()?)))).collect();
            if let Some((page, last)) = lists.last() {
                let climbs = |k: usize| {
                    let d = last[k].1 - *page as i64;
                    lists.iter().all(|(p, l)| l.get(k).is_some_and(|n| n.1 - *p as i64 == d)) && (lists.len() > 1 || d == 1) && (0..100_000).contains(&d)
                };
                let n = (0..last.len()).find(|k| climbs(*k));
                if let Some(n) = n { first = last[n].1 - *page as i64; }
                for (k, (r, v)) in last.iter().enumerate().rev() {
                    if Some(k) == n { code.replace_range(r.clone(), "{n}"); } else if n.is_some_and(|n| k > n) && *v == total as i64 + first - 1 { code.replace_range(r.clone(), "{t}"); }
                }
            }
            let style = self.items(b.page).ok().and_then(|v| v.into_iter().find_map(|x| match x.kind { ItemKind::Text { style: s, .. } if b.area.grow(1.).contains(pt((x.rect.x0 + x.rect.x1) / 2., (x.rect.y0 + x.rect.y1) / 2.)) => Some((crate::fonts::name(s.family).to_string(), s.size, s.color, s.bold, s.italic)), _ => None }));
            Found { top: b.top, marked: g.iter().any(|b| b.marked), key: b.key.clone(), text: b.text.clone(), pages: g.len(), side, code, first, style }
        }).collect())
    }
    /// Take them off. `want` says which, by top or bottom and key. Returns how many pages changed,
    /// and how many had to be left alone.
    /// `sure`: where the file labels its headers, trust that and leave other repeated text alone.
    pub fn strip_margins(&mut self, sure: bool, want: &dyn Fn(bool, &str) -> bool, step: &mut dyn FnMut(f64)) -> Result<(usize, usize)> {
        let data = self.save()?;
        self.swap(data)?;
        let mut doc = lopdf::Document::load_mem(&self.data)?;
        let all: Vec<usize> = (0..self.page_count()).collect();
        let mut by: BTreeMap<usize, Vec<Bit>> = BTreeMap::new();
        let found = self.margin_scan(&doc, &all, &mut |f| step(f * 0.4));
        let labeled = sure && found.iter().any(|b| b.marked && b.key != " ");
        for b in found {
            if labeled && !b.marked { continue; }
            if want(b.top, &b.key) { by.entry(b.page).or_default().push(b); }
        }
        by.retain(|_, v| v.iter().any(|b| b.key != " "));
        if by.is_empty() { return Ok((0, 0)); }
        let ids = doc.get_pages();
        let mut old = BTreeMap::new();
        let mut left = 0;
        for (i, bits) in &by {
            let id = ids[&(*i as u32 + 1)];
            let (page, at, _) = self.margin_bits(&doc, id, *i)?;
            let mut ch = content::Changes::default();
            for p in bits.iter().flat_map(|b| &b.parts) {
                match p {
                    Part::Text(n) => { ch.blank.insert(*n); }
                    Part::Image(n) => ch.images.push((*n, content::Pic::Delete)),
                    Part::Path(n) => if !page.clips(*n) { ch.paths.push((*n, content::Line::Delete)) },
                    Part::Form(n) => ch.forms.push(*n),
                }
            }
            let was = doc.get_dictionary(id)?.get(b"Contents")?.clone();
            match page.rewrite(&mut doc, &at, &ch) { Ok(()) => { old.insert(*i, was); } Err(_) => left += 1 }
        }
        // Nothing else on a page may look different; if it does, that page goes back to how it was.
        let mut out = vec![];
        doc.save_to(&mut out)?;
        let new = Pdf::load(Arc::new(out), None)?;
        content::check(new.page_count() == self.page_count())?;
        let count = old.len();
        let mut bad = vec![];
        for (k, i) in old.keys().enumerate() {
            step(0.4 + 0.6 * k as f64 / count as f64);
            let (a, b) = (self.render(*i, 1., false, false)?, new.render(*i, 1., false, false)?);
            let moved = a.enumerate_pixels().filter(|(x, y, p)| {
                let q = b.get_pixel(*x, *y);
                (0..3).any(|c| p[c].abs_diff(q[c]) > 48) && !by[i].iter().any(|r| r.area.grow(4.).contains(pt(*x as f64, *y as f64)))
            }).count();
            if moved >= 12 { bad.push(*i); }
            self.trim_pages(16);
            new.trim_pages(16);
        }
        for i in &bad { doc.get_object_mut(ids[&(*i as u32 + 1)])?.as_dict_mut()?.set("Contents", old[i].clone()); }
        doc.prune_objects();
        let mut out = vec![];
        doc.save_to(&mut out)?;
        self.swap(out)?;
        Ok((count - bad.len(), left + bad.len()))
    }
}
