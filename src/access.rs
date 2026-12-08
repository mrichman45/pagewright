//! Accessibility: tags that tell screen readers what is a heading, a paragraph or a picture.
use crate::content;
use crate::engine::*;
use crate::geom::*;
use crate::structure::{self, catalog_part, text, untext};
use anyhow::Result;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct Facts {
    pub title: String,
    pub lang: String,
    pub tagged: bool,
    /// Pages with no readable text
    pub scans: Vec<usize>,
    /// Every picture: page, number on that page, description
    pub pictures: Vec<(usize, usize, String)>,
    pub unnamed_fields: usize,
    pub pages: usize,
    pub bookmarks: bool,
}
pub fn look(d: &Pdf) -> Result<Facts> {
    let doc = Document::load_mem(&d.save()?)?;
    let cat = doc.catalog()?;
    let ids = doc.get_pages();
    let mut f = Facts { title: structure::info(&doc)[0].clone(), lang: cat.get(b"Lang").map(untext).unwrap_or_default(), tagged: cat.has(b"StructTreeRoot"), pages: d.page_count(), bookmarks: !d.outline().is_empty(), ..Default::default() };
    f.unnamed_fields = structure::fields(&doc).iter().filter(|x| !doc.get_dictionary(x.id).is_ok_and(|d| d.has(b"TU"))).count();
    let known = known(&doc);
    for i in 0..f.pages {
        let (w, h) = d.page_size(i);
        if d.chars(i)?.iter().all(|c| c.c.is_whitespace() || c.c.is_control()) && d.render(i, 0.3, false, false)?.pixels().any(|p| p[0] < 200) {
            f.scans.push(i);
        }
        for (n, _) in d.items(i)?.iter().filter(|x| x.kind == ItemKind::Image && x.rect.w() > 8. && x.rect.h() > 8. && x.rect.w() * x.rect.h() < w * h * 0.95).enumerate() {
            f.pictures.push((i, n, ids.get(&(i as u32 + 1)).and_then(|id| known.get(&(*id, n))).cloned().unwrap_or_default()));
        }
        d.trim_pages(16);
    }
    Ok(f)
}
/// Descriptions written earlier by this app
fn known(doc: &Document) -> BTreeMap<(ObjectId, usize), String> {
    doc.objects.values().filter_map(|o| {
        let d = o.as_dict().ok()?;
        let n = d.get(b"PWNum").ok()?.as_i64().ok()? as usize;
        Some(((d.get(b"Pg").ok()?.as_reference().ok()?, n), d.get(b"Alt").map(untext).unwrap_or_default()))
    }).collect()
}

/// Reading order: columns left to right, each from top to bottom.
fn order(mut v: Vec<(Rect, usize)>, depth: usize) -> Vec<usize> {
    if v.len() < 2 || depth > 12 {
        return v.into_iter().map(|x| x.1).collect();
    }
    // Widest clean gap across the whole group, first side by side, then stacked.
    let gap = |v: &[(Rect, usize)], side: bool, least: f64| {
        let mut s: Vec<(f64, f64)> = v.iter().map(|(r, _)| if side { (r.x0, r.x1) } else { (r.y0, r.y1) }).collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut end, mut best) = (s[0].1, None::<(f64, f64)>);
        for (a, b) in &s[1..] {
            if *a - end > best.map(|b| b.0).unwrap_or(least) {
                best = Some((*a - end, (*a + end) / 2.));
            }
            end = end.max(*b);
        }
        best.map(|b| b.1)
    };
    for (side, least) in [(true, 8.), (false, 0.)] {
        if let Some(at) = gap(&v, side, least) {
            let (a, b): (Vec<_>, Vec<_>) = v.iter().partition(|(r, _)| if side { r.x1 <= at } else { r.y1 <= at });
            // A single number beside a paragraph is not a column.
            if !side || (a.len() > 1 && b.len() > 1) {
                return [order(a, depth + 1), order(b, depth + 1)].concat();
            }
        }
    }
    v.sort_by(|a, b| a.0.y0.total_cmp(&b.0.y0).then(a.0.x0.total_cmp(&b.0.x0)));
    v.into_iter().map(|x| x.1).collect()
}

/// Add tags from scratch. Returns pages that could not be tagged.
pub fn tag(d: &mut Pdf, title: &str, lang: &str, alts: &BTreeMap<(usize, usize), String>) -> Result<usize> {
    struct Piece {
        kind: &'static str,
        area: Rect,
        objs: Vec<usize>,
        pic: Option<usize>,
    }
    let mut pages = vec![];
    // The size most text uses is body text; clearly larger is a heading.
    let mut sizes: BTreeMap<i64, usize> = BTreeMap::new();
    for i in 0..d.page_count() {
        let (w, h) = d.page_size(i);
        let paras = d.paras(i)?;
        paras.iter().for_each(|p| *sizes.entry((p.style.size * 2.).round() as i64).or_default() += p.text.len());
        let items = d.items(i)?;
        let mut v: Vec<Piece> = paras.iter().map(|p| Piece { kind: "P", area: p.rect, objs: p.as_item().objs, pic: None }).collect();
        let look: Vec<(f64, bool, usize)> = paras.iter().map(|p| (p.style.size, p.style.bold, p.text.len())).collect();
        for x in items.iter().filter(|x| x.kind != ItemKind::Image && !paras.iter().any(|p| p.contains(x.objs[0]))) {
            v.push(Piece { kind: "P", area: x.rect, objs: x.objs.clone(), pic: None });
        }
        for (n, x) in items.iter().filter(|x| x.kind == ItemKind::Image && x.rect.w() > 8. && x.rect.h() > 8. && x.rect.w() * x.rect.h() < w * h * 0.95).enumerate() {
            v.push(Piece { kind: "Figure", area: x.rect, objs: x.objs.clone(), pic: Some(n) });
        }
        pages.push((v, look, d.object_kinds(i)?));
        d.trim_pages(16);
    }
    let body = sizes.iter().max_by_key(|s| s.1).map(|s| *s.0 as f64 / 2.).unwrap_or(11.);
    let mut heads: Vec<i64> = sizes.keys().copied().filter(|s| *s as f64 / 2. > body * 1.18).collect();
    heads.sort_unstable_by(|a, b| b.cmp(a));
    for (v, look, _) in &mut pages {
        for (p, (size, _, len)) in v.iter_mut().zip(look.iter()) {
            if *len < 160 {
                if let Some(k) = heads.iter().position(|h| *h == (size * 2.).round() as i64) {
                    p.kind = ["H1", "H2", "H3"][k.min(2)];
                }
            }
        }
    }
    let mut failed = 0;
    d.restructure(|doc| {
        let old = known(doc);
        let root = doc.new_object_id();
        let top = doc.new_object_id();
        let (mut kids, mut nums): (Vec<Object>, Vec<Object>) = (vec![], vec![]);
        for (i, id) in doc.get_pages().into_values().enumerate() {
            let (v, _, (texts, pics)) = &pages[i];
            let order = order(v.iter().enumerate().map(|(n, p)| (p.area, n)).collect(), 0);
            // text run or picture -> mark number
            let (mut shows, mut images, mut owners): (BTreeMap<usize, (usize, &str)>, BTreeMap<usize, (usize, &str)>, Vec<Object>) = (BTreeMap::new(), BTreeMap::new(), vec![]);
            let mut made = vec![];
            for n in order {
                let p = &v[n];
                let e = doc.new_object_id();
                let mut marks: Vec<Object> = vec![];
                for o in &p.objs {
                    let slot = if p.pic.is_some() { pics.iter().position(|x| x == o).map(|k| (&mut images, k)) } else { texts.iter().position(|x| x == o).map(|k| (&mut shows, k)) };
                    if let Some((map, k)) = slot {
                        map.insert(k, (owners.len(), p.kind));
                        marks.push((owners.len() as i64).into());
                        owners.push(e.into());
                    }
                }
                if marks.is_empty() { continue; }
                let mut el = dictionary! { "Type" => "StructElem", "S" => p.kind, "P" => top, "Pg" => id, "K" => marks };
                if let Some(n) = p.pic {
                    let alt = alts.get(&(i, n)).cloned().or_else(|| old.get(&(id, n)).cloned()).unwrap_or_default();
                    el.set("Alt", text(&alt));
                    el.set("PWNum", n as i64);
                }
                made.push((e, el));
            }
            if content::tag(doc, id, texts.len(), pics.len(), &shows, &images).is_err() {
                failed += 1;
                doc.get_object_mut(id)?.as_dict_mut()?.remove(b"StructParents");
                continue;
            }
            for (e, el) in made {
                doc.set_object(e, el);
                kids.push(e.into());
            }
            let page = doc.get_object_mut(id)?.as_dict_mut()?;
            page.set("StructParents", i as i64);
            page.set("Tabs", "S");
            nums.extend([(i as i64).into(), owners.into()]);
        }
        let n = doc.get_pages().len() as i64;
        doc.set_object(top, dictionary! { "Type" => "StructElem", "S" => "Document", "P" => root, "K" => kids });
        doc.set_object(root, dictionary! { "Type" => "StructTreeRoot", "K" => top, "ParentTree" => dictionary! { "Nums" => nums }, "ParentTreeNextKey" => n });
        let fields = structure::fields(doc);
        for f in fields {
            let d = doc.get_object_mut(f.id)?.as_dict_mut()?;
            if !d.has(b"TU") { d.set("TU", text(&f.name)); }
        }
        let mut info = structure::info(doc);
        info[0] = title.trim().into();
        structure::set_info(doc, &info)?;
        let prefs = catalog_part(doc, "ViewerPreferences", Dictionary::new())?;
        doc.get_object_mut(prefs)?.as_dict_mut()?.set("DisplayDocTitle", true);
        let c = doc.catalog_mut()?;
        c.set("StructTreeRoot", root);
        c.set("MarkInfo", dictionary! { "Marked" => true });
        c.set("Lang", text(lang.trim()));
        doc.prune_objects();
        Ok(())
    })?;
    Ok(failed)
}
