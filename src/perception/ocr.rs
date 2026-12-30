// Module nhận diện chữ cục bộ siêu nhanh bằng WinRT Windows.Media.Ocr (hỗ trợ tiếng Việt & tiếng Anh)
use crate::capture::CapturedFrame;
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub bounds: Rect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    pub bounds: Rect,
    pub words: Vec<OcrWord>,
}

/// Chạy WinRT OCR trực tiếp trên bộ đệm RGBA của CapturedFrame (trả về tọa độ pixel vật lý tuyệt đối)
pub fn recognize_frame(frame: &CapturedFrame) -> Result<Vec<OcrLine>, String> {
    if frame.width == 0 || frame.height == 0 {
        return Ok(Vec::new());
    }

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| format!("Không khởi tạo được WinRT OcrEngine: {}", e))?;

    // WinRT SoftwareBitmap yêu cầu định dạng Bgra8
    let mut bgra = frame.rgba.clone();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }

    let stream = InMemoryRandomAccessStream::new().map_err(|e| e.to_string())?;
    let writer = DataWriter::CreateDataWriter(&stream).map_err(|e| e.to_string())?;
    writer.WriteBytes(&bgra).map_err(|e| e.to_string())?;
    let buffer = writer.DetachBuffer().map_err(|e| e.to_string())?;

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        frame.width as i32,
        frame.height as i32,
    )
    .map_err(|e| format!("SoftwareBitmap thất bại: {}", e))?;

    let ocr_result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("RecognizeAsync start thất bại: {}", e))?
        .join()
        .map_err(|e| format!("RecognizeAsync join thất bại: {}", e))?;

    let lines_view = ocr_result.Lines().map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(lines_view.Size().unwrap_or(0) as usize);

    for line in lines_view {
        let line_text = line.Text().map(|s| s.to_string()).unwrap_or_default();
        let words_view = match line.Words() {
            Ok(w) => w,
            Err(_) => continue,
        };

        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        let mut words_out = Vec::new();

        for word in words_view {
            let wtext = word.Text().map(|s| s.to_string()).unwrap_or_default();
            if let Ok(br) = word.BoundingRect() {
                let wx = frame.bounds.x + br.X.floor() as i32;
                let wy = frame.bounds.y + br.Y.floor() as i32;
                let ww = br.Width.ceil().max(1.0) as i32;
                let wh = br.Height.ceil().max(1.0) as i32;
                min_x = min_x.min(wx);
                min_y = min_y.min(wy);
                max_x = max_x.max(wx + ww);
                max_y = max_y.max(wy + wh);

                words_out.push(OcrWord {
                    text: wtext,
                    bounds: Rect {
                        x: wx,
                        y: wy,
                        width: ww,
                        height: wh,
                    },
                });
            }
        }

        if min_x < max_x && min_y < max_y {
            out.push(OcrLine {
                text: line_text,
                bounds: Rect {
                    x: min_x,
                    y: min_y,
                    width: max_x - min_x,
                    height: max_y - min_y,
                },
                words: words_out,
            });
        }
    }

    Ok(out)
}
