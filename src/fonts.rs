// =========================================================================
// Windows 전체 설치 글꼴 탐색 + 오프스크린 예시 미리보기 + 글꼴/크기 선택 창
// =========================================================================

use crate::config::{DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE};
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemFontEntry {
    pub display_name: String,
    pub path: PathBuf,
    pub face_index: u32,
    pub supports_hangul: bool,
}

impl SystemFontEntry {
    pub fn key(&self) -> String {
        format!("{}#{}", self.path.to_string_lossy(), self.face_index)
    }
}

static BASE_KOREAN_FONT_BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();

fn base_korean_font_bytes() -> Option<&'static Vec<u8>> {
    BASE_KOREAN_FONT_BYTES
        .get_or_init(|| {
            let font_paths: &[&str] = if cfg!(target_os = "windows") {
                &[
                    r"C:\Windows\Fonts\malgun.ttf",
                    r"C:\Windows\Fonts\gulim.ttc",
                    r"C:\Windows\Fonts\batang.ttc",
                ]
            } else if cfg!(target_os = "macos") {
                &[
                    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                    "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
                    "/Library/Fonts/AppleGothic.ttf",
                ]
            } else {
                &[
                    "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                ]
            };

            for path in font_paths {
                if let Ok(bytes) = std::fs::read(path) {
                    return Some(bytes);
                }
            }
            None
        })
        .as_ref()
}

fn build_base_korean_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();

    if let Some(bytes) = base_korean_font_bytes() {
        fonts.font_data.insert(
            "korean_font".to_owned(),
            egui::FontData::from_owned(bytes.clone()),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "korean_font".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("korean_font".to_owned());
    }

    fonts
}

/// 리더용 폰트를 검증 후 적용합니다.
/// 손상되었거나 egui(ab_glyph)가 지원하지 않는 폰트는 기존 폰트를 유지하고 Err를 반환합니다.
pub fn apply_reader_font(
    ctx: &egui::Context,
    font_path: Option<&Path>,
    face_index: u32,
) -> Result<(), String> {
    let mut fonts = build_base_korean_fonts();
    let mut reader_family = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(p) = font_path {
        let bytes = std::fs::read(p).map_err(|e| format!("글꼴 파일 읽기 실패: {}", e))?;
        let valid = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ab_glyph::FontRef::try_from_slice_and_index(&bytes, face_index).is_ok()
        }))
        .unwrap_or(false);
        if !valid {
            return Err(format!(
                "이 글꼴 형식은 지원되지 않거나 손상되어 적용할 수 없습니다: {}",
                p.file_name().and_then(|n| n.to_str()).unwrap_or("알 수 없음")
            ));
        }
        let mut fd = egui::FontData::from_owned(bytes);
        fd.index = face_index;
        fonts.font_data.insert("reader_font_data".to_owned(), fd);
        reader_family.insert(0, "reader_font_data".to_owned());
    }

    fonts
        .families
        .insert(egui::FontFamily::Name("reader_font".into()), reader_family);
    ctx.set_fonts(fonts);
    Ok(())
}

pub fn setup_korean_fonts(ctx: &egui::Context) {
    let _ = apply_reader_font(ctx, None, 0);
}

fn is_supported_font_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("ttf" | "otf" | "ttc" | "otc")
    )
}

fn clean_reg_font_name(name: &str) -> String {
    let mut s = name.trim().to_string();
    for suffix in [
        " (TrueType)",
        " (OpenType)",
        " (All res)",
        " (VGA res)",
        " (8514 res)",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    s
}

fn extract_face_display_name(face: &ttf_parser::Face<'_>) -> Option<String> {
    use ttf_parser::name_id;

    let find_name = |id: u16, lang: u16| -> Option<String> {
        face.names()
            .into_iter()
            .find(|n| n.name_id == id && n.language_id == lang)
            .and_then(|n| n.to_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let find_any = |id: u16| -> Option<String> {
        face.names()
            .into_iter()
            .filter(|n| n.name_id == id)
            .filter_map(|n| n.to_string())
            .map(|s| s.trim().to_string())
            .find(|s| !s.is_empty())
    };

    // 1. 한국어(0x0412) Full Name 우선
    if let Some(n) = find_name(name_id::FULL_NAME, 0x0412) {
        return Some(n);
    }
    // 2. 한국어 패밀리명 + 영문/한국어 스타일명
    if let Some(fam) = find_name(name_id::FAMILY, 0x0412) {
        let sub = find_name(name_id::SUBFAMILY, 0x0412)
            .or_else(|| find_name(name_id::SUBFAMILY, 0x0409));
        if let Some(sub) = sub {
            if !sub.eq_ignore_ascii_case("Regular") && !fam.contains(&sub) {
                return Some(format!("{} {}", fam, sub));
            }
        }
        return Some(fam);
    }
    // 3. 영어(0x0409) Full Name
    if let Some(n) = find_name(name_id::FULL_NAME, 0x0409) {
        return Some(n);
    }
    // 4. 영어 패밀리명 + 스타일명
    if let Some(fam) = find_name(name_id::FAMILY, 0x0409) {
        if let Some(sub) = find_name(name_id::SUBFAMILY, 0x0409) {
            if !sub.eq_ignore_ascii_case("Regular") && !fam.contains(&sub) {
                return Some(format!("{} {}", fam, sub));
            }
        }
        return Some(fam);
    }
    // 5. 임의 언어 Full Name / Family
    find_any(name_id::FULL_NAME).or_else(|| find_any(name_id::FAMILY))
}

fn parse_font_file(path: &Path, fallback_name: Option<&str>) -> Vec<SystemFontEntry> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
    let mut entries = Vec::with_capacity(count as usize);
    let file_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Font")
        .to_string();

    for face_idx in 0..count {
        let Ok(face) = ttf_parser::Face::parse(&bytes, face_idx) else {
            continue;
        };
        let display_name = extract_face_display_name(&face)
            .or_else(|| {
                if count == 1 {
                    fallback_name.map(|s| s.to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                if count > 1 {
                    format!("{} #{}", file_stem, face_idx + 1)
                } else {
                    file_stem.clone()
                }
            });
        let supports_hangul =
            face.glyph_index('가').is_some() && face.glyph_index('한').is_some();

        entries.push(SystemFontEntry {
            display_name,
            path: path.to_path_buf(),
            face_index: face_idx,
            supports_hangul,
        });
    }

    entries
}

#[cfg(windows)]
fn expand_env_vars(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if let Ok(val) = std::env::var(var_name) {
                out.push_str(&val);
            } else {
                out.push('%');
                out.push_str(var_name);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(windows)]
fn collect_registry_fonts(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    default_dir: &Path,
    out: &mut Vec<(PathBuf, Option<String>)>,
) {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    let open_res =
        unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), 0, KEY_READ, &mut hkey) };
    if open_res != ERROR_SUCCESS {
        return;
    }

    let mut index: u32 = 0;
    let mut name_buf = vec![0u16; 512];
    let mut data_buf = vec![0u8; 2048];

    loop {
        let mut name_len = name_buf.len() as u32;
        let mut data_len = data_buf.len() as u32;
        let mut val_type: u32 = 0;

        let err = unsafe {
            RegEnumValueW(
                hkey,
                index,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut val_type),
                Some(data_buf.as_mut_ptr()),
                Some(&mut data_len),
            )
        };

        if err == ERROR_MORE_DATA {
            name_buf.resize(name_buf.len().max(name_len as usize + 4) * 2, 0);
            data_buf.resize(data_buf.len().max(data_len as usize + 4) * 2, 0);
            continue;
        }
        if err == ERROR_NO_MORE_ITEMS || err != ERROR_SUCCESS {
            break;
        }
        index += 1;

        if val_type != REG_SZ.0 && val_type != REG_EXPAND_SZ.0 {
            continue;
        }

        let reg_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let u16_count = (data_len as usize) / 2;
        let raw_u16: Vec<u16> = data_buf[..u16_count * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&v| v != 0)
            .collect();
        let raw_path = expand_env_vars(&String::from_utf16_lossy(&raw_u16));
        let p = PathBuf::from(raw_path.trim());
        let resolved = if p.is_absolute() {
            p
        } else {
            default_dir.join(p)
        };
        if is_supported_font_ext(&resolved) && resolved.is_file() {
            out.push((resolved, Some(clean_reg_font_name(&reg_name))));
        }
    }

    unsafe {
        let _ = RegCloseKey(hkey);
    }
}

pub fn discover_system_fonts() -> Vec<SystemFontEntry> {
    let mut candidate_files: Vec<(PathBuf, Option<String>)> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

        let windir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let sys_dir = windir.join("Fonts");
        let user_dir = std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("Microsoft").join("Windows").join("Fonts"));

        const FONTS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
        collect_registry_fonts(HKEY_LOCAL_MACHINE, FONTS_KEY, &sys_dir, &mut candidate_files);
        if let Some(ref ud) = user_dir {
            collect_registry_fonts(HKEY_CURRENT_USER, FONTS_KEY, ud, &mut candidate_files);
        }

        // 레지스트리에 누락된 파일도 보조 스캔
        for dir in [Some(sys_dir), user_dir].into_iter().flatten() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_file() && is_supported_font_ext(&p) {
                        candidate_files.push((p, None));
                    }
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        let dirs: &[&str] = if cfg!(target_os = "macos") {
            &[
                "/System/Library/Fonts",
                "/System/Library/Fonts/Supplemental",
                "/Library/Fonts",
            ]
        } else {
            &["/usr/share/fonts", "/usr/local/share/fonts"]
        };
        for d in dirs {
            let mut stack = vec![PathBuf::from(d)];
            while let Some(cur) = stack.pop() {
                if let Ok(rd) = std::fs::read_dir(&cur) {
                    for entry in rd.flatten() {
                        let p = entry.path();
                        if p.is_dir() {
                            stack.push(p);
                        } else if p.is_file() && is_supported_font_ext(&p) {
                            candidate_files.push((p, None));
                        }
                    }
                }
            }
        }
    }

    let mut entries = Vec::new();
    let mut seen_display: HashSet<String> = HashSet::new();

    for (path, fallback_name) in candidate_files {
        let norm_path = path.to_string_lossy().to_lowercase();
        if !seen_paths.insert(norm_path) {
            continue;
        }
        for entry in parse_font_file(&path, fallback_name.as_deref()) {
            let dedup_key = entry.display_name.to_lowercase();
            if seen_display.insert(dedup_key) {
                entries.push(entry);
            }
        }
    }

    // 한글 지원 폰트를 먼저 배치하고 이름순으로 정렬
    entries.sort_by(|a, b| {
        b.supports_hangul
            .cmp(&a.supports_hangul)
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
    });

    entries
}

// =========================================================================
// 오프스크린 폰트 예시 미리보기 래스터화 워커 (지연 파싱 ab_glyph, 폰트 캐시 0MB)
// =========================================================================

const PREVIEW_W: usize = 360;
const PREVIEW_H: usize = 34;
const PREVIEW_PX_SIZE: f32 = 18.0;
const MAX_TEXTURE_CACHE: usize = 40;
const MAX_PENDING_PREVIEW_REQUESTS: usize = 16;

struct PreviewRequest {
    cache_key: String,
    path: PathBuf,
    face_index: u32,
    sample_text: String,
}

struct PreviewResult {
    cache_key: String,
    image: Option<egui::ColorImage>,
}

struct FontPreviewWorker {
    req_tx: mpsc::Sender<PreviewRequest>,
    res_rx: mpsc::Receiver<PreviewResult>,
}

impl FontPreviewWorker {
    fn spawn(ctx: egui::Context) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PreviewRequest>();
        let (res_tx, res_rx) = mpsc::channel::<PreviewResult>();

        std::thread::spawn(move || {
            let mut queue: VecDeque<PreviewRequest> = VecDeque::new();

            loop {
                if queue.is_empty() {
                    match req_rx.recv() {
                        Ok(req) => queue.push_back(req),
                        Err(_) => break,
                    }
                }
                while let Ok(req) = req_rx.try_recv() {
                    queue.push_back(req);
                }

                // 빠르게 스크롤할 때 화면을 지나친 오래된 요청은 폐기하고 최신 요청만 처리
                while queue.len() > MAX_PENDING_PREVIEW_REQUESTS {
                    if let Some(dropped) = queue.pop_front() {
                        let _ = res_tx.send(PreviewResult {
                            cache_key: dropped.cache_key,
                            image: None,
                        });
                    }
                }

                let Some(req) = queue.pop_back() else {
                    continue;
                };

                // 미리보기 1장 생성 후 원본 폰트 바이트를 즉시 drop하여 메모리 상주 0MB 유지
                let image = rasterize_sample_from_path(&req.path, req.face_index, &req.sample_text);
                if res_tx
                    .send(PreviewResult {
                        cache_key: req.cache_key,
                        image: Some(image),
                    })
                    .is_err()
                {
                    break;
                }
                ctx.request_repaint();
            }
        });

        Self { req_tx, res_rx }
    }
}

fn rasterize_sample_from_path(path: &Path, face_index: u32, text: &str) -> egui::ColorImage {
    let bytes = std::fs::read(path).ok();
    let fallback_bytes = base_korean_font_bytes().map(|v| v.as_slice());
    let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rasterize_sample_from_bytes(bytes.as_deref(), face_index, fallback_bytes, text)
    }))
    .unwrap_or_else(|_| {
        egui::ColorImage::from_rgba_unmultiplied([PREVIEW_W, PREVIEW_H], &vec![0u8; PREVIEW_W * PREVIEW_H * 4])
    });
    drop(bytes);
    img
}

fn rasterize_sample_from_bytes(
    primary_bytes: Option<&[u8]>,
    primary_face_idx: u32,
    fallback_bytes: Option<&[u8]>,
    text: &str,
) -> egui::ColorImage {
    use ab_glyph::{point, Font as _, FontRef, GlyphId, ScaleFont as _};

    let mut pixels = vec![0u8; PREVIEW_W * PREVIEW_H * 4];

    let primary_font = primary_bytes
        .and_then(|b| FontRef::try_from_slice_and_index(b, primary_face_idx).ok());
    let primary_face = primary_bytes
        .and_then(|b| ttf_parser::Face::parse(b, primary_face_idx).ok());

    let fallback_font =
        fallback_bytes.and_then(|b| FontRef::try_from_slice_and_index(b, 0).ok());
    let fallback_face = fallback_bytes.and_then(|b| ttf_parser::Face::parse(b, 0).ok());

    let Some(base_font) = primary_font.as_ref().or(fallback_font.as_ref()) else {
        return egui::ColorImage::from_rgba_unmultiplied([PREVIEW_W, PREVIEW_H], &pixels);
    };
    let base_scaled = base_font.as_scaled(PREVIEW_PX_SIZE);
    let baseline_y = (base_scaled.ascent()
        + (PREVIEW_H as f32 - (base_scaled.ascent() - base_scaled.descent())) * 0.5)
        .clamp(12.0, PREVIEW_H as f32 - 4.0);

    let mut pen_x: f32 = 4.0;
    for ch in text.chars() {
        if pen_x >= PREVIEW_W as f32 - 6.0 {
            break;
        }

        // ttf_parser의 cmap으로 글리프 ID를 직접 조회하여 구형 한글 폰트(HY강B 등)와
        // egui(ab_glyph)의 글리프 매핑을 일치시킴
        let (chosen_font, gid) = if let (Some(pf_glyph), Some(pf_cmap)) =
            (primary_font.as_ref(), primary_face.as_ref())
        {
            if let Some(g) = pf_cmap.glyph_index(ch).filter(|g| g.0 != 0) {
                (pf_glyph, GlyphId(g.0))
            } else if let (Some(ff_glyph), Some(ff_cmap)) =
                (fallback_font.as_ref(), fallback_face.as_ref())
            {
                (
                    ff_glyph,
                    GlyphId(ff_cmap.glyph_index(ch).map(|g| g.0).unwrap_or(0)),
                )
            } else {
                (pf_glyph, GlyphId(0))
            }
        } else if let (Some(ff_glyph), Some(ff_cmap)) =
            (fallback_font.as_ref(), fallback_face.as_ref())
        {
            (
                ff_glyph,
                GlyphId(ff_cmap.glyph_index(ch).map(|g| g.0).unwrap_or(0)),
            )
        } else {
            break;
        };

        let scaled = chosen_font.as_scaled(PREVIEW_PX_SIZE);
        let glyph = gid.with_scale_and_position(PREVIEW_PX_SIZE, point(pen_x, baseline_y));
        if let Some(outlined) = chosen_font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let min_x = bounds.min.x.floor() as i32;
            let min_y = bounds.min.y.floor() as i32;
            outlined.draw(|x, y, cov| {
                let px = min_x + x as i32;
                let py = min_y + y as i32;
                if px < 0 || px >= PREVIEW_W as i32 || py < 0 || py >= PREVIEW_H as i32 {
                    return;
                }
                let alpha = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
                if alpha == 0 {
                    return;
                }
                let idx = (py as usize * PREVIEW_W + px as usize) * 4;
                pixels[idx] = 255;
                pixels[idx + 1] = 255;
                pixels[idx + 2] = 255;
                pixels[idx + 3] = pixels[idx + 3].max(alpha);
            });
        }
        pen_x += scaled.h_advance(gid);
    }

    egui::ColorImage::from_rgba_unmultiplied([PREVIEW_W, PREVIEW_H], &pixels)
}

// =========================================================================
// 글꼴 및 크기 선택 모달 창 상태/UI
// =========================================================================

pub struct FontSelection {
    pub display_name: String,
    pub path: Option<PathBuf>,
    pub face_index: u32,
    pub size: f32,
}

pub enum FontPickerOutcome {
    None,
    Changed,
    Error(String),
    Confirmed,
    Cancelled(FontSelection),
}

pub struct FontPickerState {
    pub open: bool,
    pub fonts: Vec<SystemFontEntry>,
    pub loading: bool,
    scan_rx: Option<mpsc::Receiver<Vec<SystemFontEntry>>>,
    preview_worker: Option<FontPreviewWorker>,
    texture_cache: HashMap<String, egui::TextureHandle>,
    cache_order: VecDeque<String>,
    requested_keys: HashSet<String>,

    pub search_query: String,
    pub hangul_only: bool,
    pub sample_text: String,
    last_sample_text: String,
    backup_on_open: Option<FontSelection>,
}

impl FontPickerState {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let fonts = discover_system_fonts();
            let _ = tx.send(fonts);
            ctx_clone.request_repaint();
        });

        let default_sample = "가나다라마바사 ABCabc 12345".to_string();
        Self {
            open: false,
            fonts: Vec::new(),
            loading: true,
            scan_rx: Some(rx),
            preview_worker: None,
            texture_cache: HashMap::new(),
            cache_order: VecDeque::new(),
            requested_keys: HashSet::new(),
            search_query: String::new(),
            hangul_only: false,
            last_sample_text: default_sample.clone(),
            sample_text: default_sample,
            backup_on_open: None,
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(ref rx) = self.scan_rx {
            if let Ok(list) = rx.try_recv() {
                self.fonts = list;
                self.loading = false;
                self.scan_rx = None;
            }
        }

        if let Some(ref worker) = self.preview_worker {
            while let Ok(res) = worker.res_rx.try_recv() {
                self.requested_keys.remove(&res.cache_key);
                let Some(image) = res.image else {
                    continue;
                };
                let tex = ctx.load_texture(
                    format!("font_prev_{}", res.cache_key),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                self.texture_cache.insert(res.cache_key.clone(), tex);
                self.cache_order.retain(|k| k != &res.cache_key);
                self.cache_order.push_back(res.cache_key);
                while self.cache_order.len() > MAX_TEXTURE_CACHE {
                    if let Some(old) = self.cache_order.pop_front() {
                        self.texture_cache.remove(&old);
                    }
                }
            }
        }
    }

    fn close_modal_cleanup(&mut self) {
        self.preview_worker = None;
        self.texture_cache.clear();
        self.cache_order.clear();
        self.requested_keys.clear();
    }

    pub fn open_modal(&mut self, backup: FontSelection, ctx: &egui::Context) {
        if self.preview_worker.is_none() {
            self.preview_worker = Some(FontPreviewWorker::spawn(ctx.clone()));
        }
        self.backup_on_open = Some(backup);
        self.open = true;
    }

    fn ensure_preview_texture(
        &mut self,
        entry: &SystemFontEntry,
        sample_text: &str,
    ) -> Option<egui::TextureId> {
        let cache_key = format!("{}::{}", entry.key(), sample_text);
        if let Some(tex) = self.texture_cache.get(&cache_key) {
            return Some(tex.id());
        }
        if !self.requested_keys.contains(&cache_key) {
            if let Some(ref worker) = self.preview_worker {
                self.requested_keys.insert(cache_key.clone());
                let _ = worker.req_tx.send(PreviewRequest {
                    cache_key,
                    path: entry.path.clone(),
                    face_index: entry.face_index,
                    sample_text: sample_text.to_string(),
                });
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current_name: &mut String,
        current_path: &mut Option<PathBuf>,
        current_face_index: &mut u32,
        current_size: &mut f32,
    ) -> FontPickerOutcome {
        if !self.open {
            return FontPickerOutcome::None;
        }
        if self.preview_worker.is_none() {
            self.preview_worker = Some(FontPreviewWorker::spawn(ctx.clone()));
        }

        if self.sample_text != self.last_sample_text {
            self.last_sample_text = self.sample_text.clone();
            self.texture_cache.clear();
            self.cache_order.clear();
            self.requested_keys.clear();
        }

        let mut outcome = FontPickerOutcome::None;
        let mut window_open = self.open;
        let mut clicked_confirm = false;
        let mut clicked_cancel = false;

        egui::Window::new("Aa  글꼴 및 크기 설정 (Windows 전체 글꼴)")
            .open(&mut window_open)
            .resizable(true)
            .collapsible(false)
            .default_size([720.0, 560.0])
            .min_size([520.0, 400.0])
            .show(ctx, |ui| {
                // 상단: 검색 + 한글 필터 + 글꼴 크기 숫자 직접 입력
                ui.horizontal(|ui| {
                    ui.label("검색:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .desired_width(180.0)
                            .hint_text("글꼴 이름 입력..."),
                    );
                    ui.checkbox(&mut self.hangul_only, "한글 지원만");

                    ui.separator();

                    ui.label("크기:");
                    let prev_interact_y = ui.spacing().interact_size.y;
                    let prev_btn_pad = ui.spacing().button_padding;
                    ui.spacing_mut().interact_size.y = 22.0;
                    ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);
                    if ui
                        .add(egui::Button::new("−").min_size(egui::vec2(26.0, 22.0)))
                        .clicked()
                    {
                        *current_size = (*current_size - 1.0).max(MIN_FONT_SIZE);
                        outcome = FontPickerOutcome::Changed;
                    }
                    let dv = ui.add_sized(
                        egui::vec2(64.0, 22.0),
                        egui::DragValue::new(current_size)
                            .range(MIN_FONT_SIZE..=MAX_FONT_SIZE)
                            .speed(0.5)
                            .suffix(" pt"),
                    );
                    if dv.changed() {
                        *current_size = current_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                        outcome = FontPickerOutcome::Changed;
                    }
                    if ui
                        .add(egui::Button::new("+").min_size(egui::vec2(26.0, 22.0)))
                        .clicked()
                    {
                        *current_size = (*current_size + 1.0).min(MAX_FONT_SIZE);
                        outcome = FontPickerOutcome::Changed;
                    }
                    ui.spacing_mut().interact_size.y = prev_interact_y;
                    ui.spacing_mut().button_padding = prev_btn_pad;
                });

                // 빠른 크기 프리셋 & 예시 문구 입력
                ui.horizontal(|ui| {
                    ui.label("빠른 크기:");
                    for sz in [12.0_f32, 16.0, 20.0, 24.0, 32.0, 48.0] {
                        if ui
                            .selectable_label((*current_size - sz).abs() < 0.1, format!("{:.0}", sz))
                            .clicked()
                        {
                            *current_size = sz;
                            outcome = FontPickerOutcome::Changed;
                        }
                    }
                    if ui.small_button("기본(16)").clicked() {
                        *current_size = DEFAULT_FONT_SIZE;
                        outcome = FontPickerOutcome::Changed;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("예시 문구:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sample_text)
                            .desired_width(ui.available_width() - 8.0),
                    );
                });

                // 필터링
                let query_lower = self.search_query.trim().to_lowercase();
                let filtered_indices: Vec<usize> = self
                    .fonts
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        if self.hangul_only && !f.supports_hangul {
                            return false;
                        }
                        if !query_lower.is_empty()
                            && !f.display_name.to_lowercase().contains(&query_lower)
                        {
                            return false;
                        }
                        true
                    })
                    .map(|(i, _)| i)
                    .collect();

                if self.loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("시스템에 설치된 모든 글꼴을 스캔하는 중...");
                    });
                } else {
                    ui.label(
                        egui::RichText::new(format!(
                            "표시됨: {}개 / 전체 설치 글꼴: {}개 (행 클릭 시 즉시 적용·미리보기)",
                            filtered_indices.len(),
                            self.fonts.len()
                        ))
                        .small()
                        .weak(),
                    );
                }

                ui.separator();

                // 중앙: 가상화된 전체 글꼴 목록 + 실제 서체 예시 이미지 스트립
                let list_height = (ui.available_height() - 165.0).max(160.0);
                let sample_snapshot = self.sample_text.clone();
                let text_tint = ui.visuals().text_color();
                let mut picked_entry: Option<SystemFontEntry> = None;

                egui::ScrollArea::vertical()
                    .id_salt("system_font_picker_scroll")
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    .show_rows(ui, 42.0, filtered_indices.len(), |ui, row_range| {
                        let row_full_w = (ui.available_width() - 4.0).max(240.0);
                        for row_idx in row_range {
                            let entry = self.fonts[filtered_indices[row_idx]].clone();
                            let is_selected = current_path.as_deref() == Some(entry.path.as_path())
                                && *current_face_index == entry.face_index;

                            let row_rect_bg = if is_selected {
                                ui.visuals().selection.bg_fill.linear_multiply(0.35)
                            } else if row_idx % 2 == 0 {
                                ui.visuals().faint_bg_color
                            } else {
                                egui::Color32::TRANSPARENT
                            };

                            let frame_resp = egui::Frame::none()
                                .fill(row_rect_bg)
                                .rounding(egui::Rounding::same(5.0))
                                .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                .show(ui, |ui| {
                                    ui.set_width((row_full_w - 16.0).max(200.0));
                                    ui.set_min_height(32.0);
                                    ui.horizontal(|ui| {
                                        let name_width = 210.0_f32;
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(name_width, 32.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.set_width(name_width);
                                                let badge = if entry.supports_hangul {
                                                    egui::RichText::new("[한]")
                                                        .small()
                                                        .color(egui::Color32::from_rgb(
                                                            56, 189, 248,
                                                        ))
                                                } else {
                                                    egui::RichText::new("[EN]").small().weak()
                                                };
                                                ui.label(badge);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&entry.display_name)
                                                            .strong(),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );

                                        if let Some(tex_id) =
                                            self.ensure_preview_texture(&entry, &sample_snapshot)
                                        {
                                            let avail_w =
                                                ui.available_width().clamp(120.0, PREVIEW_W as f32);
                                            ui.add(
                                                egui::Image::new((
                                                    tex_id,
                                                    egui::vec2(avail_w, PREVIEW_H as f32),
                                                ))
                                                .tint(text_tint),
                                            );
                                        } else {
                                            ui.label(
                                                egui::RichText::new("미리보기 생성 중...")
                                                    .small()
                                                    .weak(),
                                            );
                                        }
                                    });
                                });

                            let click_resp = ui.interact(
                                frame_resp.response.rect,
                                ui.id().with(("font_row", row_idx, entry.face_index)),
                                egui::Sense::click(),
                            );
                            if click_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if click_resp.clicked() {
                                picked_entry = Some(entry);
                            }
                        }
                    });

                if let Some(entry) = picked_entry {
                    match apply_reader_font(ctx, Some(&entry.path), entry.face_index) {
                        Ok(()) => {
                            *current_name = entry.display_name.clone();
                            *current_path = Some(entry.path.clone());
                            *current_face_index = entry.face_index;
                            outcome = FontPickerOutcome::Changed;
                        }
                        Err(err) => {
                            outcome = FontPickerOutcome::Error(err);
                        }
                    }
                }

                ui.separator();

                // 하단 대형 미리보기 (현재 선택된 reader_font + 현재 크기)
                ui.label(
                    egui::RichText::new(format!(
                        "현재 선택 미리보기: {} ({:.1} pt)",
                        current_name, *current_size
                    ))
                    .small()
                    .strong(),
                );
                egui::Frame::none()
                    .fill(ui.visuals().extreme_bg_color)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("font_big_preview_scroll")
                            .max_height(84.0)
                            .show(ui, |ui| {
                                let preview_font = egui::FontId::new(
                                    *current_size,
                                    egui::FontFamily::Name("reader_font".into()),
                                );
                                let preview_str = format!(
                                    "{}\n다람쥐 헌 쳇바퀴에 타고파. The quick brown fox jumps over the lazy dog. 0123456789",
                                    self.sample_text
                                );
                                ui.label(egui::RichText::new(preview_str).font(preview_font));
                            });
                    });

                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("적용 및 닫기").clicked() {
                        clicked_confirm = true;
                    }
                    if ui.button("취소").clicked() {
                        clicked_cancel = true;
                    }
                });
            });

        if clicked_confirm {
            self.open = false;
            self.backup_on_open = None;
            self.close_modal_cleanup();
            return FontPickerOutcome::Confirmed;
        }
        if clicked_cancel || !window_open {
            self.open = false;
            self.close_modal_cleanup();
            if let Some(backup) = self.backup_on_open.take() {
                let _ = apply_reader_font(ctx, backup.path.as_deref(), backup.face_index);
                return FontPickerOutcome::Cancelled(backup);
            }
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn test_discover_system_fonts_windows() {
        let fonts = discover_system_fonts();
        assert!(!fonts.is_empty(), "Windows 시스템 글꼴이 1개 이상 발견되어야 함");
        assert!(
            fonts.iter().any(|f| f.supports_hangul),
            "한글 지원 글꼴이 최소 1개 이상 포함되어야 함"
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_preview_all_installed_fonts_no_crash() {
        let fonts = discover_system_fonts();
        let sample = "가나다라마바사 ABCabc 12345";
        let mut rendered = 0usize;
        for f in &fonts {
            let img = rasterize_sample_from_path(&f.path, f.face_index, sample);
            assert_eq!(img.size, [PREVIEW_W, PREVIEW_H]);
            rendered += 1;
        }
        println!("Stress-tested {} installed Windows fonts with lazy ab_glyph (0 crashes)", rendered);
        assert!(rendered > 0);
    }
}
