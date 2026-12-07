//! Things that live in the file around the pages: form fields, links, bookmarks,
//! attachments and document properties.
use crate::geom::*;
use anyhow::{anyhow, bail, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};

pub fn text(s: &str) -> Object {
    if s.is_ascii() {
        return Object::String(s.as_bytes().to_vec(), StringFormat::Literal);
    }
    Object::String([0xFE, 0xFF].into_iter().chain(s.encode_utf16().flat_map(|u| u.to_be_bytes())).collect(), StringFormat::Hexadecimal)
}
pub fn untext(o: &Object) -> String {
    match o {
        Object::String(b, _) if b.starts_with(&[0xFE, 0xFF]) => String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        Object::String(b, _) => String::from_utf8(b.clone()).unwrap_or_else(|_| b.iter().map(|c| *c as char).collect()),
        _ => String::new(),
    }
}
fn rect(r: &Rect) -> Object {
    Object::Array([r.x0, r.y0, r.x1, r.y1].iter().map(|v| Object::Real(*v as f32)).collect())
}
fn page_id(doc: &Document, i: usize) -> Result<ObjectId> {
    doc.get_pages().get(&(i as u32 + 1)).copied().ok_or_else(|| anyhow!("Page {} is missing.", i + 1))
}
fn dict<'a>(doc: &'a Document, d: &'a Dictionary, k: &[u8]) -> Option<&'a Dictionary> {
    doc.dereference(d.get(k).ok()?).ok()?.1.as_dict().ok()
}
fn add_annot(doc: &mut Document, i: usize, a: Dictionary) -> Result<ObjectId> {
    let pid = page_id(doc, i)?;
    let id = doc.add_object(a);
    let old = doc.get_dictionary(pid)?.get(b"Annots").cloned();
    let mut list = match old {
        Ok(o) => doc.dereference(&o)?.1.as_array().cloned().unwrap_or_default(),
        Err(_) => vec![],
    };
    list.push(id.into());
    doc.get_object_mut(pid)?.as_dict_mut()?.set("Annots", list);
    Ok(id)
}
/// Make a catalog entry a separate, editable object and return its id.
pub fn catalog_part(doc: &mut Document, k: &str, empty: Dictionary) -> Result<ObjectId> {
    let cur = doc.catalog()?.get(k.as_bytes()).cloned();
    if let Ok(Object::Reference(r)) = cur {
        if doc.get_dictionary(r).is_ok() {
            return Ok(r);
        }
    }
    let d = match cur {
        Ok(Object::Dictionary(d)) => d,
        _ => empty,
    };
    let id = doc.add_object(d);
    doc.catalog_mut()?.set(k, id);
    Ok(id)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Text,
    Multiline,
    Check,
    Choice,
}
/// `r` is in page space.
pub fn add_field(doc: &mut Document, i: usize, r: &Rect, kind: Field, name: &str, options: &[String]) -> Result<()> {
    let form = catalog_part(doc, "AcroForm", dictionary! { "Fields" => Vec::<Object>::new() })?;
    let mut fields = match doc.get_dictionary(form)?.get(b"Fields").cloned() {
        Ok(f) => doc.dereference(&f)?.1.as_array().cloned().unwrap_or_default(),
        Err(_) => vec![],
    };
    let taken: Vec<String> = fields.iter().filter_map(|f| doc.dereference(f).ok()?.1.as_dict().ok()?.get(b"T").ok().map(untext)).collect();
    let base = if name.trim().is_empty() { match kind { Field::Check => "Checkbox", Field::Choice => "List", _ => "Text" } } else { name.trim() };
    let name = (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") }).find(|n| !taken.contains(n)).unwrap();
    // Fonts the viewer needs to draw answers
    let helv = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let zadb = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "ZapfDingbats" });
    let fd = doc.get_dictionary(form)?;
    let mut dr = dict(doc, fd, b"DR").cloned().unwrap_or_default();
    let mut fonts = dict(doc, &dr, b"Font").cloned().unwrap_or_default();
    if !fonts.has(b"Helv") {
        fonts.set("Helv", helv);
    }
    if !fonts.has(b"ZaDb") {
        fonts.set("ZaDb", zadb);
    }
    dr.set("Font", fonts);
    let (w, h) = (r.w(), r.h());
    let frame = format!("0.55 0.6 0.65 RG 1 w 0.5 0.5 {:.2} {:.2} re S", w - 1., h - 1.);
    let ap = |doc: &mut Document, body: String| {
        doc.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)],
            "Resources" => dictionary! { "Font" => dictionary! { "ZaDb" => zadb, "Helv" => helv } } }, body.into_bytes()))
    };
    let mut f = dictionary! { "Type" => "Annot", "Subtype" => "Widget", "T" => text(&name), "F" => 4, "Rect" => rect(r), "P" => page_id(doc, i)?,
        "MK" => dictionary! { "BC" => vec![Object::Real(0.55), Object::Real(0.6), Object::Real(0.65)] }, "BS" => dictionary! { "W" => 1, "S" => "S" } };
    let size = (h * 0.62).clamp(6., 12.);
    match kind {
        Field::Check => {
            let z = w.min(h) * 0.8;
            let on = ap(doc, format!("{frame} q BT /ZaDb {z:.2} Tf 0 g {:.2} {:.2} Td (4) Tj ET Q", (w - z * 0.85) / 2., (h - z * 0.7) / 2.));
            let off = ap(doc, frame);
            f.set("FT", "Btn");
            f.set("V", "Off");
            f.set("AS", "Off");
            f.set("DA", text("/ZaDb 0 Tf 0 g"));
            f.set("AP", dictionary! { "N" => dictionary! { "Yes" => on, "Off" => off } });
        }
        _ => {
            f.set("FT", if kind == Field::Choice { "Ch" } else { "Tx" });
            f.set("DA", text(&format!("/Helv {:.1} Tf 0 g", if kind == Field::Multiline { 11. } else { size })));
            let n = ap(doc, format!("{frame} /Tx BMC EMC"));
            f.set("AP", dictionary! { "N" => n });
            if kind == Field::Multiline {
                f.set("Ff", 1 << 12);
            }
            if kind == Field::Choice {
                f.set("Ff", 1 << 17);
                f.set("Opt", options.iter().map(|o| text(o)).collect::<Vec<_>>());
            }
        }
    }
    let id = add_annot(doc, i, f)?;
    fields.push(id.into());
    let fd = doc.get_object_mut(form)?.as_dict_mut()?;
    fd.set("Fields", fields);
    fd.set("DR", dr);
    if !fd.has(b"DA") {
        fd.set("DA", text("/Helv 0 Tf 0 g"));
    }
    Ok(())
}

pub enum Target {
    Url(String),
    Page(usize),
}
pub fn add_link(doc: &mut Document, i: usize, r: &Rect, to: &Target) -> Result<()> {
    let mut a = dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => rect(r), "F" => 4, "Border" => vec![0.into(), 0.into(), 0.into()] };
    match to {
        Target::Url(u) => {
            let u = u.trim();
            let u = if u.contains("://") || u.starts_with("mailto:") { u.to_string() } else if u.contains('@') && !u.contains('/') { format!("mailto:{u}") } else { format!("https://{u}") };
            if !["http://", "https://", "mailto:"].iter().any(|p| u.to_lowercase().starts_with(p)) || !u.is_ascii() {
                bail!("Use a web address or an email address.");
            }
            a.set("A", dictionary! { "S" => "URI", "URI" => text(&u) });
        }
        Target::Page(p) => a.set("Dest", vec![page_id(doc, *p)?.into(), "Fit".into()]),
    }
    add_annot(doc, i, a).map(|_| ())
}

// -------------------------------------------------------------------- bookmarks

/// Bookmark objects in the order they are listed.
fn marks(doc: &Document) -> Vec<(ObjectId, ObjectId)> {
    fn walk(doc: &Document, parent: ObjectId, out: &mut Vec<(ObjectId, ObjectId)>, depth: usize) {
        let mut cur = doc.get_dictionary(parent).and_then(|d| d.get(b"First")).and_then(|f| f.as_reference()).ok();
        while let Some(c) = cur {
            if out.len() > 5000 || depth > 12 || out.iter().any(|o| o.0 == c) {
                return;
            }
            out.push((c, parent));
            walk(doc, c, out, depth + 1);
            cur = doc.get_dictionary(c).and_then(|d| d.get(b"Next")).and_then(|f| f.as_reference()).ok();
        }
    }
    let mut v = vec![];
    if let Some(r) = doc.catalog().ok().and_then(|c| c.get(b"Outlines").ok()?.as_reference().ok()) {
        walk(doc, r, &mut v, 0);
    }
    v
}
fn relink(doc: &mut Document, parent: ObjectId, kids: &[ObjectId]) -> Result<()> {
    for (n, k) in kids.iter().enumerate() {
        let d = doc.get_object_mut(*k)?.as_dict_mut()?;
        d.set("Parent", parent);
        for (key, at) in [("Prev", n.checked_sub(1)), ("Next", Some(n + 1))] {
            match at.and_then(|a| kids.get(a)) {
                Some(o) => d.set(key, *o),
                None => {
                    d.remove(key.as_bytes());
                }
            }
        }
    }
    let p = doc.get_object_mut(parent)?.as_dict_mut()?;
    match (kids.first(), kids.last()) {
        (Some(a), Some(b)) => {
            p.set("First", *a);
            p.set("Last", *b);
            p.set("Count", kids.len() as i64);
        }
        _ => {
            for k in [&b"First"[..], b"Last", b"Count"] {
                p.remove(k);
            }
        }
    }
    Ok(())
}
fn siblings(list: &[(ObjectId, ObjectId)], parent: ObjectId) -> Vec<ObjectId> {
    list.iter().filter(|m| m.1 == parent).map(|m| m.0).collect()
}
/// New bookmark after number `after`, or at the end.
pub fn add_bookmark(doc: &mut Document, after: Option<usize>, title: &str, page: usize) -> Result<()> {
    let root = catalog_part(doc, "Outlines", dictionary! { "Type" => "Outlines" })?;
    let list = marks(doc);
    let dest = vec![page_id(doc, page)?.into(), "Fit".into()];
    let id = doc.add_object(dictionary! { "Title" => text(title), "Dest" => dest });
    let (parent, prev) = after.and_then(|a| list.get(a)).map(|m| (m.1, Some(m.0))).unwrap_or((root, None));
    let mut kids = siblings(&list, parent);
    let at = prev.and_then(|p| kids.iter().position(|k| *k == p)).map(|p| p + 1).unwrap_or(kids.len());
    kids.insert(at, id);
    relink(doc, parent, &kids)
}
pub fn rename_bookmark(doc: &mut Document, n: usize, title: &str) -> Result<()> {
    let id = marks(doc).get(n).ok_or_else(|| anyhow!("That bookmark is gone."))?.0;
    doc.get_object_mut(id)?.as_dict_mut()?.set("Title", text(title));
    Ok(())
}
pub fn delete_bookmark(doc: &mut Document, n: usize) -> Result<()> {
    let list = marks(doc);
    let (id, parent) = *list.get(n).ok_or_else(|| anyhow!("That bookmark is gone."))?;
    let kids: Vec<ObjectId> = siblings(&list, parent).into_iter().filter(|k| *k != id).collect();
    relink(doc, parent, &kids)
}

// -------------------------------------------------------------------- attachments

fn name_pairs(doc: &Document, d: &Dictionary, out: &mut Vec<(String, Object)>, depth: usize) {
    let arr = |k: &[u8]| d.get(k).ok().and_then(|o| doc.dereference(o).ok()).and_then(|o| o.1.as_array().ok()).cloned().unwrap_or_default();
    for p in arr(b"Names").chunks_exact(2) {
        out.push((untext(&p[0]), p[1].clone()));
    }
    if depth < 16 {
        for k in arr(b"Kids") {
            if let Ok((_, Object::Dictionary(k))) = doc.dereference(&k) {
                name_pairs(doc, k, out, depth + 1);
            }
        }
    }
}
fn files(doc: &Document) -> Vec<(String, Object)> {
    let mut v = vec![];
    if let Some(e) = doc.catalog().ok().and_then(|c| dict(doc, c, b"Names")).and_then(|n| dict(doc, n, b"EmbeddedFiles")) {
        name_pairs(doc, e, &mut v, 0);
    }
    v
}
pub fn attachments(doc: &Document) -> Vec<(String, Vec<u8>)> {
    files(doc)
        .into_iter()
        .filter_map(|(key, spec)| {
            let d = doc.dereference(&spec).ok()?.1.as_dict().ok()?;
            let name = d.get(b"UF").or(d.get(b"F")).map(untext).ok().filter(|n| !n.is_empty()).unwrap_or(key);
            let ef = dict(doc, d, b"EF")?;
            let s = doc.dereference(ef.get(b"F").or(ef.get(b"UF")).ok()?).ok()?.1.as_stream().ok()?;
            let data = if s.dict.has(b"Filter") { s.decompressed_content().ok()? } else { s.content.clone() };
            // Never let a stored name point outside the folder it is saved to.
            let safe = name.rsplit(['/', '\\']).next().unwrap_or("").replace([':', '\0'], "_");
            Some((if safe.is_empty() || safe.starts_with('.') { format!("file{safe}") } else { safe }, data))
        })
        .collect()
}
fn store_files(doc: &mut Document, mut v: Vec<(String, Object)>) -> Result<()> {
    v.sort_by(|a, b| a.0.cmp(&b.0));
    let names = catalog_part(doc, "Names", Dictionary::new())?;
    let list: Vec<Object> = v.into_iter().flat_map(|(k, o)| [text(&k), o]).collect();
    doc.get_object_mut(names)?.as_dict_mut()?.set("EmbeddedFiles", dictionary! { "Names" => list });
    Ok(())
}
pub fn attach(doc: &mut Document, name: &str, data: Vec<u8>) -> Result<()> {
    let n = data.len() as i64;
    let mut s = Stream::new(dictionary! { "Type" => "EmbeddedFile", "Params" => dictionary! { "Size" => n } }, data);
    let _ = s.compress();
    let s = doc.add_object(s);
    let spec = doc.add_object(dictionary! { "Type" => "Filespec", "F" => text(name), "UF" => text(name), "EF" => dictionary! { "F" => s } });
    let mut v = files(doc);
    let key = (1..).map(|n| if n == 1 { name.to_string() } else { format!("{name} {n}") }).find(|k| v.iter().all(|x| x.0 != *k)).unwrap();
    v.push((key, spec.into()));
    store_files(doc, v)
}
pub fn detach(doc: &mut Document, n: usize) -> Result<()> {
    let mut v = files(doc);
    if n < v.len() {
        v.remove(n);
    }
    store_files(doc, v)
}

// -------------------------------------------------------------------- properties

pub const INFO: [&str; 4] = ["Title", "Author", "Subject", "Keywords"];
pub fn info(doc: &Document) -> [String; 4] {
    let d = doc.trailer.get(b"Info").and_then(|i| doc.dereference(i)).ok().and_then(|i| i.1.as_dict().ok());
    INFO.map(|k| d.and_then(|d| doc.dereference(d.get(k.as_bytes()).ok()?).ok()).map(|o| untext(o.1)).unwrap_or_default())
}
pub fn set_info(doc: &mut Document, v: &[String; 4]) -> Result<()> {
    let mut d = doc.trailer.get(b"Info").and_then(|i| doc.dereference(i)).ok().and_then(|i| i.1.as_dict().ok()).cloned().unwrap_or_default();
    for (k, v) in INFO.iter().zip(v) {
        if v.trim().is_empty() {
            d.remove(k.as_bytes());
        } else {
            d.set(*k, text(v.trim()));
        }
    }
    let id = doc.add_object(d);
    doc.trailer.set("Info", id);
    // The XML copy would otherwise contradict the new values.
    doc.catalog_mut()?.remove(b"Metadata");
    Ok(())
}
