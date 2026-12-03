use std::path::Path;
use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_FACTORY_TYPE_MULTI_THREADED,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_BITFIELDS, BI_RGB};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICBitmapDecoder, IWICBitmapFrameDecode,
    IWICBitmapSource, IWICImagingFactory, WICBitmapCacheOnDemand, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STATFLAG_NONAME};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::Win32::Foundation::{GENERIC_READ, HGLOBAL};

use crate::model::{calculate_photo_size, ThumbBitmap};

fn create_wic_factory() -> Option<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn decode_first_frame_from_file(factory: &IWICImagingFactory, path: &Path) -> Option<IWICBitmapFrameDecode> {
    let wide = to_wide_null(&path.to_string_lossy());
    unsafe {
        let decoder: IWICBitmapDecoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        decoder.GetFrame(0).ok()
    }
}

fn source_to_pbgra_thumb(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
) -> Option<(ThumbBitmap, f32, f32)> {
    unsafe {
        let mut orig_w = 0u32;
        let mut orig_h = 0u32;
        source.GetSize(&mut orig_w, &mut orig_h).ok()?;
        if orig_w == 0 || orig_h == 0 {
            return None;
        }

        let (pw, ph) = calculate_photo_size(orig_w as f32, orig_h as f32);
        let tw = (pw.round() as u32).max(1);
        let th = (ph.round() as u32).max(1);

        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(source, tw, th, WICBitmapInterpolationModeFant)
            .ok()?;

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .ok()?;

        let stride = tw * 4;
        let mut buf = vec![0u8; (stride * th) as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut buf).ok()?;

        Some((
            ThumbBitmap {
                width: tw,
                height: th,
                bgra: buf,
            },
            pw,
            ph,
        ))
    }
}

pub fn load_thumbnail_from_file(path: &Path) -> Option<(ThumbBitmap, f32, f32)> {
    if !path.exists() {
        return None;
    }
    let factory = create_wic_factory()?;
    let frame = decode_first_frame_from_file(&factory, path)?;
    let source: IWICBitmapSource = frame.cast().ok()?;
    source_to_pbgra_thumb(&factory, &source)
}

pub fn load_thumbnail_from_bytes(bytes: &[u8]) -> Option<(ThumbBitmap, f32, f32)> {
    if bytes.is_empty() {
        return None;
    }
    let factory = create_wic_factory()?;
    unsafe {
        let stream = factory.CreateStream().ok()?;
        // Keep `bytes`, `stream`, `decoder`, and `frame` alive in this scope while decoding pixels.
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let source: IWICBitmapSource = frame.cast().ok()?;
        source_to_pbgra_thumb(&factory, &source)
    }
}

pub fn encode_wic_source_to_png(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Option<Vec<u8>> {
    unsafe {
        let mut w = 0u32;
        let mut h = 0u32;
        source.GetSize(&mut w, &mut h).ok()?;

        let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        encoder
            .Initialize(&stream, windows::Win32::Graphics::Imaging::WICBitmapEncoderNoCache)
            .ok()?;

        let mut frame_enc = None;
        let mut prop_bag = None;
        encoder.CreateNewFrame(&mut frame_enc, &mut prop_bag).ok()?;
        let frame_enc = frame_enc?;
        frame_enc.Initialize(prop_bag.as_ref()).ok()?;
        frame_enc.SetSize(w, h).ok()?;

        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame_enc.SetPixelFormat(&mut fmt).ok()?;
        frame_enc.WriteSource(source, std::ptr::null()).ok()?;
        frame_enc.Commit().ok()?;
        encoder.Commit().ok()?;

        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let hglobal = windows::Win32::System::Com::StructuredStorage::GetHGlobalFromStream(&stream).ok()?;
        let ptr = GlobalLock(hglobal) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let size = GlobalSize(hglobal);
        let actual_len = (stat.cbSize as usize).min(size);
        let bytes = std::slice::from_raw_parts(ptr, actual_len).to_vec();
        let _ = GlobalUnlock(hglobal);
        Some(bytes)
    }
}

/// Converts a WIC bitmap source to standard bottom-up 32bpp BI_RGB CF_DIB bytes
/// (without BITMAPFILEHEADER) for maximum clipboard compatibility across Windows apps.
pub fn wic_source_to_bottom_up_dib(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Option<Vec<u8>> {
    unsafe {
        let mut w = 0u32;
        let mut h = 0u32;
        source.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                source,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .ok()?;

        let stride = (w * 4) as usize;
        let mut top_down = vec![0u8; stride * h as usize];
        converter
            .CopyPixels(std::ptr::null(), stride as u32, &mut top_down)
            .ok()?;

        let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
        let mut out = vec![0u8; hdr_size + top_down.len()];
        let hdr = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: w as i32,
            biHeight: h as i32, // Positive = bottom-up DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: top_down.len() as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, out.as_mut_ptr(), hdr_size);

        let dst_pixels = &mut out[hdr_size..];
        for row in 0..h as usize {
            let src_row = (h as usize - 1 - row) * stride;
            let dst_row = row * stride;
            dst_pixels[dst_row..dst_row + stride].copy_from_slice(&top_down[src_row..src_row + stride]);
        }
        Some(out)
    }
}

pub fn image_file_to_dib_bytes(path: &Path) -> Option<Vec<u8>> {
    let factory = create_wic_factory()?;
    let frame = decode_first_frame_from_file(&factory, path)?;
    let source: IWICBitmapSource = frame.cast().ok()?;
    wic_source_to_bottom_up_dib(&factory, &source)
}

/// Parses raw clipboard CF_DIB / CF_DIBV5 bytes into an IWICBitmap, encodes PNG,
/// and builds the card thumbnail.
pub fn dib_bytes_to_png_and_thumb(dib: &[u8]) -> Option<(Vec<u8>, ThumbBitmap, f32, f32)> {
    if dib.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
        return None;
    }
    let hdr = unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPINFOHEADER) };
    let hdr_size = hdr.biSize as usize;
    if hdr_size < std::mem::size_of::<BITMAPINFOHEADER>() || dib.len() < hdr_size {
        return None;
    }
    let w = hdr.biWidth;
    let h_raw = hdr.biHeight;
    if w <= 0 || h_raw == 0 {
        return None;
    }
    let w_u = w as u32;
    let h_u = h_raw.unsigned_abs();
    let top_down = h_raw < 0;
    let bpp = hdr.biBitCount;
    if w_u < 10 || h_u < 10 {
        return None;
    }

    let mut mask_offset = 0usize;
    let mut r_mask = 0x00FF_0000u32;
    let mut g_mask = 0x0000_FF00u32;
    let mut b_mask = 0x0000_00FFu32;
    let mut a_mask = 0xFF00_0000u32;

    if hdr.biCompression == BI_BITFIELDS.0 && hdr_size == std::mem::size_of::<BITMAPINFOHEADER>() {
        if dib.len() >= hdr_size + 12 {
            r_mask = u32::from_le_bytes(dib[hdr_size..hdr_size + 4].try_into().ok()?);
            g_mask = u32::from_le_bytes(dib[hdr_size + 4..hdr_size + 8].try_into().ok()?);
            b_mask = u32::from_le_bytes(dib[hdr_size + 8..hdr_size + 12].try_into().ok()?);
            mask_offset = 12;
        }
    } else if hdr_size >= 56 {
        // BITMAPV4HEADER / BITMAPV5HEADER carries masks at offsets 40..56
        r_mask = u32::from_le_bytes(dib[40..44].try_into().ok()?);
        g_mask = u32::from_le_bytes(dib[44..48].try_into().ok()?);
        b_mask = u32::from_le_bytes(dib[48..52].try_into().ok()?);
        a_mask = u32::from_le_bytes(dib[52..56].try_into().ok()?);
    }

    let color_table_bytes = if hdr.biClrUsed > 0 && bpp <= 8 {
        (hdr.biClrUsed as usize) * 4
    } else {
        0
    };
    let pixel_offset = hdr_size + mask_offset + color_table_bytes;
    if pixel_offset >= dib.len() {
        return None;
    }
    let pixel_data = &dib[pixel_offset..];

    let mut bgra_top_down = vec![255u8; (w_u * h_u * 4) as usize];
    if bpp == 32 && (hdr.biCompression == BI_RGB.0 || hdr.biCompression == BI_BITFIELDS.0) {
        let src_stride = (w_u as usize) * 4;
        if pixel_data.len() < src_stride * (h_u as usize) {
            return None;
        }
        let is_standard_bgra = hdr.biCompression == BI_RGB.0
            || (r_mask == 0x00FF_0000 && g_mask == 0x0000_FF00 && b_mask == 0x0000_00FF);

        // Check if alpha channel is entirely 0 (common in GDI PrintScreen/DIBs); if so, force alpha=255.
        let mut any_nonzero_alpha = false;
        for row in 0..h_u as usize {
            let src_y = if top_down { row } else { h_u as usize - 1 - row };
            let src_row = &pixel_data[src_y * src_stride..(src_y + 1) * src_stride];
            let dst_row = &mut bgra_top_down[row * src_stride..(row + 1) * src_stride];
            if is_standard_bgra {
                dst_row.copy_from_slice(src_row);
                for px in dst_row.chunks_exact(4) {
                    if px[3] != 0 {
                        any_nonzero_alpha = true;
                        break;
                    }
                }
            } else {
                let r_shift = r_mask.trailing_zeros();
                let g_shift = g_mask.trailing_zeros();
                let b_shift = b_mask.trailing_zeros();
                let a_shift = if a_mask != 0 { a_mask.trailing_zeros() } else { 24 };
                for x in 0..w_u as usize {
                    let v = u32::from_le_bytes(src_row[x * 4..x * 4 + 4].try_into().unwrap());
                    let b = ((v & b_mask) >> b_shift) as u8;
                    let g = ((v & g_mask) >> g_shift) as u8;
                    let r = ((v & r_mask) >> r_shift) as u8;
                    let a = if a_mask != 0 { ((v & a_mask) >> a_shift) as u8 } else { 255 };
                    if a != 0 {
                        any_nonzero_alpha = true;
                    }
                    dst_row[x * 4] = b;
                    dst_row[x * 4 + 1] = g;
                    dst_row[x * 4 + 2] = r;
                    dst_row[x * 4 + 3] = a;
                }
            }
        }
        if !any_nonzero_alpha {
            for px in bgra_top_down.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
    } else if bpp == 24 && hdr.biCompression == BI_RGB.0 {
        let src_stride = (w_u as usize * 3).div_ceil(4) * 4;
        if pixel_data.len() < src_stride * (h_u as usize) {
            return None;
        }
        let dst_stride = (w_u as usize) * 4;
        for row in 0..h_u as usize {
            let src_y = if top_down { row } else { h_u as usize - 1 - row };
            let src_row = &pixel_data[src_y * src_stride..src_y * src_stride + (w_u as usize) * 3];
            let dst_row = &mut bgra_top_down[row * dst_stride..(row + 1) * dst_stride];
            for x in 0..w_u as usize {
                dst_row[x * 4] = src_row[x * 3];
                dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                dst_row[x * 4 + 2] = src_row[x * 3 + 2];
                dst_row[x * 4 + 3] = 255;
            }
        }
    } else {
        return None;
    }

    let factory = create_wic_factory()?;
    unsafe {
        let bitmap: IWICBitmap = factory
            .CreateBitmapFromMemory(
                w_u,
                h_u,
                &GUID_WICPixelFormat32bppBGRA,
                w_u * 4,
                &bgra_top_down,
            )
            .ok()?;
        let source: IWICBitmapSource = bitmap.cast().ok()?;
        let png_bytes = encode_wic_source_to_png(&factory, &source)?;
        let (thumb, pw, ph) = source_to_pbgra_thumb(&factory, &source)?;
        Some((png_bytes, thumb, pw, ph))
    }
}

/// Stitches multiple screenshots vertically with rounded corners, subtle border,
/// balanced margins and gap using WIC + Direct2D WIC RenderTarget.
/// Returns `(png_bytes, bottom_up_dib_bytes)`.
pub fn stitch_images_vertically(
    image_paths: &[std::path::PathBuf],
    target_width: u32,
    gap: u32,
    padding: u32,
    corner_radius: f32,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let valid: Vec<&std::path::PathBuf> = image_paths.iter().filter(|p| p.exists()).collect();
    if valid.is_empty() || target_width <= padding * 2 {
        return None;
    }

    let factory = create_wic_factory()?;
    let inner_w = target_width - padding * 2;

    struct ScaledPiece {
        source: IWICBitmapSource,
        w: u32,
        h: u32,
    }

    let mut pieces = Vec::new();
    let mut total_inner_h = 0u32;

    for p in valid {
        let Some(frame) = decode_first_frame_from_file(&factory, p) else {
            continue;
        };
        let Ok(src): Result<IWICBitmapSource, _> = frame.cast() else {
            continue;
        };
        unsafe {
            let mut orig_w = 0u32;
            let mut orig_h = 0u32;
            if src.GetSize(&mut orig_w, &mut orig_h).is_err() || orig_w == 0 {
                continue;
            }
            let new_h = (((orig_h as f64) * (inner_w as f64) / (orig_w as f64)).round() as u32).max(1);
            let Ok(scaler) = factory.CreateBitmapScaler() else {
                continue;
            };
            if scaler
                .Initialize(&src, inner_w, new_h, WICBitmapInterpolationModeHighQualityCubic)
                .is_err()
            {
                continue;
            }
            let Ok(conv) = factory.CreateFormatConverter() else {
                continue;
            };
            if conv
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .is_err()
            {
                continue;
            }
            let scaled_src: IWICBitmapSource = conv.cast().ok()?;
            total_inner_h += new_h;
            pieces.push(ScaledPiece {
                source: scaled_src,
                w: inner_w,
                h: new_h,
            });
        }
    }

    if pieces.is_empty() {
        return None;
    }
    total_inner_h += gap * (pieces.len().saturating_sub(1) as u32);
    let canvas_h = total_inner_h + padding * 2;

    unsafe {
        let canvas_bmp: IWICBitmap = factory
            .CreateBitmap(
                target_width,
                canvas_h,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnDemand,
            )
            .ok()?;

        let d2d_factory: ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok()?;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        let rt = d2d_factory
            .CreateWicBitmapRenderTarget(&canvas_bmp, &rt_props)
            .ok()?;

        let border_brush = rt
            .CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 218.0 / 255.0,
                    g: 224.0 / 255.0,
                    b: 233.0 / 255.0,
                    a: 200.0 / 255.0,
                },
                None,
            )
            .ok()?;

        let layer = rt.CreateLayer(None).ok()?;

        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F {
            r: 248.0 / 255.0,
            g: 250.0 / 255.0,
            b: 252.0 / 255.0,
            a: 1.0,
        }));

        let mut curr_y = padding as f32;
        for piece in &pieces {
            let d2d_bmp = rt.CreateBitmapFromWicBitmap(&piece.source, None).ok()?;
            let rect = D2D_RECT_F {
                left: padding as f32,
                top: curr_y,
                right: (padding + piece.w) as f32,
                bottom: curr_y + piece.h as f32,
            };
            let rrect = D2D1_ROUNDED_RECT {
                rect,
                radiusX: corner_radius,
                radiusY: corner_radius,
            };

            if corner_radius > 0.0 {
                let geom = d2d_factory.CreateRoundedRectangleGeometry(&rrect).ok()?;
                let layer_params = D2D1_LAYER_PARAMETERS {
                    contentBounds: rect,
                    geometricMask: std::mem::ManuallyDrop::new(Some(geom.into())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                rt.PushLayer(&layer_params, &layer);
                rt.DrawBitmap(
                    &d2d_bmp,
                    Some(&rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                rt.PopLayer();
                rt.DrawRoundedRectangle(&rrect, &border_brush, 1.0, None);
            } else {
                rt.DrawBitmap(
                    &d2d_bmp,
                    Some(&rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }

            curr_y += (piece.h + gap) as f32;
        }

        rt.EndDraw(None, None).ok()?;

        let canvas_src: IWICBitmapSource = canvas_bmp.cast().ok()?;
        let png_bytes = encode_wic_source_to_png(&factory, &canvas_src)?;
        let dib_bytes = wic_source_to_bottom_up_dib(&factory, &canvas_src)?;
        Some((png_bytes, dib_bytes))
    }
}

#[cfg(test)]
pub fn encode_bgra_buffer_to_png(width: u32, height: u32, pbgra: &[u8]) -> Option<Vec<u8>> {
    let factory = create_wic_factory()?;
    unsafe {
        let bmp = factory
            .CreateBitmapFromMemory(
                width,
                height,
                &GUID_WICPixelFormat32bppPBGRA,
                width * 4,
                pbgra,
            )
            .ok()?;
        let src: IWICBitmapSource = bmp.cast().ok()?;
        encode_wic_source_to_png(&factory, &src)
    }
}

#[allow(dead_code)]
fn _unused_types(_: HICON) {}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    #[test]
    fn encode_decode_and_stitch_roundtrip() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("clipline_img_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("a.png");
        let p2 = dir.join("b.png");
        let buf1 = vec![120u8; 320 * 240 * 4];
        let buf2 = vec![200u8; 400 * 300 * 4];
        let png1 = encode_bgra_buffer_to_png(320, 240, &buf1).unwrap();
        let png2 = encode_bgra_buffer_to_png(400, 300, &buf2).unwrap();
        std::fs::write(&p1, &png1).unwrap();
        std::fs::write(&p2, &png2).unwrap();

        let (thumb, pw, ph) = load_thumbnail_from_file(&p1).unwrap();
        assert!(thumb.width <= 136 && thumb.height <= 104);
        assert!(pw <= 136.1 && ph <= 104.1);

        let (stitched_png, stitched_dib) =
            stitch_images_vertically(&[p1.clone(), p2.clone()], 1080, 20, 24, 12.0).unwrap();
        assert!(!stitched_png.is_empty());
        assert!(!stitched_dib.is_empty());

        let (roundtrip_png, rt_thumb, _, _) = dib_bytes_to_png_and_thumb(&stitched_dib).unwrap();
        assert!(!roundtrip_png.is_empty());
        assert!(rt_thumb.width > 0);

        let _ = std::fs::remove_dir_all(&dir);
        unsafe {
            CoUninitialize();
        }
    }
}
