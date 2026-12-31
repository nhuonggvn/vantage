// Module chụp màn hình tốc độ cao (GDI BitBlt hỗ trợ đa màn hình tọa độ âm, ROI crop và resize trước khi annotate)
pub mod annotate;

use crate::geometry::Rect;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageBuffer, ImageFormat, Rgba, codecs::jpeg::JpegEncoder, imageops::FilterType};
use std::io::Cursor;
use std::ptr::null_mut;
use thiserror::Error;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("Vùng chụp không hợp lệ: {width}x{height}")]
    InvalidBounds { width: i32, height: i32 },
    #[error("Win32 GDI thất bại tại bước: {0}")]
    Gdi(&'static str),
    #[error("Lỗi mã hóa ảnh: {0}")]
    Encode(String),
}

pub struct CapturedFrame {
    pub bounds: Rect,
    pub width: u32,
    pub height: u32,
    /// Dữ liệu RGBA nguyên bản (4 byte/pixel) dùng chung cho OCR, pixel hash và encode
    pub rgba: Vec<u8>,
    pub pixel_hash: u64,
}

impl CapturedFrame {
    /// Tô đen tuyệt đối các vùng mật khẩu (Password Redaction) ngay trên bộ đệm RGBA trước khi OCR hoặc mã hóa
    pub fn redact_rects(&mut self, rects: &[Rect]) -> usize {
        let mut count = 0usize;
        for r in rects {
            let Some(clamped) = self.bounds.clamp_subrect(*r) else {
                continue;
            };
            let rx0 = (clamped.x - self.bounds.x).max(0) as u32;
            let ry0 = (clamped.y - self.bounds.y).max(0) as u32;
            let rx1 = (rx0 + clamped.width as u32).min(self.width);
            let ry1 = (ry0 + clamped.height as u32).min(self.height);
            if rx0 >= rx1 || ry0 >= ry1 {
                continue;
            }
            for py in ry0..ry1 {
                let row_start = (py as usize * self.width as usize + rx0 as usize) * 4;
                let row_end = (py as usize * self.width as usize + rx1 as usize) * 4;
                for px in self.rgba[row_start..row_end].chunks_exact_mut(4) {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                    px[3] = 255;
                }
            }
            count += 1;
        }
        if count > 0 {
            self.pixel_hash = xxh3_64(&self.rgba);
        }
        count
    }

    /// Thu nhỏ khung hình về bộ đệm RGBA ở đúng độ phân giải gửi đi (để vẽ annotation sắc nét sau resize)
    pub fn resize_to_rgba(&self, max_edge: Option<u32>) -> Result<(Vec<u8>, u32, u32), CaptureError> {
        let should_resize = matches!(max_edge, Some(limit) if limit > 0 && (self.width > limit || self.height > limit));
        if !should_resize {
            return Ok((self.rgba.clone(), self.width, self.height));
        }
        let limit = max_edge.unwrap_or(self.width);
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(|| CaptureError::Encode("Không thể dựng ImageBuffer từ RGBA".to_string()))?;
        let resized = image::DynamicImage::ImageRgba8(img)
            .resize(limit, limit, FilterType::Triangle)
            .to_rgba8();
        let (ow, oh) = resized.dimensions();
        Ok((resized.into_raw(), ow, oh))
    }

    /// Mã hóa bộ đệm RGBA có sẵn (sau resize/annotate) sang JPEG Base64 mà không resize lại
    pub fn encode_rgba_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<String, CaptureError> {
        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for px in rgba.chunks_exact(4) {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        }
        let mut buf = Vec::with_capacity(((width * height) / 6).max(1024) as usize);
        let mut encoder = JpegEncoder::new_with_quality(&mut buf, quality.clamp(35, 95));
        encoder
            .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .map_err(|e| CaptureError::Encode(e.to_string()))?;
        Ok(STANDARD.encode(&buf))
    }

    /// Mã hóa bộ đệm RGBA có sẵn sang PNG Base64 không nén mất mát
    pub fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<String, CaptureError> {
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba.to_vec())
            .ok_or_else(|| CaptureError::Encode("Không thể dựng ImageBuffer từ RGBA".to_string()))?;
        let mut cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, ImageFormat::Png)
            .map_err(|e| CaptureError::Encode(e.to_string()))?;
        Ok(STANDARD.encode(cursor.into_inner()))
    }

    /// Mã hóa sang JPEG Base64 có tùy chọn thu nhỏ theo max_edge để tiết kiệm token LLM
    pub fn to_jpeg_base64(&self, max_edge: Option<u32>, quality: u8) -> Result<(String, u32, u32), CaptureError> {
        let (rgba, out_w, out_h) = self.resize_to_rgba(max_edge)?;
        let b64 = Self::encode_rgba_jpeg(&rgba, out_w, out_h, quality)?;
        Ok((b64, out_w, out_h))
    }
}

/// Chụp vùng màn hình bất kỳ (hỗ trợ cả tọa độ âm trên màn hình phụ)
pub fn capture_rect(rect: Rect) -> Result<CapturedFrame, CaptureError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Err(CaptureError::InvalidBounds {
            width: rect.width,
            height: rect.height,
        });
    }

    let width = rect.width as u32;
    let height = rect.height as u32;

    unsafe {
        let hdc_screen = GetDC(null_mut());
        if hdc_screen.is_null() {
            return Err(CaptureError::Gdi("GetDC"));
        }

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_null() {
            ReleaseDC(null_mut(), hdc_screen);
            return Err(CaptureError::Gdi("CreateCompatibleDC"));
        }

        let hbm = CreateCompatibleBitmap(hdc_screen, rect.width, rect.height);
        if hbm.is_null() {
            DeleteDC(hdc_mem);
            ReleaseDC(null_mut(), hdc_screen);
            return Err(CaptureError::Gdi("CreateCompatibleBitmap"));
        }

        let old_obj = SelectObject(hdc_mem, hbm);
        let blt_ok = BitBlt(
            hdc_mem,
            0,
            0,
            rect.width,
            rect.height,
            hdc_screen,
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        );

        if blt_ok == 0 {
            SelectObject(hdc_mem, old_obj);
            DeleteObject(hbm);
            DeleteDC(hdc_mem);
            ReleaseDC(null_mut(), hdc_screen);
            return Err(CaptureError::Gdi("BitBlt"));
        }

        // Cấu hình DIB top-down (biHeight âm) để lấy trực tiếp thứ tự hàng từ trên xuống
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = rect.width;
        bmi.bmiHeader.biHeight = -rect.height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let byte_len = (width as usize) * (height as usize) * 4;
        let mut bgra = vec![0u8; byte_len];
        let lines = GetDIBits(
            hdc_mem,
            hbm,
            0,
            height,
            bgra.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(hdc_mem, old_obj);
        DeleteObject(hbm);
        DeleteDC(hdc_mem);
        ReleaseDC(null_mut(), hdc_screen);

        if lines == 0 {
            return Err(CaptureError::Gdi("GetDIBits"));
        }

        // Chuyển BGRA -> RGBA tại chỗ và đặt kênh Alpha = 255
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }

        let pixel_hash = xxh3_64(&bgra);

        Ok(CapturedFrame {
            bounds: rect,
            width,
            height,
            rgba: bgra,
            pixel_hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_rects_blacks_out_password_box_and_updates_hash() {
        let mut frame = CapturedFrame {
            bounds: Rect { x: 100, y: 200, width: 20, height: 20 },
            width: 20,
            height: 20,
            rgba: vec![255u8; 20 * 20 * 4],
            pixel_hash: 0,
        };
        frame.pixel_hash = xxh3_64(&frame.rgba);
        let old_hash = frame.pixel_hash;

        // Vùng mật khẩu giao với frame tại góc (105..115, 205..215)
        let n = frame.redact_rects(&[Rect { x: 105, y: 205, width: 10, height: 10 }]);
        assert_eq!(n, 1);
        assert_ne!(frame.pixel_hash, old_hash);

        // Pixel bên trong vùng mật khẩu phải bị tô đen [0,0,0,255]
        let inside_idx = (7 * 20 + 7) * 4;
        assert_eq!(&frame.rgba[inside_idx..inside_idx + 4], &[0, 0, 0, 255]);
        // Pixel bên ngoài giữ nguyên [255,255,255,255]
        assert_eq!(&frame.rgba[0..4], &[255, 255, 255, 255]);
    }
}
