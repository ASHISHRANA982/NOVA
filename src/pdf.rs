//! PDF page rendering through the built-in Windows.Data.Pdf API (Windows 10/11).
use std::path::Path;

pub struct PdfPage {
    pub png: Vec<u8>,
    pub pages: u32,
}

#[cfg(windows)]
pub fn render(path: &Path, page: u32, width: u32) -> Result<PdfPage, String> {
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    use windows::Storage::StorageFile;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    fn e<T: std::fmt::Display>(x: T) -> String {
        x.to_string()
    }
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let full = std::fs::canonicalize(path).map_err(e)?;
    let mut s = full.to_string_lossy().into_owned();
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        s = stripped.to_string();
    }
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(s)).map_err(e)?.get().map_err(e)?;
    let doc = PdfDocument::LoadFromFileAsync(&file).map_err(e)?.get().map_err(e)?;
    let pages = doc.PageCount().map_err(e)?;
    if pages == 0 {
        return Err("Empty PDF".into());
    }
    let pg = doc.GetPage(page.min(pages - 1)).map_err(e)?;
    let opts = PdfPageRenderOptions::new().map_err(e)?;
    opts.SetDestinationWidth(width).map_err(e)?;
    let stream = InMemoryRandomAccessStream::new().map_err(e)?;
    pg.RenderWithOptionsToStreamAsync(&stream, &opts).map_err(e)?.get().map_err(e)?;
    let size = stream.Size().map_err(e)? as u32;
    let input = stream.GetInputStreamAt(0).map_err(e)?;
    let reader = DataReader::CreateDataReader(&input).map_err(e)?;
    reader.LoadAsync(size).map_err(e)?.get().map_err(e)?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).map_err(e)?;
    Ok(PdfPage { png: buf, pages })
}

#[cfg(not(windows))]
pub fn render(_path: &Path, _page: u32, _width: u32) -> Result<PdfPage, String> {
    Err("PDF preview is available on Windows only".into())
}
