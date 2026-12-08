# Pagewright

Offline PDF editor and toolbox for Linux and Windows, written in Rust.

- **Edit:** whole paragraphs that re-wrap, single lines, pictures (turn, crop, replace), links, crop, find and replace. Headers, page numbers and watermarks with a live preview; update or remove them later.
- **Comment:** highlight, underline, strike out, draw, notes, text boxes, callouts, replies, stamps, measure, list of all comments.
- **Forms and sign:** fill in, create fields (with radio buttons, required fields and sums), drawn/typed/photo signatures, certificate signatures, signature check.
- **Pages:** reorder, cut, copy, paste, duplicate, rotate, flip, delete, extract, print a selection. Drop PDFs, Word, Excel, OpenDocument files or pictures on the thumbnails to insert them, drag pages onto another PDF’s tab to copy them, or scan straight in. **Protect:** redact (with a private-info finder), passwords, properties, attachments.
- **View:** two pages, sepia, night, full-screen presenting, bookmarks, read aloud, snapshot.
- **33 tools** for merging, splitting, compressing, OCR, converting, signing, stamping and protecting in bulk.

## Install
Linux: unpack `pagewright-linux-x64.tar.gz`, run `./install.sh` (`--uninstall` removes it).
Windows: run `Pagewright.exe` (one file, nothing to install) or `Pagewright-Setup.exe` (adds a Start menu entry). They are not code-signed, so SmartScreen may ask you to confirm.

Virtual machines without a graphics driver (WinBoat, for example) are fine: the window is then drawn on the CPU. `--software` forces that.

Optional helpers: LibreOffice (Office files and spreadsheets), Tesseract (OCR), Ghostscript (PDF/A), SANE (scanning on Linux). Unsaved work is copied aside every 30 seconds and offered again after a crash.

## Command line (Linux)
`pagewright --help` lists every tool, e.g. `pagewright tool compress scan.pdf --level strong`. Originals are never overwritten.

## Build
`./build-all.sh windows` makes a single `dist/Pagewright.exe` from Linux, `./build-all.sh linux` the Linux package, and `./build-all.sh` both. Packages needed are listed at the top of the script. Tests: `cargo test`.

## Code
| File | Job |
|---|---|
| `src/ffi.rs` | loads PDFium at run time |
| `src/engine.rs` | one open PDF: rendering, text, annotations, forms, pages |
| `src/content.rs` | edits page instructions in place, then checks nothing else moved |
| `src/merge.rs` | joins PDFs, keeping forms, links and bookmarks |
| `src/surgery.rs` | passwords, compression, redaction |
| `src/tools.rs`, `src/export.rs` | batch tools, Word/Excel/PowerPoint output |
| `src/ui/` | the window (egui) |

## Known limits
- A longer paragraph grows downward; the text below it does not move out of the way.
- New text: Latin, Greek and Cyrillic only.
- Redacted pages become pictures. Document title and bookmarks are left alone.
- Certificate signing supports RSA IDs, without a timestamp server. The signature check covers RSA signatures and tells whether the content changed, not whether the signer is who they say.
- Form sums use the standard sum, product, average, smallest and largest. Other form scripts do not run.
- Text boxes and callouts: Western European letters only.
- PDF to PowerPoint makes picture slides. On Windows, scanning takes one page at a time.
