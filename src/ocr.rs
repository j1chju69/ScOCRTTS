// =========================================================================
// OS별 OCR 백엔드 및 단일 페이지 지연(Lazy) PDF 세션 워커
// =========================================================================

use eframe::egui;
use image::RgbaImage;
use std::sync::mpsc;

pub enum PdfWorkerCmd {
    Open {
        bytes: Vec<u8>,
        title: String,
        generation: u64,
        initial_page: usize,
        run_initial_ocr: bool,
    },
    RequestPage {
        generation: u64,
        page_idx: usize,
        need_image: bool,
        need_ocr: bool,
        is_prefetch: bool,
    },
    OcrRegion {
        generation: u64,
        page_idx: usize,
        cropped: RgbaImage,
    },
    Close,
    Shutdown,
}

pub enum PdfWorkerEvent {
    Opened {
        generation: u64,
        title: String,
        page_count: usize,
    },
    PageImage {
        generation: u64,
        page_idx: usize,
        rgba: RgbaImage,
    },
    PageOcr {
        generation: u64,
        page_idx: usize,
        result: Result<String, String>,
    },
    RegionOcr {
        generation: u64,
        page_idx: usize,
        result: Result<String, String>,
    },
    Error {
        generation: u64,
        message: String,
    },
}

/// 정규화된 선택 영역(0.0..=1.0)을 원본 이미지 픽셀 크롭 좌표 (x, y, w, h)로 변환합니다.
/// 역방향 드래그와 경계 초과를 안전하게 처리하며, 너무 작은 영역(< 8px)은 None을 반환합니다.
pub fn norm_rect_to_crop_px(
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    img_w: u32,
    img_h: u32,
) -> Option<(u32, u32, u32, u32)> {
    if img_w == 0 || img_h == 0 {
        return None;
    }
    let nx0 = min_x.min(max_x).clamp(0.0, 1.0);
    let ny0 = min_y.min(max_y).clamp(0.0, 1.0);
    let nx1 = min_x.max(max_x).clamp(0.0, 1.0);
    let ny1 = min_y.max(max_y).clamp(0.0, 1.0);

    let x0 = (nx0 * img_w as f32).floor().clamp(0.0, img_w as f32) as u32;
    let y0 = (ny0 * img_h as f32).floor().clamp(0.0, img_h as f32) as u32;
    let x1 = (nx1 * img_w as f32).ceil().clamp(0.0, img_w as f32) as u32;
    let y1 = (ny1 * img_h as f32).ceil().clamp(0.0, img_h as f32) as u32;

    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    if w < 8 || h < 8 {
        return None;
    }
    Some((x0, y0, w, h))
}

pub struct PdfWorker {
    cmd_tx: mpsc::Sender<PdfWorkerCmd>,
    event_rx: mpsc::Receiver<PdfWorkerEvent>,
}

impl PdfWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<PdfWorkerCmd>();
        let (event_tx, event_rx) = mpsc::channel::<PdfWorkerEvent>();

        std::thread::spawn(move || {
            pdf_worker_loop(cmd_rx, event_tx, ctx);
        });

        Self { cmd_tx, event_rx }
    }

    pub fn open(
        &self,
        bytes: Vec<u8>,
        title: String,
        generation: u64,
        initial_page: usize,
        run_initial_ocr: bool,
    ) {
        let _ = self.cmd_tx.send(PdfWorkerCmd::Open {
            bytes,
            title,
            generation,
            initial_page,
            run_initial_ocr,
        });
    }

    pub fn request_page(
        &self,
        generation: u64,
        page_idx: usize,
        need_image: bool,
        need_ocr: bool,
        is_prefetch: bool,
    ) {
        let _ = self.cmd_tx.send(PdfWorkerCmd::RequestPage {
            generation,
            page_idx,
            need_image,
            need_ocr,
            is_prefetch,
        });
    }

    pub fn ocr_region(&self, generation: u64, page_idx: usize, cropped: RgbaImage) {
        let _ = self.cmd_tx.send(PdfWorkerCmd::OcrRegion {
            generation,
            page_idx,
            cropped,
        });
    }

    pub fn close(&self) {
        let _ = self.cmd_tx.send(PdfWorkerCmd::Close);
    }

    pub fn try_recv(&self) -> Option<PdfWorkerEvent> {
        self.event_rx.try_recv().ok()
    }
}

impl Drop for PdfWorker {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PdfWorkerCmd::Shutdown);
    }
}

#[cfg(windows)]
fn pdf_worker_loop(
    cmd_rx: mpsc::Receiver<PdfWorkerCmd>,
    event_tx: mpsc::Sender<PdfWorkerEvent>,
    ctx: egui::Context,
) {
    use std::collections::VecDeque;
    use windows::core::Interface;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{
        DataReader, DataWriter, IRandomAccessStream, InMemoryRandomAccessStream,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let ocr_engine: Result<OcrEngine, String> =
        OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
            format!("Windows 내장 OCR 초기화 실패 (언어팩 확인 필요): {}", e)
        });
    let max_dim_u32 = OcrEngine::MaxImageDimension().unwrap_or(2600);
    let max_dim = max_dim_u32 as f32;

    let mut current_doc: Option<(u64, PdfDocument, u32)> = None;
    let mut pending: VecDeque<PdfWorkerCmd> = VecDeque::new();

    let send_event = |evt: PdfWorkerEvent| {
        let _ = event_tx.send(evt);
        ctx.request_repaint();
    };

    let open_pdf_doc = |bytes: &[u8]| -> Result<(PdfDocument, u32), String> {
        let mem_stream = InMemoryRandomAccessStream::new()
            .map_err(|e| format!("PDF 스트림 생성 실패: {}", e))?;
        let writer = DataWriter::CreateDataWriter(&mem_stream)
            .map_err(|e| format!("PDF DataWriter 생성 실패: {}", e))?;
        writer
            .WriteBytes(bytes)
            .map_err(|e| format!("PDF 데이터 쓰기 실패: {}", e))?;
        writer
            .StoreAsync()
            .map_err(|e| format!("PDF 저장 요청 실패: {}", e))?
            .get()
            .map_err(|e| format!("PDF 저장 실패: {}", e))?;
        let _ = writer.DetachStream();

        let ras: IRandomAccessStream = mem_stream
            .cast()
            .map_err(|e| format!("PDF 스트림 변환 실패: {}", e))?;
        let _ = ras.Seek(0);

        let pdf_doc = PdfDocument::LoadFromStreamAsync(&ras)
            .map_err(|e| format!("PDF 열기 요청 실패: {}", e))?
            .get()
            .map_err(|e| format!("PDF 문서 로드 실패: {}", e))?;

        let page_count = pdf_doc.PageCount().unwrap_or(0);
        if page_count == 0 {
            return Err("PDF에 페이지가 없습니다.".to_string());
        }
        Ok((pdf_doc, page_count))
    };

    let render_page_stream = |pdf_doc: &PdfDocument, page_idx: u32| -> Result<IRandomAccessStream, String> {
        let page = pdf_doc
            .GetPage(page_idx)
            .map_err(|e| format!("PDF {}페이지 로드 실패: {}", page_idx + 1, e))?;

        let page_stream = InMemoryRandomAccessStream::new()
            .map_err(|e| format!("페이지 스트림 생성 실패: {}", e))?;
        let page_ras: IRandomAccessStream = page_stream
            .cast()
            .map_err(|e| format!("페이지 스트림 변환 실패: {}", e))?;

        let opts = PdfPageRenderOptions::new()
            .map_err(|e| format!("PDF 렌더 옵션 생성 실패: {}", e))?;
        if let Ok(sz) = page.Size() {
            let scale = 2.0_f32
                .min(max_dim / sz.Width.max(1.0))
                .min(max_dim / sz.Height.max(1.0))
                .max(1.0);
            let _ = opts.SetDestinationWidth((sz.Width * scale) as u32);
            let _ = opts.SetDestinationHeight((sz.Height * scale) as u32);
        }

        page.RenderWithOptionsToStreamAsync(&page_ras, &opts)
            .map_err(|e| format!("{}페이지 렌더링 요청 실패: {}", page_idx + 1, e))?
            .get()
            .map_err(|e| format!("{}페이지 렌더링 실패: {}", page_idx + 1, e))?;

        let _ = page_ras.Seek(0);
        Ok(page_ras)
    };

    let stream_to_rgba = |page_ras: &IRandomAccessStream| -> Result<RgbaImage, String> {
        let size = page_ras
            .Size()
            .map_err(|e| format!("렌더 스트림 크기 조회 실패: {}", e))?;
        if size == 0 || size > u32::MAX as u64 {
            return Err("렌더 이미지 스트림 크기가 올바르지 않습니다.".to_string());
        }
        let len = size as u32;
        let _ = page_ras.Seek(0);
        let reader = DataReader::CreateDataReader(page_ras)
            .map_err(|e| format!("DataReader 생성 실패: {}", e))?;
        let loaded = reader
            .LoadAsync(len)
            .map_err(|e| format!("이미지 바이트 로드 요청 실패: {}", e))?
            .get()
            .map_err(|e| format!("이미지 바이트 로드 실패: {}", e))?;
        let mut png_bytes = vec![0u8; loaded as usize];
        if !png_bytes.is_empty() {
            reader
                .ReadBytes(&mut png_bytes)
                .map_err(|e| format!("이미지 바이트 읽기 실패: {}", e))?;
        }
        let _ = reader.DetachStream();

        image::load_from_memory(&png_bytes)
            .map_err(|e| format!("PNG 이미지 디코딩 실패: {}", e))
            .map(|im| im.into_rgba8())
    };

    let ocr_from_stream =
        |page_ras: &IRandomAccessStream, page_idx: u32| -> Result<String, String> {
            let engine = match ocr_engine {
                Ok(ref e) => e,
                Err(ref err) => return Err(err.clone()),
            };
            let _ = page_ras.Seek(0);
            let decoder = BitmapDecoder::CreateAsync(page_ras)
                .map_err(|e| format!("{}페이지 디코더 생성 실패: {}", page_idx + 1, e))?
                .get()
                .map_err(|e| format!("{}페이지 디코딩 실패: {}", page_idx + 1, e))?;

            let bitmap = decoder
                .GetSoftwareBitmapAsync()
                .map_err(|e| format!("{}페이지 비트맵 요청 실패: {}", page_idx + 1, e))?
                .get()
                .map_err(|e| format!("{}페이지 비트맵 변환 실패: {}", page_idx + 1, e))?;

            let ocr_res = engine
                .RecognizeAsync(&bitmap)
                .map_err(|e| format!("{}페이지 OCR 요청 실패: {}", page_idx + 1, e))?
                .get()
                .map_err(|e| format!("{}페이지 OCR 실패: {}", page_idx + 1, e))?;

            let lines = ocr_res
                .Lines()
                .map_err(|e| format!("{}페이지 OCR 라인 추출 실패: {}", page_idx + 1, e))?;
            let count = lines.Size().unwrap_or(0);
            let mut page_lines = Vec::with_capacity(count as usize);
            for l in 0..count {
                if let Ok(line) = lines.GetAt(l) {
                    if let Ok(t) = line.Text() {
                        page_lines.push(t.to_string());
                    }
                }
            }
            Ok(page_lines.join("\n").trim().to_string())
        };

    loop {
        if pending.is_empty() {
            match cmd_rx.recv() {
                Ok(cmd) => pending.push_back(cmd),
                Err(_) => break,
            }
        }
        while let Ok(cmd) = cmd_rx.try_recv() {
            pending.push_back(cmd);
        }

        let Some(cmd) = pending.pop_front() else {
            continue;
        };

        // 더 최신의 Open/Close/Shutdown이 큐에 있으면 오래된 작업은 건너뜀
        let has_newer_open_or_close = pending
            .iter()
            .any(|c| matches!(c, PdfWorkerCmd::Open { .. } | PdfWorkerCmd::Close | PdfWorkerCmd::Shutdown));

        match cmd {
            PdfWorkerCmd::Shutdown => break,
            PdfWorkerCmd::Close => {
                current_doc = None;
            }
            PdfWorkerCmd::Open {
                bytes,
                title,
                generation,
                initial_page,
                run_initial_ocr,
            } => {
                if has_newer_open_or_close {
                    continue;
                }
                match open_pdf_doc(&bytes) {
                    Ok((doc, page_count)) => {
                        let clamped = initial_page.min(page_count.saturating_sub(1) as usize);
                        current_doc = Some((generation, doc, page_count));
                        send_event(PdfWorkerEvent::Opened {
                            generation,
                            title,
                            page_count: page_count as usize,
                        });
                        // 초기 1페이지만 즉시 렌더링 (+ 옵션에 따라 전체 OCR)
                        pending.push_front(PdfWorkerCmd::RequestPage {
                            generation,
                            page_idx: clamped,
                            need_image: true,
                            need_ocr: run_initial_ocr,
                            is_prefetch: false,
                        });
                    }
                    Err(message) => {
                        current_doc = None;
                        send_event(PdfWorkerEvent::Error { generation, message });
                    }
                }
            }
            PdfWorkerCmd::OcrRegion {
                generation,
                page_idx,
                cropped,
            } => {
                if has_newer_open_or_close {
                    continue;
                }
                let superseded = pending.iter().any(|c| {
                    matches!(
                        c,
                        PdfWorkerCmd::OcrRegion { generation: g, .. } if *g >= generation
                    )
                });
                if superseded {
                    continue;
                }
                let result = match ocr_engine {
                    Ok(ref engine) => ocr_rgba_with_engine(engine, &cropped, max_dim_u32),
                    Err(ref err) => Err(err.clone()),
                };
                send_event(PdfWorkerEvent::RegionOcr {
                    generation,
                    page_idx,
                    result,
                });
            }
            PdfWorkerCmd::RequestPage {
                generation,
                page_idx,
                need_image,
                need_ocr,
                is_prefetch,
            } => {
                if has_newer_open_or_close {
                    continue;
                }
                // 같은 generation의 더 최근 비-프리페치 페이지 요청이 뒤에 있으면 현재 요청은 생략
                let superseded = pending.iter().any(|c| match c {
                    PdfWorkerCmd::RequestPage {
                        generation: g,
                        page_idx: p,
                        is_prefetch: pf,
                        ..
                    } => {
                        if *g > generation {
                            true
                        } else if *g == generation && !*pf {
                            is_prefetch || *p != page_idx
                        } else {
                            false
                        }
                    }
                    _ => false,
                });
                if superseded {
                    continue;
                }

                let Some((doc_gen, ref pdf_doc, page_count)) = current_doc else {
                    continue;
                };
                if doc_gen != generation || page_idx >= page_count as usize {
                    continue;
                }
                if !need_image && !need_ocr {
                    continue;
                }

                match render_page_stream(pdf_doc, page_idx as u32) {
                    Ok(page_ras) => {
                        if need_image {
                            match stream_to_rgba(&page_ras) {
                                Ok(rgba) => {
                                    send_event(PdfWorkerEvent::PageImage {
                                        generation,
                                        page_idx,
                                        rgba,
                                    });
                                }
                                Err(e) => {
                                    send_event(PdfWorkerEvent::Error {
                                        generation,
                                        message: format!("{}페이지 이미지 변환 실패: {}", page_idx + 1, e),
                                    });
                                }
                            }
                        }

                        // 이미지 전송 직후, OCR을 돌리기 전에 사용자가 이미 다른 페이지로 넘어갔는지 재확인
                        if need_ocr {
                            while let Ok(c) = cmd_rx.try_recv() {
                                pending.push_back(c);
                            }
                            let skip_ocr = pending.iter().any(|c| match c {
                                PdfWorkerCmd::Open { .. }
                                | PdfWorkerCmd::Close
                                | PdfWorkerCmd::Shutdown
                                | PdfWorkerCmd::OcrRegion { .. } => true,
                                PdfWorkerCmd::RequestPage {
                                    generation: g,
                                    page_idx: p,
                                    is_prefetch: pf,
                                    ..
                                } => *g > generation || (*g == generation && !*pf && *p != page_idx),
                            });
                            if !skip_ocr {
                                let result = ocr_from_stream(&page_ras, page_idx as u32);
                                send_event(PdfWorkerEvent::PageOcr {
                                    generation,
                                    page_idx,
                                    result,
                                });
                            }
                        }
                    }
                    Err(message) => {
                        if need_ocr {
                            send_event(PdfWorkerEvent::PageOcr {
                                generation,
                                page_idx,
                                result: Err(message.clone()),
                            });
                        }
                        send_event(PdfWorkerEvent::Error {
                            generation,
                            message,
                        });
                    }
                }
            }
        }
    }

    drop(current_doc);
    if com_hr.is_ok() {
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
fn ocr_rgba_with_engine(
    engine: &windows::Media::Ocr::OcrEngine,
    img: &RgbaImage,
    max_dim: u32,
) -> Result<String, String> {
    use image::imageops::FilterType;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Storage::Streams::DataWriter;

    let processed = if img.width() * 2 <= max_dim && img.height() * 2 <= max_dim {
        image::imageops::resize(img, img.width() * 2, img.height() * 2, FilterType::Lanczos3)
    } else if img.width() > max_dim || img.height() > max_dim {
        let ratio =
            (max_dim as f32 / img.width() as f32).min(max_dim as f32 / img.height() as f32);
        let nw = ((img.width() as f32) * ratio).max(1.0) as u32;
        let nh = ((img.height() as f32) * ratio).max(1.0) as u32;
        image::imageops::resize(img, nw, nh, FilterType::Lanczos3)
    } else {
        img.clone()
    };

    let width = processed.width();
    let height = processed.height();

    let mut bgra_bytes = processed.into_raw();
    for chunk in bgra_bytes.chunks_exact_mut(4) {
        chunk.swap(0, 2);
    }

    let writer = DataWriter::new().map_err(|e| format!("DataWriter 생성 실패: {}", e))?;
    writer
        .WriteBytes(&bgra_bytes)
        .map_err(|e| format!("이미지 버퍼 쓰기 실패: {}", e))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("이미지 버퍼 분리 실패: {}", e))?;

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|e| format!("SoftwareBitmap 생성 실패: {}", e))?;

    let async_op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("OCR 비동기 요청 실패: {}", e))?;
    let result = async_op
        .get()
        .map_err(|e| format!("OCR 결과 수신 실패: {}", e))?;

    let lines = result
        .Lines()
        .map_err(|e| format!("OCR 라인 추출 실패: {}", e))?;
    let count = lines.Size().unwrap_or(0);
    let mut extracted = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(line) = lines.GetAt(i) {
            if let Ok(text) = line.Text() {
                extracted.push(text.to_string());
            }
        }
    }

    Ok(extracted.join("\n").trim().to_string())
}

#[cfg(not(windows))]
fn pdf_worker_loop(
    cmd_rx: mpsc::Receiver<PdfWorkerCmd>,
    event_tx: mpsc::Sender<PdfWorkerEvent>,
    ctx: egui::Context,
) {
    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            PdfWorkerCmd::Open { generation, .. } => {
                let _ = event_tx.send(PdfWorkerEvent::Error {
                    generation,
                    message: "PDF 페이지 이미지+OCR 분할 보기는 Windows 환경에서만 지원됩니다."
                        .to_string(),
                });
                ctx.request_repaint();
            }
            PdfWorkerCmd::OcrRegion {
                generation,
                page_idx,
                cropped,
            } => {
                let result = recognize(&cropped);
                let _ = event_tx.send(PdfWorkerEvent::RegionOcr {
                    generation,
                    page_idx,
                    result,
                });
                ctx.request_repaint();
            }
            PdfWorkerCmd::Shutdown => break,
            _ => {}
        }
    }
}

#[cfg(windows)]
pub fn recognize(img: &RgbaImage) -> Result<String, String> {
    use windows::Media::Ocr::OcrEngine;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    let img_owned = img.clone();
    let handle = std::thread::spawn(move || -> Result<String, String> {
        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let res = (|| -> Result<String, String> {
            let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600);
            let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
                format!("Windows 내장 OCR 초기화 실패 (언어팩 확인 필요): {}", e)
            })?;
            ocr_rgba_with_engine(&engine, &img_owned, max_dim)
        })();

        if com_hr.is_ok() {
            unsafe { CoUninitialize() };
        }
        res
    });

    handle
        .join()
        .map_err(|_| "OCR 작업 스레드가 예기치 않게 종료되었습니다.".to_string())?
}

#[cfg(not(windows))]
pub fn recognize(img: &RgbaImage) -> Result<String, String> {
    use std::process::Command;

    let temp_path = std::env::temp_dir().join("rust_ocr_crop.png");
    img.save(&temp_path)
        .map_err(|e| format!("임시 이미지 저장 실패: {}", e))?;

    let output = Command::new("tesseract")
        .arg(&temp_path)
        .arg("stdout")
        .args(["-l", "kor+eng"])
        .output();

    let _ = std::fs::remove_file(&temp_path);

    match output {
        Ok(out) if out.status.success() => {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        Ok(out) => Err(format!(
            "Tesseract 오류: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Err(format!("Tesseract 실행 실패 (설치 확인 필요): {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::norm_rect_to_crop_px;

    #[test]
    fn test_norm_rect_to_crop_px() {
        // 정상 드래그
        assert_eq!(
            norm_rect_to_crop_px(0.1, 0.2, 0.6, 0.5, 1000, 2000),
            Some((100, 400, 500, 600))
        );
        // 역방향 드래그 (우하단 -> 좌상단)
        assert_eq!(
            norm_rect_to_crop_px(0.6, 0.5, 0.1, 0.2, 1000, 2000),
            Some((100, 400, 500, 600))
        );
        // 경계 초과 클램핑
        assert_eq!(
            norm_rect_to_crop_px(-0.2, -0.1, 1.4, 1.2, 1000, 500),
            Some((0, 0, 1000, 500))
        );
        // 너무 작은 영역 거부 (< 8px)
        assert_eq!(norm_rect_to_crop_px(0.5, 0.5, 0.502, 0.502, 1000, 1000), None);
        // 이미지 크기 0 거부
        assert_eq!(norm_rect_to_crop_px(0.0, 0.0, 1.0, 1.0, 0, 100), None);
    }
}
