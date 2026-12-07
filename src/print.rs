//! Printing: CUPS on Linux, the standard print dialog on Windows.
use anyhow::{bail, Result};

#[cfg(not(windows))]
pub fn printers() -> Vec<String> {
    std::process::Command::new("lpstat").arg("-e").output().map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect()).unwrap_or_default()
}

#[cfg(not(windows))]
pub fn print(pdf: &[u8], printer: &str, copies: u32, pages: &str) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut c = Command::new("lp");
    c.args(["-d", printer, "-n", &copies.to_string(), "-o", "fit-to-page"]);
    if !pages.trim().is_empty() {
        c.args(["-P", &pages.replace(' ', "")]);
    }
    let Ok(mut p) = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() else { bail!("Printing needs CUPS. On CachyOS or Arch: sudo pacman -S cups") };
    let _ = p.stdin.take().unwrap().write_all(pdf);
    let o = p.wait_with_output()?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    Ok(())
}

/// Returns false if the person cancelled.
#[cfg(windows)]
pub fn print_dialog(pdf: &mut crate::engine::Pdf, title: &str) -> Result<bool> {
    use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, Storage::Xps::*, UI::Controls::Dialogs::*};
    pdf.enable_form();
    unsafe {
        let mut pd: PRINTDLGW = std::mem::zeroed();
        pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
        pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
        pd.nMinPage = 1;
        pd.nMaxPage = pdf.page_count().min(65535) as u16;
        pd.nFromPage = 1;
        pd.nToPage = pd.nMaxPage;
        if PrintDlgW(&mut pd) == 0 {
            return Ok(false);
        }
        let dc = pd.hDC;
        let (from, to) = if pd.Flags & PD_PAGENUMS != 0 { (pd.nFromPage as usize, pd.nToPage as usize) } else { (1, pdf.page_count()) };
        let name = crate::ffi::wide(title);
        let mut di: DOCINFOW = std::mem::zeroed();
        di.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        di.lpszDocName = name.as_ptr();
        let mut ok = StartDocW(dc, &di) > 0;
        let (pw, ph) = (GetDeviceCaps(dc, HORZRES as _), GetDeviceCaps(dc, VERTRES as _));
        for i in from.max(1) - 1..to.min(pdf.page_count()) {
            if !ok {
                break;
            }
            let Ok(img) = pdf.render(i, 200. / 72., true, false) else { ok = false; break };
            let img = if (img.width() > img.height()) != (pw > ph) { image::imageops::rotate90(&img) } else { img };
            let (w, h) = (img.width() as i32, img.height() as i32);
            let mut px = img.into_raw();
            px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let k = (pw as f64 / w as f64).min(ph as f64 / h as f64);
            let (dw, dh) = ((w as f64 * k) as i32, (h as f64 * k) as i32);
            StartPage(dc);
            SetStretchBltMode(dc, HALFTONE as _);
            StretchDIBits(dc, (pw - dw) / 2, (ph - dh) / 2, dw, dh, 0, 0, w, h, px.as_ptr() as _, &bi, DIB_RGB_COLORS, SRCCOPY);
            ok = EndPage(dc) > 0;
        }
        if ok { EndDoc(dc) } else { AbortDoc(dc) };
        DeleteDC(dc);
        for h in [pd.hDevMode, pd.hDevNames] {
            if !h.is_null() {
                GlobalFree(h as HGLOBAL);
            }
        }
        if !ok {
            bail!("The printer did not accept the document.");
        }
    }
    Ok(true)
}
