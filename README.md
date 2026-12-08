# Pagewright

Offline PDF editor and toolbox for Linux and Windows, written in Rust.

- **Edit:** whole paragraphs that re-wrap (alignment, spacing, lists, text below moves down), spell check, single lines, pictures (turn, crop, replace), links, crop, find and replace. Headers, page numbers, watermarks, logos and backgrounds with a live preview; update or remove them later.
- **Comment:** highlight, underline, strike out, draw, notes, text boxes, callouts, replies, resolve, stamps, measure (distance, area, scale), printable summary, list of all comments.
- **Forms and sign:** fill in, create fields (with radio buttons, dates, required fields and sums), find the blanks on a flat form, fill many forms from a table,, drawn/typed/photo signatures, certificate signatures, signature check.
- **Pages:** reorder, cut, copy, paste, duplicate, rotate, flip, delete, extract, print a selection. Drop PDFs, Word, Excel, OpenDocument files or pictures on the thumbnails to insert them, drag pages onto another PDF’s tab to copy them, or scan straight in. **Protect:** redact (removes only what you mark, with a private-info finder), passwords, properties, attachments, accessibility check and tags.
- **View:** two pages, sepia, night, full-screen presenting, layers, bookmarks, read aloud, snapshot.
- **44 tools** for merging, splitting, compressing, OCR, converting, signing, stamping and protecting in bulk, plus batch actions, folder search, comparison, scan cleanup and print-shop checks.

## Install
Linux: unpack `pagewright-linux-x64.tar.gz`, run `./install.sh` (`--uninstall` removes it).
Windows: run `Pagewright.exe` (one file, nothing to install) or `Pagewright-Setup.exe` (adds a Start menu entry). They are not code-signed, so SmartScreen may ask you to confirm.

Virtual machines without a graphics driver (WinBoat, for example) are fine: the window is then drawn on the CPU. `--software` forces that.

Optional helpers: LibreOffice (Office files and spreadsheets), Tesseract (OCR), Ghostscript (PDF/A, PDF/X, ink preview), SANE (scanning on Linux). Unsaved work is copied aside every 30 seconds and offered again after a crash.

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
- Text below a growing paragraph only moves if no lines or boxes are drawn there and the page has room.
- New text: Latin, Greek and Cyrillic only.
- Redaction turns a page into a picture when it can’t take it apart safely. Document title and bookmarks are left alone.
- Certificate signing supports RSA IDs, without a timestamp server. The signature check says whether the content changed. It confirms who signed only if the certificate leads to an authority this computer trusts; it does not check for revoked certificates.
- Form sums use the standard sum, product, average, smallest and largest. Other form scripts do not run.
- Text boxes and callouts: Western European letters only.
- Accessibility tags cover headings, paragraphs and pictures, not tables or links.
- On Windows, scanning takes one page at a time.
