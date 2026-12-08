use std::cell::RefCell;
use std::path::Path;

use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Graphics::Imaging::BitmapDecoder as WinRtBitmapDecoder;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Win32::Foundation::{GENERIC_READ, HGLOBAL};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_BITFIELDS, BI_RGB};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICBitmapSource, IWICImagingFactory,
    WICBitmapCacheOnDemand, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STATFLAG_NONAME};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

use crate::model::{calculate_photo_size, ThumbBitmap, THUMB_SUPERSAMPLE};
use crate::win::to_wide_null;

const MAX_DIB_DIM: u32 = 16_384;
const MAX_DIB_PIXELS: usize = 64_000_000;
const MIN_CLIP_DIM: u32 = 10;

thread_local! {
    static TLS_WIC: RefCell<Option<IWICImagingFactory>> = const { RefCell::new(None) };
    static TLS_D2D: RefCell<Option<ID2D1Factory>> = const { RefCell::new(None) };
}

fn with_wic<R>(f: impl FnOnce(&IWICImagingFactory) -> Option<R>) -> Option<R> {
    TLS_WIC.with(|cell| {
        let mut g = cell.borrow_mut();
        if g.is_none() { *g = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() }; }
        g.as_ref().and_then(f)
    })
}

fn with_d2d_mt<R>(f: impl FnOnce(&ID2D1Factory) -> Option<R>) -> Option<R> {
    TLS_D2D.with(|cell| {
        let mut g = cell.borrow_mut();
        if g.is_none() { *g = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok() }; }
        g.as_ref().and_then(f)
    })
}

pub type ThumbLoadResult = (ThumbBitmap, f32, f32, u32, u32);

unsafe fn decode_first_frame(factory: &IWICImagingFactory, path: &Path) -> Option<IWICBitmapSource> {
    let wide = to_wide_null(&path.to_string_lossy());
    let dec = factory.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
    dec.GetFrame(0).ok()?.cast().ok()
}

unsafe fn wic_convert(factory: &IWICImagingFactory, src: &IWICBitmapSource, pbgra: bool, scale: Option<(u32, u32, bool)>) -> Option<IWICBitmapSource> {
    let input: IWICBitmapSource = if let Some((w, h, cubic)) = scale {
        let scaler = factory.CreateBitmapScaler().ok()?;
        let mode = if cubic { WICBitmapInterpolationModeHighQualityCubic } else { WICBitmapInterpolationModeFant };
        scaler.Initialize(src, w, h, mode).ok()?;
        scaler.cast().ok()?
    } else {
        src.clone()
    };
    let conv = factory.CreateFormatConverter().ok()?;
    let fmt = if pbgra { &GUID_WICPixelFormat32bppPBGRA } else { &GUID_WICPixelFormat32bppBGRA };
    conv.Initialize(&input, fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
    conv.cast().ok()
}

unsafe fn source_to_thumb(factory: &IWICImagingFactory, src: &IWICBitmapSource, enforce_min: bool) -> Option<ThumbLoadResult> {
    let (mut ow, mut oh) = (0u32, 0u32);
    src.GetSize(&mut ow, &mut oh).ok()?;
    if ow == 0 || oh == 0 || (enforce_min && (ow < MIN_CLIP_DIM || oh < MIN_CLIP_DIM)) {
        return None;
    }
    let (pw, ph) = calculate_photo_size(ow as f32, oh as f32);
    let tw = ((pw * THUMB_SUPERSAMPLE).round().max(1.0) as u32).min(ow.max(280));
    let th = ((ph * THUMB_SUPERSAMPLE).round().max(1.0) as u32).min(oh.max(216));
    let conv = wic_convert(factory, src, true, Some((tw, th, false)))?;
    let stride = tw.checked_mul(4)?;
    let mut bgra = vec![0u8; (stride as usize).checked_mul(th as usize)?];
    conv.CopyPixels(std::ptr::null(), stride, &mut bgra).ok()?;
    Some((ThumbBitmap { width: tw, height: th, bgra }, pw, ph, ow, oh))
}

pub fn load_thumbnail_from_file(path: &Path) -> Option<ThumbLoadResult> {
    path.exists().then(|| with_wic(|f| unsafe { source_to_thumb(f, &decode_first_frame(f, path)?, false) })).flatten()
}

pub fn load_thumbnail_from_bytes(bytes: &[u8]) -> Option<ThumbLoadResult> {
    if bytes.is_empty() { return None; }
    with_wic(|f| unsafe {
        let st = f.CreateStream().ok()?;
        st.InitializeFromMemory(bytes).ok()?;
        let dec = f.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        source_to_thumb(f, &dec.GetFrame(0).ok()?.cast().ok()?, true)
    })
}

pub fn load_full_pbgra_from_file(path: &Path) -> Option<ThumbBitmap> {
    if !path.exists() { return None; }
    with_wic(|f| unsafe {
        let src = decode_first_frame(f, path)?;
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > MAX_DIB_DIM || h > MAX_DIB_DIM { return None; }
        let conv = wic_convert(f, &src, true, None)?;
        let stride = w.checked_mul(4)?;
        let mut bgra = vec![0u8; (stride as usize).checked_mul(h as usize)?];
        conv.CopyPixels(std::ptr::null(), stride, &mut bgra).ok()?;
        Some(ThumbBitmap { width: w, height: h, bgra })
    })
}

pub fn encode_wic_source_to_png(factory: &IWICImagingFactory, src: &IWICBitmapSource) -> Option<Vec<u8>> {
    unsafe {
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h).ok()?;
        let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let enc = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let (mut fenc, mut bag) = (None, None);
        enc.CreateNewFrame(&mut fenc, &mut bag).ok()?;
        let fenc = fenc?;
        fenc.Initialize(bag.as_ref()).ok()?;
        fenc.SetSize(w, h).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        fenc.SetPixelFormat(&mut fmt).ok()?;
        fenc.WriteSource(src, std::ptr::null()).ok()?;
        fenc.Commit().ok()?;
        enc.Commit().ok()?;
        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let hg = GetHGlobalFromStream(&stream).ok()?;
        let ptr = GlobalLock(hg) as *const u8;
        if ptr.is_null() { return None; }
        let bytes = std::slice::from_raw_parts(ptr, (stat.cbSize as usize).min(GlobalSize(hg))).to_vec();
        let _ = GlobalUnlock(hg);
        Some(bytes)
    }
}

pub fn wic_source_to_bottom_up_dib(factory: &IWICImagingFactory, src: &IWICBitmapSource) -> Option<Vec<u8>> {
    unsafe {
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > MAX_DIB_DIM || h > MAX_DIB_DIM || (w as usize).checked_mul(h as usize)? > MAX_DIB_PIXELS {
            return None;
        }
        let conv = wic_convert(factory, src, false, None)?;
        let stride = (w as usize).checked_mul(4)?;
        let buf_len = stride.checked_mul(h as usize)?;
        let mut top_down = vec![0u8; buf_len];
        conv.CopyPixels(std::ptr::null(), stride as u32, &mut top_down).ok()?;
        let hdr_sz = std::mem::size_of::<BITMAPINFOHEADER>();
        let mut out = vec![0u8; hdr_sz + buf_len];
        let hdr = BITMAPINFOHEADER { biSize: hdr_sz as u32, biWidth: w as i32, biHeight: h as i32, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, biSizeImage: buf_len as u32, ..Default::default() };
        std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, out.as_mut_ptr(), hdr_sz);
        for row in 0..h as usize {
            out[hdr_sz + row * stride..hdr_sz + (row + 1) * stride]
                .copy_from_slice(&top_down[(h as usize - 1 - row) * stride..(h as usize - row) * stride]);
        }
        Some(out)
    }
}

pub fn image_file_to_dib_bytes(path: &Path) -> Option<Vec<u8>> {
    with_wic(|f| unsafe { wic_source_to_bottom_up_dib(f, &decode_first_frame(f, path)?) })
}

pub fn dib_bytes_to_png_and_thumb(dib: &[u8]) -> Option<(Vec<u8>, ThumbLoadResult)> {
    let min_hdr = std::mem::size_of::<BITMAPINFOHEADER>();
    if dib.len() < min_hdr { return None; }
    let hdr = unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPINFOHEADER) };
    let hsz = hdr.biSize as usize;
    if hsz < min_hdr || dib.len() < hsz || hdr.biWidth <= 0 || hdr.biHeight == 0 { return None; }
    let (w_u, h_u, top_down, bpp) = (hdr.biWidth as u32, hdr.biHeight.unsigned_abs(), hdr.biHeight < 0, hdr.biBitCount);
    if w_u < MIN_CLIP_DIM || h_u < MIN_CLIP_DIM || w_u > MAX_DIB_DIM || h_u > MAX_DIB_DIM { return None; }
    let px_cnt = (w_u as usize).checked_mul(h_u as usize)?;
    if px_cnt > MAX_DIB_PIXELS { return None; }

    let (mut rm, mut gm, mut bm, mut am) = (0x00FF_0000u32, 0x0000_FF00u32, 0x0000_00FFu32, 0xFF00_0000u32);
    let mut mask_off = 0usize;
    if hdr.biCompression == BI_BITFIELDS.0 && hsz == min_hdr && dib.len() >= hsz + 12 {
        rm = u32::from_le_bytes(dib[hsz..hsz + 4].try_into().ok()?);
        gm = u32::from_le_bytes(dib[hsz + 4..hsz + 8].try_into().ok()?);
        bm = u32::from_le_bytes(dib[hsz + 8..hsz + 12].try_into().ok()?);
        mask_off = 12;
    } else if hsz >= 56 {
        rm = u32::from_le_bytes(dib[40..44].try_into().ok()?);
        gm = u32::from_le_bytes(dib[44..48].try_into().ok()?);
        bm = u32::from_le_bytes(dib[48..52].try_into().ok()?);
        am = u32::from_le_bytes(dib[52..56].try_into().ok()?);
    }
    let pal = if hdr.biClrUsed > 0 && bpp <= 8 { (hdr.biClrUsed as usize).checked_mul(4)? } else { 0 };
    let px_off = hsz.checked_add(mask_off)?.checked_add(pal)?;
    if px_off >= dib.len() { return None; }
    let src = &dib[px_off..];
    let mut bgra = vec![255u8; px_cnt.checked_mul(4)?];
    let dst_stride = (w_u as usize) * 4;

    if bpp == 32 && (hdr.biCompression == BI_RGB.0 || hdr.biCompression == BI_BITFIELDS.0) {
        if src.len() < dst_stride.checked_mul(h_u as usize)? { return None; }
        let std_bgra = hdr.biCompression == BI_RGB.0 || (rm == 0x00FF_0000 && gm == 0x0000_FF00 && bm == 0x0000_00FF);
        let (rs, gs, bs, as_) = (rm.trailing_zeros(), gm.trailing_zeros(), bm.trailing_zeros(), if am != 0 { am.trailing_zeros() } else { 24 });
        let mut any_alpha = false;
        for row in 0..h_u as usize {
            let sr = &src[if top_down { row } else { h_u as usize - 1 - row } * dst_stride..];
            let dr = &mut bgra[row * dst_stride..(row + 1) * dst_stride];
            if std_bgra {
                dr.copy_from_slice(&sr[..dst_stride]);
                any_alpha |= dr.chunks_exact(4).any(|p| p[3] != 0);
            } else {
                for (x, dpx) in dr.chunks_exact_mut(4).enumerate() {
                    let v = u32::from_le_bytes(sr[x * 4..x * 4 + 4].try_into().ok()?);
                    let a = if am != 0 { ((v & am) >> as_) as u8 } else { 255 };
                    any_alpha |= a != 0;
                    dpx.copy_from_slice(&[((v & bm) >> bs) as u8, ((v & gm) >> gs) as u8, ((v & rm) >> rs) as u8, a]);
                }
            }
        }
        if !any_alpha { for p in bgra.chunks_exact_mut(4) { p[3] = 255; } }
    } else if bpp == 24 && hdr.biCompression == BI_RGB.0 {
        let row_bytes = (w_u as usize).checked_mul(3)?;
        let src_stride = row_bytes.checked_add(3)? / 4 * 4;
        if src.len() < src_stride.checked_mul(h_u as usize)? { return None; }
        for row in 0..h_u as usize {
            let sr = &src[if top_down { row } else { h_u as usize - 1 - row } * src_stride..];
            let dr = &mut bgra[row * dst_stride..(row + 1) * dst_stride];
            for (x, dpx) in dr.chunks_exact_mut(4).enumerate() {
                dpx[..3].copy_from_slice(&sr[x * 3..x * 3 + 3]);
            }
        }
    } else {
        return None;
    }

    with_wic(|f| unsafe {
        let bmp = f.CreateBitmapFromMemory(w_u, h_u, &GUID_WICPixelFormat32bppBGRA, w_u * 4, &bgra).ok()?;
        let source: IWICBitmapSource = bmp.cast().ok()?;
        Some((encode_wic_source_to_png(f, &source)?, source_to_thumb(f, &source, false)?))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StitchDir { Vertical, Horizontal }

pub fn stitch_images(
    image_paths: &[std::path::PathBuf], dir: StitchDir, target_dim: u32, gap: u32, padding: u32, corner_radius: f32,
) -> Option<(Vec<u8>, Vec<u8>)> {
    if target_dim <= padding * 2 { return None; }
    let inner_dim = target_dim - padding * 2;
    struct Piece { src: IWICBitmapSource, w: u32, h: u32 }

    let p: u32 = padding;
    with_wic(|factory| unsafe {
        let mut raw = Vec::new();
        let mut sum_var = 0u64;
        for path in image_paths.iter().filter(|path| path.exists()) {
            let Some(src) = decode_first_frame(factory, path) else { continue };
            let (mut ow, mut oh) = (0u32, 0u32);
            if src.GetSize(&mut ow, &mut oh).is_err() || ow == 0 || oh == 0 { continue; }
            let (pw, ph) = match dir {
                StitchDir::Vertical => (inner_dim, (oh as f64 * inner_dim as f64 / ow as f64).round().max(1.0) as u32),
                StitchDir::Horizontal => ((ow as f64 * inner_dim as f64 / oh as f64).round().max(1.0) as u32, inner_dim),
            };
            sum_var += if dir == StitchDir::Vertical { ph } else { pw } as u64;
            raw.push((src, pw, ph));
        }
        if raw.is_empty() { return None; }
        let gaps_tot = gap as u64 * raw.len().saturating_sub(1) as u64;
        let max_inner = (MAX_DIB_DIM - p * 2) as u64;
        let shrink = if sum_var + gaps_tot > max_inner { (max_inner.saturating_sub(gaps_tot) as f64 / sum_var.max(1) as f64).min(1.0) } else { 1.0 };

        let (mut pieces, mut used_var) = (Vec::with_capacity(raw.len()), 0u32);
        for (src, w0, h0) in raw {
            let (w, h) = ((w0 as f64 * shrink).round().max(1.0) as u32, (h0 as f64 * shrink).round().max(1.0) as u32);
            let Some(scaled) = wic_convert(factory, &src, true, Some((w, h, true))) else { continue };
            used_var += if dir == StitchDir::Vertical { h } else { w };
            pieces.push(Piece { src: scaled, w, h });
        }
        if pieces.is_empty() { return None; }
        used_var += gap * pieces.len().saturating_sub(1) as u32;
        let fixed = (inner_dim as f64 * shrink).round().max(1.0) as u32 + p * 2;
        let (cw, ch) = match dir { StitchDir::Vertical => (fixed, used_var + p * 2), StitchDir::Horizontal => (used_var + p * 2, fixed) };

        with_d2d_mt(|d2d| {
            let bmp: IWICBitmap = factory.CreateBitmap(cw, ch, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
            let rt = d2d.CreateWicBitmapRenderTarget(&bmp, &props).ok()?;
            let border = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.855, g: 0.878, b: 0.914, a: 0.784 }, None).ok()?;
            let layer = rt.CreateLayer(None).ok()?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: 0.973, g: 0.980, b: 0.988, a: 1.0 }));
            let mut cursor = p as f32;
            for piece in &pieces {
                let d2d_bmp = rt.CreateBitmapFromWicBitmap(&piece.src, None).ok()?;
                let rect = match dir {
                    StitchDir::Vertical => D2D_RECT_F { left: p as f32, top: cursor, right: (p + piece.w) as f32, bottom: cursor + piece.h as f32 },
                    StitchDir::Horizontal => D2D_RECT_F { left: cursor, top: p as f32, right: cursor + piece.w as f32, bottom: (p + piece.h) as f32 },
                };
                if corner_radius > 0.0 {
                    let rr = D2D1_ROUNDED_RECT { rect, radiusX: corner_radius, radiusY: corner_radius };
                    let geom = d2d.CreateRoundedRectangleGeometry(&rr).ok()?;
                    let mut lp = D2D1_LAYER_PARAMETERS { contentBounds: rect, geometricMask: std::mem::ManuallyDrop::new(Some(geom.into())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
                    rt.PushLayer(&lp, &layer);
                    rt.DrawBitmap(&d2d_bmp, Some(&rect), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                    rt.PopLayer();
                    std::mem::ManuallyDrop::drop(&mut lp.geometricMask);
                    rt.DrawRoundedRectangle(&rr, &border, 1.0, None);
                } else { rt.DrawBitmap(&d2d_bmp, Some(&rect), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
                cursor += (if dir == StitchDir::Vertical { piece.h } else { piece.w } + gap) as f32;
            }
            rt.EndDraw(None, None).ok()?;
            let csrc: IWICBitmapSource = bmp.cast().ok()?;
            Some((encode_wic_source_to_png(factory, &csrc)?, wic_source_to_bottom_up_dib(factory, &csrc)?))
        })
    })
}

#[derive(Debug)]
pub enum OcrError { NoLanguagePack, Empty, Failed }

pub fn recognize_text_from_file(path: &Path) -> Result<String, OcrError> {
    fn ocr_fail<T>(r: windows::core::Result<T>) -> Result<T, OcrError> { r.map_err(|_| OcrError::Failed) }
    let bytes = std::fs::read(path).map_err(|_| OcrError::Failed)?;
    let stream = ocr_fail(InMemoryRandomAccessStream::new())?;
    let writer = ocr_fail(DataWriter::CreateDataWriter(&stream))?;
    ocr_fail(writer.WriteBytes(&bytes))?;
    ocr_fail(ocr_fail(writer.StoreAsync())?.get())?;
    ocr_fail(ocr_fail(writer.FlushAsync())?.get())?;
    let _ = writer.DetachStream();
    ocr_fail(stream.Seek(0))?;
    let dec = ocr_fail(ocr_fail(WinRtBitmapDecoder::CreateAsync(&stream))?.get())?;
    let sb = ocr_fail(ocr_fail(dec.GetSoftwareBitmapAsync())?.get())?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| OcrError::NoLanguagePack)?;
    let result = ocr_fail(ocr_fail(engine.RecognizeAsync(&sb))?.get())?;
    let lines = ocr_fail(result.Lines())?;
    let count = ocr_fail(lines.Size())?;
    let out: Vec<String> = (0..count).filter_map(|i| lines.GetAt(i).ok()?.Text().ok().map(|h| h.to_string_lossy())).filter(|s| !s.trim().is_empty()).collect();
    let joined = if out.is_empty() { result.Text().map(|h| h.to_string_lossy()).unwrap_or_default() } else { out.join("\n") };
    if joined.trim().is_empty() { Err(OcrError::Empty) } else { Ok(joined) }
}

#[cfg(test)]
pub fn encode_bgra_buffer_to_png(width: u32, height: u32, pbgra: &[u8]) -> Option<Vec<u8>> {
    with_wic(|f| unsafe {
        let bmp = f.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppPBGRA, width * 4, pbgra).ok()?;
        encode_wic_source_to_png(f, &bmp.cast().ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    #[test]
    fn encode_decode_stitch_and_malformed_dib_safety() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let dir = std::env::temp_dir().join(format!("clipline_img2_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (p1, p2) = (dir.join("a.png"), dir.join("b.png"));
        std::fs::write(&p1, encode_bgra_buffer_to_png(640, 480, &vec![120u8; 640 * 480 * 4]).unwrap()).unwrap();
        std::fs::write(&p2, encode_bgra_buffer_to_png(800, 600, &vec![200u8; 800 * 600 * 4]).unwrap()).unwrap();

        let (thumb, pw, ph, ow, oh) = load_thumbnail_from_file(&p1).unwrap();
        assert_eq!((ow, oh), (640, 480));
        assert!(thumb.width >= 200 && thumb.width <= 272 && pw <= 136.1 && ph <= 104.1);

        let (sv_png, sv_dib) = stitch_images(&[p1.clone(), p2.clone()], StitchDir::Vertical, 1080, 20, 24, 12.0).unwrap();
        let (sh_png, _) = stitch_images(&[p1, p2], StitchDir::Horizontal, 600, 16, 20, 12.0).unwrap();
        assert!(!sv_png.is_empty() && !sh_png.is_empty() && dib_bytes_to_png_and_thumb(&sv_dib).is_some());

        let hdr = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: 0x4000_0001, biHeight: 4, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let mut bad = vec![0u8; std::mem::size_of::<BITMAPINFOHEADER>() + 64];
        unsafe { std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, bad.as_mut_ptr(), std::mem::size_of::<BITMAPINFOHEADER>()); }
        assert!(dib_bytes_to_png_and_thumb(&bad).is_none());

        let _ = std::fs::remove_dir_all(&dir);
        unsafe { CoUninitialize(); }
    }
}
