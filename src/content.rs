//! Surgical edits to a page's drawing instructions.
//!
//! PDFium can regenerate a page after a change, but doing so confuses fonts that share a name and
//! drops Type 3 text. So existing text and pictures are changed here instead, by rewriting only the
//! instructions that draw them and leaving every other byte of the page alone.
use crate::geom::*;
use anyhow::{anyhow, bail, Result};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Clone, Debug, Default)]
struct State {
    font: Vec<u8>,
    size: f64,
    tc: f64,
    tw: f64,
    tr: i64,
    fill: Vec<u8>,
    stroke: Vec<u8>,
    gs: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct Show {
    /// operands and operator
    span: Range<usize>,
    /// strings and spacing as one TJ array body
    body: Vec<u8>,
    codes: Vec<u8>,
    prefix: Vec<u8>,
    /// continues from where the previous text ended, with no repositioning in between
    flows: bool,
    st: State,
}
pub struct Page {
    pub src: Vec<u8>,
    pub shows: Vec<Show>,
    pub images: Vec<Range<usize>>,
    depth: i32,
    min_depth: i32,
    id: ObjectId,
    fonts: Dictionary,
}

fn ws(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delim(c: u8) -> bool {
    b"()<>[]{}/%".contains(&c)
}

/// End of the token or composite object starting at `i`.
fn object_end(s: &[u8], mut i: usize) -> Option<usize> {
    let start = i;
    match *s.get(i)? {
        b'(' => {
            let mut d = 0;
            while i < s.len() {
                match s[i] {
                    b'\\' => i += 1,
                    b'(' => d += 1,
                    b')' => {
                        d -= 1;
                        if d == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        b'<' if s.get(i + 1) != Some(&b'<') => s[i..].iter().position(|c| *c == b'>').map(|p| i + p + 1),
        b'[' | b'<' => {
            let (w, close): (usize, &[u8]) = if s[i] == b'[' { (1, b"]") } else { (2, b">>") };
            i += w;
            loop {
                i = skip(s, i);
                if s.get(i..)?.starts_with(close) {
                    return Some(i + w);
                }
                i = object_end(s, i)?;
            }
        }
        b'/' => {
            i += 1;
            while i < s.len() && !ws(s[i]) && !delim(s[i]) {
                i += 1;
            }
            Some(i)
        }
        _ => {
            while i < s.len() && !ws(s[i]) && !delim(s[i]) {
                i += 1;
            }
            Some(i.max(start + 1))
        }
    }
}
fn skip(s: &[u8], mut i: usize) -> usize {
    while i < s.len() {
        if s[i] == b'%' {
            while i < s.len() && s[i] != b'\n' && s[i] != b'\r' {
                i += 1;
            }
        } else if ws(s[i]) {
            i += 1;
        } else {
            break;
        }
    }
    i
}
fn string_bytes(t: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    if t[0] == b'<' {
        let mut h: Vec<u8> = t.iter().filter_map(|c| (*c as char).to_digit(16).map(|d| d as u8)).collect();
        if h.len() % 2 == 1 {
            h.push(0);
        }
        return h.chunks(2).map(|c| c[0] * 16 + c[1]).collect();
    }
    let t = &t[1..t.len() - 1];
    let mut i = 0;
    while i < t.len() {
        if t[i] != b'\\' {
            out.push(t[i]);
            i += 1;
            continue;
        }
        i += 1;
        match t.get(i) {
            Some(b'n') => out.push(b'\n'),
            Some(b'r') => out.push(b'\r'),
            Some(b't') => out.push(b'\t'),
            Some(b'b') => out.push(8),
            Some(b'f') => out.push(12),
            Some(b'\r') => {
                if t.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            Some(b'\n') | None => {}
            Some(b'0'..=b'7') => {
                let (mut v, mut n) = (0u32, 0);
                while n < 3 && t.get(i).is_some_and(|c| (b'0'..=b'7').contains(c)) {
                    v = v * 8 + (t[i] - b'0') as u32;
                    i += 1;
                    n += 1;
                }
                out.push(v as u8);
                continue;
            }
            Some(c) => out.push(*c),
        }
        i += 1;
    }
    out
}

impl Page {
    pub fn read(doc: &Document, id: ObjectId) -> Result<Page> {
        let mut src = vec![];
        for s in doc.get_page_contents(id) {
            let st = doc.get_object(s)?.as_stream()?;
            let c = if st.dict.has(b"Filter") { st.decompressed_content().map_err(|_| anyhow!("This page is stored in a way that can’t be edited."))? } else { st.content.clone() };
            src.extend(c);
            src.push(b'\n');
        }
        let (mut fonts, mut xobj) = (Dictionary::new(), Dictionary::new());
        let mut cur = Some(id);
        for _ in 0..32 {
            let Some(c) = cur else { break };
            let d = doc.get_dictionary(c)?;
            if let Ok(r) = d.get(b"Resources").and_then(|r| doc.dereference(r)).and_then(|r| r.1.as_dict()) {
                let sub = |k: &[u8]| r.get(k).and_then(|r| doc.dereference(r)).and_then(|r| r.1.as_dict()).cloned().unwrap_or_default();
                (fonts, xobj) = (sub(b"Font"), sub(b"XObject"));
                break;
            }
            cur = d.get(b"Parent").and_then(|p| p.as_reference()).ok();
        }
        let is_image = |n: &[u8]| xobj.get(n).and_then(|o| doc.dereference(o)).and_then(|o| o.1.as_stream()).is_ok_and(|s| s.dict.get(b"Subtype").and_then(|t| t.as_name()).is_ok_and(|t| t == b"Image"));
        let mut p = Page { src, shows: vec![], images: vec![], depth: 0, min_depth: 0, id, fonts };
        p.scan(&is_image)?;
        Ok(p)
    }

    fn scan(&mut self, is_image: &dyn Fn(&[u8]) -> bool) -> Result<()> {
        let s = std::mem::take(&mut self.src);
        let mut args: Vec<Range<usize>> = vec![];
        let (mut st, mut stack) = (State::default(), vec![]);
        let mut flows = false;
        let mut i = 0;
        loop {
            i = skip(&s, i);
            if i >= s.len() {
                break;
            }
            let e = object_end(&s, i).ok_or_else(|| anyhow!("This page’s instructions are damaged, so it can’t be edited."))?;
            let t = &s[i..e];
            let c = t[0];
            let operand = b"/(<[+-.".contains(&c) || c.is_ascii_digit() || matches!(t, b"true" | b"false" | b"null");
            if operand || b")]>{}".contains(&c) {
                args.push(i..e);
                i = e;
                continue;
            }
            let span = args.first().map(|a| a.start).unwrap_or(i)..e;
            let num = |k: usize| args.get(k).and_then(|r| std::str::from_utf8(&s[r.clone()]).ok()).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.);
            let all = s[span.clone()].to_vec();
            match t {
                b"q" => {
                    stack.push(st.clone());
                    self.depth += 1;
                }
                b"Q" => {
                    if let Some(x) = stack.pop() {
                        st = x;
                    }
                    self.depth -= 1;
                    self.min_depth = self.min_depth.min(self.depth);
                }
                b"BT" | b"Tm" | b"Td" | b"T*" | b"ET" => flows = false,
                b"TD" => flows = false,
                b"Tf" => {
                    st.font = args.first().map(|r| s[r.clone()].to_vec()).unwrap_or_default();
                    st.size = num(1);
                }
                b"Tc" => st.tc = num(0),
                b"Tw" => st.tw = num(0),
                b"Tr" => st.tr = num(0) as i64,
                b"g" | b"rg" | b"k" | b"cs" => st.fill = all,
                b"sc" | b"scn" => {
                    // keep the colour space that this colour belongs to
                    let keep = st.fill.windows(2).position(|w| w == b"cs").map(|p| st.fill[..p + 2].to_vec()).unwrap_or_default();
                    st.fill = [keep, b" ".to_vec(), all].concat();
                }
                b"G" | b"RG" | b"K" | b"CS" => st.stroke = all,
                b"SC" | b"SCN" => {
                    let keep = st.stroke.windows(2).position(|w| w == b"CS").map(|p| st.stroke[..p + 2].to_vec()).unwrap_or_default();
                    st.stroke = [keep, b" ".to_vec(), all].concat();
                }
                b"gs" => {
                    st.gs.extend(all);
                    st.gs.push(b' ');
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    let last = args.last().cloned().unwrap_or(i..i);
                    let mut prefix = vec![];
                    if t == b"'" || t == b"\"" {
                        flows = false;
                        if t == b"\"" {
                            (st.tw, st.tc) = (num(0), num(1));
                            prefix = format!("{} Tw {} Tc ", st.tw, st.tc).into_bytes();
                        }
                        prefix.extend(b"T* ");
                    }
                    let (mut codes, body) = (vec![], if t == b"TJ" { s[last.start + 1..last.end.max(last.start + 2) - 1].to_vec() } else { s[last.clone()].to_vec() });
                    let mut k = skip(&body, 0);
                    while k < body.len() {
                        let Some(e) = object_end(&body, k) else { break };
                        if body[k] == b'(' || body[k] == b'<' {
                            codes.extend(string_bytes(&body[k..e]));
                        }
                        k = skip(&body, e);
                    }
                    if !codes.is_empty() {
                        self.shows.push(Show { span, body, codes, prefix, flows, st: st.clone() });
                        flows = true;
                    }
                }
                b"Do" => {
                    if args.last().is_some_and(|r| is_image(&s[r.start + 1..r.end])) {
                        self.images.push(span);
                    }
                }
                b"BI" => {
                    // Binary data runs to an EI standing on its own and followed by something sane.
                    let id = s[e..].windows(3).position(|w| w[0..2] == *b"ID" && ws(w[2])).map(|p| e + p + 3).ok_or_else(|| anyhow!("Unreadable picture on this page."))?;
                    let mut k = id;
                    let end = loop {
                        let p = s[k..].windows(3).position(|w| ws(w[0]) && w[1..] == *b"EI").ok_or_else(|| anyhow!("Unreadable picture on this page."))?;
                        let at = k + p + 3;
                        let tail = &s[at..(at + 12).min(s.len())];
                        if tail.first().is_none_or(|c| ws(*c)) && tail.iter().all(|c| ws(*c) || (32..127).contains(c)) {
                            break at;
                        }
                        k = at;
                    };
                    self.images.push(i..end);
                    args.clear();
                    i = end;
                    continue;
                }
                _ => {}
            }
            args.clear();
            i = e;
        }
        self.src = s;
        Ok(())
    }

    /// 2 for composite fonts, 1 for simple ones, None when the encoding is something exotic.
    pub fn code_len(&self, doc: &Document, n: usize) -> Option<usize> {
        let f = self.font(doc, n)?;
        if f.get(b"Subtype").ok()?.as_name().ok()? != b"Type0" {
            return Some(1);
        }
        (f.get(b"Encoding").and_then(|e| doc.dereference(e)).ok()?.1.as_name().ok()? == b"Identity-H").then_some(2)
    }
    fn font<'a>(&'a self, doc: &'a Document, n: usize) -> Option<&'a Dictionary> {
        doc.dereference(self.fonts.get(self.shows[n].st.font.get(1..)?).ok()?).ok()?.1.as_dict().ok()
    }
    pub fn font_id(&self, n: usize) -> Option<ObjectId> {
        self.fonts.get(self.shows[n].st.font.get(1..)?).ok()?.as_reference().ok()
    }
    /// Fonts that every reader supplies itself can draw letters the document never used:
    /// None, or Some(true) for the full Windows set and Some(false) for plain ASCII.
    pub fn built_in(&self, doc: &Document, n: usize) -> Option<bool> {
        let f = self.font(doc, n)?;
        let mut win = false;
        let named = match f.get(b"Encoding").and_then(|e| doc.dereference(e)).map(|e| e.1) {
            Ok(Object::Name(n)) => {
                win = n == b"WinAnsiEncoding";
                win || n == b"MacRomanEncoding"
            }
            Ok(_) => false,
            Err(_) => !f.get(b"BaseFont").and_then(|b| b.as_name()).is_ok_and(|b| b == b"Symbol" || b == b"ZapfDingbats"),
        };
        let outside = match f.get(b"FontDescriptor").and_then(|d| doc.dereference(d)).and_then(|d| d.1.as_dict()) {
            Ok(d) => !d.has(b"FontFile") && !d.has(b"FontFile2") && !d.has(b"FontFile3"),
            Err(_) => true,
        };
        (named && outside && f.get(b"Subtype").and_then(|s| s.as_name()).is_ok_and(|s| s == b"Type1" || s == b"TrueType")).then_some(win)
    }
    pub fn codes(&self, n: usize) -> &[u8] {
        &self.shows[n].codes
    }

    /// Apply changes. `at` gives each text run's position matrix, as PDFium reports it.
    pub fn rewrite(&self, doc: &mut Document, at: &[Mat], ch: &Changes) -> Result<()> {
        let mut edits: Vec<(Range<usize>, Vec<u8>)> = vec![];
        for n in &ch.blank {
            let s = &self.shows[*n];
            let mut v = s.prefix.clone();
            // Later text may start where this ended: keep that spot in place.
            if let Some(next) = self.shows.get(n + 1).filter(|x| x.flows) {
                let (m, o) = (&at[*n], &at[n + 1]);
                let l2 = m.a * m.a + m.b * m.b;
                if l2 > 0. && s.st.size != 0. {
                    let adv = ((o.e - m.e) * m.a + (o.f - m.f) * m.b) / l2;
                    v.extend(format!("[{:.3}] TJ", -adv / s.st.size * 1000.).bytes());
                }
                let _ = next;
            }
            edits.push((s.span.clone(), v));
        }
        for (n, m) in &ch.images {
            let r = self.images[*n].clone();
            let v = match m {
                Some(m) => [format!("q {} cm ", mat(m)).into_bytes(), self.src[r.clone()].to_vec(), b" Q".to_vec()].concat(),
                None => vec![],
            };
            edits.push((r, v));
        }
        edits.sort_by_key(|e| e.0.start);
        let mut out = vec![];
        const MARK: &[u8] = b"%pagewright\n";
        let wrapped = self.src.starts_with(MARK) && self.depth == 0 && self.min_depth == 0;
        if !wrapped {
            out.extend(MARK);
            out.extend(b"q ".repeat(1 + (-self.min_depth) as usize));
        }
        let mut k = 0;
        for (r, v) in edits {
            out.extend(&self.src[k..r.start]);
            out.push(b' ');
            out.extend(v);
            out.push(b' ');
            k = r.end;
        }
        out.extend(&self.src[k..]);
        if !wrapped {
            out.extend(b" Q".repeat((1 - self.min_depth + self.depth).max(0) as usize));
            out.push(b'\n');
        }
        for d in &ch.draw {
            let s = &self.shows[d.like];
            let st = &s.st;
            let fill = match d.color {
                Some(c) => format!("{:.4} {:.4} {:.4} rg", c[0] as f64 / 255., c[1] as f64 / 255., c[2] as f64 / 255.).into_bytes(),
                None => st.fill.clone(),
            };
            out.extend(b"q ");
            for p in [&st.gs, &fill, &st.stroke] {
                out.extend(p);
                out.push(b' ');
            }
            out.extend(b"BT ");
            out.extend(&st.font);
            out.extend(format!(" {} Tf {} Tc {} Tw {} Tr {} Tm [", st.size, if d.plain { 0. } else { st.tc }, if d.plain { 0. } else { st.tw }, st.tr, mat(&d.at)).bytes());
            out.extend(d.body.as_ref().unwrap_or(&s.body));
            out.extend(b"] TJ ET Q\n");
        }
        let id = doc.add_object(Stream::new(Dictionary::new(), out));
        doc.get_object_mut(self.id)?.as_dict_mut()?.set("Contents", id);
        Ok(())
    }
}
fn mat(m: &Mat) -> String {
    format!("{:.6} {:.6} {:.6} {:.6} {:.4} {:.4}", m.a, m.b, m.c, m.d, m.e, m.f)
}

pub struct Draw {
    /// Take font, spacing and colour from this run
    pub like: usize,
    pub at: Mat,
    /// New TJ array body, or the original text when None
    pub body: Option<Vec<u8>>,
    pub color: Option<[u8; 3]>,
    /// Ignore the original letter and word spacing
    pub plain: bool,
}
#[derive(Default)]
pub struct Changes {
    pub blank: HashSet<usize>,
    /// Move by this matrix (applied before the current one), or delete
    pub images: Vec<(usize, Option<Mat>)>,
    pub draw: Vec<Draw>,
    /// Areas (as displayed) that are expected to look different
    pub touched: Vec<Rect>,
}

/// Spell `text` with codes the document already uses for each letter.
pub fn spell(text: &str, map: &HashMap<char, Vec<u8>>) -> Option<Vec<u8>> {
    let mut v = vec![];
    for c in text.chars() {
        match map.get(&c) {
            Some(code) => v.extend(format!("<{}>", code.iter().map(|b| format!("{b:02X}")).collect::<String>()).bytes()),
            // Typeset documents often have no space character, only gaps.
            None if c == ' ' => v.extend(b" -300 "),
            None => return None,
        }
    }
    Some(v)
}
pub fn check(ok: bool) -> Result<()> {
    if !ok {
        bail!("This page is built in an unusual way, so that text can’t be changed safely.");
    }
    Ok(())
}

/// Copy each layer page's drawing onto a page of `doc`, over or under what is there.
/// `pairs` is (target page, layer page), both zero-based.
pub fn graft(doc: &mut Document, mut layer: Document, pairs: &[(usize, usize)], behind: bool) -> Result<()> {
    let first = doc.max_id;
    layer.renumber_objects_with(doc.max_id + 1);
    doc.max_id = layer.max_id;
    let from = layer.get_pages();
    let to = doc.get_pages();
    let mut jobs = vec![];
    for (n, (t, l)) in pairs.iter().enumerate() {
        // Unique per layer, so stacking several on one page never mixes up their fonts.
        let tag = format!("Pw{first:x}x{n:x}");
        let lid = *from.get(&(*l as u32 + 1)).ok_or_else(|| anyhow!("Missing layer."))?;
        let tid = *to.get(&(*t as u32 + 1)).ok_or_else(|| anyhow!("Page {} is missing.", t + 1))?;
        let mut raw = vec![];
        for s in layer.get_page_contents(lid) {
            let st = layer.get_object(s)?.as_stream()?;
            raw.extend(if st.dict.has(b"Filter") { st.decompressed_content()? } else { st.content.clone() });
            raw.push(b'\n');
        }
        let res = layer.get_dictionary(lid)?.get(b"Resources").and_then(|r| layer.dereference(r)).and_then(|r| r.1.as_dict()).cloned().unwrap_or_default();
        let mut subs = vec![];
        let mut names = HashSet::new();
        for (k, v) in res.iter() {
            if let Ok((_, Object::Dictionary(d))) = layer.dereference(v) {
                names.extend(d.iter().map(|x| x.0.clone()));
                subs.push((k.clone(), d.clone()));
            }
        }
        let mut out = b"q ".to_vec();
        let mut i = skip(&raw, 0);
        while i < raw.len() {
            let e = object_end(&raw, i).ok_or_else(|| anyhow!("Bad layer."))?;
            if raw[i] == b'/' && names.contains(&raw[i + 1..e]) {
                out.push(b'/');
                out.extend(tag.bytes());
                out.extend(&raw[i + 1..e]);
            } else {
                out.extend(&raw[i..e]);
            }
            out.push(b' ');
            i = skip(&raw, e);
        }
        out.extend(b"Q\n");
        jobs.push((tid, out, subs, tag));
    }
    let skip_ids: HashSet<ObjectId> = from.values().copied().collect();
    for (id, mut o) in layer.objects {
        if !skip_ids.contains(&id) {
            if let Object::Stream(s) = &mut o {
                let _ = s.compress();
            }
            doc.objects.insert(id, o);
        }
    }
    for (tid, out, subs, tag) in jobs {
        // Resources may be shared with other pages, so this page gets its own copy.
        let mut res = Dictionary::new();
        let mut cur = Some(tid);
        for _ in 0..32 {
            let Some(c) = cur else { break };
            let d = doc.get_dictionary(c)?;
            if let Ok(r) = d.get(b"Resources").and_then(|r| doc.dereference(r)).and_then(|r| r.1.as_dict()) {
                res = r.clone();
                break;
            }
            cur = d.get(b"Parent").and_then(|p| p.as_reference()).ok();
        }
        for (k, add) in subs {
            let mut d = res.get(&k).and_then(|r| doc.dereference(r)).and_then(|r| r.1.as_dict()).cloned().unwrap_or_default();
            for (n, v) in add.iter() {
                d.set([tag.as_bytes(), n].concat(), v.clone());
            }
            res.set(k, d);
        }
        let old = doc.get_page_contents(tid);
        // Unbalanced pages would otherwise leak their coordinate system into ours.
        let (mut open, mut close) = (b"q\n".to_vec(), b"\nQ\n".to_vec());
        if let Ok(p) = Page::read(doc, tid) {
            open = b"q ".repeat((1 - p.min_depth) as usize);
            close = b" Q".repeat((1 - p.min_depth + p.depth).max(0) as usize);
            close.push(b'\n');
        }
        let mut add = |b: Vec<u8>| Object::Reference(doc.add_object(Stream::new(Dictionary::new(), b)));
        let mut list = vec![];
        if behind {
            list.push(add(out.clone()));
        }
        list.push(add(open));
        list.extend(old.into_iter().map(Object::Reference));
        list.push(add(close));
        if !behind {
            list.push(add(out));
        }
        let page = doc.get_object_mut(tid)?.as_dict_mut()?;
        page.set("Contents", list);
        page.set("Resources", res);
    }
    Ok(())
}
