//! Digital signatures (PKCS#7 detached, RSA with SHA-256), added as an incremental update so
//! that the original bytes, and any earlier signatures, stay intact.
use crate::structure::{catalog_part, text};
use anyhow::{anyhow, bail, Context, Result};
use lopdf::{dictionary, Document, IncrementalDocument, Object, StringFormat};
use p12_keystore::{Certificate, EncryptionAlgorithm, KeyStore, KeyStoreEntry, PrivateKeyChain};
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use rsa::{Pkcs1v15Sign, RsaPrivateKey};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

// ---- just enough DER
fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let mut v = vec![tag];
    if n < 128 {
        v.push(n as u8);
    } else {
        let b: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
        v.push(0x80 | b.len() as u8);
        v.extend(b);
    }
    v.extend(body);
    v
}
fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    der(0x30, &parts.concat())
}
fn set(mut parts: Vec<Vec<u8>>) -> Vec<u8> {
    parts.sort();
    der(0x31, &parts.concat())
}
fn oid(s: &str) -> Vec<u8> {
    let n: Vec<u32> = s.split('.').map(|x| x.parse().unwrap()).collect();
    let mut b = vec![(n[0] * 40 + n[1]) as u8];
    for v in &n[2..] {
        let mut t = vec![(v & 127) as u8];
        let mut v = v >> 7;
        while v > 0 {
            t.push((v & 127) as u8 | 128);
            v >>= 7;
        }
        b.extend(t.iter().rev());
    }
    der(6, &b)
}
/// (tag, header length, total length) of the element at the start of `d`
fn head(d: &[u8]) -> Option<(u8, usize, usize)> {
    let l = *d.get(1)? as usize;
    let (h, n) = if l < 128 { (2, l) } else { (2 + (l & 127), d.get(2..2 + (l & 127))?.iter().fold(0usize, |a, b| (a << 8) | *b as usize)) };
    (d.len() >= h + n).then_some((d[0], h, h + n))
}
fn kids(d: &[u8]) -> Option<Vec<&[u8]>> {
    let (_, h, t) = head(d)?;
    let (mut k, mut v) = (h, vec![]);
    while k < t {
        let n = head(&d[k..t])?.2;
        v.push(&d[k..k + n]);
        k += n;
    }
    Some(v)
}
/// (year, month, day, hour, minute, second) in UTC
pub fn civil(t: u64) -> (i64, u64, u64, u64, u64, u64) {
    let days = (t / 86400) as i64 + 719468;
    let era = days / 146097;
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m as u64, (doy - (153 * mp + 2) / 5 + 1) as u64, t % 86400 / 3600, t % 3600 / 60, t % 60)
}
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn time(t: u64) -> Vec<u8> {
    let c = civil(t);
    if c.0 < 2050 { der(0x17, format!("{:02}{:02}{:02}{:02}{:02}{:02}Z", c.0 % 100, c.1, c.2, c.3, c.4, c.5).as_bytes()) } else { der(0x18, format!("{:04}{:02}{:02}{:02}{:02}{:02}Z", c.0, c.1, c.2, c.3, c.4, c.5).as_bytes()) }
}
const SHA256: &str = "2.16.840.1.101.3.4.2.1";
const RSA_SHA256: &str = "1.2.840.113549.1.1.11";
fn alg(o: &str) -> Vec<u8> {
    seq(&[oid(o), der(5, &[])])
}

/// A self-made ID. Other people see it as "not verified" until they choose to trust it.
pub fn create(name: &str, email: &str, password: &str) -> Result<Vec<u8>> {
    if name.trim().is_empty() {
        bail!("Enter your name.");
    }
    if password.chars().count() < 6 {
        bail!("Choose a password of at least 6 characters.");
    }
    let key = RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048)?;
    let spki = key.to_public_key().to_public_key_der()?.as_bytes().to_vec();
    let mut serial: [u8; 16] = rand::random();
    serial[0] = serial[0] & 0x7f | 1;
    let mut dn = vec![set(vec![seq(&[oid("2.5.4.3"), der(12, name.trim().as_bytes())])])];
    if !email.trim().is_empty() {
        if !email.is_ascii() {
            bail!("That email address has characters that are not allowed.");
        }
        dn.push(set(vec![seq(&[oid("1.2.840.113549.1.9.1"), der(0x16, email.trim().as_bytes())])]));
    }
    let dn = seq(&dn);
    // digital signature + non-repudiation
    let usage = seq(&[oid("2.5.29.15"), der(1, &[255]), der(4, &der(3, &[6, 0xC0]))]);
    let t = now();
    let tbs = seq(&[der(0xA0, &der(2, &[2])), der(2, &serial), alg(RSA_SHA256), dn.clone(), seq(&[time(t - 86400), time(t + 5 * 365 * 86400)]), dn, spki, der(0xA3, &seq(&[usage]))]);
    let sig = key.sign(Pkcs1v15Sign::new::<Sha256>(), &Sha256::digest(&tbs))?;
    let cert = seq(&[tbs, alg(RSA_SHA256), der(3, &[vec![0], sig].concat())]);
    let chain = PrivateKeyChain::new(key.to_pkcs8_der()?.as_bytes().to_vec(), serial.to_vec(), vec![Certificate::from_der(&cert).map_err(|e| anyhow!("{e}"))?]);
    let mut ks = KeyStore::new();
    ks.add_entry(name.trim(), KeyStoreEntry::PrivateKeyChain(chain));
    ks.writer(password).encryption_algorithm(EncryptionAlgorithm::PbeWithHmacSha256AndAes256).write().map_err(|e| anyhow!("{e}"))
}

struct Id {
    key: RsaPrivateKey,
    certs: Vec<Vec<u8>>,
    name: String,
}
fn open(p12: &[u8], password: &str) -> Result<Id> {
    let ks = KeyStore::from_pkcs12(p12, password).map_err(|_| anyhow!("That digital ID could not be opened. Check the password."))?;
    let (alias, c) = ks.private_key_chain().ok_or_else(|| anyhow!("That file has no signing key in it."))?;
    let key = RsaPrivateKey::from_pkcs8_der(c.key()).map_err(|_| anyhow!("Only RSA digital IDs are supported."))?;
    let certs: Vec<Vec<u8>> = c.chain().iter().map(|c| c.as_der().to_vec()).collect();
    if certs.is_empty() {
        bail!("That file has no certificate in it.");
    }
    let subject = c.chain()[0].subject().to_string();
    let name = subject.split(',').find_map(|p| p.trim().strip_prefix("CN=")).unwrap_or(alias).to_string();
    Ok(Id { key, certs, name })
}
fn cms(id: &Id, digest: &[u8]) -> Result<Vec<u8>> {
    let bad = || anyhow!("The certificate could not be read.");
    let tbs = kids(&id.certs[0]).and_then(|k| k.first().and_then(|t| kids(t))).ok_or_else(bad)?;
    let o = (tbs.first().ok_or_else(bad)?[0] == 0xA0) as usize;
    let (serial, issuer) = (tbs.get(o).ok_or_else(bad)?.to_vec(), tbs.get(o + 2).ok_or_else(bad)?.to_vec());
    let attr = |o: &str, v: Vec<u8>| seq(&[oid(o), set(vec![v])]);
    let v2 = seq(&[seq(&[seq(&[der(4, &Sha256::digest(&id.certs[0]))])])]);
    let attrs = set(vec![attr("1.2.840.113549.1.9.3", oid("1.2.840.113549.1.7.1")), attr("1.2.840.113549.1.9.4", der(4, digest)), attr("1.2.840.113549.1.9.16.2.47", v2)]);
    let sig = id.key.sign(Pkcs1v15Sign::new::<Sha256>(), &Sha256::digest(&attrs))?;
    let mut inner = attrs.clone();
    inner[0] = 0xA0;
    let signer = seq(&[der(2, &[1]), seq(&[issuer, serial]), alg(SHA256), inner, alg("1.2.840.113549.1.1.1"), der(4, &sig)]);
    let sd = seq(&[der(2, &[1]), der(0x31, &alg(SHA256)), seq(&[oid("1.2.840.113549.1.7.1")]), der(0xA0, &id.certs.concat()), der(0x31, &signer)]);
    Ok(seq(&[oid("1.2.840.113549.1.7.2"), der(0xA0, &sd)]))
}

/// `look` draws the visible mark: (page, rectangle in page space, appearance stream).
pub fn sign(pdf: &[u8], p12: &[u8], password: &str, reason: &str, place: &str, visible: bool) -> Result<(Vec<u8>, String)> {
    let id = open(p12, password)?;
    let prev = Document::load_mem(pdf).context("This PDF’s structure could not be read.")?;
    if prev.is_encrypted() {
        bail!("Unlock the PDF first; password-protected files can’t be signed.");
    }
    let pages = prev.get_pages();
    let pid = *pages.values().last().ok_or_else(|| anyhow!("This PDF has no pages."))?;
    let root = prev.trailer.get(b"Root")?.as_reference()?;
    let media = crate::engine::Pdf::load(std::sync::Arc::new(pdf.to_vec()), None)?;
    let last = media.page_count() - 1;
    let (w, h) = media.page_size(last);
    let box_ = media.view_matrix(last)?.inv().rect(&crate::geom::Rect::new(w - 226., h - 86., w - 36., h - 36.));
    drop(media);

    let mut inc = IncrementalDocument::create_from(pdf.to_vec(), prev);
    inc.opt_clone_object_to_new_document(root)?;
    inc.opt_clone_object_to_new_document(pid)?;
    let old = inc.get_prev_documents();
    let form_now = old.get_dictionary(root)?.get(b"AcroForm").and_then(|f| old.dereference(f)).and_then(|f| f.1.as_dict()).cloned().unwrap_or_default();
    let mut fields = form_now.get(b"Fields").and_then(|f| old.dereference(f)).and_then(|f| f.1.as_array()).cloned().unwrap_or_default();
    let mut annots = old.get_dictionary(pid)?.get(b"Annots").and_then(|f| old.dereference(f)).and_then(|f| f.1.as_array()).cloned().unwrap_or_default();
    let c = civil(now());
    const ROOM: usize = 16384;
    const RANGE: i64 = 9_999_999_999;
    let doc = &mut inc.new_document;
    let mut v = dictionary! { "Type" => "Sig", "Filter" => "Adobe.PPKLite", "SubFilter" => "adbe.pkcs7.detached", "Name" => text(&id.name),
        "M" => text(&format!("D:{:04}{:02}{:02}{:02}{:02}{:02}Z", c.0, c.1, c.2, c.3, c.4, c.5)),
        "ByteRange" => vec![0.into(), RANGE.into(), RANGE.into(), RANGE.into()], "Contents" => Object::String(vec![0; ROOM], StringFormat::Hexadecimal) };
    for (k, t) in [("Reason", reason), ("Location", place)] {
        if !t.trim().is_empty() {
            v.set(k, text(t.trim()));
        }
    }
    let v = doc.add_object(v);
    let mut f = dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => text(&format!("Signature{}", fields.len() + 1)), "V" => v, "P" => pid, "F" => 132,
        "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()] };
    if visible {
        let helv = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let esc = |s: &str| s.chars().map(|c| match c { '(' | ')' | '\\' => format!("\\{c}"), ' '..='~' => c.to_string(), '\u{a1}'..='\u{ff}' => format!("\\{:03o}", c as u32), _ => "?".into() }).collect::<String>();
        let (bw, bh) = (box_.w(), box_.h());
        let mut lines = vec![format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", c.0, c.1, c.2, c.3, c.4)];
        if !reason.trim().is_empty() {
            lines.push(reason.trim().chars().take(44).collect());
        }
        let small: String = lines.iter().map(|l| format!("0 -11 Td ({}) Tj ", esc(l))).collect();
        let body = format!("0.05 0.49 0.45 RG 1 w 0.5 0.5 {:.1} {:.1} re S BT /F 7 Tf 0.3 g 8 {:.1} Td (Digitally signed by) Tj /F 11 Tf 0 g 0 -13 Td ({}) Tj /F 7 Tf 0.3 g {small}ET", bw - 1., bh - 1., bh - 11., esc(&id.name.chars().take(32).collect::<String>()));
        let ap = doc.add_object(lopdf::Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), Object::Real(bw as f32), Object::Real(bh as f32)], "Resources" => dictionary! { "Font" => dictionary! { "F" => helv } } }, body.into_bytes()));
        f.set("Rect", [box_.x0, box_.y0, box_.x1, box_.y1].iter().map(|x| Object::Real(*x as f32)).collect::<Vec<_>>());
        f.set("AP", dictionary! { "N" => ap });
    }
    let f = doc.add_object(f);
    fields.push(f.into());
    annots.push(f.into());
    let mut form = form_now;
    form.set("Fields", fields);
    form.set("SigFlags", 3);
    doc.get_object_mut(root)?.as_dict_mut()?.remove(b"AcroForm");
    let fid = doc.add_object(form);
    doc.get_object_mut(root)?.as_dict_mut()?.set("AcroForm", fid);
    doc.get_object_mut(pid)?.as_dict_mut()?.set("Annots", annots);
    let _ = catalog_part;

    let mut out = vec![];
    inc.save_to(&mut out)?;
    let start = pdf.len();
    let find = |hay: &[u8], n: &[u8]| hay.windows(n.len()).position(|w| w == n).map(|p| p + start);
    let zeros = [&b"<"[..], &vec![b'0'; ROOM * 2], b">"].concat();
    let a = find(&out[start..], &zeros).ok_or_else(|| anyhow!("Signing failed."))?;
    let b = a + zeros.len();
    let mark = format!("{RANGE} {RANGE} {RANGE}");
    let r = find(&out[start..], mark.as_bytes()).ok_or_else(|| anyhow!("Signing failed."))?;
    let real = format!("{a} {b} {}", out.len() - b);
    out[r..r + mark.len()].copy_from_slice(format!("{real:<w$}", w = mark.len()).as_bytes());
    let mut h = Sha256::new();
    h.update(&out[..a]);
    h.update(&out[b..]);
    let sig = cms(&id, &h.finalize())?;
    if sig.len() > ROOM {
        bail!("That certificate chain is too long.");
    }
    let hex: String = sig.iter().map(|b| format!("{b:02x}")).collect();
    out[a + 1..a + 1 + hex.len()].copy_from_slice(hex.as_bytes());
    Ok((out, id.name))
}
