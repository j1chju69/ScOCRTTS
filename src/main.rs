// 릴리즈 빌드(--release) 시 Windows 백그라운드 콘솔 창 숨김
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_export;
mod capture;
mod config;
mod doc_loader;
mod fonts;
mod ocr;
mod theme;
mod tray;
mod tts;

use audio_export::AudioFormat;
use capture::{capture_virtual_desktop, split_image_into_tiles, VirtualDesktopCapture};

use config::{
    clamp_window_pos_to_screen, AppConfig, DEFAULT_FONT_SIZE, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, MAX_FONT_SIZE, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_FONT_SIZE,
    MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
};
use doc_loader::{document_loader, pronunciation_dict};
use eframe::egui;
use fonts::{apply_reader_font, setup_korean_fonts, FontPickerOutcome, FontPickerState, FontSelection};
use image::RgbaImage;
use ocr::{PdfWorker, PdfWorkerEvent};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use theme::{
    apply_modern_theme, format_with_commas, icons, load_app_icon, load_app_logo_texture,
    paint_gradient_h_line, ThemePalette,
};
use tray::{auto_start, tray_and_hotkey, TrayAction};
use tts::{map_spoken_utf16_to_char_range, AudioOutputDevice, TtsHandle};

pub const MAIN_WINDOW_TITLE: &str = "ScOCRTTS";
const MAX_PDF_TEXTURE_CACHE: usize = 5;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let start_in_tray = args.iter().any(|arg| arg == "--tray");
    let initial_file = args
        .into_iter()
        .find(|arg| !arg.starts_with("--"))
        .map(PathBuf::from)
        .filter(|p| p.is_file());

    let startup_cfg = AppConfig::load();
    let init_w = startup_cfg
        .window_width
        .unwrap_or(DEFAULT_WINDOW_WIDTH)
        .clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH);
    let init_h = startup_cfg
        .window_height
        .unwrap_or(DEFAULT_WINDOW_HEIGHT)
        .clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([init_w, init_h])
        .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT])
        .with_resizable(true)
        .with_visible(!start_in_tray);

    if let (Some(px), Some(py)) = (startup_cfg.window_pos_x, startup_cfg.window_pos_y) {
        let (safe_x, safe_y) = clamp_window_pos_to_screen(px, py, init_w, init_h);
        viewport = viewport.with_position([safe_x, safe_y]);
    }

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        MAIN_WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            setup_korean_fonts(&cc.egui_ctx);
            Ok(Box::new(ScreenTtsApp::new(cc, start_in_tray, initial_file)))
        }),
    )
}

enum AppMode {
    Normal,
    Selecting,
}

struct PdfSplitState {
    generation: u64,
    path: PathBuf,
    title: String,
    page_count: usize,
    current_page: usize,
    page_input: String,
    page_textures: Vec<(usize, egui::TextureHandle, RgbaImage)>,
    page_ocr_texts: HashMap<usize, String>,
    loading_image: bool,
    loading_ocr: bool,
    image_fit_width: bool,
    image_zoom: f32,
    split_ratio: f32,
    prefetched_pages: HashSet<usize>,
    pending_auto_speak_page: Option<usize>,
    pointer_down_in_text: bool,
    requested_wide_window: bool,
    region_drag_start: Option<egui::Pos2>,
    region_drag_current: Option<egui::Pos2>,
    last_selected_norm_rect: Option<egui::Rect>,
}

impl PdfSplitState {
    fn new(generation: u64, path: PathBuf, title: String, initial_page: usize) -> Self {
        Self {
            generation,
            path,
            title,
            page_count: 0,
            current_page: initial_page,
            page_input: (initial_page + 1).to_string(),
            page_textures: Vec::new(),
            page_ocr_texts: HashMap::new(),
            loading_image: true,
            loading_ocr: true,
            image_fit_width: true,
            image_zoom: 1.0,
            split_ratio: 0.48,
            prefetched_pages: HashSet::new(),
            pending_auto_speak_page: None,
            pointer_down_in_text: false,
            requested_wide_window: true,
            region_drag_start: None,
            region_drag_current: None,
            last_selected_norm_rect: None,
        }
    }

    fn insert_texture(&mut self, page_idx: usize, texture: egui::TextureHandle, rgba: RgbaImage) {
        self.page_textures.retain(|(idx, _, _)| *idx != page_idx);
        self.page_textures.push((page_idx, texture, rgba));
        while self.page_textures.len() > MAX_PDF_TEXTURE_CACHE {
            drop(self.page_textures.remove(0));
        }
    }

    fn get_texture(&self, page_idx: usize) -> Option<&egui::TextureHandle> {
        self.page_textures
            .iter()
            .find(|(idx, _, _)| *idx == page_idx)
            .map(|(_, tex, _)| tex)
    }

    fn get_rgba(&self, page_idx: usize) -> Option<&RgbaImage> {
        self.page_textures
            .iter()
            .find(|(idx, _, _)| *idx == page_idx)
            .map(|(_, _, rgba)| rgba)
    }

    fn has_texture(&self, page_idx: usize) -> bool {
        self.page_textures.iter().any(|(idx, _, _)| *idx == page_idx)
    }

    fn clear_region_selection(&mut self) {
        self.region_drag_start = None;
        self.region_drag_current = None;
        self.last_selected_norm_rect = None;
    }
}

struct ScreenTtsApp {
    mode: AppMode,
    tts_engine: Option<TtsHandle>,
    voice_names: Vec<String>,
    selected_voice_idx: usize,
    audio_output_devices: Vec<AudioOutputDevice>,
    selected_audio_output_idx: Option<usize>,
    speech_rate: i32,
    speech_volume: i32,
    recognized_text: String,
    last_spoken_text: String,
    status_msg: String,

    // 문서 / 전자책 챕터 네비게이션 상태
    book_title: Option<String>,
    loaded_file_path: Option<PathBuf>,
    loaded_file_name: Option<String>,
    loaded_encoding: Option<String>,
    title_dirty: bool,
    book_chapters: Vec<document_loader::BookChapter>,
    current_chapter_idx: usize,

    // 스캔/이미지 PDF 좌우 분할 지연 OCR 상태
    pdf_worker: Option<PdfWorker>,
    pdf_generation_counter: u64,
    pdf_split: Option<PdfSplitState>,
    pdf_auto_read_on_select: bool,
    pdf_click_read_cursor: bool,
    pdf_auto_next_page: bool,
    pdf_region_only_mode: bool,
    pdf_region_append: bool,

    // 발음 사전 & 옵션
    dict: Option<pronunciation_dict::PronunciationDict>,
    dict_path: Option<PathBuf>,
    use_dict: bool,
    auto_speak_on_load: bool,
    dark_mode: bool,
    minimize_to_tray: bool,
    auto_start: bool,
    hidden_to_tray: bool,
    restore_grace_until: Option<std::time::Instant>,
    force_exit: bool,
    tray_action: Arc<AtomicU8>,
    audio_export_rx: Option<std::sync::mpsc::Receiver<Result<tts::SaveAudioOutcome, String>>>,

    // 읽기 커서 / 하이라이트 / 스크롤
    last_tracked_char_pos: Option<usize>,
    user_cursor_char_idx: usize,
    user_selection_range: Option<(usize, usize)>,
    speak_base_char_offset: usize,
    speak_end_char_offset: Option<usize>,
    pending_scroll_to_char: Option<usize>,
    scroll_offset_y: f32,
    scroll_max_y: f32,
    scroll_viewport_h: f32,
    pending_scroll_offset_y: Option<f32>,
    release_text_focus: bool,

    // 전체 Windows 폰트 & 크기 설정
    reader_font_name: String,
    reader_font_path: Option<PathBuf>,
    reader_font_face_index: u32,
    text_font_size: f32,
    font_picker: FontPickerState,

    // 브랜드 로고 & 창 위치/크기 기억 상태
    app_logo_tex: Option<egui::TextureHandle>,
    window_pos: Option<[f32; 2]>,
    window_size: Option<[f32; 2]>,
    window_geom_dirty_since: Option<std::time::Instant>,
    has_saved_window_size: bool,

    // 화면 영역 캡처 상태 (듀얼/트리플 확장 데스크탑 전체 지원)
    captured_desktop: Option<VirtualDesktopCapture>,
    captured_tiles: Vec<(u32, u32, egui::TextureHandle)>,
    overlay_apply_frames: u8,
    pre_capture_window_pos: Option<[f32; 2]>,
    pre_capture_window_size: Option<[f32; 2]>,
    drag_start: Option<egui::Pos2>,
    drag_current: Option<egui::Pos2>,
}

impl ScreenTtsApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        start_in_tray: bool,
        initial_file: Option<PathBuf>,
    ) -> Self {
        let cfg = AppConfig::load();
        let dark_mode = cfg.dark_mode.unwrap_or(true);
        apply_modern_theme(&cc.egui_ctx, dark_mode);

        let reader_font_name = cfg
            .text_font_name
            .clone()
            .unwrap_or_else(|| "기본 글꼴 (맑은 고딕)".to_string());
        let reader_font_path = cfg
            .text_font_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        let reader_font_face_index = cfg.text_font_face_index.unwrap_or(0);
        let text_font_size = cfg
            .text_font_size
            .unwrap_or(DEFAULT_FONT_SIZE)
            .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);

        if let Err(err) = apply_reader_font(
            &cc.egui_ctx,
            reader_font_path.as_deref(),
            reader_font_face_index,
        ) {
            eprintln!("{}", err);
        }

        let font_picker = FontPickerState::new(&cc.egui_ctx);
        let (auto_dict, auto_dict_path) = Self::try_autoload_dict(cfg.last_dict_path.as_deref());

        let (tts_engine, voice_names, audio_output_devices, mut status_msg) =
            match TtsHandle::spawn(cc.egui_ctx.clone()) {
                Ok((handle, names, outputs)) => {
                    let msg = format!(
                        "시스템 음성 {}개 · 출력 장치 {}개 로드됨",
                        names.len(),
                        outputs.len()
                    );
                    (Some(handle), names, outputs, msg)
                }
                Err(e) => (None, Vec::new(), Vec::new(), e),
            };

        let tray_action = Arc::new(AtomicU8::new(TrayAction::None as u8));
        tray_and_hotkey::spawn_service(
            cc.egui_ctx.clone(),
            Arc::clone(&tray_action),
            tts_engine.clone(),
        );

        let selected_voice_idx = cfg
            .last_voice
            .as_deref()
            .and_then(|saved| voice_names.iter().position(|name| name == saved))
            .unwrap_or(0);

        let selected_audio_output_idx = cfg.audio_output_id.as_deref().and_then(|saved| {
            audio_output_devices
                .iter()
                .position(|d| d.id == saved || d.name == saved)
        });

        if let Some(ref d) = auto_dict {
            status_msg.push_str(&format!(" | 사전 '{}' ({}개) 자동 로드", d.name, d.len()));
        }

        let speech_rate = cfg.speech_rate.unwrap_or(0).clamp(-10, 10);
        let speech_volume = cfg.speech_volume.unwrap_or(100).clamp(0, 100);
        if let Some(ref engine) = tts_engine {
            engine.update_audio(selected_voice_idx, speech_rate, speech_volume);
            if selected_audio_output_idx.is_some() {
                engine.set_audio_output(selected_audio_output_idx);
            }
        }

        let mut app = Self {
            mode: AppMode::Normal,
            tts_engine,
            voice_names,
            selected_voice_idx,
            audio_output_devices,
            selected_audio_output_idx,
            speech_rate,
            speech_volume,
            recognized_text: String::new(),
            last_spoken_text: String::new(),
            status_msg,
            book_title: None,
            loaded_file_path: None,
            loaded_file_name: None,
            loaded_encoding: None,
            title_dirty: false,
            book_chapters: Vec::new(),
            current_chapter_idx: 0,
            pdf_worker: Some(PdfWorker::spawn(cc.egui_ctx.clone())),
            pdf_generation_counter: 0,
            pdf_split: None,
            pdf_auto_read_on_select: cfg.pdf_auto_read_on_select.unwrap_or(true),
            pdf_click_read_cursor: cfg.pdf_click_read_cursor.unwrap_or(true),
            pdf_auto_next_page: cfg.pdf_auto_next_page.unwrap_or(false),
            pdf_region_only_mode: cfg.pdf_region_only_mode.unwrap_or(false),
            pdf_region_append: cfg.pdf_region_append.unwrap_or(false),
            dict: auto_dict,
            dict_path: auto_dict_path,
            use_dict: cfg.use_dict.unwrap_or(true),
            auto_speak_on_load: cfg.auto_speak_on_load.unwrap_or(false),
            dark_mode,
            minimize_to_tray: cfg.minimize_to_tray.unwrap_or(true),
            auto_start: auto_start::is_enabled(),
            hidden_to_tray: start_in_tray,
            restore_grace_until: None,
            force_exit: false,
            tray_action,
            audio_export_rx: None,
            last_tracked_char_pos: None,
            user_cursor_char_idx: 0,
            user_selection_range: None,
            speak_base_char_offset: 0,
            speak_end_char_offset: None,
            pending_scroll_to_char: None,
            scroll_offset_y: 0.0,
            scroll_max_y: 0.0,
            scroll_viewport_h: 300.0,
            pending_scroll_offset_y: None,
            release_text_focus: false,
            reader_font_name,
            reader_font_path,
            reader_font_face_index,
            text_font_size,
            font_picker,
            app_logo_tex: load_app_logo_texture(&cc.egui_ctx),
            window_pos: cfg
                .window_pos_x
                .zip(cfg.window_pos_y)
                .map(|(x, y)| [x, y]),
            window_size: cfg
                .window_width
                .zip(cfg.window_height)
                .map(|(w, h)| [w, h]),
            window_geom_dirty_since: None,
            has_saved_window_size: cfg.window_width.is_some() && cfg.window_height.is_some(),
            captured_desktop: None,
            captured_tiles: Vec::new(),
            overlay_apply_frames: 0,
            pre_capture_window_pos: None,
            pre_capture_window_size: None,
            drag_start: None,
            drag_current: None,
        };

        // CLI 인자로 전달된 파일이 있으면 최우선으로 열고, 없으면 이전 세션 파일 복원
        if let Some(ref init_path) = initial_file {
            app.load_document_with_options(init_path, false, 0, 0, &cc.egui_ctx);
        } else if let Some(ref resume_path_str) = cfg.resume_file_path {
            let resume_path = PathBuf::from(resume_path_str);
            if resume_path.is_file() {
                let resume_ch = cfg.resume_chapter_idx.unwrap_or(0);
                let resume_pos = cfg.resume_char_pos.unwrap_or(0);
                let is_pdf = resume_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("pdf"))
                    .unwrap_or(false);
                app.load_document_with_options(
                    &resume_path,
                    !is_pdf,
                    resume_ch,
                    resume_pos,
                    &cc.egui_ctx,
                );
            }
        }

        app
    }

    fn current_reading_char_pos(&self) -> usize {
        let total_chars = self.recognized_text.chars().count();
        if total_chars == 0 {
            return 0;
        }
        let (speaking, paused, u16_pos, u16_len) = self
            .tts_engine
            .as_ref()
            .map(|e| {
                let (p, l) = e.reading_position();
                (e.is_speaking(), e.is_paused(), p, l)
            })
            .unwrap_or((false, false, 0, 0));

        if speaking || paused {
            let base_offset = self.speak_base_char_offset.min(total_chars);
            let end_offset = self
                .speak_end_char_offset
                .map(|e| e.min(total_chars).max(base_offset))
                .unwrap_or(total_chars);
            let base_byte = self
                .recognized_text
                .char_indices()
                .nth(base_offset)
                .map(|(b, _)| b)
                .unwrap_or(self.recognized_text.len());
            let end_byte = self
                .recognized_text
                .char_indices()
                .nth(end_offset)
                .map(|(b, _)| b)
                .unwrap_or(self.recognized_text.len());
            let active_slice = &self.recognized_text[base_byte..end_byte];
            let spoken_ref = if self.last_spoken_text.is_empty() {
                active_slice
            } else {
                self.last_spoken_text.as_str()
            };
            let (rel_start, _) =
                map_spoken_utf16_to_char_range(active_slice, spoken_ref, u16_pos, u16_len);
            (base_offset + rel_start).min(total_chars)
        } else {
            self.user_cursor_char_idx.min(total_chars)
        }
    }

    fn save_config(&self) {
        let (resume_file_path, resume_chapter_idx, resume_char_pos) =
            if let Some(ref split) = self.pdf_split {
                (
                    Some(split.path.to_string_lossy().into_owned()),
                    Some(split.current_page),
                    Some(self.current_reading_char_pos()),
                )
            } else if !self.recognized_text.trim().is_empty() {
                if let Some(ref p) = self.loaded_file_path {
                    (
                        Some(p.to_string_lossy().into_owned()),
                        Some(self.current_chapter_idx),
                        Some(self.current_reading_char_pos()),
                    )
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            };

        let cfg = AppConfig {
            last_voice: self.voice_names.get(self.selected_voice_idx).cloned(),
            audio_output_id: self
                .selected_audio_output_idx
                .and_then(|i| self.audio_output_devices.get(i))
                .map(|d| d.id.clone()),
            last_dict_path: self
                .dict_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            use_dict: Some(self.use_dict),
            auto_speak_on_load: Some(self.auto_speak_on_load),
            speech_rate: Some(self.speech_rate),
            speech_volume: Some(self.speech_volume),
            dark_mode: Some(self.dark_mode),
            minimize_to_tray: Some(self.minimize_to_tray),
            resume_file_path,
            resume_chapter_idx,
            resume_char_pos,
            text_font_name: Some(self.reader_font_name.clone()),
            text_font_path: self
                .reader_font_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            text_font_face_index: Some(self.reader_font_face_index),
            text_font_size: Some(self.text_font_size),
            pdf_auto_read_on_select: Some(self.pdf_auto_read_on_select),
            pdf_click_read_cursor: Some(self.pdf_click_read_cursor),
            pdf_auto_next_page: Some(self.pdf_auto_next_page),
            pdf_region_only_mode: Some(self.pdf_region_only_mode),
            pdf_region_append: Some(self.pdf_region_append),
            window_pos_x: self.window_pos.map(|p| p[0]),
            window_pos_y: self.window_pos.map(|p| p[1]),
            window_width: self.window_size.map(|s| s[0]),
            window_height: self.window_size.map(|s| s[1]),
        };
        cfg.save();
    }

    fn try_autoload_dict(
        saved_path: Option<&str>,
    ) -> (Option<pronunciation_dict::PronunciationDict>, Option<PathBuf>) {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(p) = saved_path {
            candidates.push(PathBuf::from(p));
        }
        if let Some(exe_dict) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("My Dictionary.xml")))
        {
            candidates.push(exe_dict);
        }
        candidates.push(PathBuf::from("My Dictionary.xml"));

        for path in candidates {
            if path.exists() {
                if let Ok(d) = pronunciation_dict::PronunciationDict::load_from_file(&path) {
                    return (Some(d), Some(path));
                }
            }
        }
        (None, None)
    }

    fn load_dict_from_path(&mut self, path: &Path) {
        match pronunciation_dict::PronunciationDict::load_from_file(path) {
            Ok(d) => {
                self.status_msg = format!("발음 사전 '{}' 로드 완료 ({}개 항목)", d.name, d.len());
                self.dict = Some(d);
                self.dict_path = Some(path.to_path_buf());
                self.use_dict = true;
                self.save_config();
            }
            Err(e) => {
                self.status_msg = e;
            }
        }
    }

    fn close_pdf_split(&mut self) {
        if self.pdf_split.take().is_some() {
            if let Some(ref worker) = self.pdf_worker {
                worker.close();
            }
        }
    }

    fn clear_all_text(&mut self) {
        self.close_pdf_split();
        if let Some(ref engine) = self.tts_engine {
            engine.stop();
            engine.set_prepared_text(String::new());
        }
        self.recognized_text.clear();
        self.last_spoken_text.clear();
        self.book_title = None;
        self.book_chapters.clear();
        self.current_chapter_idx = 0;
        self.loaded_file_path = None;
        self.loaded_file_name = None;
        self.loaded_encoding = None;
        self.title_dirty = true;
        self.user_cursor_char_idx = 0;
        self.user_selection_range = None;
        self.speak_base_char_offset = 0;
        self.speak_end_char_offset = None;
        self.last_tracked_char_pos = None;
        self.pending_scroll_to_char = None;
        self.save_config();
    }

    fn open_pdf_split_mode(&mut self, path: &Path, initial_page: usize, ctx: &egui::Context) {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(err) => {
                self.status_msg = format!("PDF 파일 읽기 실패: {}", err);
                return;
            }
        };

        if let Some(ref engine) = self.tts_engine {
            engine.stop();
            engine.set_prepared_text(String::new());
        }

        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("PDF 문서")
            .to_string();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| title.clone());

        self.pdf_generation_counter = self.pdf_generation_counter.wrapping_add(1);
        let gen = self.pdf_generation_counter;

        let mut split = PdfSplitState::new(gen, path.to_path_buf(), title.clone(), initial_page);
        let run_initial_ocr = !self.pdf_region_only_mode;
        split.loading_ocr = run_initial_ocr;
        self.pdf_split = Some(split);

        self.book_title = Some(title.clone());
        self.loaded_file_path = Some(path.to_path_buf());
        self.loaded_file_name = Some(file_name);
        self.loaded_encoding = Some("PDF 분할 OCR".to_string());
        self.title_dirty = true;
        self.book_chapters.clear();
        self.current_chapter_idx = 0;
        self.recognized_text.clear();
        self.last_spoken_text.clear();
        self.user_cursor_char_idx = 0;
        self.user_selection_range = None;
        self.speak_base_char_offset = 0;
        self.speak_end_char_offset = None;
        self.last_tracked_char_pos = None;
        self.pending_scroll_offset_y = Some(0.0);
        self.release_text_focus = true;

        if self.pdf_worker.is_none() {
            self.pdf_worker = Some(PdfWorker::spawn(ctx.clone()));
        }
        if let Some(ref worker) = self.pdf_worker {
            worker.open(bytes, title.clone(), gen, initial_page, run_initial_ocr);
        }

        self.status_msg = if self.pdf_region_only_mode {
            format!(
                "'{}' PDF 열기 중... (좌측 이미지에서 원하는 영역을 드래그해 선택하세요)",
                title
            )
        } else {
            format!(
                "'{}' PDF 열기 중... (현재 페이지만 이미지+OCR 표시)",
                title
            )
        };
    }

    fn goto_pdf_page(&mut self, target_page: usize, force_re_ocr: bool, auto_speak_when_ready: bool) {
        let Some(ref mut split) = self.pdf_split else {
            return;
        };
        if split.page_count == 0 {
            return;
        }
        let target = target_page.min(split.page_count - 1);

        // 현재 페이지 텍스트(사용자 편집 포함) 저장
        if !split.loading_ocr && !self.pdf_region_only_mode {
            split
                .page_ocr_texts
                .insert(split.current_page, self.recognized_text.clone());
        }

        let page_changed = target != split.current_page;
        if page_changed {
            if let Some(ref engine) = self.tts_engine {
                engine.stop();
            }
            split.current_page = target;
            split.page_input = (target + 1).to_string();
            split.clear_region_selection();
            self.user_cursor_char_idx = 0;
            self.user_selection_range = None;
            self.speak_base_char_offset = 0;
            self.speak_end_char_offset = None;
            self.last_tracked_char_pos = None;
            self.pending_scroll_offset_y = Some(0.0);
            self.release_text_focus = true;
        }

        let need_image = !split.has_texture(target);
        if self.pdf_region_only_mode && !force_re_ocr {
            split.loading_image = need_image;
            split.loading_ocr = false;
            split.pending_auto_speak_page = None;
            let gen = split.generation;
            let page_count = split.page_count;
            if page_changed {
                self.recognized_text.clear();
                self.last_spoken_text.clear();
                if let Some(ref engine) = self.tts_engine {
                    engine.set_prepared_text(String::new());
                }
            }
            self.status_msg = format!(
                "{} / {} 페이지: 좌측 이미지에서 원하는 영역을 마우스로 드래그해 선택하세요.",
                target + 1,
                page_count
            );
            if need_image {
                if let Some(ref worker) = self.pdf_worker {
                    worker.request_page(gen, target, true, false, false);
                }
            }
            self.save_config();
            return;
        }

        let cached_text = if force_re_ocr {
            split.page_ocr_texts.remove(&target);
            None
        } else {
            split.page_ocr_texts.get(&target).cloned()
        };
        let need_ocr = cached_text.is_none();

        split.loading_image = need_image;
        split.loading_ocr = need_ocr;
        split.pending_auto_speak_page = if auto_speak_when_ready {
            Some(target)
        } else {
            None
        };

        let gen = split.generation;
        if let Some(text) = cached_text {
            self.recognized_text = text.clone();
            if auto_speak_when_ready && !text.trim().is_empty() {
                self.pdf_split.as_mut().unwrap().pending_auto_speak_page = None;
                self.speak(&text);
            } else {
                self.sync_prepared_text_to_tts(&text);
                self.status_msg = format!(
                    "{} / {} 페이지 표시 - 텍스트를 마우스로 선택하면 읽기를 시작합니다.",
                    target + 1,
                    self.pdf_split.as_ref().unwrap().page_count
                );
            }
            // 캐시된 페이지로 이동한 경우 다음 페이지 프리페치 확인
            self.maybe_prefetch_next_pdf_page();
        } else {
            self.recognized_text.clear();
            self.last_spoken_text.clear();
            self.status_msg = format!("{}페이지 이미지 및 OCR 인식 중...", target + 1);
        }

        if need_image || need_ocr {
            if let Some(ref worker) = self.pdf_worker {
                worker.request_page(gen, target, need_image, need_ocr, false);
            }
        }
        self.save_config();
    }

    fn maybe_prefetch_next_pdf_page(&mut self) {
        let Some(ref mut split) = self.pdf_split else {
            return;
        };
        let next = split.current_page + 1;
        if next >= split.page_count {
            return;
        }
        let need_ocr = !self.pdf_region_only_mode && !split.page_ocr_texts.contains_key(&next);
        let need_img = !split.has_texture(next);
        if (need_ocr || need_img) && split.prefetched_pages.insert(next) {
            if let Some(ref worker) = self.pdf_worker {
                worker.request_page(split.generation, next, need_img, need_ocr, true);
            }
        }
    }

    fn poll_pdf_worker(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(ref worker) = self.pdf_worker {
            while let Some(ev) = worker.try_recv() {
                events.push(ev);
            }
        }

        for ev in events {
            match ev {
                PdfWorkerEvent::Opened {
                    generation,
                    title,
                    page_count,
                } => {
                    if let Some(ref mut split) = self.pdf_split {
                        if split.generation != generation {
                            continue;
                        }
                        split.page_count = page_count;
                        if split.current_page >= page_count {
                            split.current_page = page_count.saturating_sub(1);
                        }
                        split.page_input = (split.current_page + 1).to_string();
                        self.status_msg = if self.pdf_region_only_mode {
                            format!(
                                "'{}' ({}페이지) 열림 - 좌측 {}페이지 이미지 렌더링 중...",
                                title,
                                page_count,
                                split.current_page + 1
                            )
                        } else {
                            format!(
                                "'{}' ({}페이지) 열림 - {}페이지 렌더링/OCR 중...",
                                title,
                                page_count,
                                split.current_page + 1
                            )
                        };
                    }
                }
                PdfWorkerEvent::PageImage {
                    generation,
                    page_idx,
                    rgba,
                } => {
                    let mut should_prefetch = false;
                    if let Some(ref mut split) = self.pdf_split {
                        if split.generation != generation {
                            continue;
                        }
                        let dims = [rgba.width() as usize, rgba.height() as usize];
                        let color_img =
                            egui::ColorImage::from_rgba_unmultiplied(dims, rgba.as_raw());
                        let tex = ctx.load_texture(
                            format!("pdf_page_{}_{}", generation, page_idx),
                            color_img,
                            egui::TextureOptions::LINEAR,
                        );
                        split.insert_texture(page_idx, tex, rgba);
                        if page_idx == split.current_page {
                            split.loading_image = false;
                            if self.pdf_region_only_mode {
                                should_prefetch = true;
                                self.status_msg = format!(
                                    "{} / {} 페이지: 좌측 이미지에서 원하는 영역을 마우스로 드래그해 선택하세요.",
                                    page_idx + 1,
                                    split.page_count
                                );
                            }
                        }
                    }
                    if should_prefetch {
                        self.maybe_prefetch_next_pdf_page();
                    }
                }
                PdfWorkerEvent::RegionOcr {
                    generation,
                    page_idx,
                    result,
                } => {
                    let mut synced_text: Option<String> = None;
                    if let Some(ref mut split) = self.pdf_split {
                        if split.generation != generation || split.current_page != page_idx {
                            continue;
                        }
                        split.loading_ocr = false;
                        match result {
                            Ok(text) => {
                                let trimmed = text.trim().to_string();
                                if trimmed.is_empty() {
                                    self.status_msg =
                                        "선택한 영역에서 텍스트를 인식하지 못했습니다.".to_string();
                                } else {
                                    if self.pdf_region_append
                                        && !self.recognized_text.trim().is_empty()
                                    {
                                        self.recognized_text.push_str("\n\n");
                                        self.recognized_text.push_str(&trimmed);
                                    } else {
                                        self.recognized_text = trimmed;
                                    }
                                    self.user_cursor_char_idx = 0;
                                    self.user_selection_range = None;
                                    self.speak_base_char_offset = 0;
                                    self.speak_end_char_offset = None;
                                    self.last_tracked_char_pos = None;
                                    self.pending_scroll_offset_y = Some(0.0);
                                    let count = self.recognized_text.chars().count();
                                    self.status_msg = format!(
                                        "선택 영역 OCR 완료 ({}자) - ▶ 읽기 버튼을 누르면 읽어줍니다.",
                                        count
                                    );
                                    synced_text = Some(self.recognized_text.clone());
                                }
                            }
                            Err(err) => {
                                self.status_msg = err;
                            }
                        }
                    }
                    if let Some(text) = synced_text {
                        self.sync_prepared_text_to_tts(&text);
                    }
                }
                PdfWorkerEvent::PageOcr {
                    generation,
                    page_idx,
                    result,
                } => {
                    let mut auto_speak_text: Option<String> = None;
                    let mut is_current_done = false;

                    if let Some(ref mut split) = self.pdf_split {
                        if split.generation != generation {
                            continue;
                        }
                        match result {
                            Ok(text) => {
                                split.page_ocr_texts.insert(page_idx, text.clone());
                                if page_idx == split.current_page
                                    && (!self.pdf_region_only_mode || split.loading_ocr)
                                {
                                    split.loading_ocr = false;
                                    self.recognized_text = text.clone();
                                    is_current_done = true;
                                    if split.pending_auto_speak_page == Some(page_idx) {
                                        split.pending_auto_speak_page = None;
                                        if !text.trim().is_empty() {
                                            auto_speak_text = Some(text);
                                        }
                                    } else if text.trim().is_empty() {
                                        self.status_msg = format!(
                                            "{} / {} 페이지: 인식된 텍스트가 없습니다.",
                                            page_idx + 1,
                                            split.page_count
                                        );
                                    } else {
                                        self.status_msg = format!(
                                            "{} / {} 페이지 OCR 완료 ({}자) - 텍스트를 마우스로 선택하면 읽습니다.",
                                            page_idx + 1,
                                            split.page_count,
                                            text.chars().count()
                                        );
                                    }
                                }
                            }
                            Err(err) => {
                                if page_idx == split.current_page {
                                    split.loading_ocr = false;
                                    split.pending_auto_speak_page = None;
                                    self.status_msg = err;
                                }
                            }
                        }
                    }

                    if let Some(text) = auto_speak_text {
                        self.speak(&text);
                    } else if is_current_done {
                        let text = self.recognized_text.clone();
                        self.sync_prepared_text_to_tts(&text);
                        self.maybe_prefetch_next_pdf_page();
                    }
                }
                PdfWorkerEvent::Error { generation, message } => {
                    if let Some(ref mut split) = self.pdf_split {
                        if split.generation != generation {
                            continue;
                        }
                        split.loading_image = false;
                        split.loading_ocr = false;
                        self.status_msg = message;
                    }
                }
            }
        }
    }

    fn load_document_from_path(&mut self, path: &Path, ctx: &egui::Context) {
        self.load_document_with_options(path, false, 0, 0, ctx);
    }

    fn open_adjacent_file(&mut self, step: isize, ctx: &egui::Context) {
        let Some(ref cur_path) = self.loaded_file_path else {
            self.status_msg = "먼저 파일을 불러와 주세요.".to_string();
            return;
        };
        let target = if step < 0 {
            document_loader::find_prev_sequential_file(cur_path)
        } else {
            document_loader::find_next_sequential_file(cur_path)
        };
        if let Some(next_path) = target {
            self.load_document_with_options(&next_path, false, 0, 0, ctx);
        } else {
            self.status_msg = if step < 0 {
                "이전 연속 파일이 없습니다.".to_string()
            } else {
                "다음 연속 파일이 없습니다.".to_string()
            };
        }
    }

    fn load_document_with_options(
        &mut self,
        path: &Path,
        force_play: bool,
        chapter_idx: usize,
        resume_char: usize,
        ctx: &egui::Context,
    ) {
        match document_loader::load_file(path) {
            Ok(doc) => {
                self.close_pdf_split();
                let total_chapters = doc.chapters.len();
                let title = doc.title;
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| title.clone());
                self.book_title = Some(title.clone());
                self.loaded_file_path = Some(path.to_path_buf());
                self.loaded_file_name = Some(file_name);
                self.loaded_encoding = Some(doc.encoding_name);
                self.title_dirty = true;
                self.book_chapters = doc.chapters;
                self.current_chapter_idx = chapter_idx.min(total_chapters.saturating_sub(1));

                if let Some(ch) = self.book_chapters.get(self.current_chapter_idx) {
                    let content = ch.content.clone();
                    let ch_title = ch.title.clone();
                    let total_chars = content.chars().count();
                    let start_char = resume_char.min(total_chars);
                    self.recognized_text = content.clone();
                    self.user_cursor_char_idx = start_char;
                    self.user_selection_range = None;
                    self.pending_scroll_to_char = Some(start_char);
                    if start_char == 0 {
                        self.pending_scroll_offset_y = Some(0.0);
                    }
                    self.release_text_focus = true;

                    if force_play && !content.is_empty() {
                        let byte_idx = content
                            .char_indices()
                            .nth(start_char)
                            .map(|(b, _)| b)
                            .unwrap_or(0);
                        let slice = content[byte_idx..].to_string();
                        if !slice.trim().is_empty() {
                            self.speak_with_offset(&slice, start_char, None);
                        } else {
                            self.speak(&content);
                        }
                        if total_chapters > 1 {
                            self.status_msg = format!(
                                "'{}' [{}/{}] {} 이어서 읽기 시작",
                                title,
                                self.current_chapter_idx + 1,
                                total_chapters,
                                ch_title
                            );
                        } else {
                            self.status_msg = format!("'{}' 읽기 시작 ({}자)", title, total_chars);
                        }
                    } else {
                        if let Some(ref engine) = self.tts_engine {
                            engine.stop();
                        }
                        self.sync_prepared_text_to_tts(&content);
                        if total_chapters > 1 {
                            self.status_msg = format!(
                                "'{}' 로드 완료 (총 {}개 챕터) - 음성을 확인 후 ▶ 읽기를 눌러주세요.",
                                title, total_chapters
                            );
                        } else {
                            self.status_msg = format!(
                                "'{}' 로드 완료 ({}자) - 음성을 확인 후 ▶ 읽기를 눌러주세요.",
                                title, total_chars
                            );
                        }
                    }
                    self.save_config();
                }
            }
            Err(e) if e == "PDF_NEEDS_OCR" => {
                // 전체 OCR 대신 좌우 분할 지연(1페이지씩) OCR 모드로 즉시 오픈
                self.open_pdf_split_mode(path, chapter_idx, ctx);
            }
            Err(e) => {
                self.status_msg = e;
            }
        }
    }

    fn select_chapter(&mut self, idx: usize, speak_now: bool) {
        if let Some(ch) = self.book_chapters.get(idx) {
            self.current_chapter_idx = idx;
            let content = ch.content.clone();
            let ch_title = ch.title.clone();
            let total = self.book_chapters.len();
            self.recognized_text = content.clone();

            if speak_now && !content.is_empty() {
                self.speak(&content);
                self.status_msg = format!(
                    "[{}/{}] {} 재생 중 ({}자)",
                    idx + 1,
                    total,
                    ch_title,
                    content.chars().count()
                );
            } else {
                self.sync_prepared_text_to_tts(&content);
                self.status_msg = format!(
                    "[{}/{}] {} ({}자)",
                    idx + 1,
                    total,
                    ch_title,
                    content.chars().count()
                );
            }
        }
    }

    fn start_selection(&mut self, ctx: &egui::Context) {
        // 캡처 시 메인 창이 화면을 가리지 않도록 잠시 숨긴 뒤 전체 가상 데스크탑을 캡처
        let was_visible = !self.hidden_to_tray;
        if was_visible {
            tray_and_hotkey::hide_main_window_temporarily();
            std::thread::sleep(std::time::Duration::from_millis(120));
        }

        match capture_virtual_desktop() {
            Ok(cap) => self.start_selection_with_capture(ctx, cap),
            Err(e) => {
                if was_visible {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                self.status_msg = format!("화면 캡처 실패: {}", e);
            }
        }
    }

    fn start_selection_with_capture(&mut self, ctx: &egui::Context, cap: VirtualDesktopCapture) {
        self.pre_capture_window_pos = self.window_pos;
        self.pre_capture_window_size = self.window_size;

        let raw_tiles = split_image_into_tiles(&cap.image, 4096);
        let mut tex_tiles = Vec::with_capacity(raw_tiles.len());
        for (i, (tx, ty, color_img)) in raw_tiles.into_iter().enumerate() {
            let tex = ctx.load_texture(
                format!("screen_capture_tile_{}", i),
                color_img,
                egui::TextureOptions::LINEAR,
            );
            tex_tiles.push((tx, ty, tex));
        }

        let ox = cap.origin_x;
        let oy = cap.origin_y;
        let ow = cap.width as i32;
        let oh = cap.height as i32;

        self.captured_desktop = Some(cap);
        self.captured_tiles = tex_tiles;
        self.drag_start = None;
        self.drag_current = None;
        self.mode = AppMode::Selecting;
        self.hidden_to_tray = false;
        self.overlay_apply_frames = 3;
        self.restore_grace_until =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(700));

        // 단일 모니터 Fullscreen(true) 대신 보더리스 최상위 오버레이 창으로
        // 듀얼·트리플 확장 데스크탑 전체 영역을 덮습니다.
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        tray_and_hotkey::position_overlay_over_virtual_desktop(ox, oy, ow, oh);
        ctx.request_repaint();
    }

    fn exit_selection_overlay(&mut self, ctx: &egui::Context) {
        self.mode = AppMode::Normal;
        self.captured_desktop = None;
        self.captured_tiles.clear();
        self.overlay_apply_frames = 0;
        self.drag_start = None;
        self.drag_current = None;

        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));

        let px = self
            .pre_capture_window_pos
            .take()
            .or(self.window_pos)
            .unwrap_or([120.0, 100.0]);
        let sz = self
            .pre_capture_window_size
            .take()
            .or(self.window_size)
            .unwrap_or([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT]);
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(px[0], px[1])));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(sz[0], sz[1])));
        tray_and_hotkey::restore_normal_window_pos(
            px[0].round() as i32,
            px[1].round() as i32,
            (sz[0] + 16.0).round() as i32,
            (sz[1] + 39.0).round() as i32,
        );
    }

    fn finish_selection(&mut self, ctx: &egui::Context, rect: egui::Rect, screen_rect: egui::Rect) {
        let Some(cap) = self.captured_desktop.take() else {
            self.exit_selection_overlay(ctx);
            return;
        };
        let img = cap.image;
        self.exit_selection_overlay(ctx);

        let scale_x = img.width() as f32 / screen_rect.width().max(1.0);
        let scale_y = img.height() as f32 / screen_rect.height().max(1.0);

        let x = ((rect.min.x - screen_rect.min.x) * scale_x)
            .floor()
            .clamp(0.0, img.width() as f32) as u32;
        let y = ((rect.min.y - screen_rect.min.y) * scale_y)
            .floor()
            .clamp(0.0, img.height() as f32) as u32;
        let x2 = ((rect.max.x - screen_rect.min.x) * scale_x)
            .ceil()
            .clamp(0.0, img.width() as f32) as u32;
        let y2 = ((rect.max.y - screen_rect.min.y) * scale_y)
            .ceil()
            .clamp(0.0, img.height() as f32) as u32;
        let w = x2.saturating_sub(x);
        let h = y2.saturating_sub(y);

        if w < 10 || h < 10 {
            self.status_msg = "선택 영역이 너무 작거나 잘못되었습니다.".to_string();
            return;
        }

        let cropped = image::imageops::crop_imm(&img, x, y, w, h).to_image();

        match ocr::recognize(&cropped) {
            Ok(text) => {
                let text = text.trim().to_string();
                if self.pdf_split.is_some() {
                    // PDF 좌우 분할 모드에서는 분할 화면을 유지하고 우측 텍스트 영역에 반영
                    if text.is_empty() {
                        self.status_msg =
                            "선택한 영역에서 텍스트를 찾지 못했습니다.".to_string();
                    } else {
                        if self.pdf_region_append && !self.recognized_text.trim().is_empty() {
                            self.recognized_text.push_str("\n\n");
                            self.recognized_text.push_str(&text);
                        } else {
                            self.recognized_text = text;
                        }
                        self.user_cursor_char_idx = 0;
                        self.user_selection_range = None;
                        self.speak_base_char_offset = 0;
                        self.speak_end_char_offset = None;
                        self.last_tracked_char_pos = None;
                        let full = self.recognized_text.clone();
                        self.sync_prepared_text_to_tts(&full);
                        self.status_msg = format!(
                            "선택 영역 OCR 완료 ({}자) - ▶ 읽기 버튼을 누르면 읽어줍니다.",
                            full.chars().count()
                        );
                    }
                } else {
                    self.book_title = None;
                    self.loaded_file_path = None;
                    self.loaded_file_name = None;
                    self.loaded_encoding = None;
                    self.title_dirty = true;
                    self.book_chapters.clear();
                    self.current_chapter_idx = 0;

                    if text.is_empty() {
                        self.recognized_text = "(인식된 텍스트가 없습니다.)".to_string();
                        self.status_msg = "텍스트를 찾지 못했습니다.".to_string();
                    } else {
                        self.recognized_text = text.clone();
                        self.speak(&text);
                    }
                }
            }
            Err(e) => {
                self.status_msg = e;
            }
        }
    }

    fn sync_prepared_text_to_tts(&mut self, text: &str) {
        let prepared = if self.use_dict {
            if let Some(ref d) = self.dict {
                d.apply(text)
            } else {
                text.to_string()
            }
        } else {
            text.to_string()
        };
        self.last_spoken_text = prepared.clone();
        self.speak_base_char_offset = 0;
        self.speak_end_char_offset = None;
        if let Some(ref engine) = self.tts_engine {
            engine.set_prepared_text(prepared);
        }
    }

    fn speak(&mut self, text: &str) {
        self.speak_with_offset(text, 0, None);
    }

    fn speak_from_cursor(&mut self) {
        let total_chars = self.recognized_text.chars().count();
        if total_chars == 0 {
            self.status_msg = "읽을 텍스트가 없습니다.".to_string();
            return;
        }
        let start_char = if self.user_cursor_char_idx >= total_chars {
            0
        } else {
            self.user_cursor_char_idx
        };
        let byte_idx = self
            .recognized_text
            .char_indices()
            .nth(start_char)
            .map(|(b, _)| b)
            .unwrap_or(0);
        let slice = self.recognized_text[byte_idx..].to_string();
        if slice.trim().is_empty() {
            self.status_msg = "커서 이후에 읽을 텍스트가 없습니다.".to_string();
            return;
        }
        self.speak_with_offset(&slice, start_char, None);
    }

    fn speak_selection(&mut self) {
        let Some((sel_start, sel_end)) = self.user_selection_range else {
            self.status_msg =
                "먼저 텍스트 창에서 읽을 부분을 마우스로 드래그해 선택해 주세요.".to_string();
            return;
        };
        let total_chars = self.recognized_text.chars().count();
        let start_char = sel_start.min(total_chars);
        let end_char = sel_end.min(total_chars);
        if start_char >= end_char {
            self.status_msg = "선택된 텍스트가 없습니다.".to_string();
            return;
        }
        let start_byte = self
            .recognized_text
            .char_indices()
            .nth(start_char)
            .map(|(b, _)| b)
            .unwrap_or(self.recognized_text.len());
        let end_byte = self
            .recognized_text
            .char_indices()
            .nth(end_char)
            .map(|(b, _)| b)
            .unwrap_or(self.recognized_text.len());
        let slice = self.recognized_text[start_byte..end_byte].to_string();
        if slice.trim().is_empty() {
            self.status_msg = "선택된 영역에 읽을 텍스트가 없습니다.".to_string();
            return;
        }
        self.speak_with_offset(&slice, start_char, Some(end_char));
    }

    fn speak_with_offset(
        &mut self,
        text: &str,
        base_char_offset: usize,
        end_char_offset: Option<usize>,
    ) {
        self.speak_base_char_offset = base_char_offset;
        self.speak_end_char_offset = end_char_offset;
        self.last_tracked_char_pos = None;
        let text_to_speak = if self.use_dict {
            if let Some(ref d) = self.dict {
                d.apply(text)
            } else {
                text.to_string()
            }
        } else {
            text.to_string()
        };

        self.last_spoken_text = text_to_speak.clone();

        if let Some(engine) = &self.tts_engine {
            engine.speak(
                self.selected_voice_idx,
                self.speech_rate,
                self.speech_volume,
                text_to_speak.clone(),
            );
            let voice_name = self
                .voice_names
                .get(self.selected_voice_idx)
                .map(|s| s.as_str())
                .unwrap_or("기본 음성");
            self.status_msg = format!(
                "재생 중: {} ({}자)",
                voice_name,
                text_to_speak.chars().count()
            );
        } else {
            self.status_msg = "TTS 엔진이 초기화되지 않았습니다.".to_string();
        }
    }

    fn seek_to_ratio(&mut self, ratio: f32, was_speaking: bool) {
        let ratio = ratio.clamp(0.0, 1.0);

        let (target_chapter_idx, target_char_idx) = if self.book_chapters.len() > 1 {
            let book_total: usize = self
                .book_chapters
                .iter()
                .map(|c| c.content.chars().count())
                .sum();
            if book_total == 0 {
                return;
            }
            let target_overall = ((ratio as f64) * (book_total as f64)).round() as usize;
            let mut acc = 0usize;
            let mut found_ch = self.book_chapters.len() - 1;
            let mut found_local = 0usize;
            for (i, ch) in self.book_chapters.iter().enumerate() {
                let len = ch.content.chars().count();
                if target_overall < acc + len || i + 1 == self.book_chapters.len() {
                    found_ch = i;
                    found_local = target_overall.saturating_sub(acc).min(len);
                    break;
                }
                acc += len;
            }
            (Some(found_ch), found_local)
        } else {
            let total_chars = self.recognized_text.chars().count();
            if total_chars == 0 {
                return;
            }
            let target = ((ratio as f64) * (total_chars as f64)).round() as usize;
            (None, target.min(total_chars))
        };

        if let Some(ch_idx) = target_chapter_idx {
            if ch_idx != self.current_chapter_idx {
                if let Some(ch) = self.book_chapters.get(ch_idx) {
                    self.current_chapter_idx = ch_idx;
                    self.recognized_text = ch.content.clone();
                }
            }
        }

        let total_chars = self.recognized_text.chars().count();
        let start_char = target_char_idx.min(total_chars);

        self.user_cursor_char_idx = start_char;
        self.user_selection_range = None;
        self.pending_scroll_to_char = Some(start_char);

        if was_speaking {
            let byte_idx = self
                .recognized_text
                .char_indices()
                .nth(start_char)
                .map(|(b, _)| b)
                .unwrap_or(self.recognized_text.len());
            let slice = self.recognized_text[byte_idx..].to_string();
            if !slice.trim().is_empty() {
                self.speak_with_offset(&slice, start_char, None);
            }
        } else {
            if let Some(ref engine) = self.tts_engine {
                if engine.is_paused() {
                    engine.stop();
                }
            }
            self.speak_base_char_offset = start_char;
            self.speak_end_char_offset = None;
            self.status_msg = format!(
                "{:.1}% 위치로 이동했습니다. ('커서 위치부터 읽기'로 바로 재생 가능)",
                ratio * 100.0
            );
        }
    }

    fn export_audio(&mut self, ctx: &egui::Context) {
        let raw_text = self.recognized_text.trim().to_string();
        if raw_text.is_empty() {
            self.status_msg = "저장할 텍스트가 없습니다.".to_string();
            return;
        }

        let default_stem = self.book_title.as_deref();
        let Some(path) = doc_loader::pick_save_audio_file(default_stem) else {
            return;
        };
        let format = AudioFormat::from_path(&path);

        let text_to_save = if self.use_dict {
            if let Some(ref d) = self.dict {
                d.apply(&raw_text)
            } else {
                raw_text
            }
        } else {
            raw_text
        };

        if let Some(ref engine) = self.tts_engine {
            let (tx, rx) = std::sync::mpsc::channel();
            self.audio_export_rx = Some(rx);
            self.status_msg = format!("{} 파일 생성 중... ({})", format.label(), path.display());
            engine.save_audio(
                self.selected_voice_idx,
                self.speech_rate,
                self.speech_volume,
                text_to_save,
                path,
                format,
                tx,
                ctx.clone(),
            );
        } else {
            self.status_msg = "TTS 엔진이 초기화되지 않았습니다.".to_string();
        }
    }

    fn open_font_picker_modal(&mut self, ctx: &egui::Context) {
        let backup = FontSelection {
            display_name: self.reader_font_name.clone(),
            path: self.reader_font_path.clone(),
            face_index: self.reader_font_face_index,
            size: self.text_font_size,
        };
        self.font_picker.open_modal(backup, ctx);
    }

    fn render_font_controls(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let prev_interact_y = ui.spacing().interact_size.y;
        let prev_btn_pad = ui.spacing().button_padding;
        ui.spacing_mut().interact_size.y = 22.0;
        ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);

        // 글꼴 크기: 숫자 직접 입력(DragValue) + A- / A+ (동일 수직 중앙 정렬)
        if ui
            .add(egui::Button::new("A+").min_size(egui::vec2(28.0, 22.0)))
            .on_hover_text("글꼴 크기 확대")
            .clicked()
        {
            self.text_font_size = (self.text_font_size + 2.0).min(MAX_FONT_SIZE);
            self.save_config();
        }
        let dv = ui
            .add_sized(
                egui::vec2(64.0, 22.0),
                egui::DragValue::new(&mut self.text_font_size)
                    .range(MIN_FONT_SIZE..=MAX_FONT_SIZE)
                    .speed(0.5)
                    .suffix(" pt"),
            )
            .on_hover_text("클릭해 원하는 숫자를 직접 입력하거나 드래그하세요 (8~120pt)");
        if dv.changed() {
            self.text_font_size = self.text_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
            self.save_config();
        }
        if ui
            .add(egui::Button::new("A-").min_size(egui::vec2(28.0, 22.0)))
            .on_hover_text("글꼴 크기 축소")
            .clicked()
        {
            self.text_font_size = (self.text_font_size - 2.0).max(MIN_FONT_SIZE);
            self.save_config();
        }

        // Windows 전체 글꼴 선택 모달 열기 버튼 (컬러 스타일 적용)
        let palette = ThemePalette::for_mode(self.dark_mode);
        let short_name = if self.reader_font_name.chars().count() > 16 {
            let prefix: String = self.reader_font_name.chars().take(15).collect();
            format!("Aa  {}…  ▼", prefix)
        } else {
            format!("Aa  {}  ▼", self.reader_font_name)
        };
        let font_btn = egui::Button::new(
            egui::RichText::new(short_name)
                .color(palette.font_btn_fg)
                .strong(),
        )
        .fill(palette.font_btn_bg)
        .stroke(egui::Stroke::new(1.0_f32, palette.font_btn_border))
        .rounding(egui::Rounding::same(7.0_f32))
        .min_size(egui::vec2(0.0, 22.0));
        if ui
            .add(font_btn)
            .on_hover_text("Windows에 설치된 전체 글꼴 및 예시 미리보기 열기")
            .clicked()
        {
            self.open_font_picker_modal(ctx);
        }

        ui.spacing_mut().interact_size.y = prev_interact_y;
        ui.spacing_mut().button_padding = prev_btn_pad;
    }

    fn render_reader_text_editor(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        is_pdf_split_mode: bool,
    ) {
        let (is_speaking, is_paused, u16_pos, u16_len) = self
            .tts_engine
            .as_ref()
            .map(|e| {
                let (p, l) = e.reading_position();
                (e.is_speaking(), e.is_paused(), p, l)
            })
            .unwrap_or((false, false, 0, 0));

        let active_range = if (is_speaking || is_paused) && !self.recognized_text.is_empty() {
            let total_chars = self.recognized_text.chars().count();
            let base_offset = self.speak_base_char_offset.min(total_chars);
            let end_offset = self
                .speak_end_char_offset
                .map(|e| e.min(total_chars).max(base_offset))
                .unwrap_or(total_chars);
            let base_byte = self
                .recognized_text
                .char_indices()
                .nth(base_offset)
                .map(|(b, _)| b)
                .unwrap_or(self.recognized_text.len());
            let end_byte = self
                .recognized_text
                .char_indices()
                .nth(end_offset)
                .map(|(b, _)| b)
                .unwrap_or(self.recognized_text.len());
            let active_slice = &self.recognized_text[base_byte..end_byte];
            let spoken_ref = if self.last_spoken_text.is_empty() {
                active_slice
            } else {
                self.last_spoken_text.as_str()
            };
            let (rel_start, rel_end) =
                map_spoken_utf16_to_char_range(active_slice, spoken_ref, u16_pos, u16_len);
            Some((base_offset + rel_start, base_offset + rel_end))
        } else {
            self.last_tracked_char_pos = None;
            None
        };

        let available = ui.available_size();
        let text_edit_id = ui.make_persistent_id("recognized_text_edit");

        if self.release_text_focus {
            self.release_text_focus = false;
            ctx.memory_mut(|m| m.surrender_focus(text_edit_id));
        }

        let text_edit_focused = ctx.memory(|m| m.has_focus(text_edit_id));

        if text_edit_focused && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.memory_mut(|m| m.surrender_focus(text_edit_id));
        }

        // Ctrl + 마우스 휠로 글꼴 크기 조절
        let (ctrl_held, wheel_y) = ctx.input(|i| (i.modifiers.ctrl, i.raw_scroll_delta.y));
        if ctrl_held && wheel_y.abs() > 0.1 && ui.rect_contains_pointer(ui.max_rect()) {
            let delta = if wheel_y > 0.0 { 1.0 } else { -1.0 };
            self.text_font_size = (self.text_font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
            self.save_config();
        }

        if !text_edit_focused && self.loaded_file_path.is_some() && !is_pdf_split_mode {
            let prev_pressed = ctx.input(|i| i.key_pressed(egui::Key::OpenBracket));
            let next_pressed = ctx.input(|i| i.key_pressed(egui::Key::CloseBracket));
            if prev_pressed {
                self.open_adjacent_file(-1, ctx);
            } else if next_pressed {
                self.open_adjacent_file(1, ctx);
            }
        }

        let line_step = (self.text_font_size * 3.0).max(48.0);
        let page_step = (self.scroll_viewport_h * 0.85).max(120.0);
        let (up_k, down_k, pgup_k, pgdn_k, home_k, end_k) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
            )
        });

        if pgup_k {
            self.pending_scroll_offset_y = Some((self.scroll_offset_y - page_step).max(0.0));
        } else if pgdn_k {
            self.pending_scroll_offset_y =
                Some((self.scroll_offset_y + page_step).min(self.scroll_max_y));
        } else if (!text_edit_focused && home_k) || (text_edit_focused && ctrl_held && home_k) {
            self.pending_scroll_offset_y = Some(0.0);
            self.user_cursor_char_idx = 0;
        } else if (!text_edit_focused && end_k) || (text_edit_focused && ctrl_held && end_k) {
            self.pending_scroll_offset_y = Some(self.scroll_max_y);
            self.user_cursor_char_idx = self.recognized_text.chars().count();
        } else if !text_edit_focused && up_k {
            self.pending_scroll_offset_y = Some((self.scroll_offset_y - line_step).max(0.0));
        } else if !text_edit_focused && down_k {
            self.pending_scroll_offset_y =
                Some((self.scroll_offset_y + line_step).min(self.scroll_max_y));
        }

        let mut scroll_area = egui::ScrollArea::vertical()
            .id_salt("recognized_scroll")
            .auto_shrink([false, false]);
        if let Some(target_y) = self.pending_scroll_offset_y.take() {
            scroll_area = scroll_area.vertical_scroll_offset(target_y);
        }

        let reader_font_id = egui::FontId::new(
            self.text_font_size,
            egui::FontFamily::Name("reader_font".into()),
        );

        let mut trigger_speak_selection = false;
        let mut trigger_speak_cursor = false;

        let scroll_out = scroll_area.show(ui, |ui| {
            let output = egui::TextEdit::multiline(&mut self.recognized_text)
                .id(text_edit_id)
                .font(reader_font_id)
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(
                    (available.x - 16.0).max(80.0),
                    (available.y - 8.0).max(80.0),
                ))
                .show(ui);

            let pointer_pressed_in = ctx.input(|i| i.pointer.primary_pressed())
                && output
                    .response
                    .interact_pointer_pos()
                    .or_else(|| ctx.input(|i| i.pointer.interact_pos()))
                    .map(|pos| output.response.rect.contains(pos))
                    .unwrap_or(false);
            let pointer_released = ctx.input(|i| i.pointer.primary_released());

            if output.response.has_focus()
                || output.response.clicked()
                || output.response.dragged()
                || pointer_released
            {
                if let Some(range) = output.cursor_range {
                    let p = range.primary.ccursor.index;
                    let s = range.secondary.ccursor.index;
                    self.user_cursor_char_idx = p.min(s);
                    if p != s {
                        self.user_selection_range = Some((p.min(s), p.max(s)));
                    } else {
                        self.user_selection_range = None;
                    }
                }
            }

            // PDF 좌우 분할 모드: 사용자가 텍스트를 마우스로 선택/클릭하고 버튼을 놓으면 즉시 읽기 시작
            if is_pdf_split_mode {
                if let Some(ref mut split) = self.pdf_split {
                    if pointer_pressed_in {
                        split.pointer_down_in_text = true;
                    }
                    if split.pointer_down_in_text && pointer_released {
                        split.pointer_down_in_text = false;
                        if self.pdf_auto_read_on_select
                            && !split.loading_ocr
                            && !self.recognized_text.trim().is_empty()
                        {
                            if let Some(range) = output.cursor_range {
                                let p = range.primary.ccursor.index;
                                let s = range.secondary.ccursor.index;
                                if p != s {
                                    self.user_selection_range = Some((p.min(s), p.max(s)));
                                    trigger_speak_selection = true;
                                } else if self.pdf_click_read_cursor {
                                    self.user_cursor_char_idx = p;
                                    trigger_speak_cursor = true;
                                }
                            }
                        }
                    }
                }
            }

            // 프로그레스 바 클릭으로 이동한 경우 해당 위치로 커서 배치 및 자동 스크롤
            if let Some(target_char) = self.pending_scroll_to_char.take() {
                if let Some(mut state) = egui::TextEdit::load_state(ctx, text_edit_id) {
                    let c = egui::text::CCursor::new(target_char);
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(c)));
                    state.store(ctx, text_edit_id);
                }
                let cur = output
                    .galley
                    .from_ccursor(egui::text::CCursor::new(target_char));
                let rect = output
                    .galley
                    .pos_from_cursor(&cur)
                    .translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(rect.expand(48.0), Some(egui::Align::Center));
            }

            if let Some((start_char, end_char)) = active_range {
                let pos_changed = self.last_tracked_char_pos != Some(start_char);
                if pos_changed && !output.response.has_focus() {
                    if let Some(mut state) = egui::TextEdit::load_state(ctx, text_edit_id) {
                        let c_start = egui::text::CCursor::new(start_char);
                        let c_end = egui::text::CCursor::new(end_char);
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(c_start, c_end)));
                        state.store(ctx, text_edit_id);
                    }
                }

                let cur_start = output
                    .galley
                    .from_ccursor(egui::text::CCursor::new(start_char));
                let cur_end = output
                    .galley
                    .from_ccursor(egui::text::CCursor::new(end_char));
                let rect_start = output
                    .galley
                    .pos_from_cursor(&cur_start)
                    .translate(output.galley_pos.to_vec2());
                let rect_end = output
                    .galley
                    .pos_from_cursor(&cur_end)
                    .translate(output.galley_pos.to_vec2());

                let (hl_fill, cursor_color) = if is_paused {
                    (
                        egui::Color32::from_rgba_unmultiplied(245, 158, 11, 95),
                        egui::Color32::from_rgb(245, 158, 11),
                    )
                } else {
                    (
                        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 85),
                        egui::Color32::from_rgb(14, 165, 233),
                    )
                };

                let highlight_rect =
                    if (rect_start.min.y - rect_end.min.y).abs() < rect_start.height().max(4.0) {
                        egui::Rect::from_min_max(
                            rect_start.min,
                            egui::pos2(
                                rect_end.max.x.max(rect_start.max.x + 8.0),
                                rect_start.max.y,
                            ),
                        )
                    } else {
                        egui::Rect::from_min_size(
                            rect_start.min,
                            egui::vec2(24.0, rect_start.height()),
                        )
                    };

                ui.painter()
                    .rect_filled(highlight_rect, egui::Rounding::same(3.0_f32), hl_fill);
                let caret_rect = egui::Rect::from_min_size(
                    rect_start.min,
                    egui::vec2(2.5_f32, rect_start.height()),
                );
                ui.painter().rect_filled(caret_rect, 0.0_f32, cursor_color);

                if pos_changed {
                    self.last_tracked_char_pos = Some(start_char);
                    ui.scroll_to_rect(highlight_rect.expand(48.0), Some(egui::Align::Center));
                }
            }
        });

        self.scroll_offset_y = scroll_out.state.offset.y;
        self.scroll_viewport_h = scroll_out.inner_rect.height().max(100.0);
        self.scroll_max_y = (scroll_out.content_size.y - scroll_out.inner_rect.height()).max(0.0);

        if trigger_speak_selection {
            self.speak_selection();
        } else if trigger_speak_cursor {
            self.speak_from_cursor();
        }
    }

    fn render_pdf_split_area(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(ref mut split) = self.pdf_split {
            if split.requested_wide_window {
                split.requested_wide_window = false;
                // 사용자가 저장한 창 크기가 충분히 크면 존중하고, 좁은 기본 창일 때만 확장
                if !self.has_saved_window_size && ctx.screen_rect().width() < 1050.0 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        1180.0, 800.0,
                    )));
                }
            }
        }

        let mut goto_page_req: Option<(usize, bool)> = None;
        let mut close_split_req = false;
        let mut save_cfg_req = false;
        let mut mode_switched_to_full = false;
        let mut region_ocr_req: Option<(u64, usize, RgbaImage)> = None;

        // 1. PDF 상단 페이지 컨트롤 바
        let (page_count, current_page, loading_image, loading_ocr, pdf_title) = {
            let split = self.pdf_split.as_ref().unwrap();
            (
                split.page_count,
                split.current_page,
                split.loading_image,
                split.loading_ocr,
                split.title.clone(),
            )
        };

        egui::Frame::none()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(format!("📄 {}", pdf_title)).strong());
                    ui.separator();

                    if ui
                        .add_enabled(current_page > 0, egui::Button::new("◀ 이전 페이지"))
                        .clicked()
                    {
                        goto_page_req = Some((current_page.saturating_sub(1), false));
                    }

                    if let Some(ref mut split) = self.pdf_split {
                        ui.label("페이지");
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut split.page_input)
                                .desired_width(44.0),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            if let Ok(num) = split.page_input.trim().parse::<usize>() {
                                let target = num.saturating_sub(1).min(page_count.saturating_sub(1));
                                goto_page_req = Some((target, false));
                            } else {
                                split.page_input = (current_page + 1).to_string();
                            }
                        }
                        ui.label(format!("/ {}", page_count));
                    }

                    if ui
                        .add_enabled(
                            page_count > 0 && current_page + 1 < page_count,
                            egui::Button::new("다음 페이지 ▶"),
                        )
                        .clicked()
                    {
                        goto_page_req = Some((current_page + 1, false));
                    }

                    ui.separator();

                    if let Some(ref mut split) = self.pdf_split {
                        if ui
                            .selectable_label(split.image_fit_width, "너비 맞춤")
                            .clicked()
                        {
                            split.image_fit_width = !split.image_fit_width;
                        }
                        if ui.small_button("−").clicked() {
                            split.image_fit_width = false;
                            split.image_zoom = (split.image_zoom - 0.15).max(0.3);
                        }
                        if ui
                            .small_button(format!("{:.0}%", split.image_zoom * 100.0))
                            .on_hover_text("100%로 초기화")
                            .clicked()
                        {
                            split.image_fit_width = false;
                            split.image_zoom = 1.0;
                        }
                        if ui.small_button("+").clicked() {
                            split.image_fit_width = false;
                            split.image_zoom = (split.image_zoom + 0.15).min(3.5);
                        }
                    }

                    ui.separator();

                    // 전체 OCR / 영역 선택 OCR 모드 전환 토글
                    if ui
                        .selectable_label(!self.pdf_region_only_mode, "전체 OCR")
                        .on_hover_text("페이지 열기 시 현재 페이지 전체를 자동으로 OCR 인식합니다")
                        .clicked()
                        && self.pdf_region_only_mode
                    {
                        self.pdf_region_only_mode = false;
                        save_cfg_req = true;
                        mode_switched_to_full = true;
                    }
                    if ui
                        .selectable_label(self.pdf_region_only_mode, "영역 선택 OCR")
                        .on_hover_text("전체 OCR 없이 좌측 이미지에서 드래그한 영역만 OCR 인식 후 ▶ 읽기로 재생합니다")
                        .clicked()
                        && !self.pdf_region_only_mode
                    {
                        self.pdf_region_only_mode = true;
                        save_cfg_req = true;
                        self.status_msg =
                            "영역 선택 OCR 모드: 좌측 이미지에서 원하는 영역을 마우스로 드래그해 선택하세요."
                                .to_string();
                    }
                    if ui
                        .checkbox(&mut self.pdf_region_append, "이어붙이기")
                        .on_hover_text("좌측 이미지에서 새로 선택한 영역 텍스트를 우측 기존 텍스트 아래에 이어붙입니다")
                        .changed()
                    {
                        save_cfg_req = true;
                    }

                    ui.separator();

                    if ui
                        .checkbox(&mut self.pdf_auto_read_on_select, "선택 시 바로 읽기")
                        .on_hover_text("우측 OCR 텍스트에서 마우스로 범위를 선택하거나 클릭하면 즉시 읽기를 시작합니다")
                        .changed()
                    {
                        save_cfg_req = true;
                    }
                    if self.pdf_auto_read_on_select {
                        let mode_label = if self.pdf_click_read_cursor {
                            "클릭+드래그"
                        } else {
                            "드래그 선택만"
                        };
                        if ui
                            .small_button(mode_label)
                            .on_hover_text("클릭 시: 단일 클릭부터 읽기 포함 / 드래그 선택만: 범위 선택 시만 읽기")
                            .clicked()
                        {
                            self.pdf_click_read_cursor = !self.pdf_click_read_cursor;
                            save_cfg_req = true;
                        }
                    }
                    if ui
                        .checkbox(&mut self.pdf_auto_next_page, "끝 자동 넘김")
                        .changed()
                    {
                        save_cfg_req = true;
                    }

                    if ui
                        .add_enabled(!loading_ocr && page_count > 0, egui::Button::new("↻ 재OCR"))
                        .clicked()
                    {
                        goto_page_req = Some((current_page, true));
                    }

                    if ui.small_button("× 분할 닫기").clicked() {
                        close_split_req = true;
                    }
                });
            });

        ui.add_space(6.0);

        if save_cfg_req {
            self.save_config();
        }
        if close_split_req {
            self.close_pdf_split();
            return;
        }
        if mode_switched_to_full {
            if let Some(ref split) = self.pdf_split {
                let cur = split.current_page;
                goto_page_req = Some((cur, false));
            }
        }
        if let Some((target, force_re_ocr)) = goto_page_req {
            self.goto_pdf_page(target, force_re_ocr, false);
        }

        // 2. 좌우 분할 메인 영역 (드래그 가능한 중앙 분할선 포함)
        let total_rect = ui.available_rect_before_wrap();
        let splitter_w = 8.0_f32;
        let split_ratio = self
            .pdf_split
            .as_ref()
            .map(|s| s.split_ratio)
            .unwrap_or(0.48)
            .clamp(0.22, 0.78);
        let left_w = ((total_rect.width() - splitter_w) * split_ratio).max(160.0);
        let right_w = (total_rect.width() - splitter_w - left_w).max(180.0);

        let left_rect = egui::Rect::from_min_size(
            total_rect.min,
            egui::vec2(left_w, total_rect.height().max(120.0)),
        );
        let splitter_rect = egui::Rect::from_min_size(
            egui::pos2(left_rect.max.x, total_rect.min.y),
            egui::vec2(splitter_w, total_rect.height().max(120.0)),
        );
        let right_rect = egui::Rect::from_min_size(
            egui::pos2(splitter_rect.max.x, total_rect.min.y),
            egui::vec2(right_w, total_rect.height().max(120.0)),
        );

        // 남은 공간을 예약
        ui.allocate_rect(total_rect, egui::Sense::hover());

        // 좌측: PDF 페이지 이미지 뷰어
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(left_rect), |ui| {
            egui::Frame::none()
                .fill(ui.visuals().extreme_bg_color)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .rounding(egui::Rounding::same(6.0))
                .inner_margin(egui::Margin::same(6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "원본 이미지 ({} / {} 페이지)",
                                current_page + 1,
                                page_count.max(1)
                            ))
                            .small()
                            .strong(),
                        );
                        if loading_image {
                            ui.spinner();
                            ui.label(egui::RichText::new("렌더링 중...").small().weak());
                        } else {
                            ui.label(
                                egui::RichText::new("• 드래그하여 원하는 영역만 OCR")
                                    .small()
                                    .color(egui::Color32::from_rgb(56, 189, 248)),
                            );
                        }
                    });
                    ui.separator();

                    let img_area_w = (ui.available_width() - 12.0).max(100.0);
                    egui::ScrollArea::both()
                        .id_salt("pdf_image_scroll")
                        .drag_to_scroll(false)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let Some(ref mut split) = self.pdf_split else {
                                return;
                            };
                            let Some(tex_info) = split
                                .get_texture(current_page)
                                .map(|t| (t.id(), t.size_vec2()))
                            else {
                                if loading_image {
                                    ui.centered_and_justified(|ui| {
                                        ui.vertical_centered(|ui| {
                                            ui.spinner();
                                            ui.label(format!(
                                                "{}페이지 이미지를 렌더링하는 중...",
                                                current_page + 1
                                            ));
                                        });
                                    });
                                } else {
                                    ui.centered_and_justified(|ui| {
                                        ui.label("이미지를 불러올 수 없습니다.");
                                    });
                                }
                                return;
                            };

                            let (tex_id, tex_size) = tex_info;
                            let draw_size = if split.image_fit_width {
                                let scale = img_area_w / tex_size.x.max(1.0);
                                egui::vec2(img_area_w, tex_size.y * scale)
                            } else {
                                tex_size * split.image_zoom
                            };

                            let img_resp = ui
                                .add(
                                    egui::Image::new((tex_id, draw_size))
                                        .sense(egui::Sense::click_and_drag()),
                                )
                                .on_hover_cursor(egui::CursorIcon::Crosshair);
                            let img_rect = img_resp.rect;

                            // 우클릭 시 마지막 선택 표시 해제
                            if img_resp.secondary_clicked() {
                                split.clear_region_selection();
                            }

                            let to_norm = |pos: egui::Pos2| -> egui::Pos2 {
                                let nx = ((pos.x - img_rect.left()) / img_rect.width().max(1.0))
                                    .clamp(0.0, 1.0);
                                let ny = ((pos.y - img_rect.top()) / img_rect.height().max(1.0))
                                    .clamp(0.0, 1.0);
                                egui::pos2(nx, ny)
                            };
                            let from_norm = |nrect: egui::Rect| -> egui::Rect {
                                egui::Rect::from_min_max(
                                    egui::pos2(
                                        img_rect.left() + nrect.min.x * img_rect.width(),
                                        img_rect.top() + nrect.min.y * img_rect.height(),
                                    ),
                                    egui::pos2(
                                        img_rect.left() + nrect.max.x * img_rect.width(),
                                        img_rect.top() + nrect.max.y * img_rect.height(),
                                    ),
                                )
                            };

                            if img_resp.drag_started_by(egui::PointerButton::Primary) {
                                if let Some(pos) = img_resp.interact_pointer_pos() {
                                    let n = to_norm(pos);
                                    split.region_drag_start = Some(n);
                                    split.region_drag_current = Some(n);
                                }
                            }
                            if img_resp.dragged_by(egui::PointerButton::Primary) {
                                if let Some(pos) = img_resp.interact_pointer_pos() {
                                    split.region_drag_current = Some(to_norm(pos));
                                }
                            }

                            // 선택 완료 후 은은한 테두리 유지
                            if let Some(last_nr) = split.last_selected_norm_rect {
                                let disp_rect = from_norm(last_nr);
                                ui.painter().rect(
                                    disp_rect,
                                    2.0_f32,
                                    egui::Color32::from_rgba_unmultiplied(14, 165, 233, 28),
                                    egui::Stroke::new(
                                        1.8_f32,
                                        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 210),
                                    ),
                                );
                            }

                            // 드래그 중 선명한 선택 영역 오버레이
                            if let (Some(ns), Some(nc)) =
                                (split.region_drag_start, split.region_drag_current)
                            {
                                let nrect = egui::Rect::from_two_pos(ns, nc);
                                let disp_rect = from_norm(nrect);
                                ui.painter().rect(
                                    disp_rect,
                                    2.0_f32,
                                    egui::Color32::from_rgba_unmultiplied(56, 189, 248, 48),
                                    egui::Stroke::new(
                                        2.5_f32,
                                        egui::Color32::from_rgb(56, 189, 248),
                                    ),
                                );
                            }

                            if img_resp.drag_stopped_by(egui::PointerButton::Primary) {
                                if let (Some(ns), Some(nc)) = (
                                    split.region_drag_start.take(),
                                    split.region_drag_current.take(),
                                ) {
                                    let nrect = egui::Rect::from_two_pos(ns, nc);
                                    if let Some(rgba) = split.get_rgba(current_page) {
                                        if let Some((x, y, w, h)) = ocr::norm_rect_to_crop_px(
                                            nrect.min.x,
                                            nrect.min.y,
                                            nrect.max.x,
                                            nrect.max.y,
                                            rgba.width(),
                                            rgba.height(),
                                        ) {
                                            let cropped =
                                                image::imageops::crop_imm(rgba, x, y, w, h)
                                                    .to_image();
                                            split.last_selected_norm_rect = Some(nrect);
                                            split.loading_ocr = true;
                                            region_ocr_req =
                                                Some((split.generation, current_page, cropped));
                                        }
                                    }
                                }
                            }
                        });
                });
        });

        if let Some((gen, page_idx, cropped)) = region_ocr_req {
            if let Some(ref engine) = self.tts_engine {
                engine.stop();
            }
            if let Some(ref worker) = self.pdf_worker {
                worker.ocr_region(gen, page_idx, cropped);
            }
            self.status_msg = "선택한 영역을 OCR 인식 중...".to_string();
        }

        // 중앙: 드래그 가능한 분할 손잡이
        let split_resp = ui
            .interact(
                splitter_rect,
                ui.id().with("pdf_split_divider"),
                egui::Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if split_resp.dragged() {
            if let Some(ref mut split) = self.pdf_split {
                let delta = split_resp.drag_delta().x / (total_rect.width() - splitter_w).max(1.0);
                split.split_ratio = (split.split_ratio + delta).clamp(0.22, 0.78);
            }
        }
        let line_color = if split_resp.hovered() || split_resp.dragged() {
            egui::Color32::from_rgb(56, 189, 248)
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        ui.painter().line_segment(
            [
                egui::pos2(splitter_rect.center().x, splitter_rect.top() + 8.0),
                egui::pos2(splitter_rect.center().x, splitter_rect.bottom() - 8.0),
            ],
            egui::Stroke::new(2.0_f32, line_color),
        );

        // 우측: OCR 인식 텍스트 (선택/클릭 시 즉시 읽기 + 글꼴/크기 컨트롤)
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(right_rect), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("OCR 텍스트").strong());
                if loading_ocr {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new(format!("{}페이지 인식 중...", current_page + 1))
                            .small()
                            .color(egui::Color32::from_rgb(56, 189, 248)),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.render_font_controls(ui, ctx);
                });
            });
            ui.add_space(4.0);
            self.render_reader_text_editor(ui, ctx, true);
        });
    }
}

impl eframe::App for ScreenTtsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.style().visuals.dark_mode != self.dark_mode {
            apply_modern_theme(ctx, self.dark_mode);
        }

        // 백그라운드 글꼴 스캔 / 미리보기 텍스처 수신
        self.font_picker.poll(ctx);

        // 지연 PDF 워커 이벤트 수신
        self.poll_pdf_worker(ctx);

        // 창 위치 및 크기 실시간 추적 (정상 표시 중일 때만 기록, 0.6초 디바운스 자동 저장)
        if matches!(self.mode, AppMode::Normal) && !self.hidden_to_tray {
            let (is_min, is_fs, outer_rect, inner_rect) = ctx.input(|i| {
                let vp = i.viewport();
                (
                    vp.minimized.unwrap_or(false),
                    vp.fullscreen.unwrap_or(false),
                    vp.outer_rect,
                    vp.inner_rect,
                )
            });
            if !is_min && !is_fs {
                let mut changed = false;
                if let Some(outer) = outer_rect {
                    let nx = outer.min.x;
                    let ny = outer.min.y;
                    if nx.is_finite() && ny.is_finite() && nx > -16000.0 && ny > -16000.0 {
                        let diff = self
                            .window_pos
                            .map(|p| (p[0] - nx).abs() >= 1.0 || (p[1] - ny).abs() >= 1.0)
                            .unwrap_or(true);
                        if diff {
                            self.window_pos = Some([nx, ny]);
                            changed = true;
                        }
                    }
                }
                if let Some(inner) = inner_rect {
                    let nw = inner.width().clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH);
                    let nh = inner.height().clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);
                    if nw.is_finite() && nh.is_finite() {
                        let diff = self
                            .window_size
                            .map(|s| (s[0] - nw).abs() >= 1.0 || (s[1] - nh).abs() >= 1.0)
                            .unwrap_or(true);
                        if diff {
                            self.window_size = Some([nw, nh]);
                            changed = true;
                        }
                    }
                }
                if changed {
                    self.window_geom_dirty_since = Some(std::time::Instant::now());
                }
            }
        }
        if let Some(since) = self.window_geom_dirty_since {
            let elapsed = since.elapsed();
            if elapsed >= std::time::Duration::from_millis(500) {
                self.window_geom_dirty_since = None;
                self.save_config();
            } else {
                // 유휴 상태에서도 디바운스 타이머가 반드시 실행되어 창 위치/크기가 저장되도록 요청
                ctx.request_repaint_after(
                    std::time::Duration::from_millis(520).saturating_sub(elapsed),
                );
            }
        }

        let palette = ThemePalette::for_mode(self.dark_mode);

        if self.title_dirty {
            self.title_dirty = false;
            let new_title = match (&self.loaded_file_name, &self.loaded_encoding) {
                (Some(fname), Some(enc)) => format!("{} ({}) [{}]", MAIN_WINDOW_TITLE, fname, enc),
                (Some(fname), None) => format!("{} ({})", MAIN_WINDOW_TITLE, fname),
                _ => MAIN_WINDOW_TITLE.to_string(),
            };
            tray_and_hotkey::set_window_title(&new_title);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(new_title));
        }

        // 텍스트를 끝까지 다 읽었을 때 자동 처리
        let finished_naturally = self
            .tts_engine
            .as_ref()
            .map(|e| e.take_natural_finish())
            .unwrap_or(false);
        if finished_naturally && self.speak_end_char_offset.is_none() {
            if let Some(ref split) = self.pdf_split {
                // PDF 좌우 분할 모드에서는 절대 텍스트를 자동으로 비우지 않음!
                let next_page = split.current_page + 1;
                let page_count = split.page_count;
                if self.pdf_auto_next_page && next_page < page_count {
                    self.goto_pdf_page(next_page, false, true);
                } else {
                    self.status_msg = format!(
                        "{} / {} 페이지 읽기를 완료했습니다.",
                        split.current_page + 1,
                        page_count
                    );
                }
            } else if self.book_chapters.len() > 1
                && self.current_chapter_idx + 1 < self.book_chapters.len()
            {
                let next_ch = self.current_chapter_idx + 1;
                self.select_chapter(next_ch, true);
                self.save_config();
            } else if let Some(next_path) = self
                .loaded_file_path
                .as_deref()
                .and_then(document_loader::find_next_sequential_file)
            {
                self.load_document_with_options(&next_path, true, 0, 0, ctx);
            } else {
                self.clear_all_text();
                self.status_msg = "읽기를 완료하여 텍스트를 자동으로 비웠습니다.".to_string();
            }
        }

        // 오디오 파일(MP3 / FLAC / WAV) 저장 결과 확인
        if let Some(ref rx) = self.audio_export_rx {
            if let Ok(result) = rx.try_recv() {
                match result {
                    Ok(out) => {
                        let size_str = if out.file_bytes >= 1024 * 1024 {
                            format!("{:.2} MB", out.file_bytes as f64 / (1024.0 * 1024.0))
                        } else if out.file_bytes >= 1024 {
                            format!("{:.1} KB", out.file_bytes as f64 / 1024.0)
                        } else {
                            format!("{} B", out.file_bytes)
                        };
                        let total_sec = out.duration_secs.round() as u64;
                        let dur_str = if total_sec >= 3600 {
                            format!(
                                "{}:{:02}:{:02}",
                                total_sec / 3600,
                                (total_sec % 3600) / 60,
                                total_sec % 60
                            )
                        } else {
                            format!("{}:{:02}", total_sec / 60, total_sec % 60)
                        };
                        if let Some(warn) = out.warning {
                            self.status_msg = format!(
                                "⚠ {} 저장 완료 ({}, {}): {}",
                                out.format.label(),
                                size_str,
                                dur_str,
                                warn
                            );
                        } else {
                            self.status_msg = format!(
                                "{} 저장 완료 ({}, {}): {}",
                                out.format.label(),
                                size_str,
                                dur_str,
                                out.path.display()
                            );
                        }
                    }
                    Err(err) => {
                        self.status_msg = err;
                    }
                }
                self.audio_export_rx = None;
            }
        }

        if let Some(msg) = tray_and_hotkey::take_tray_status() {
            self.status_msg = msg;
        }

        // 시스템 트레이 / 글로벌 단축키 처리
        let pending_action = self.tray_action.swap(TrayAction::None as u8, Ordering::SeqCst);
        if pending_action == TrayAction::ShowWindow as u8 {
            self.hidden_to_tray = false;
            self.restore_grace_until =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(600));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else if pending_action == TrayAction::Capture as u8 {
            if matches!(self.mode, AppMode::Normal) {
                if let Some(cap) = tray_and_hotkey::take_precaptured_desktop() {
                    self.start_selection_with_capture(ctx, cap);
                } else {
                    self.start_selection(ctx);
                }
            }
        } else if pending_action == TrayAction::Exit as u8 {
            self.force_exit = true;
            self.save_config();
            tray_and_hotkey::shutdown();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // 창 닫기(X) / 최소화 시 트레이 숨김 (숨기기 직전 창 위치/크기 저장)
        if self.minimize_to_tray && !self.force_exit && matches!(self.mode, AppMode::Normal) {
            if ctx.input(|i| i.viewport().close_requested()) {
                self.save_config();
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.hidden_to_tray = true;
                return;
            }
            let in_restore_grace = self
                .restore_grace_until
                .map(|t| std::time::Instant::now() < t)
                .unwrap_or(false);
            if !in_restore_grace
                && !self.hidden_to_tray
                && ctx.input(|i| i.viewport().minimized) == Some(true)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.hidden_to_tray = true;
                return;
            }
        }

        // 파일 드래그 앤 드롭 지원
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match ext.as_str() {
                    "xml" => {
                        self.load_dict_from_path(&path);
                        break;
                    }
                    "txt" | "md" | "pdf" | "epub" | "mobi" | "azw" | "prc" | "html" | "htm" => {
                        self.load_document_from_path(&path, ctx);
                        break;
                    }
                    _ => {}
                }
            }
        }

        match self.mode {
            AppMode::Normal => {
                // =========================================================
                // 1. 상단 메뉴 바 (앱 로고 + 컬러 배지 + 테마 전환)
                // =========================================================
                let menu_frame = egui::Frame::none()
                    .fill(palette.menu_fill)
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgba_unmultiplied(
                            palette.brand_cyan.r(),
                            palette.brand_cyan.g(),
                            palette.brand_cyan.b(),
                            70,
                        ),
                    ));
                egui::TopBottomPanel::top("top_menu_bar")
                    .frame(menu_frame)
                    .show(ctx, |ui| {
                        egui::menu::bar(ui, |ui| {
                            if let Some(ref logo) = self.app_logo_tex {
                                ui.add(
                                    egui::Image::new((logo.id(), egui::vec2(18.0, 18.0)))
                                        .rounding(egui::Rounding::same(4.0_f32)),
                                );
                                ui.add_space(2.0);
                            }
                            ui.menu_button("파일 (File)", |ui| {
                            if ui
                                .button("📚 문서 / 전자책 열기 (TXT, PDF, EPUB, MOBI)...")
                                .clicked()
                            {
                                ui.close_menu();
                                if let Some(path) = doc_loader::pick_document_file() {
                                    self.load_document_from_path(&path, ctx);
                                }
                            }
                            let is_pdf_loaded = self
                                .loaded_file_path
                                .as_ref()
                                .and_then(|p| p.extension())
                                .and_then(|e| e.to_str())
                                .map(|e| e.eq_ignore_ascii_case("pdf"))
                                .unwrap_or(false);
                            if is_pdf_loaded && self.pdf_split.is_none() {
                                if ui.button("⊞ 이미지+OCR 분할 보기로 열기").clicked() {
                                    ui.close_menu();
                                    if let Some(p) = self.loaded_file_path.clone() {
                                        self.open_pdf_split_mode(&p, 0, ctx);
                                    }
                                }
                            }
                            let has_loaded_file = self.loaded_file_path.is_some();
                            if ui
                                .add_enabled(
                                    has_loaded_file,
                                    egui::Button::new("◀ 이전 연속 파일 ([)"),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_adjacent_file(-1, ctx);
                            }
                            if ui
                                .add_enabled(
                                    has_loaded_file,
                                    egui::Button::new("▶ 다음 연속 파일 (])"),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_adjacent_file(1, ctx);
                            }
                            if ui.button("📷 화면 영역 선택 후 읽기").clicked() {
                                ui.close_menu();
                                self.start_selection(ctx);
                            }
                            if ui
                                .add_enabled(
                                    !self.recognized_text.trim().is_empty()
                                        && self.audio_export_rx.is_none(),
                                    egui::Button::new("💾 오디오 파일로 저장 (MP3, FLAC, WAV)..."),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.export_audio(ctx);
                            }
                            ui.separator();
                            if ui
                                .checkbox(
                                    &mut self.auto_speak_on_load,
                                    "파일 / 챕터 열기 시 바로 읽기",
                                )
                                .changed()
                            {
                                self.save_config();
                            }
                            if ui.button("🧹 텍스트 비우기").clicked() {
                                self.clear_all_text();
                                self.status_msg = "텍스트를 비웠습니다.".to_string();
                                ui.close_menu();
                            }
                            if ui
                                .checkbox(
                                    &mut self.minimize_to_tray,
                                    "창 닫기/최소화 시 트레이로 숨기기",
                                )
                                .changed()
                            {
                                self.save_config();
                            }
                            if ui
                                .checkbox(
                                    &mut self.auto_start,
                                    "🚀 Windows 시작 시 자동 실행 (트레이)",
                                )
                                .changed()
                            {
                                match auto_start::set_enabled(self.auto_start) {
                                    Ok(()) => {
                                        self.status_msg = if self.auto_start {
                                            "Windows 시작 시 트레이 자동 실행을 등록했습니다."
                                                .to_string()
                                        } else {
                                            "Windows 시작 시 자동 실행을 해제했습니다.".to_string()
                                        };
                                    }
                                    Err(e) => {
                                        self.auto_start = !self.auto_start;
                                        self.status_msg = e;
                                    }
                                }
                            }
                            ui.separator();
                            if ui.button("🚪 완전 종료 (Exit)").clicked() {
                                ui.close_menu();
                                self.force_exit = true;
                                self.save_config();
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });

                        ui.menu_button("사전 (Dictionary)", |ui| {
                            if ui.button("📖 발음 사전 불러오기 (.xml)...").clicked() {
                                ui.close_menu();
                                if let Some(path) = doc_loader::pick_xml_file() {
                                    self.load_dict_from_path(&path);
                                }
                            }
                            if ui.checkbox(&mut self.use_dict, "발음 사전 적용").changed() {
                                self.save_config();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    self.dict.is_some(),
                                    egui::Button::new("❌ 발음 사전 해제"),
                                )
                                .clicked()
                            {
                                self.dict = None;
                                self.dict_path = None;
                                self.status_msg = "발음 사전을 해제했습니다.".to_string();
                                self.save_config();
                                ui.close_menu();
                            }
                        });

                        ui.menu_button("보기 (View)", |ui| {
                            if ui
                                .button("Aa  글꼴 및 크기 설정 (Windows 전체 글꼴)...")
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_font_picker_modal(ctx);
                            }
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("크기:");
                                let dv = ui.add(
                                    egui::DragValue::new(&mut self.text_font_size)
                                        .range(MIN_FONT_SIZE..=MAX_FONT_SIZE)
                                        .speed(0.5)
                                        .suffix(" pt"),
                                );
                                if dv.changed() {
                                    self.text_font_size =
                                        self.text_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                                    self.save_config();
                                }
                            });
                            if ui.button("🔍 글꼴 크게 (A+)").clicked() {
                                self.text_font_size = (self.text_font_size + 2.0).min(MAX_FONT_SIZE);
                                self.save_config();
                            }
                            if ui.button("🔎 글꼴 작게 (A-)").clicked() {
                                self.text_font_size = (self.text_font_size - 2.0).max(MIN_FONT_SIZE);
                                self.save_config();
                            }
                            if ui.button("↺ 기본 크기 (16pt)").clicked() {
                                self.text_font_size = DEFAULT_FONT_SIZE;
                                self.save_config();
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (theme_icon, theme_label, t_ip, t_ia) = if self.dark_mode {
                                (
                                    icons::IconKind::Sun,
                                    "라이트",
                                    egui::Color32::from_rgb(251, 191, 36),
                                    egui::Color32::from_rgb(253, 224, 71),
                                )
                            } else {
                                (
                                    icons::IconKind::Moon,
                                    "다크",
                                    egui::Color32::from_rgb(99, 102, 241),
                                    palette.menu_fill,
                                )
                            };
                            let theme_btn = ui.horizontal(|ui| {
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(68.0, 22.0),
                                    egui::Sense::click(),
                                );
                                let bg = if resp.hovered() {
                                    theme::lerp_color(palette.card_fill, palette.brand_cyan, 0.25)
                                } else {
                                    palette.card_fill
                                };
                                ui.painter().rect(
                                    rect,
                                    egui::Rounding::same(11.0_f32),
                                    bg,
                                    egui::Stroke::new(1.0_f32, palette.card_stroke),
                                );
                                let icon_r = egui::Rect::from_center_size(
                                    egui::pos2(rect.left() + 13.0, rect.center().y),
                                    egui::vec2(14.0, 14.0),
                                );
                                icons::draw_icon(ui.painter(), icon_r, theme_icon, t_ip, t_ia);
                                ui.painter().text(
                                    egui::pos2(rect.left() + 24.0, rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    theme_label,
                                    egui::FontId::proportional(11.5),
                                    palette.brand_text,
                                );
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                resp
                            });
                            if theme_btn.inner.clicked() {
                                self.dark_mode = !self.dark_mode;
                                apply_modern_theme(ctx, self.dark_mode);
                                self.save_config();
                            }

                            ui.add_space(4.0);

                            if let Some(ref d) = self.dict {
                                let state = if self.use_dict { "적용 중" } else { "꺼짐" };
                                let (bg, fg, ia) = if self.use_dict {
                                    (
                                        palette.badge_dict_bg,
                                        palette.badge_dict_fg,
                                        palette.brand_aqua,
                                    )
                                } else {
                                    (
                                        ui.visuals().faint_bg_color,
                                        ui.visuals().weak_text_color(),
                                        ui.visuals().weak_text_color(),
                                    )
                                };
                                egui::Frame::none()
                                    .fill(bg)
                                    .rounding(egui::Rounding::same(10.0_f32))
                                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} ({}, {})",
                                                    d.name,
                                                    d.len(),
                                                    state
                                                ))
                                                .small()
                                                .color(fg),
                                            );
                                            icons::inline_icon(
                                                ui,
                                                13.0,
                                                icons::IconKind::BookDict,
                                                fg,
                                                ia,
                                            );
                                        });
                                    });
                            } else {
                                egui::Frame::none()
                                    .fill(ui.visuals().faint_bg_color)
                                    .rounding(egui::Rounding::same(10.0_f32))
                                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                                    .show(ui, |ui| {
                                        ui.label(egui::RichText::new("사전 없음").small().weak());
                                    });
                            }
                        });
                    });
                });

                // =========================================================
                // 2. 최하단 브랜드 푸터 (큰 ScOCRTTS 로고 + 버전 배지 + 제작자 서명)
                // =========================================================
                let footer_frame = egui::Frame::none()
                    .fill(palette.footer_fill)
                    .inner_margin(egui::Margin::symmetric(14.0, 7.0));
                egui::TopBottomPanel::bottom("bottom_footer_bar")
                    .frame(footer_frame)
                    .show(ctx, |ui| {
                        let frect = ui.max_rect();
                        let line_rect = egui::Rect::from_min_max(
                            egui::pos2(frect.left() - 14.0, frect.top() - 7.0),
                            egui::pos2(frect.right() + 14.0, frect.top() - 5.0),
                        );
                        paint_gradient_h_line(
                            ui.painter(),
                            line_rect,
                            palette.brand_cyan,
                            palette.brand_indigo,
                            palette.brand_gold,
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if let Some(ref logo) = self.app_logo_tex {
                                ui.add(
                                    egui::Image::new((logo.id(), egui::vec2(26.0, 26.0)))
                                        .rounding(egui::Rounding::same(6.0_f32)),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.label(
                                    egui::RichText::new("Sc")
                                        .size(18.0)
                                        .strong()
                                        .color(palette.brand_cyan),
                                );
                                ui.label(
                                    egui::RichText::new("OCR")
                                        .size(18.0)
                                        .strong()
                                        .color(palette.brand_text),
                                );
                                ui.label(
                                    egui::RichText::new("TTS")
                                        .size(18.0)
                                        .strong()
                                        .color(palette.brand_aqua),
                                );
                            });
                            egui::Frame::none()
                                .fill(palette.badge_ver_bg)
                                .rounding(egui::Rounding::same(8.0_f32))
                                .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new("v1.3")
                                            .size(10.5)
                                            .strong()
                                            .color(palette.badge_ver_fg),
                                    );
                                });

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(
                                    egui::RichText::new("Chun Jong-Un")
                                        .size(15.0)
                                        .strong()
                                        .color(palette.brand_gold),
                                );
                                ui.label(
                                    egui::RichText::new("Produced by")
                                        .size(12.5)
                                        .italics()
                                        .color(palette.brand_text.linear_multiply(0.82)),
                                );
                                ui.label(
                                    egui::RichText::new("◆")
                                        .size(12.0)
                                        .color(palette.brand_cyan),
                                );
                            });
                        });
                    });

                let status_frame = egui::Frame::none()
                    .fill(palette.status_fill)
                    .inner_margin(egui::Margin::symmetric(12.0, 4.0));
                egui::TopBottomPanel::bottom("bottom_status_bar")
                    .frame(status_frame)
                    .show(ctx, |ui| {
                        let dot_color = if self.status_msg.contains("재생 중") {
                            palette.status_ok_dot
                        } else if self.status_msg.contains("일시 중지")
                            || self.status_msg.contains("실패")
                            || self.status_msg.contains("오류")
                        {
                            palette.status_warn_dot
                        } else if self.status_msg.contains("인식 중")
                            || self.status_msg.contains("열기 중")
                            || self.status_msg.contains("렌더링")
                            || self.status_msg.contains("생성 중")
                        {
                            palette.status_busy_dot
                        } else {
                            palette.status_idle_dot
                        };
                        ui.horizontal(|ui| {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 4.2, dot_color);
                            ui.label(
                                egui::RichText::new(&self.status_msg)
                                    .size(12.5)
                                    .color(palette.brand_text),
                            );
                        });
                    });

                let (prog_speaking, prog_paused, prog_u16_pos, prog_u16_len) = self
                    .tts_engine
                    .as_ref()
                    .map(|e| {
                        let (p, l) = e.reading_position();
                        (e.is_speaking(), e.is_paused(), p, l)
                    })
                    .unwrap_or((false, false, 0, 0));

                let total_doc_chars = self.recognized_text.chars().count();
                let current_char_pos = if (prog_speaking || prog_paused) && total_doc_chars > 0 {
                    let base_offset = self.speak_base_char_offset.min(total_doc_chars);
                    let end_offset = self
                        .speak_end_char_offset
                        .map(|e| e.min(total_doc_chars).max(base_offset))
                        .unwrap_or(total_doc_chars);
                    let base_byte = self
                        .recognized_text
                        .char_indices()
                        .nth(base_offset)
                        .map(|(b, _)| b)
                        .unwrap_or(self.recognized_text.len());
                    let end_byte = self
                        .recognized_text
                        .char_indices()
                        .nth(end_offset)
                        .map(|(b, _)| b)
                        .unwrap_or(self.recognized_text.len());
                    let active_slice = &self.recognized_text[base_byte..end_byte];
                    let spoken_ref = if self.last_spoken_text.is_empty() {
                        active_slice
                    } else {
                        self.last_spoken_text.as_str()
                    };
                    let (rel_start, _) = map_spoken_utf16_to_char_range(
                        active_slice,
                        spoken_ref,
                        prog_u16_pos,
                        prog_u16_len,
                    );
                    (base_offset + rel_start).min(total_doc_chars)
                } else {
                    self.user_cursor_char_idx.min(total_doc_chars)
                };

                let (overall_pos, overall_total, chapter_pct_opt) =
                    if self.book_chapters.len() > 1 {
                        let chars_before: usize = self.book_chapters[..self.current_chapter_idx]
                            .iter()
                            .map(|c| c.content.chars().count())
                            .sum();
                        let book_total: usize = self
                            .book_chapters
                            .iter()
                            .map(|c| c.content.chars().count())
                            .sum();
                        let ch_pct = if total_doc_chars > 0 {
                            (current_char_pos as f32 / total_doc_chars as f32).clamp(0.0, 1.0)
                                * 100.0
                        } else {
                            0.0
                        };
                        (
                            (chars_before + current_char_pos).min(book_total),
                            book_total,
                            Some(ch_pct),
                        )
                    } else {
                        (current_char_pos, total_doc_chars, None)
                    };

                let progress_ratio = if overall_total > 0 {
                    (overall_pos as f32 / overall_total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let progress_pct = progress_ratio * 100.0;

                let mut seek_target_ratio: Option<f32> = None;
                egui::TopBottomPanel::bottom("reading_progress_bar").show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let (state_icon, ip, ia) = if prog_paused {
                            (
                                icons::IconKind::Pause,
                                palette.progress_paused,
                                palette.progress_paused,
                            )
                        } else if prog_speaking {
                            (
                                icons::IconKind::Speaker,
                                palette.progress_playing,
                                palette.brand_cyan,
                            )
                        } else {
                            (
                                icons::IconKind::BookDict,
                                palette.brand_cyan,
                                palette.brand_indigo,
                            )
                        };
                        icons::inline_icon(ui, 15.0, state_icon, ip, ia);
                        ui.label(egui::RichText::new("진행률").small().strong());

                        let bar_fill = if prog_paused {
                            palette.progress_paused
                        } else if prog_speaking {
                            palette.progress_playing
                        } else {
                            palette.progress_idle
                        };

                        let right_text = if let Some(ch_pct) = chapter_pct_opt {
                            format!(
                                "{:.1}% ({} / {}자) · 챕터 {:.1}%",
                                progress_pct,
                                format_with_commas(overall_pos),
                                format_with_commas(overall_total),
                                ch_pct
                            )
                        } else {
                            format!(
                                "{:.1}% ({} / {}자)",
                                progress_pct,
                                format_with_commas(overall_pos),
                                format_with_commas(overall_total)
                            )
                        };

                        let bar_width = (ui.available_width() - 210.0).max(100.0);
                        let bar_resp = ui.add(
                            egui::ProgressBar::new(progress_ratio)
                                .desired_width(bar_width)
                                .desired_height(14.0)
                                .fill(bar_fill)
                                .rounding(egui::Rounding::same(7.0_f32)),
                        );

                        if overall_total > 0 {
                            let seek_resp = ui
                                .interact(
                                    bar_resp.rect,
                                    ui.id().with("progress_bar_seek"),
                                    egui::Sense::click_and_drag(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);

                            if let Some(pos) = seek_resp.hover_pos() {
                                let hover_ratio = ((pos.x - bar_resp.rect.left())
                                    / bar_resp.rect.width().max(1.0))
                                .clamp(0.0, 1.0);
                                seek_resp.clone().on_hover_text(format!(
                                    "클릭하여 {:.1}% 위치로 이동",
                                    hover_ratio * 100.0
                                ));
                            }

                            if seek_resp.clicked() || seek_resp.drag_stopped() {
                                if let Some(pos) = seek_resp.interact_pointer_pos() {
                                    let click_ratio = ((pos.x - bar_resp.rect.left())
                                        / bar_resp.rect.width().max(1.0))
                                    .clamp(0.0, 1.0);
                                    seek_target_ratio = Some(click_ratio);
                                }
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(right_text).small());
                        });
                    });
                    ui.add_space(4.0);
                });

                if let Some(ratio) = seek_target_ratio {
                    self.seek_to_ratio(ratio, prog_speaking);
                }

                // =========================================================
                // 3. 중앙 메인 영역 (컬러 카드 + 컬러 벡터 아이콘 툴바)
                // =========================================================
                egui::CentralPanel::default().show(ctx, |ui| {
                    // 음성 및 오디오 설정 카드 (좌측 시안->인디고 그라데이션 악센트 바)
                    let card_resp = egui::Frame::none()
                        .fill(palette.card_fill)
                        .stroke(egui::Stroke::new(1.1_f32, palette.card_stroke))
                        .rounding(egui::Rounding::same(11.0_f32))
                        .inner_margin(egui::Margin {
                            left: 16.0,
                            right: 12.0,
                            top: 9.0,
                            bottom: 9.0,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                icons::inline_icon(
                                    ui,
                                    17.0,
                                    icons::IconKind::Speaker,
                                    palette.brand_cyan,
                                    palette.brand_indigo,
                                );
                                ui.label(
                                    egui::RichText::new("TTS 음성")
                                        .strong()
                                        .color(palette.brand_text),
                                );
                                let current_name = self
                                    .voice_names
                                    .get(self.selected_voice_idx)
                                    .cloned()
                                    .unwrap_or_else(|| "음성 없음".to_string());

                                let combo_width = (ui.available_width() - 8.0).max(160.0);
                                let mut voice_changed = false;
                                egui::ComboBox::from_id_salt("voice_selector")
                                    .width(combo_width)
                                    .selected_text(current_name)
                                    .show_ui(ui, |ui| {
                                        for (i, name) in self.voice_names.iter().enumerate() {
                                            if ui
                                                .selectable_value(
                                                    &mut self.selected_voice_idx,
                                                    i,
                                                    name,
                                                )
                                                .changed()
                                            {
                                                voice_changed = true;
                                            }
                                        }
                                    });
                                if voice_changed {
                                    if let Some(ref engine) = self.tts_engine {
                                        engine.update_audio(
                                            self.selected_voice_idx,
                                            self.speech_rate,
                                            self.speech_volume,
                                        );
                                    }
                                    self.save_config();
                                }
                            });

                            ui.add_space(5.0);

                            ui.horizontal(|ui| {
                                icons::inline_icon(
                                    ui,
                                    16.0,
                                    icons::IconKind::Volume,
                                    palette.brand_aqua,
                                    palette.brand_indigo,
                                );
                                ui.label(
                                    egui::RichText::new("출력 장치")
                                        .strong()
                                        .color(palette.brand_text),
                                );
                                let selected_out_label = self
                                    .selected_audio_output_idx
                                    .and_then(|i| self.audio_output_devices.get(i))
                                    .map(|d| d.name.as_str())
                                    .unwrap_or("시스템 기본 출력 장치")
                                    .to_string();

                                let out_combo_w = (ui.available_width() - 82.0).max(150.0);
                                let mut output_changed = false;
                                egui::ComboBox::from_id_salt("audio_output_selector")
                                    .width(out_combo_w)
                                    .selected_text(selected_out_label)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_value(
                                                &mut self.selected_audio_output_idx,
                                                None,
                                                "시스템 기본 출력 장치",
                                            )
                                            .changed()
                                        {
                                            output_changed = true;
                                        }
                                        for (i, dev) in self.audio_output_devices.iter().enumerate()
                                        {
                                            if ui
                                                .selectable_value(
                                                    &mut self.selected_audio_output_idx,
                                                    Some(i),
                                                    &dev.name,
                                                )
                                                .changed()
                                            {
                                                output_changed = true;
                                            }
                                        }
                                    });

                                if ui
                                    .add(
                                        egui::Button::new("새로고침")
                                            .min_size(egui::vec2(68.0, 22.0)),
                                    )
                                    .on_hover_text(
                                        "USB-DAC 등 연결된 사운드 출력 장치 목록을 다시 검색합니다",
                                    )
                                    .clicked()
                                {
                                    if let Some(ref engine) = self.tts_engine {
                                        if let Some((devices, new_idx)) =
                                            engine.refresh_audio_outputs()
                                        {
                                            self.audio_output_devices = devices;
                                            self.selected_audio_output_idx = new_idx;
                                            self.status_msg = format!(
                                                "출력 장치 {}개 확인됨",
                                                self.audio_output_devices.len()
                                            );
                                            self.save_config();
                                        }
                                    }
                                }

                                if output_changed {
                                    let was_speaking = self
                                        .tts_engine
                                        .as_ref()
                                        .map(|e| e.is_speaking())
                                        .unwrap_or(false);
                                    let cur_char_pos = if was_speaking {
                                        self.current_reading_char_pos()
                                    } else {
                                        0
                                    };
                                    if let Some(ref engine) = self.tts_engine {
                                        engine.set_audio_output(self.selected_audio_output_idx);
                                    }
                                    let dev_label = self
                                        .selected_audio_output_idx
                                        .and_then(|i| self.audio_output_devices.get(i))
                                        .map(|d| d.name.as_str())
                                        .unwrap_or("시스템 기본 출력 장치");
                                    self.status_msg =
                                        format!("출력 장치 변경: {}", dev_label);
                                    self.save_config();
                                    if was_speaking && !self.recognized_text.trim().is_empty() {
                                        let byte_idx = self
                                            .recognized_text
                                            .char_indices()
                                            .nth(cur_char_pos)
                                            .map(|(b, _)| b)
                                            .unwrap_or(0);
                                        let slice = self.recognized_text[byte_idx..].to_string();
                                        if !slice.trim().is_empty() {
                                            self.speak_with_offset(
                                                &slice,
                                                cur_char_pos,
                                                self.speak_end_char_offset,
                                            );
                                        }
                                    }
                                }
                            });

                            ui.add_space(5.0);

                            ui.horizontal_wrapped(|ui| {
                                let mut audio_changed = false;
                                icons::inline_icon(
                                    ui,
                                    16.0,
                                    icons::IconKind::Speed,
                                    palette.brand_indigo,
                                    palette.brand_cyan,
                                );
                                ui.label("속도");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.speech_rate, -10..=10)
                                            .step_by(1.0)
                                            .show_value(true),
                                    )
                                    .changed()
                                {
                                    audio_changed = true;
                                }

                                ui.add_space(10.0);

                                icons::inline_icon(
                                    ui,
                                    16.0,
                                    icons::IconKind::Volume,
                                    palette.brand_aqua,
                                    palette.brand_cyan,
                                );
                                ui.label("음량");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.speech_volume, 0..=100)
                                            .step_by(1.0)
                                            .suffix("%"),
                                    )
                                    .changed()
                                {
                                    audio_changed = true;
                                }

                                ui.add_space(4.0);
                                let reset_btn = ui.horizontal(|ui| {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(68.0, 22.0),
                                        egui::Sense::click(),
                                    );
                                    let bg = if resp.hovered() {
                                        theme::lerp_color(
                                            palette.font_btn_bg,
                                            palette.brand_cyan,
                                            0.2,
                                        )
                                    } else {
                                        palette.font_btn_bg
                                    };
                                    ui.painter().rect(
                                        rect,
                                        egui::Rounding::same(7.0_f32),
                                        bg,
                                        egui::Stroke::new(1.0_f32, palette.font_btn_border),
                                    );
                                    let ir = egui::Rect::from_center_size(
                                        egui::pos2(rect.left() + 13.0, rect.center().y),
                                        egui::vec2(13.0, 13.0),
                                    );
                                    icons::draw_icon(
                                        ui.painter(),
                                        ir,
                                        icons::IconKind::Reset,
                                        palette.font_btn_fg,
                                        palette.brand_cyan,
                                    );
                                    ui.painter().text(
                                        egui::pos2(rect.left() + 24.0, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        "기본값",
                                        egui::FontId::proportional(11.5),
                                        palette.font_btn_fg,
                                    );
                                    if resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    resp
                                });
                                if reset_btn.inner.clicked() {
                                    self.speech_rate = 0;
                                    self.speech_volume = 100;
                                    audio_changed = true;
                                }

                                if audio_changed {
                                    if let Some(ref engine) = self.tts_engine {
                                        engine.update_audio(
                                            self.selected_voice_idx,
                                            self.speech_rate,
                                            self.speech_volume,
                                        );
                                    }
                                    self.save_config();
                                }
                            });
                        });
                    // 카드 왼쪽 시안→인디고 세로 컬러 바
                    let cr = card_resp.response.rect;
                    let accent_top = egui::Rect::from_min_max(
                        egui::pos2(cr.left() + 1.5, cr.top() + 9.0),
                        egui::pos2(cr.left() + 5.5, cr.center().y),
                    );
                    let accent_bot = egui::Rect::from_min_max(
                        egui::pos2(cr.left() + 1.5, cr.center().y),
                        egui::pos2(cr.left() + 5.5, cr.bottom() - 9.0),
                    );
                    ui.painter().rect_filled(
                        accent_top,
                        egui::Rounding {
                            nw: 2.0,
                            ne: 2.0,
                            sw: 0.0,
                            se: 0.0,
                        },
                        palette.accent_bar_top,
                    );
                    ui.painter().rect_filled(
                        accent_bot,
                        egui::Rounding {
                            nw: 0.0,
                            ne: 0.0,
                            sw: 2.0,
                            se: 2.0,
                        },
                        palette.accent_bar_bottom,
                    );

                    ui.add_space(7.0);

                    // 주요 실행 툴바 버튼 (컬러 배경 + 선명한 벡터 아이콘)
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(7.0, 6.0);

                        if icons::color_icon_button(
                            ui,
                            icons::IconKind::OpenFolder,
                            "문서 열기",
                            palette.btn_open_bg,
                            palette.btn_open_border,
                            egui::Color32::WHITE,
                            egui::Color32::from_rgb(253, 224, 71),
                            egui::Color32::from_rgb(245, 158, 11),
                            true,
                        )
                        .on_hover_text("TXT, PDF, EPUB, MOBI 문서/전자책 열기")
                        .clicked()
                        {
                            if let Some(path) = doc_loader::pick_document_file() {
                                self.load_document_from_path(&path, ctx);
                            }
                        }

                        if icons::color_icon_button(
                            ui,
                            icons::IconKind::Capture,
                            "화면 영역 선택 (Ctrl+Shift+S)",
                            palette.btn_capture_bg,
                            palette.btn_capture_border,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            egui::Color32::from_rgb(165, 243, 252),
                            true,
                        )
                        .clicked()
                        {
                            self.start_selection(ctx);
                        }

                        let (is_paused, is_speaking_now) = self
                            .tts_engine
                            .as_ref()
                            .map(|e| (e.is_paused(), e.is_speaking()))
                            .unwrap_or((false, false));
                        let has_text = !self.recognized_text.trim().is_empty();

                        let (play_icon, play_label, play_bg, play_border) = if is_paused {
                            (
                                icons::IconKind::Play,
                                "이어서 읽기 (Ctrl+Shift+P)",
                                palette.btn_play_bg,
                                palette.btn_play_border,
                            )
                        } else if is_speaking_now {
                            (
                                icons::IconKind::Pause,
                                "일시 중지 (Ctrl+Shift+P)",
                                palette.btn_pause_bg,
                                palette.btn_pause_border,
                            )
                        } else {
                            (
                                icons::IconKind::Play,
                                "읽기 (Ctrl+Shift+P)",
                                palette.btn_play_bg,
                                palette.btn_play_border,
                            )
                        };

                        if icons::color_icon_button(
                            ui,
                            play_icon,
                            play_label,
                            play_bg,
                            play_border,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            has_text || is_paused || is_speaking_now,
                        )
                        .clicked()
                        {
                            if is_paused || is_speaking_now {
                                if let Some(engine) = &self.tts_engine {
                                    engine.toggle_pause();
                                    self.status_msg = if is_paused {
                                        "멈춘 위치에서 이어서 재생합니다.".to_string()
                                    } else {
                                        "재생을 일시 중지했습니다.".to_string()
                                    };
                                    self.save_config();
                                }
                            } else if has_text {
                                if self.user_cursor_char_idx > 0
                                    && self.user_cursor_char_idx
                                        < self.recognized_text.chars().count()
                                {
                                    self.speak_from_cursor();
                                } else {
                                    let text = self.recognized_text.clone();
                                    self.speak(&text);
                                }
                            }
                        }

                        if icons::color_icon_button(
                            ui,
                            icons::IconKind::CursorRead,
                            "커서 위치부터 읽기",
                            palette.btn_cursor_bg,
                            palette.btn_cursor_border,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            egui::Color32::from_rgb(253, 224, 71),
                            has_text,
                        )
                        .clicked()
                        {
                            self.speak_from_cursor();
                        }

                        let has_selection = self.user_selection_range.is_some();
                        if icons::color_icon_button(
                            ui,
                            icons::IconKind::SelectRead,
                            "선택 영역 읽기",
                            palette.btn_select_bg,
                            palette.btn_select_border,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            egui::Color32::from_rgb(165, 243, 252),
                            has_selection,
                        )
                        .clicked()
                        {
                            self.speak_selection();
                        }

                        if icons::color_icon_button(
                            ui,
                            icons::IconKind::Stop,
                            "중지 (Ctrl+Shift+X)",
                            palette.btn_stop_bg,
                            palette.btn_stop_border,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            egui::Color32::WHITE,
                            true,
                        )
                        .clicked()
                        {
                            if let Some(engine) = &mut self.tts_engine {
                                engine.stop();
                                self.status_msg = "재생을 중지했습니다.".to_string();
                            }
                        }
                    });

                    // 전자책 다중 챕터 네비게이션 바
                    if self.book_chapters.len() > 1 {
                        ui.add_space(6.0);
                        let total = self.book_chapters.len();
                        let mut target_idx: Option<usize> = None;

                        ui.horizontal(|ui| {
                            if let Some(ref title) = self.book_title {
                                ui.label(egui::RichText::new(format!("📖 {}", title)).strong());
                            }
                            if ui
                                .add_enabled(
                                    self.current_chapter_idx > 0,
                                    egui::Button::new("◀ 이전"),
                                )
                                .clicked()
                            {
                                target_idx = Some(self.current_chapter_idx - 1);
                            }

                            let curr_label = format!(
                                "[{}/{}] {}",
                                self.current_chapter_idx + 1,
                                total,
                                self.book_chapters[self.current_chapter_idx].title
                            );

                            let ch_combo_w = (ui.available_width() - 75.0).max(140.0);
                            egui::ComboBox::from_id_salt("chapter_selector")
                                .width(ch_combo_w)
                                .selected_text(curr_label)
                                .show_ui(ui, |ui| {
                                    for (i, ch) in self.book_chapters.iter().enumerate() {
                                        let label = format!("[{}/{}] {}", i + 1, total, ch.title);
                                        if ui
                                            .selectable_label(i == self.current_chapter_idx, label)
                                            .clicked()
                                        {
                                            target_idx = Some(i);
                                        }
                                    }
                                });

                            if ui
                                .add_enabled(
                                    self.current_chapter_idx + 1 < total,
                                    egui::Button::new("다음 ▶"),
                                )
                                .clicked()
                            {
                                target_idx = Some(self.current_chapter_idx + 1);
                            }
                        });

                        if let Some(new_idx) = target_idx {
                            self.select_chapter(new_idx, self.auto_speak_on_load);
                        }
                    }

                    ui.add_space(6.0);

                    if !self.last_spoken_text.is_empty() {
                        egui::CollapsingHeader::new("발음 사전 변환 결과 미리보기")
                            .default_open(false)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt("preview_scroll")
                                    .max_height(90.0)
                                    .show(ui, |ui| {
                                        ui.label(&self.last_spoken_text);
                                    });
                            });
                        ui.add_space(4.0);
                    }

                    // PDF 좌우 분할 모드 vs 일반 텍스트 리더 모드
                    if self.pdf_split.is_some() {
                        self.render_pdf_split_area(ui, ctx);
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("인식된 / 불러온 텍스트:");

                            let is_pdf_loaded = self
                                .loaded_file_path
                                .as_ref()
                                .and_then(|p| p.extension())
                                .and_then(|e| e.to_str())
                                .map(|e| e.eq_ignore_ascii_case("pdf"))
                                .unwrap_or(false);
                            if is_pdf_loaded
                                && ui
                                    .small_button("⊞ 분할 OCR 보기")
                                    .on_hover_text("PDF 원본 이미지와 OCR 텍스트를 좌우 분할로 봅니다")
                                    .clicked()
                            {
                                if let Some(p) = self.loaded_file_path.clone() {
                                    self.open_pdf_split_mode(&p, 0, ctx);
                                    return;
                                }
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                self.render_font_controls(ui, ctx);

                                if self.loaded_file_path.is_some() {
                                    ui.separator();
                                    if ui
                                        .small_button("다음 ▶")
                                        .on_hover_text("다음 연속 파일 열기 (단축키: ])")
                                        .clicked()
                                    {
                                        self.open_adjacent_file(1, ctx);
                                    }
                                    if ui
                                        .small_button("◀ 이전")
                                        .on_hover_text("이전 연속 파일 열기 (단축키: [)")
                                        .clicked()
                                    {
                                        self.open_adjacent_file(-1, ctx);
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);

                        self.render_reader_text_editor(ui, ctx, false);
                    }
                });

                // Windows 전체 글꼴 및 크기 설정 모달 창
                let outcome = self.font_picker.show(
                    ctx,
                    &mut self.reader_font_name,
                    &mut self.reader_font_path,
                    &mut self.reader_font_face_index,
                    &mut self.text_font_size,
                );
                match outcome {
                    FontPickerOutcome::None => {}
                    FontPickerOutcome::Changed => {}
                    FontPickerOutcome::Error(err) => {
                        self.status_msg = err;
                    }
                    FontPickerOutcome::Confirmed => {
                        self.status_msg = format!(
                            "글꼴 적용: '{}' ({:.1}pt)",
                            self.reader_font_name, self.text_font_size
                        );
                        self.save_config();
                    }
                    FontPickerOutcome::Cancelled(backup) => {
                        self.reader_font_name = backup.display_name;
                        self.reader_font_path = backup.path;
                        self.reader_font_face_index = backup.face_index;
                        self.text_font_size = backup.size;
                    }
                }
            }

            AppMode::Selecting => {
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.exit_selection_overlay(ctx);
                    return;
                }

                // Decorations(false) 적용 직후 Windows가 창 크기를 재조정하는 경우
                // 몇 프레임 동안 전체 가상 데스크탑 영역으로 확실히 고정합니다.
                if self.overlay_apply_frames > 0 {
                    self.overlay_apply_frames -= 1;
                    if let Some(ref cap) = self.captured_desktop {
                        tray_and_hotkey::position_overlay_over_virtual_desktop(
                            cap.origin_x,
                            cap.origin_y,
                            cap.width as i32,
                            cap.height as i32,
                        );
                    }
                    ctx.request_repaint();
                }

                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        let screen_rect = ui.max_rect();

                        if let Some(ref cap) = self.captured_desktop {
                            let img_w = cap.width.max(1) as f32;
                            let img_h = cap.height.max(1) as f32;
                            let sx = screen_rect.width() / img_w;
                            let sy = screen_rect.height() / img_h;

                            // 초대형 멀티모니터(트리플 4K 등) 타일 이미지 렌더링
                            for (tx, ty, tex) in &self.captured_tiles {
                                let tsize = tex.size_vec2();
                                let tile_rect = egui::Rect::from_min_size(
                                    egui::pos2(
                                        screen_rect.left() + (*tx as f32) * sx,
                                        screen_rect.top() + (*ty as f32) * sy,
                                    ),
                                    egui::vec2(tsize.x * sx, tsize.y * sy),
                                );
                                ui.painter().image(
                                    tex.id(),
                                    tile_rect,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::from_gray(185),
                                );
                            }

                            // 각 모니터 상단 중앙에 안내 배너 표시
                            for (idx, m) in cap.monitors.iter().enumerate() {
                                let mx = screen_rect.left() + (m.rel_x as f32) * sx;
                                let my = screen_rect.top() + (m.rel_y as f32) * sy;
                                let mw = (m.width as f32) * sx;
                                let hint_pos = egui::pos2(mx + mw * 0.5, my + 30.0);
                                let tag = if cap.monitors.len() > 1 {
                                    format!(
                                        "모니터 {} {} · 드래그하여 영역 선택  •  ESC 취소",
                                        idx + 1,
                                        if m.is_primary { "(주)" } else { "(확장)" }
                                    )
                                } else {
                                    "마우스로 드래그하여 영역 선택  •  ESC 취소".to_string()
                                };
                                let banner_w = if cap.monitors.len() > 1 { 390.0 } else { 320.0 };
                                let hint_bg = egui::Rect::from_center_size(
                                    hint_pos,
                                    egui::vec2(banner_w, 32.0),
                                );
                                ui.painter().rect_filled(
                                    hint_bg,
                                    egui::Rounding::same(16.0_f32),
                                    egui::Color32::from_rgba_unmultiplied(15, 23, 42, 220),
                                );
                                ui.painter().rect_stroke(
                                    hint_bg,
                                    egui::Rounding::same(16.0_f32),
                                    egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 160),
                                    ),
                                );
                                ui.painter().text(
                                    hint_pos,
                                    egui::Align2::CENTER_CENTER,
                                    tag,
                                    egui::FontId::proportional(14.0),
                                    egui::Color32::WHITE,
                                );
                            }
                        }

                        let response = ui
                            .allocate_rect(screen_rect, egui::Sense::drag())
                            .on_hover_cursor(egui::CursorIcon::Crosshair);

                        if response.drag_started() {
                            self.drag_start = response.interact_pointer_pos();
                        }
                        if response.dragged() {
                            self.drag_current = response.interact_pointer_pos();
                        }

                        if let (Some(start), Some(curr)) = (self.drag_start, self.drag_current) {
                            let sel_rect = egui::Rect::from_two_pos(start, curr);
                            ui.painter().rect(
                                sel_rect,
                                2.0_f32,
                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 45),
                                egui::Stroke::new(2.5_f32, egui::Color32::from_rgb(56, 189, 248)),
                            );

                            // 실시간 선택 크기 배지 표시 (물리 픽셀 기준)
                            if let Some(ref cap) = self.captured_desktop {
                                let px_w = (sel_rect.width() * cap.width as f32
                                    / screen_rect.width().max(1.0))
                                .round() as u32;
                                let px_h = (sel_rect.height() * cap.height as f32
                                    / screen_rect.height().max(1.0))
                                .round() as u32;
                                let badge_pos = egui::pos2(
                                    sel_rect.center().x,
                                    (sel_rect.bottom() + 18.0).min(screen_rect.bottom() - 18.0),
                                );
                                let badge_rect = egui::Rect::from_center_size(
                                    badge_pos,
                                    egui::vec2(104.0, 22.0),
                                );
                                ui.painter().rect_filled(
                                    badge_rect,
                                    egui::Rounding::same(6.0_f32),
                                    egui::Color32::from_rgba_unmultiplied(15, 23, 42, 225),
                                );
                                ui.painter().text(
                                    badge_pos,
                                    egui::Align2::CENTER_CENTER,
                                    format!("{} × {}", px_w, px_h),
                                    egui::FontId::proportional(12.0),
                                    egui::Color32::from_rgb(125, 211, 252),
                                );
                            }

                            if response.drag_stopped() {
                                self.finish_selection(ctx, sel_rect, screen_rect);
                            }
                        }
                    });
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_config();
        if let Some(ref engine) = self.tts_engine {
            engine.shutdown();
        }
        tray_and_hotkey::shutdown();
    }
}
