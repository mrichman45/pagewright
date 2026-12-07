# Pagewright

Offline PDF editor and toolbox for Linux and Windows, written in Rust.

- **Edit:** whole paragraphs that re-wrap, single lines, pictures, links, crop, find and replace.
- **Comment:** highlight, underline, strike out, draw, notes, stamps, measure, list of all comments.
- **Forms and sign:** fill in, create fields, drawn/typed/photo signatures, certificate signatures.
- **Pages:** reorder, rotate, delete, insert, extract. **Protect:** redact (with a private-info finder), passwords, properties, attachments.
- **View:** two pages, sepia, night, full-screen presenting, bookmarks, read aloud, snapshot.
- **Ask:** summaries, translation and questions answered by [Ollama](https://ollama.com) on your own computer. Optional.
- **30 tools** for merging, splitting, compressing, OCR, converting, signing, stamping and protecting in bulk.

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
- A longer paragraph grows downward; the text below it does not move out of the way.
- New text: Latin, Greek and Cyrillic only.
- Redacted pages become pictures. Document title and bookmarks are left alone.
- Certificate signing supports RSA IDs, without a timestamp server. Signatures are not checked when a PDF is opened.
- Merging, splitting or extracting a fillable form keeps its answers but not its fields.
- PDF to PowerPoint makes picture slides. No PDF/A output.
