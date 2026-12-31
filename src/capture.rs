// =========================================================================
// 멀티모니터(듀얼/트리플 확장 데스크탑) 전체 가상 화면 원자적 캡처 및 타일 분할
// =========================================================================

use eframe::egui;
use image::RgbaImage;

#[derive(Clone, Debug)]
pub struct MonitorRegion {
    pub rel_x: i32,
    pub rel_y: i32,
    pub width: u32,
    pub is_primary: bool,
}

#[derive(Clone)]
pub struct VirtualDesktopCapture {
    pub image: RgbaImage,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub monitors: Vec<MonitorRegion>,
}

/// GPU 최대 텍스처 크기(예: 8192px)를 초과하지 않도록 초대형 가상 데스크탑 이미지를
/// 가로 max_tile_w 이하 타일(x_offset, y_offset, ColorImage)로 분할합니다.
pub fn split_image_into_tiles(
    img: &RgbaImage,
    max_tile_w: u32,
) -> Vec<(u32, u32, egui::ColorImage)> {
    let total_w = img.width();
    let total_h = img.height();
    let tile_max_w = max_tile_w.max(256);
    let tile_max_h = max_tile_w.max(256);
    let mut tiles = Vec::new();

    let mut y = 0u32;
    while y < total_h {
        let th = (total_h - y).min(tile_max_h);
        let mut x = 0u32;
        while x < total_w {
            let tw = (total_w - x).min(tile_max_w);
            let sub = if x == 0 && y == 0 && tw == total_w && th == total_h {
                img.clone()
            } else {
                image::imageops::crop_imm(img, x, y, tw, th).to_image()
            };
            let color_img =
                egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], sub.as_raw());
            tiles.push((x, y, color_img));
            x += tw;
        }
        y += th;
    }

    tiles
}

#[cfg(windows)]
pub fn capture_virtual_desktop() -> Result<VirtualDesktopCapture, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    use xcap::Monitor;

    let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let virt_w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let virt_h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

    if virt_w <= 0 || virt_h <= 0 {
        return Err("가상 데스크탑 크기를 확인할 수 없습니다.".to_string());
    }

    let width = virt_w as u32;
    let height = virt_h as u32;

    let mut monitors = Vec::new();
    if let Ok(list) = Monitor::all() {
        for m in list {
            let rel_x = m.x() - origin_x;
            let rel_y = m.y() - origin_y;
            let is_primary = m.is_primary();
            monitors.push(MonitorRegion {
                rel_x,
                rel_y,
                width: m.width(),
                is_primary,
            });
        }
    }
    if monitors.is_empty() {
        monitors.push(MonitorRegion {
            rel_x: 0,
            rel_y: 0,
            width,
            is_primary: true,
        });
    }

    let image = unsafe {
        let hdc_screen = GetDC(HWND::default());
        if hdc_screen.0.is_null() {
            return Err("화면 DC 획득 실패".to_string());
        }

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.0.is_null() {
            let _ = ReleaseDC(HWND::default(), hdc_screen);
            return Err("호환 DC 생성 실패".to_string());
        }

        let hbmp = CreateCompatibleBitmap(hdc_screen, virt_w, virt_h);
        if hbmp.0.is_null() {
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(HWND::default(), hdc_screen);
            return Err("호환 비트맵 생성 실패".to_string());
        }

        let old_obj = SelectObject(hdc_mem, hbmp);
        let blt_res = BitBlt(
            hdc_mem,
            0,
            0,
            virt_w,
            virt_h,
            hdc_screen,
            origin_x,
            origin_y,
            SRCCOPY,
        );

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: virt_w,
            // 음수 높이 -> top-down 비트맵(위에서 아래 순서)
            biHeight: -virt_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let buf_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "캡처 이미지 버퍼 크기가 너무 큽니다.".to_string());

        let result = match (blt_res, buf_len) {
            (Ok(()), Ok(len)) => {
                let mut bgra = vec![0u8; len];
                let rows = GetDIBits(
                    hdc_mem,
                    hbmp,
                    0,
                    height,
                    Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if rows == 0 {
                    Err("화면 픽셀 데이터 읽기(GetDIBits) 실패".to_string())
                } else {
                    for chunk in bgra.chunks_exact_mut(4) {
                        chunk.swap(0, 2);
                        chunk[3] = 255;
                    }
                    RgbaImage::from_raw(width, height, bgra)
                        .ok_or_else(|| "캡처 RgbaImage 변환 실패".to_string())
                }
            }
            (Err(e), _) => Err(format!("화면 캡처(BitBlt) 실패: {}", e)),
            (_, Err(e)) => Err(e),
        };

        let _ = SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(HWND::default(), hdc_screen);

        result?
    };

    Ok(VirtualDesktopCapture {
        image,
        origin_x,
        origin_y,
        width,
        height,
        monitors,
    })
}

#[cfg(not(windows))]
pub fn capture_virtual_desktop() -> Result<VirtualDesktopCapture, String> {
    use xcap::Monitor;

    let list = Monitor::all().map_err(|e| format!("모니터 정보 조회 실패: {}", e))?;
    if list.is_empty() {
        return Err("연결된 모니터가 없습니다.".to_string());
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let mut captured_parts = Vec::new();

    for (idx, m) in list.into_iter().enumerate() {
        let mx = m.x();
        let my = m.y();
        let mw = m.width();
        let is_primary = m.is_primary();
        let img = m
            .capture_image()
            .map_err(|e| format!("모니터 #{} 캡처 실패: {}", idx + 1, e))?;

        min_x = min_x.min(mx);
        min_y = min_y.min(my);
        max_x = max_x.max(mx + mw as i32);
        max_y = max_y.max(my + m.height() as i32);
        captured_parts.push((mx, my, mw, is_primary, img));
    }

    let width = (max_x - min_x).max(1) as u32;
    let height = (max_y - min_y).max(1) as u32;
    let mut canvas = RgbaImage::new(width, height);
    let mut monitors = Vec::new();

    for (mx, my, mw, is_primary, img) in captured_parts {
        let rel_x = mx - min_x;
        let rel_y = my - min_y;
        image::imageops::overlay(&mut canvas, &img, rel_x as i64, rel_y as i64);
        monitors.push(MonitorRegion {
            rel_x,
            rel_y,
            width: mw,
            is_primary,
        });
    }

    Ok(VirtualDesktopCapture {
        image: canvas,
        origin_x: min_x,
        origin_y: min_y,
        width,
        height,
        monitors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tile_split_triple_4k_coords() {
        let img = RgbaImage::new(11520, 128);
        let tiles = split_image_into_tiles(&img, 4096);
        assert_eq!(tiles.len(), 3);
        assert_eq!(tiles[0].0, 0);
        assert_eq!(tiles[0].2.size[0], 4096);
        assert_eq!(tiles[1].0, 4096);
        assert_eq!(tiles[1].2.size[0], 4096);
        assert_eq!(tiles[2].0, 8192);
        assert_eq!(tiles[2].2.size[0], 3328);
    }

    #[cfg(windows)]
    #[test]
    fn test_virtual_desktop_capture_windows() {
        let cap = capture_virtual_desktop().expect("가상 데스크탑 캡처 성공해야 함");
        assert!(cap.width > 0 && cap.height > 0);
        assert_eq!(cap.image.width(), cap.width);
        assert_eq!(cap.image.height(), cap.height);
        assert!(!cap.monitors.is_empty());
        println!(
            "Captured virtual desktop: origin=({}, {}) size={}x{} monitors={}",
            cap.origin_x,
            cap.origin_y,
            cap.width,
            cap.height,
            cap.monitors.len()
        );
    }
}
