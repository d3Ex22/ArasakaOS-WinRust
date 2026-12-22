//! The small pictures of the icon choices: an icon of the set drawn from its SVG, or a picture of the `Icons` folder
//! fitted in its square. Premultiplied BGRA, square, drawn on the settings' GDI canvas.
use std::rc::Rc;
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::{
            Direct2D::{
                Common::{D2D_SIZE_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT},
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES, D2D1CreateFactory, ID2D1DeviceContext5, ID2D1Factory6,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapDitherTypeNone,
                WICBitmapInterpolationModeHighQualityCubic, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
            },
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::SHCreateMemStream,
    },
    core::{HSTRING, Interface},
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HDC,
    SelectObject,
};

thread_local! {
    static WIC: Option<IWICImagingFactory> = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() };
    static D2D: Option<ID2D1Factory6> = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok() };
}

fn wic() -> Option<IWICImagingFactory> {
    WIC.with(Clone::clone)
}

fn pixels(src: &IWICBitmapSource, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    unsafe { src.CopyPixels(std::ptr::null(), w * 4, &mut px) }.ok()?;
    Some(px)
}

/// An SVG document drawn `n` square. Needs COM on the calling thread.
pub fn svg(text: &str, n: u32) -> Option<Rc<[u8]>> {
    unsafe {
        let bitmap = wic()?.CreateBitmap(n, n, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
        let factory = D2D.with(Clone::clone)?;
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let target = factory.CreateWicBitmapRenderTarget(&bitmap, &D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: format, ..Default::default() }).ok()?;
        let dc: ID2D1DeviceContext5 = target.cast().ok()?;
        let doc = dc.CreateSvgDocument(&SHCreateMemStream(Some(text.as_bytes()))?, D2D_SIZE_F { width: n as f32, height: n as f32 }).ok()?;
        dc.BeginDraw();
        dc.Clear(Some(&D2D1_COLOR_F::default()));
        dc.DrawSvgDocument(&doc);
        dc.EndDraw(None, None).ok()?;
        Some(pixels(&bitmap.cast().ok()?, n, n)?.into())
    }
}

/// A picture file fitted in an `n` square, centred with its aspect kept. Needs COM on the calling thread.
pub fn picture(file: &std::path::Path, n: u32) -> Option<Rc<[u8]>> {
    unsafe {
        let wic = wic()?;
        let frame = wic.CreateDecoderFromFilename(&HSTRING::from(file.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let pbgra = wic.CreateFormatConverter().ok()?;
        pbgra.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        pbgra.GetSize(&mut w, &mut h).ok()?;
        let (w, h) = winrust_common::groups::fit(w, h, n);
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&pbgra, w, h, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        Some(winrust_common::groups::centred(&pixels(&scaler.cast().ok()?, w, h)?, w, h, n).into())
    }
}

/// Draws a square picture with its top left at `x`, `y`.
pub unsafe fn draw(dc: HDC, px: &[u8], x: i32, y: i32) {
    let n = ((px.len() / 4) as f64).sqrt() as i32;
    let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &BITMAPINFO { bmiHeader: head, ..std::mem::zeroed() }, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if bmp.is_null() {
        return;
    }
    std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len());
    let mem = CreateCompatibleDC(dc);
    let old = SelectObject(mem, bmp);
    AlphaBlend(dc, x, y, n, n, mem, 0, 0, n, n, BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 });
    SelectObject(mem, old);
    DeleteDC(mem);
    DeleteObject(bmp);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_file_is_read_from_its_path() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let file = std::env::temp_dir().join(format!("topbar-picture-{}.bmp", std::process::id()));
        // a 2x1 24-bit BMP: a red pixel and a blue one
        let mut bmp = b"BM".to_vec();
        for v in [62u32, 0, 54, 40, 2, 1] {
            bmp.extend(v.to_le_bytes());
        }
        bmp.extend([1u8, 0, 24, 0]);
        bmp.extend([0u8; 24]);
        bmp.extend([0, 0, 255, 255, 0, 0, 0, 0]);
        std::fs::write(&file, &bmp).unwrap();
        let px = super::picture(&file, 4);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(px.map(|p| p.len()), Some(4 * 4 * 4));
        assert!(super::picture(&file, 4).is_none());
    }
}
