# Pagewright

Offline PDF editor and toolbox for Linux and Windows, written in Rust.

- **Editor:** change existing text and pictures, add text, pictures, signatures, highlights, drawings, notes and stamps, fill forms, redact, organize pages, search, print.
- **Tools:** merge, split, extract, remove, rotate, compress, repair, OCR, compare, images/Office to PDF, PDF to images/Word/Excel/PowerPoint/text, protect, unlock, watermark, page numbers, crop, flatten, remove metadata.

## Install
Linux: unpack `pagewright-linux-x64.tar.gz`, run `./install.sh` (`--uninstall` removes it).
Windows: run `Pagewright.exe` (one file, nothing to install) or `Pagewright-Setup.exe` (adds a Start menu entry). They are not code-signed, so SmartScreen may ask you to confirm.

Virtual machines without a graphics driver (WinBoat, for example) are fine: the window is then drawn on the CPU. `--software` forces that.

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
| `src/surgery.rs` | passwords, compression, redaction |
| `src/tools.rs`, `src/export.rs` | batch tools, Word/Excel/PowerPoint output |
| `src/ui/` | the window (egui) |

## Known limits
- Text is edited a line at a time; paragraphs do not re-wrap.
- New text: Latin, Greek and Cyrillic only.
- Redacted pages become pictures. Document title and bookmarks are left alone.
- Signatures are pictures, not digital certificates.
- Merging, splitting or extracting a fillable form keeps its answers but not its fields.
- PDF to PowerPoint makes picture slides. No PDF/A output.
