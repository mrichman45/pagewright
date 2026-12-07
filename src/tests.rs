use crate::engine::*;
use crate::geom::*;
use crate::{surgery, tools};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

// PDFium is not thread-safe, so tests take turns.
static L: Mutex<()> = Mutex::new(());
fn lock() -> MutexGuard<'static, ()> {
    L.lock().unwrap_or_else(|e| e.into_inner())
}
fn fx(n: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(n)
}
fn basic() -> Pdf {
    Pdf::open(&fx("basic.pdf"), None).unwrap()
}
fn again(p: &Pdf) -> Pdf {
    Pdf::load(Arc::new(p.save().unwrap()), None).unwrap()
}
fn text_item(p: &Pdf, page: usize, has: &str) -> (Item, String, Style) {
    let it = p.items(page).unwrap().into_iter().find(|i| matches!(&i.kind, ItemKind::Text { text, .. } if text.contains(has))).expect(has);
    let ItemKind::Text { text, style, .. } = it.kind.clone() else { unreachable!() };
    (it, text, style)
}
fn ink(p: &Pdf, page: usize, r: Rect) -> usize {
    let k = 2.0;
    let img = p.render(page, k, true, false).unwrap();
    let mut n = 0;
    for y in (r.y0 * k) as u32..((r.y1 * k) as u32).min(img.height()) {
        for x in (r.x0 * k) as u32..((r.x1 * k) as u32).min(img.width()) {
            n += (img.get_pixel(x, y).0[..3].iter().any(|c| *c < 200)) as usize;
        }
    }
    n
}

#[test]
fn edits_standard_font_in_place() {
    let _g = lock();
    let mut p = basic();
    let (it, t, st) = text_item(&p, 0, "Invoice");
    assert_eq!(t, "Invoice number 4471 for March");
    assert!((st.size - 14.0).abs() < 0.1 && st.family == Family::Sans && !st.bold);
    assert!(!p.edit_text(0, &it, "Invoice number 9920 for “April” – café €5", &st).unwrap());
    let q = again(&p);
    let s = q.text(0).unwrap();
    assert!(s.contains("Invoice number 9920 for “April” – café €5") && !s.contains("4471"), "{s}");
}
#[test]
fn embedded_subset_font_is_kept_or_replaced() {
    let _g = lock();
    let mut p = basic();
    let (it, t, st) = text_item(&p, 0, "subset");
    assert_eq!(t, "Embedded subset: total due now");
    // letters already in the subset keep the font
    assert!(!p.edit_text(0, &it, "Embedded note: due", &st).unwrap());
    let (it, t, st) = text_item(&p, 0, "note");
    assert_eq!(t, "Embedded note: due");
    // Z, Q and Cyrillic are not in it
    assert!(p.edit_text(0, &it, "Zebra Quiz Привет", &st).unwrap());
    let q = again(&p);
    assert!(q.text(0).unwrap().contains("Zebra Quiz Привет"));
    let (it, _, _) = text_item(&q, 0, "Zebra");
    assert!(ink(&q, 0, it.rect) > 300);
}
#[test]
fn rest_of_line_moves_with_edit() {
    let _g = lock();
    let mut p = basic();
    let (it, _, st) = text_item(&p, 0, "Bold start");
    assert!(st.bold);
    let x = text_item(&p, 0, "then plain").0.rect.x0;
    p.edit_text(0, &it, "A much longer bold start", &st).unwrap();
    let q = again(&p);
    let (a, b) = (text_item(&q, 0, "longer").0.rect, text_item(&q, 0, "then plain").0.rect);
    assert!(b.x0 > x + 30. && b.x0 > a.x1 && b.x0 < a.x1 + 8., "{a:?} {b:?}");
}
#[test]
fn restyle_move_delete() {
    let _g = lock();
    let mut p = basic();
    let (it, t, mut st) = text_item(&p, 0, "Invoice");
    st.size = 28.;
    st.color = [0, 0, 255];
    p.edit_text(0, &it, &t, &st).unwrap();
    let mut q = again(&p);
    let (it, _, s2) = text_item(&q, 0, "Invoice");
    assert!((s2.size - 28.).abs() < 0.2 && s2.color == [0, 0, 255] && (it.rect.x0 - 72.).abs() < 5.);
    let to = it.rect.shift(40., 100.);
    q.place_item(0, &it, &to).unwrap();
    let mut r = again(&q);
    let (it, _, _) = text_item(&r, 0, "Invoice");
    assert!((it.rect.x0 - to.x0).abs() < 1. && (it.rect.y0 - to.y0).abs() < 1.);
    r.delete_item(0, &it).unwrap();
    assert!(!again(&r).text(0).unwrap().contains("Invoice"));
}
#[test]
fn adds_on_rotated_page_where_clicked() {
    let _g = lock();
    let mut p = basic();
    let (w, h) = p.page_size(1);
    assert!(w > h);
    p.add_text(1, pt(300., 200.), "Hello\nSecond", &Style::default()).unwrap();
    let img = image::RgbaImage::from_pixel(10, 20, image::Rgba([0, 0, 0, 255]));
    p.add_image(1, &img, None, &Rect::new(500., 300., 520., 340.)).unwrap();
    p.add_shape(1, &Shape::Rect, pt(100., 400.), pt(180., 440.), [255, 0, 0], 2., None).unwrap();
    let q = again(&p);
    let (it, _, _) = text_item(&q, 1, "Hello");
    assert!((it.rect.x0 - 300.).abs() < 3. && it.rect.y0 > 198. && it.rect.y1 < 216., "{:?}", it.rect);
    assert!(ink(&q, 1, Rect::new(500., 300., 520., 340.)) > 3000);
    assert!(ink(&q, 1, Rect::new(98., 398., 182., 402.)) > 300);
    assert_eq!(ink(&q, 1, Rect::new(110., 410., 170., 430.)), 0);
}
#[test]
fn annotations_draw_move_and_delete() {
    let _g = lock();
    let p = basic();
    let spots = Rect::new(100., 400., 200., 450.);
    for s in [Shape::Rect, Shape::Ellipse, Shape::Line, Shape::Arrow, Shape::Ink(vec![vec![pt(100., 400.), pt(150., 440.), pt(200., 410.)]]), Shape::Marker(vec![pt(100., 420.), pt(200., 420.)])] {
        p.add_shape(0, &s, pt(100., 400.), pt(200., 450.), [0, 0, 0], 3., None).unwrap();
        let q = again(&p);
        assert!(ink(&q, 0, spots.grow(4.)) > 300);
        q.place_annot(0, 0, &spots.shift(200., 100.)).unwrap();
        assert_eq!(ink(&q, 0, spots.grow(6.)), 0);
        assert!(ink(&q, 0, spots.shift(200., 100.)) > 200);
        p.delete_annot(0, 0).unwrap();
        assert_eq!(ink(&p, 0, spots.grow(6.)), 0);
    }
    p.add_stamp_text(0, pt(300., 500.), "APPROVED", [200, 0, 0]).unwrap();
    p.add_stamp_image(0, &image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 90, 255])), &Rect::new(300., 600., 340., 620.)).unwrap();
    p.add_note(0, pt(20., 20.), "remember ü", [255, 200, 0]).unwrap();
    let (it, _, _) = text_item(&p, 0, "Invoice");
    for k in [AN_HIGHLIGHT, AN_UNDERLINE, AN_STRIKE] {
        p.add_markup(0, k, &[it.rect], [255, 220, 0]).unwrap();
    }
    let q = again(&p);
    let a = q.annots(0).unwrap();
    assert_eq!(a.len(), 6);
    assert_eq!(a[2].contents, "remember ü");
    assert!(ink(&q, 0, Rect::new(300., 600., 340., 620.)) > 2000 && ink(&q, 0, Rect::new(230., 480., 370., 520.)) > 1000);
    let px = *q.render(0, 2., true, false).unwrap().get_pixel((it.rect.x0 * 2. + 1.) as u32, (it.rect.y0 * 2. + 1.) as u32);
    assert!(px[2] < 60, "highlight missing: {px:?}");
}
#[test]
fn redaction_really_removes() {
    let _g = lock();
    let mut p = basic();
    let r = text_item(&p, 2, "Secret").0.rect;
    let out = surgery::redact(&mut p, &BTreeMap::from([(2usize, vec![r])])).unwrap();
    let d = lopdf::Document::load_mem(&out).unwrap();
    let mut all = format!("{:?}", d.trailer);
    for o in d.objects.values() {
        all += &match o {
            lopdf::Object::Stream(s) => format!("{:?}{}", s.dict, String::from_utf8_lossy(&s.decompressed_content().unwrap_or(s.content.clone()))),
            o => format!("{o:?}"),
        };
    }
    for w in ["123-45", "Secret", "Hidden Person", "Public line"] {
        assert!(!all.contains(w), "{w} survived");
    }
    let q = Pdf::load(Arc::new(out), None).unwrap();
    assert_eq!(q.page_count(), 3);
    assert!(q.text(0).unwrap().contains("Invoice") && q.text(2).unwrap().trim().is_empty());
    let area = (r.w() * 2.).floor() * (r.h() * 2.).floor();
    assert!(ink(&q, 2, r) as f64 > area * 0.9);
}
#[test]
fn forms_fill_by_mouse_and_keyboard() {
    let _g = lock();
    let mut p = basic();
    p.enable_form();
    let field = pt(100., 792. - 412.);
    assert!(p.field_at(2, field) && !p.field_at(2, pt(10., 10.)));
    for k in [0, 1, 2] {
        p.form_mouse(2, field, k);
    }
    p.form_select_all(2);
    p.form_text(2, "Ada");
    p.form_key(2, 8, 0);
    p.form_text(2, "a L.");
    let check = pt(80., 792. - 368.);
    for k in [0, 1, 2] {
        p.form_mouse(2, check, k);
    }
    p.form_blur();
    assert!(p.form_poll().0);
    let v = p.save().unwrap();
    let d = lopdf::Document::load_mem(&v).unwrap();
    let vals: Vec<String> = d.objects.values().filter_map(|o| o.as_dict().ok()?.get(b"V").ok().map(|v| format!("{v:?}"))).collect();
    assert!(vals.iter().any(|v| v.contains("Ada L.")), "{vals:?}");
    assert!(vals.iter().any(|v| v.contains("Yes")), "{vals:?}");
}
#[test]
fn page_operations() {
    let _g = lock();
    let p = basic();
    p.move_pages(&[2], 0).unwrap();
    assert!(p.text(0).unwrap().contains("Secret"));
    p.insert_blank(1, 300., 400.).unwrap();
    p.delete_pages(&[0]).unwrap();
    assert_eq!((p.page_count(), p.page_size(0)), (3, (300., 400.)));
    p.rotate(&[0], 1).unwrap();
    assert_eq!(again(&p).page_size(0), (400., 300.));
    assert!(p.delete_pages(&[0, 1, 2]).is_err());
    p.crop(1, 50., 60., 70., 80.).unwrap();
    let q = again(&p);
    assert_eq!(q.page_size(1), (612. - 120., 792. - 140.));
    let (it, _, _) = text_item(&q, 1, "Invoice");
    assert!((it.rect.x0 - 22.).abs() < 3. && (it.rect.y1 - 32.).abs() < 6., "{:?}", it.rect);
}
#[test]
fn passwords() {
    let _g = lock();
    let v = surgery::encrypt(&basic().save().unwrap(), "pä ss").unwrap();
    let a = Arc::new(v);
    assert_eq!(Pdf::load(a.clone(), Some("no")).err().unwrap().to_string(), ERR_PASSWORD);
    let p = Pdf::load(a, Some("pä ss")).unwrap();
    assert!(!p.restricted());
    assert!(again(&p).text(0).unwrap().contains("Invoice"));
}
#[test]
fn page_ranges() {
    assert_eq!(tools::parse_pages("1-3, 7,9-", 10).unwrap(), [0, 1, 2, 6, 8, 9]);
    assert_eq!(tools::parse_pages("3-1", 5).unwrap(), [2, 1, 0]);
    assert_eq!(tools::parse_pages("", 2).unwrap(), [0, 1]);
    for bad in ["0", "6", "x", "1-9", ","] {
        assert!(tools::parse_pages(bad, 5).is_err(), "{bad}");
    }
}
#[test]
fn deleted_pages_leave_nothing_behind() {
    let _g = lock();
    let p = basic();
    p.delete_pages(&[2]).unwrap();
    let v = surgery::purge_deleted(&p.save().unwrap()).unwrap();
    let d = lopdf::Document::load_mem(&v).unwrap();
    assert!(!format!("{:?}", d.objects).contains("Hidden Person"));
    assert!(Pdf::load(Arc::new(v), None).unwrap().text(0).unwrap().contains("Invoice"));
    // pages that stay keep their fields
    let p = basic();
    p.delete_pages(&[0]).unwrap();
    let v = surgery::purge_deleted(&p.save().unwrap()).unwrap();
    let mut q = Pdf::load(Arc::new(v), None).unwrap();
    q.enable_form();
    assert!(q.has_form() && q.field_at(1, pt(100., 792. - 412.)));
}
#[test]
fn search() {
    let _g = lock();
    let p = basic();
    assert_eq!(p.find(0, "").unwrap(), []);
    assert_eq!(p.find(0, "  ").unwrap(), []);
    assert_eq!(p.find(0, "INVOICE").unwrap(), [(0, 7)]);
    // across a line break
    assert_eq!(p.find(0, "march embedded").unwrap().len(), 1);
}
/// Stress check over a folder of real files: PAGEWRIGHT_CORPUS=dir cargo test corpus -- --ignored --nocapture
#[test]
#[ignore]
fn corpus() {
    let _g = lock();
    for f in std::fs::read_dir(std::env::var("PAGEWRIGHT_CORPUS").unwrap()).unwrap().map(|f| f.unwrap().path()) {
        let Ok(mut p) = Pdf::open(&f, None) else { println!("{f:?}: did not open"); continue };
        let before = p.render(0, 1.5, true, false).unwrap();
        // adding things must never disturb what is there
        let mut a = Pdf::open(&f, None).unwrap();
        a.add_labels(&[(0, Label { at: pt(60., 12.), text: "under".into(), style: Style::default(), deg: 0., alpha: 255 })], true).unwrap();
        a.add_text(0, pt(5., 5.), "Aё", &Style::default()).unwrap();
        let ar = again(&a).render(0, 1.5, true, false).unwrap();
        let harm = before.enumerate_pixels().filter(|(x, y, p)| !Rect::new(0., 0., 120., 26.).contains(pt(*x as f64 / 1.5, *y as f64 / 1.5)) && p.0.iter().zip(ar.get_pixel(*x, *y).0).any(|(m, n)| m.abs_diff(n) > 24)).count();
        if harm > 0 { println!("{f:?}: ADDING disturbed {harm} pixels"); ar.save(format!("/tmp/d_add_{}.png", f.file_stem().unwrap().to_string_lossy())).unwrap(); }
        if again(&a).text(0).unwrap().matches("Aё").count() != 1 { println!("{f:?}: added text is missing"); }
        let fl = again(&a);
        fl.flatten().unwrap();
        let fr = again(&fl).render(0, 1.5, true, false).unwrap();
        let harm = ar.enumerate_pixels().filter(|(x, y, p)| p.0.iter().zip(fr.get_pixel(*x, *y).0).any(|(m, n)| m.abs_diff(n) > 60)).count();
        if harm > 20 { println!("{f:?}: FLATTEN changed {harm} pixels"); }
        let items = p.items(0).unwrap();
        let texts: Vec<&Item> = items.iter().filter(|i| matches!(&i.kind, ItemKind::Text { text, .. } if text.trim().chars().count() > 4)).collect();
        let Some(it) = texts.get(texts.len() / 2) else { println!("{f:?}: no editable text ({} items)", items.len()); continue };
        let ItemKind::Text { text, style, font } = &it.kind else { unreachable!() };
        let new: String = text.trim().chars().rev().collect::<String>().trim().into();
        let sub = p.edit_text(0, it, &new, style);
        let q = again(&p);
        let after = q.render(0, 1.5, true, false).unwrap();
        let keep = Rect::new(0., it.rect.y0 - 3., 9999., it.rect.y1 + 3.);
        let bad = before.enumerate_pixels().filter(|(x, y, a)| !keep.contains(pt(*x as f64 / 1.5, *y as f64 / 1.5)) && a.0.iter().zip(after.get_pixel(*x, *y).0).any(|(m, n)| m.abs_diff(n) > 24)).count();
        if bad > 0 { let n = f.file_stem().unwrap().to_string_lossy().into_owned(); before.save(format!("/tmp/d_{n}_a.png")).unwrap(); after.save(format!("/tmp/d_{n}_b.png")).unwrap(); }
        let sq = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        println!("{:<26} items {:<4} changed-elsewhere {bad:<6} readback {:<5} substituted {:?} [{font} {:.1}] {text:.40?}", f.file_name().unwrap().to_string_lossy(), items.len(), sq(&q.text(0).unwrap()).contains(&sq(&new)), sub.map_err(|e| e.to_string()), style.size);
    }
}

fn para_doc() -> Pdf {
    Pdf::open(&fx("para.pdf"), None).unwrap()
}
#[test]
fn paragraphs_rewrap_and_keep_bold() {
    let _g = lock();
    let mut p = para_doc();
    let para = p.paras(0).unwrap().into_iter().find(|x| x.text.contains("committee")).unwrap();
    assert_eq!(para.line_count(), 3, "{}", para.text);
    let n = p.paras(0).unwrap().len();
    let new = para.text.replace("lazy dog", "extremely lazy and rather elderly dog next door");
    p.rewrite(0, &[para.rewrite(&new, &para.style)]).unwrap();
    let q = again(&p);
    let after = q.paras(0).unwrap();
    let b = after.iter().find(|x| x.text.contains("elderly")).unwrap();
    assert_eq!(b.text, new);
    assert_eq!(after.len(), n);
    assert!((b.rect.x1 - para.rect.x1).abs() < 4. && b.line_count() >= 3, "{:?} {:?}", b.rect, para.rect);
    // the emphasised word keeps its own font
    let font = |p: &Pdf| p.items(0).unwrap().into_iter().find_map(|i| match i.kind { ItemKind::Text { text, font, .. } if text.trim() == "committee" => Some(font), _ => None });
    assert!(font(&q).is_some() && font(&q) == font(&para_doc()));
}
#[test]
fn unchanged_paragraph_text_lands_where_it_was() {
    let _g = lock();
    let mut p = para_doc();
    let para = p.paras(0).unwrap().into_iter().find(|x| x.text.contains("committee")).unwrap();
    // change only the last letter's line; widths must match the original typesetting
    let mut st = para.style;
    st.color = [0, 0, 200];
    p.rewrite(0, &[para.rewrite(&para.text, &st)]).unwrap();
    let b = again(&p).paras(0).unwrap().into_iter().find(|x| x.text.contains("committee")).unwrap();
    assert_eq!((b.line_count(), &b.text), (para.line_count(), &para.text));
    assert!((b.rect.x1 - para.rect.x1).abs() < 2. && (b.rect.y1 - para.rect.y1).abs() < 1.);
}
#[test]
fn find_and_replace() {
    let _g = lock();
    let mut p = basic();
    assert_eq!(p.replace_all(0..3, "line", "row", false).unwrap().0, 1);
    assert_eq!(p.replace_all(0..3, "INVOICE", "Receipt", false).unwrap().0, 1);
    assert_eq!(p.replace_all(0..3, "INVOICE", "x", true).unwrap().0, 0);
    let q = again(&p);
    assert!(q.text(0).unwrap().contains("Receipt number 4471 for March") && q.text(2).unwrap().contains("Public row"));
}

#[test]
fn fields_links_bookmarks_files_info() {
    use crate::structure::*;
    let _g = lock();
    let mut p = basic();
    p.enable_form();
    p.restructure(|d| {
        add_field(d, 0, &Rect::new(72., 300., 272., 322.), Field::Text, "city", &[])?;
        add_field(d, 0, &Rect::new(72., 260., 88., 276.), Field::Check, "agree", &[])?;
        add_field(d, 0, &Rect::new(72., 220., 200., 240.), Field::Choice, "size", &["S".into(), "Größe L".into()])?;
        add_link(d, 0, &Rect::new(300., 300., 400., 320.), &Target::Url("example.com/a".into()))?;
        add_link(d, 0, &Rect::new(300., 200., 400., 220.), &Target::Page(2))?;
        assert!(add_link(d, 0, &Rect::new(0., 0., 1., 1.), &Target::Url("javascript://x".into())).is_err());
        add_bookmark(d, None, "One", 0)?;
        add_bookmark(d, None, "Três", 2)?;
        add_bookmark(d, Some(0), "Two", 1)?;
        rename_bookmark(d, 0, "Uno")?;
        attach(d, "note.txt", b"hello".to_vec())?;
        attach(d, "../evil.txt", b"x".to_vec())?;
        set_info(d, &["Tïtle".into(), "Me".into(), String::new(), String::new()])
    })
    .unwrap();
    let at = pt(100., 792. - 311.);
    assert!(p.field_at(0, at) && p.field_at(0, pt(80., 792. - 268.)));
    (0..3).for_each(|w| p.form_mouse(0, at, w));
    p.form_text(0, "Paris");
    (0..3).for_each(|w| p.form_mouse(0, pt(80., 792. - 268.), w));
    p.form_blur();
    assert!(matches!(p.link_at(0, pt(350., 792. - 310.)), Some(LinkTarget::Url(u)) if u == "https://example.com/a"));
    assert!(matches!(p.link_at(0, pt(350., 792. - 210.)), Some(LinkTarget::Page(2))));
    let o: Vec<_> = p.outline().into_iter().map(|o| (o.title, o.page)).collect();
    assert_eq!(o, [("Uno".into(), Some(0)), ("Two".into(), Some(1)), ("Três".into(), Some(2))]);
    let v = p.save().unwrap();
    let mut d = lopdf::Document::load_mem(&v).unwrap();
    assert!(format!("{:?}", d.objects).contains("Paris"));
    let f = attachments(&d);
    assert_eq!(f.iter().map(|f| f.0.as_str()).collect::<std::collections::BTreeSet<_>>(), ["evil.txt", "note.txt"].into());
    assert_eq!(info(&d)[0], "Tïtle");
    delete_bookmark(&mut d, 1).unwrap();
    detach(&mut d, 0).unwrap();
    assert_eq!(attachments(&d).len(), 1);
    let mut v = vec![];
    d.save_to(&mut v).unwrap();
    assert_eq!(Pdf::load(Arc::new(v), None).unwrap().outline().len(), 2);
}
#[test]
fn permissions_are_enforced() {
    let _g = lock();
    let v = Arc::new(surgery::lock(&basic().save().unwrap(), "", "boss", lopdf::Permissions::PRINTABLE).unwrap());
    assert!(Pdf::load(v.clone(), None).unwrap().restricted());
    assert!(!Pdf::load(v, Some("boss")).unwrap().restricted());
}
#[test]
fn certificate_signature() {
    let _g = lock();
    let id = crate::cert::create("Ada Lövelace", "ada@example.com", "secret1").unwrap();
    let src = std::fs::read(fx("basic.pdf")).unwrap();
    assert!(crate::cert::sign(&src, &id, "wrong", "", "", true).is_err());
    let (one, name) = crate::cert::sign(&src, &id, "secret1", "I approve", "Paris", true).unwrap();
    assert!(one.starts_with(&src) && name.contains("Ada"));
    let (two, _) = crate::cert::sign(&one, &id, "secret1", "", "", false).unwrap();
    assert_eq!(Pdf::load(Arc::new(two.clone()), None).unwrap().page_count(), 3);
    std::fs::write(std::env::temp_dir().join("pw-signed.pdf"), two).unwrap();
    std::fs::write(std::env::temp_dir().join("pw-id.p12"), id).unwrap();
}
#[test]
fn sheets_and_sizes() {
    let _g = lock();
    let p = basic();
    p.crop(0, 20., 30., 40., 50.).unwrap();
    p.crop(1, 25., 35., 45., 55.).unwrap();
    let n = Pdf::load(Arc::new(p.n_up(2, 1, (792., 612.)).unwrap()), None).unwrap();
    assert_eq!((n.page_count(), n.page_size(0)), (2, (792., 612.)));
    let r = Pdf::load(Arc::new(p.resized(306., 396.).unwrap()), None).unwrap();
    assert_eq!((r.page_size(0), r.page_size(1)), ((306., 396.), (396., 306.)));
    for i in 0..3 {
        // same picture, scaled and centred
        let ((w, h), (pw, ph)) = (r.page_size(i), p.page_size(i));
        let z = (w / pw).min(h / ph);
        let c = p.chars(i).unwrap();
        let t = Rect::from_pts(&c.iter().filter(|c| !c.c.is_control() && c.c != ' ').flat_map(|c| c.r.corners()).collect::<Vec<_>>());
        let (dx, dy) = ((w - pw * z) / 2., (h - ph * z) / 2.);
        let want = Rect::new(t.x0 * z + dx - 2., t.y0 * z + dy - 2., t.x1 * z + dx + 2., t.y1 * z + dy + 2.);
        assert!(ink(&r, i, want) > 100, "page {i}");
        assert_eq!(ink(&r, i, Rect::new(0., 0., w, want.y0.max(0.))), 0, "page {i}");
    }
}
#[test]
fn edited_paragraph_stays_one_paragraph() {
    let _g = lock();
    let mut p = para_doc();
    let para = p.paras(0).unwrap().into_iter().find(|x| x.text.contains("committee")).unwrap();
    assert!(para.style.family == Family::Serif);
    // S is not in the document's font, so a stand-in is drawn after everything else
    let new = format!("Surprisingly, {}", para.text);
    assert!(p.rewrite(0, &[para.rewrite(&new, &para.style)]).unwrap());
    let b = again(&p).paras(0).unwrap().into_iter().find(|x| x.text.contains("committee")).unwrap();
    assert_eq!(b.text, new);
    assert_eq!(b.line_count(), 3);
}
#[test]
#[ignore]
fn corpus_paragraphs() {
    let _g = lock();
    for f in std::fs::read_dir(std::env::var("PAGEWRIGHT_CORPUS").unwrap()).unwrap().map(|f| f.unwrap().path()) {
        let Ok(p) = Pdf::open(&f, None) else { continue };
        let t = std::time::Instant::now();
        let paras = p.paras(0).unwrap_or_default();
        let ms = t.elapsed().as_millis();
        let (mut ok, mut sub, mut errs) = (0, 0, vec![]);
        for q in paras.iter().filter(|q| q.text.chars().count() > 12).take(8) {
            let mut d = Pdf::open(&f, None).unwrap();
            let k = q.text.find(' ').map(|k| k + 1).unwrap_or(0);
            let word: String = q.text[k..].split(' ').next().unwrap().into();
            let new = format!("{}{word} {}", &q.text[..k], &q.text[k..]);
            match d.rewrite(0, &[q.rewrite(&new, &q.style)]) {
                Ok(s) => {
                    let sq = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                    if sq(&again(&d).text(0).unwrap()).contains(&sq(&format!("{word}{word}"))) { ok += 1 } else { errs.push(format!("lost {new:.40}")) }
                    sub += s as usize;
                }
                Err(e) => errs.push(e.to_string()),
            }
        }
        if !paras.is_empty() { println!("{:<16} paras {:<3} multi {:<3} {ms}ms ok {ok} sub {sub} {errs:.1?}", f.file_name().unwrap().to_string_lossy(), paras.len(), paras.iter().filter(|q| q.line_count() > 1).count()); }
    }
}
#[test]
fn header_codes() {
    let f = |t: &str| tools::fill_codes(t, 3, 12, (2026, 12, 7), "Report {n}", "000042");
    assert_eq!(f("A - <<1>>"), "A - 3");
    assert_eq!(f("<<Page 1 of n>> <<1/n>>"), "Page 3 of 12 3/12");
    assert_eq!(f("<<mm/dd/yyyy>> <<d mmm yy>>"), "12/07/2026 7 Dec 26");
    assert_eq!(f("<<Bates Number#6#1>> {bates}"), "000042 000042");
    assert_eq!(f("{n}/{t} {file} {date}"), "3/12 Report {n} 2026-12-07");
    assert_eq!(f("a << b >> c <<draft>> é<<"), "a << b >> c <<draft>> é<<");
}
#[test]
fn profiles_leave_out_passwords() {
    let t = tools::find("protect").unwrap();
    let mut o = tools::defaults(t);
    o.insert("new_password".into(), "secret".into());
    o.insert("owner".into(), "boss".into());
    o.insert("password".into(), "old".into());
    let k = crate::profiles::keep(t, &o);
    assert_eq!(k.keys().collect::<Vec<_>>(), ["limit"]);
    assert_eq!(crate::profiles::next_name(&[("Profile 1".into(), k)]), "Profile 2");
}
#[test]
fn even_and_odd_subsets() {
    assert_eq!(tools::parse_pages("even", 5).unwrap(), [1, 3]);
    assert_eq!(tools::parse_pages("2-5 Odd", 9).unwrap(), [2, 4]);
    assert!(tools::parse_pages("3 even", 5).is_err() && tools::parse_pages("2-9", 5).is_err());
    // pages 3 to 8, even only: 4, 6, 8 are 2nd, 4th and 6th of six
    assert_eq!(tools::parse_subset("3-8 even", 10).unwrap(), (vec![(1, 3), (3, 5), (5, 7)], 6));
}
