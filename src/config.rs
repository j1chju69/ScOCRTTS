// =========================================================================
// 앱 설정 자동 저장 / 불러오기 (마지막 TTS 음성, 사전 경로, 글꼴, PDF 옵션 등)
// =========================================================================

use std::path::PathBuf;

pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 120.0;
pub const DEFAULT_FONT_SIZE: f32 = 16.0;

pub const MIN_WINDOW_WIDTH: f32 = 460.0;
pub const MAX_WINDOW_WIDTH: f32 = 3840.0;
pub const MIN_WINDOW_HEIGHT: f32 = 360.0;
pub const MAX_WINDOW_HEIGHT: f32 = 2160.0;
pub const DEFAULT_WINDOW_WIDTH: f32 = 760.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 590.0;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct AppConfig {
    pub last_voice: Option<String>,
    pub audio_output_id: Option<String>,
    pub last_dict_path: Option<String>,
    pub use_dict: Option<bool>,
    pub auto_speak_on_load: Option<bool>,
    pub speech_rate: Option<i32>,
    pub speech_volume: Option<i32>,
    pub dark_mode: Option<bool>,
    pub minimize_to_tray: Option<bool>,
    pub resume_file_path: Option<String>,
    pub resume_chapter_idx: Option<usize>,
    pub resume_char_pos: Option<usize>,
    pub text_font_name: Option<String>,
    pub text_font_path: Option<String>,
    pub text_font_face_index: Option<u32>,
    pub text_font_size: Option<f32>,
    pub pdf_auto_read_on_select: Option<bool>,
    pub pdf_click_read_cursor: Option<bool>,
    pub pdf_auto_next_page: Option<bool>,
    pub pdf_region_only_mode: Option<bool>,
    pub pdf_region_append: Option<bool>,
    pub window_pos_x: Option<f32>,
    pub window_pos_y: Option<f32>,
    pub window_width: Option<f32>,
    pub window_height: Option<f32>,
}

/// 저장된 창 좌표를 현재(멀티모니터 포함) 가상 화면 영역 안으로 안전하게 보정합니다.
pub fn clamp_window_pos_to_screen(x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } as f32;
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) } as f32;
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) } as f32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) } as f32;
        if vw > 100.0 && vh > 100.0 {
            let max_x = (vx + vw - w.min(vw)).max(vx);
            let max_y = (vy + vh - h.min(vh).max(80.0)).max(vy);
            // 상단 제목표시줄이 절대 화면 밖으로 사라지지 않도록 최소 경계 확보
            let cx = x.clamp(vx - w * 0.4, max_x + w * 0.4);
            let cy = y.clamp(vy, max_y);
            // 완전히 화면 밖이면 가상 화면 안쪽으로 강제 복귀
            let final_x = if cx + w < vx + 80.0 || cx > vx + vw - 80.0 {
                vx + 60.0
            } else {
                cx
            };
            let final_y = if cy > vy + vh - 80.0 { vy + 60.0 } else { cy };
            return (final_x, final_y);
        }
    }
    (x.max(0.0), y.max(0.0))
}

impl AppConfig {
    fn exe_config_path() -> Option<PathBuf> {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("ScOCRTTS.ini")))
    }

    fn appdata_config_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join("screen_ocr_tts").join("ScOCRTTS.ini"))
    }

    pub fn load() -> Self {
        let candidates = [
            Self::exe_config_path(),
            Self::appdata_config_path(),
            Some(PathBuf::from("ScOCRTTS.ini")),
        ];

        for path in candidates.into_iter().flatten() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                return Self::parse(&content);
            }
        }
        Self::default()
    }

    pub fn parse(content: &str) -> Self {
        let mut cfg = Self::default();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, val)) = line.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                if val.is_empty() {
                    continue;
                }
                match key {
                    "last_voice" => cfg.last_voice = Some(val.to_string()),
                    "audio_output_id" => cfg.audio_output_id = Some(val.to_string()),
                    "last_dict_path" => cfg.last_dict_path = Some(val.to_string()),
                    "use_dict" => cfg.use_dict = Some(val.eq_ignore_ascii_case("true")),
                    "auto_speak_on_load" => {
                        cfg.auto_speak_on_load = Some(val.eq_ignore_ascii_case("true"))
                    }
                    "speech_rate" => {
                        if let Ok(r) = val.parse::<i32>() {
                            cfg.speech_rate = Some(r.clamp(-10, 10));
                        }
                    }
                    "speech_volume" => {
                        if let Ok(v) = val.parse::<i32>() {
                            cfg.speech_volume = Some(v.clamp(0, 100));
                        }
                    }
                    "dark_mode" => {
                        cfg.dark_mode = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "minimize_to_tray" => {
                        cfg.minimize_to_tray = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "resume_file_path" => {
                        cfg.resume_file_path = Some(val.to_string());
                    }
                    "resume_chapter_idx" => {
                        if let Ok(idx) = val.parse::<usize>() {
                            cfg.resume_chapter_idx = Some(idx);
                        }
                    }
                    "resume_char_pos" => {
                        if let Ok(pos) = val.parse::<usize>() {
                            cfg.resume_char_pos = Some(pos);
                        }
                    }
                    "text_font_name" => {
                        cfg.text_font_name = Some(val.to_string());
                    }
                    "text_font_path" => {
                        cfg.text_font_path = Some(val.to_string());
                    }
                    "text_font_face_index" => {
                        if let Ok(idx) = val.parse::<u32>() {
                            cfg.text_font_face_index = Some(idx);
                        }
                    }
                    "text_font_size" => {
                        if let Ok(sz) = val.parse::<f32>() {
                            cfg.text_font_size = Some(sz.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE));
                        }
                    }
                    "pdf_auto_read_on_select" => {
                        cfg.pdf_auto_read_on_select = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "pdf_click_read_cursor" => {
                        cfg.pdf_click_read_cursor = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "pdf_auto_next_page" => {
                        cfg.pdf_auto_next_page = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "pdf_region_only_mode" => {
                        cfg.pdf_region_only_mode = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "pdf_region_append" => {
                        cfg.pdf_region_append = Some(val.eq_ignore_ascii_case("true"));
                    }
                    "window_pos_x" => {
                        if let Ok(x) = val.parse::<f32>() {
                            if x.is_finite() {
                                cfg.window_pos_x = Some(x);
                            }
                        }
                    }
                    "window_pos_y" => {
                        if let Ok(y) = val.parse::<f32>() {
                            if y.is_finite() {
                                cfg.window_pos_y = Some(y);
                            }
                        }
                    }
                    "window_width" => {
                        if let Ok(w) = val.parse::<f32>() {
                            if w.is_finite() {
                                cfg.window_width = Some(w.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH));
                            }
                        }
                    }
                    "window_height" => {
                        if let Ok(h) = val.parse::<f32>() {
                            if h.is_finite() {
                                cfg.window_height =
                                    Some(h.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn serialize(&self) -> String {
        let mut lines = Vec::new();
        if let Some(ref v) = self.last_voice {
            lines.push(format!("last_voice={}", v));
        }
        if let Some(ref ao) = self.audio_output_id {
            lines.push(format!("audio_output_id={}", ao));
        }
        if let Some(ref p) = self.last_dict_path {
            lines.push(format!("last_dict_path={}", p));
        }
        if let Some(u) = self.use_dict {
            lines.push(format!("use_dict={}", u));
        }
        if let Some(a) = self.auto_speak_on_load {
            lines.push(format!("auto_speak_on_load={}", a));
        }
        if let Some(r) = self.speech_rate {
            lines.push(format!("speech_rate={}", r));
        }
        if let Some(v) = self.speech_volume {
            lines.push(format!("speech_volume={}", v));
        }
        if let Some(d) = self.dark_mode {
            lines.push(format!("dark_mode={}", d));
        }
        if let Some(t) = self.minimize_to_tray {
            lines.push(format!("minimize_to_tray={}", t));
        }
        if let Some(ref rf) = self.resume_file_path {
            lines.push(format!("resume_file_path={}", rf));
        }
        if let Some(rc) = self.resume_chapter_idx {
            lines.push(format!("resume_chapter_idx={}", rc));
        }
        if let Some(rp) = self.resume_char_pos {
            lines.push(format!("resume_char_pos={}", rp));
        }
        if let Some(ref fnm) = self.text_font_name {
            lines.push(format!("text_font_name={}", fnm));
        }
        if let Some(ref fpath) = self.text_font_path {
            lines.push(format!("text_font_path={}", fpath));
        }
        if let Some(fidx) = self.text_font_face_index {
            lines.push(format!("text_font_face_index={}", fidx));
        }
        if let Some(fsz) = self.text_font_size {
            lines.push(format!("text_font_size={:.1}", fsz));
        }
        if let Some(b) = self.pdf_auto_read_on_select {
            lines.push(format!("pdf_auto_read_on_select={}", b));
        }
        if let Some(b) = self.pdf_click_read_cursor {
            lines.push(format!("pdf_click_read_cursor={}", b));
        }
        if let Some(b) = self.pdf_auto_next_page {
            lines.push(format!("pdf_auto_next_page={}", b));
        }
        if let Some(b) = self.pdf_region_only_mode {
            lines.push(format!("pdf_region_only_mode={}", b));
        }
        if let Some(b) = self.pdf_region_append {
            lines.push(format!("pdf_region_append={}", b));
        }
        if let Some(x) = self.window_pos_x {
            lines.push(format!("window_pos_x={:.1}", x));
        }
        if let Some(y) = self.window_pos_y {
            lines.push(format!("window_pos_y={:.1}", y));
        }
        if let Some(w) = self.window_width {
            lines.push(format!("window_width={:.1}", w));
        }
        if let Some(h) = self.window_height {
            lines.push(format!("window_height={:.1}", h));
        }
        lines.join("\n")
    }

    pub fn save(&self) {
        let content = self.serialize();

        // 1순위: 실행 파일(.exe)과 같은 폴더 (포터블 사용 지원)
        if let Some(exe_path) = Self::exe_config_path() {
            if std::fs::write(&exe_path, &content).is_ok() {
                return;
            }
        }
        // 2순위: %APPDATA%\screen_ocr_tts\ScOCRTTS.ini (쓰기 권한 제한 폴더 대비)
        if let Some(appdata_path) = Self::appdata_config_path() {
            if let Some(parent) = appdata_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&appdata_path, &content);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_clamp() {
        let cfg = AppConfig {
            last_voice: Some("Microsoft Heami".to_string()),
            audio_output_id: Some(r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\AudioOutput\TokenEnums\MMAudioOut\{test-guid}".to_string()),
            text_font_name: Some("GulimChe".to_string()),
            text_font_path: Some(r"C:\Windows\Fonts\gulim.ttc".to_string()),
            text_font_face_index: Some(1),
            text_font_size: Some(28.5),
            pdf_auto_read_on_select: Some(true),
            pdf_click_read_cursor: Some(false),
            pdf_auto_next_page: Some(true),
            pdf_region_only_mode: Some(true),
            pdf_region_append: Some(true),
            window_pos_x: Some(-120.0),
            window_pos_y: Some(85.0),
            window_width: Some(980.0),
            window_height: Some(720.0),
            ..Default::default()
        };
        let serialized = cfg.serialize();
        let parsed = AppConfig::parse(&serialized);
        assert_eq!(parsed, cfg);

        let clamped_low = AppConfig::parse("text_font_size=2.0\nwindow_width=100\nwindow_height=50");
        assert_eq!(clamped_low.text_font_size, Some(MIN_FONT_SIZE));
        assert_eq!(clamped_low.window_width, Some(MIN_WINDOW_WIDTH));
        assert_eq!(clamped_low.window_height, Some(MIN_WINDOW_HEIGHT));

        let clamped_high = AppConfig::parse("text_font_size=999.0\nwindow_width=9999\nwindow_height=8888");
        assert_eq!(clamped_high.text_font_size, Some(MAX_FONT_SIZE));
        assert_eq!(clamped_high.window_width, Some(MAX_WINDOW_WIDTH));
        assert_eq!(clamped_high.window_height, Some(MAX_WINDOW_HEIGHT));
    }
}
