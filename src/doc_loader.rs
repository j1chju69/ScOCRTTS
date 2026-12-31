// =========================================================================
// 문서 및 전자책 로더, 발음 사전(XML) 파서, OS 네이티브 파일 선택 대화상자
// =========================================================================

use std::path::PathBuf;

pub mod document_loader {
    use regex::Regex;
    use std::collections::HashMap;
    use std::io::Read;
    use std::path::{Path, PathBuf};

    pub struct BookChapter {
        pub title: String,
        pub content: String,
    }

    /// 파일명에서 연속된 숫자를 '#'으로 치환한 패턴을 반환합니다. (예: "text01" -> "text#")
    pub fn numeric_pattern(stem: &str) -> Option<String> {
        let mut pat = String::with_capacity(stem.len());
        let mut has_digit = false;
        let mut in_digit = false;
        for ch in stem.chars() {
            if ch.is_ascii_digit() {
                has_digit = true;
                if !in_digit {
                    pat.push('#');
                    in_digit = true;
                }
            } else {
                in_digit = false;
                for lc in ch.to_lowercase() {
                    pat.push(lc);
                }
            }
        }
        if has_digit {
            Some(pat)
        } else {
            None
        }
    }

    /// 자연 정렬 비교 (숫자 구간은 정수 값으로 비교: text2 < text10)
    pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
        let mut ia = a.chars().peekable();
        let mut ib = b.chars().peekable();
        loop {
            match (ia.peek(), ib.peek()) {
                (None, None) => return std::cmp::Ordering::Equal,
                (None, Some(_)) => return std::cmp::Ordering::Less,
                (Some(_), None) => return std::cmp::Ordering::Greater,
                (Some(&ca), Some(&cb)) => {
                    if ca.is_ascii_digit() && cb.is_ascii_digit() {
                        let mut na = String::new();
                        while let Some(&c) = ia.peek() {
                            if c.is_ascii_digit() {
                                na.push(c);
                                ia.next();
                            } else {
                                break;
                            }
                        }
                        let mut nb = String::new();
                        while let Some(&c) = ib.peek() {
                            if c.is_ascii_digit() {
                                nb.push(c);
                                ib.next();
                            } else {
                                break;
                            }
                        }
                        let va = na.parse::<u128>().unwrap_or(0);
                        let vb = nb.parse::<u128>().unwrap_or(0);
                        let ord = va.cmp(&vb).then_with(|| na.len().cmp(&nb.len()));
                        if ord != std::cmp::Ordering::Equal {
                            return ord;
                        }
                    } else {
                        let la = ca.to_lowercase().to_string();
                        let lb = cb.to_lowercase().to_string();
                        ia.next();
                        ib.next();
                        let ord = la.cmp(&lb);
                        if ord != std::cmp::Ordering::Equal {
                            return ord;
                        }
                    }
                }
            }
        }
    }

    /// 같은 폴더 안에서 현재 파일과 유사한 이름 패턴을 가진 이전(-1) 또는 다음(+1) 순번 파일을 찾습니다.
    pub fn find_adjacent_sequential_file(current: &Path, step: isize) -> Option<PathBuf> {
        let parent = current.parent()?;
        let cur_ext = current
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let cur_stem = current.file_stem()?.to_str()?;
        let cur_pattern = numeric_pattern(cur_stem)?;
        let cur_name_lower = current.file_name()?.to_str()?.to_lowercase();

        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        let entries = std::fs::read_dir(parent).ok()?;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext != cur_ext {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if numeric_pattern(stem).as_deref() == Some(cur_pattern.as_str()) {
                if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                    candidates.push((fname.to_string(), p));
                }
            }
        }

        candidates.sort_by(|a, b| natural_cmp(&a.0, &b.0));

        let cur_idx = candidates
            .iter()
            .position(|(name, _)| name.to_lowercase() == cur_name_lower)?;
        let target_idx = cur_idx.checked_add_signed(step)?;
        candidates.get(target_idx).map(|(_, p)| p.clone())
    }

    pub fn find_prev_sequential_file(current: &Path) -> Option<PathBuf> {
        find_adjacent_sequential_file(current, -1)
    }

    pub fn find_next_sequential_file(current: &Path) -> Option<PathBuf> {
        find_adjacent_sequential_file(current, 1)
    }

    pub struct LoadedDocument {
        pub title: String,
        pub encoding_name: String,
        pub chapters: Vec<BookChapter>,
    }

    pub fn load_file(path: &Path) -> Result<LoadedDocument, String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("문서")
            .to_string();

        match ext.as_str() {
            "pdf" => {
                let text = load_pdf(path)?;
                Ok(LoadedDocument {
                    title: fallback_title,
                    encoding_name: "PDF".to_string(),
                    chapters: vec![BookChapter {
                        title: "전체 본문".to_string(),
                        content: text,
                    }],
                })
            }
            "epub" => load_epub(path, &fallback_title),
            "mobi" | "prc" | "azw" => load_mobi(path, &fallback_title),
            "html" | "htm" => {
                let (raw, enc_name) = load_text(path)?;
                let text = html_to_plain_text(&raw);
                Ok(LoadedDocument {
                    title: fallback_title,
                    encoding_name: enc_name.to_string(),
                    chapters: vec![BookChapter {
                        title: "전체 본문".to_string(),
                        content: text,
                    }],
                })
            }
            _ => {
                let (text, enc_name) = load_text(path)?;
                Ok(LoadedDocument {
                    title: fallback_title,
                    encoding_name: enc_name.to_string(),
                    chapters: vec![BookChapter {
                        title: "전체 본문".to_string(),
                        content: text,
                    }],
                })
            }
        }
    }

    fn load_pdf(path: &Path) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("PDF 파일 읽기 실패: {}", e))?;

        let extracted = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes));

        match extracted {
            Ok(Ok(text)) => {
                let cleaned = text.replace("\r\n", "\n").trim().to_string();
                let meaningful_chars = cleaned.chars().filter(|c| !c.is_whitespace()).count();
                if meaningful_chars < 20 {
                    Err("PDF_NEEDS_OCR".to_string())
                } else {
                    Ok(cleaned)
                }
            }
            Ok(Err(_e)) => {
                #[cfg(windows)]
                {
                    Err("PDF_NEEDS_OCR".to_string())
                }
                #[cfg(not(windows))]
                {
                    Err(format!("PDF 텍스트 추출 실패: {}", _e))
                }
            }
            Err(_) => {
                #[cfg(windows)]
                {
                    Err("PDF_NEEDS_OCR".to_string())
                }
                #[cfg(not(windows))]
                {
                    Err("PDF 분석 중 오류가 발생했습니다. (지원되지 않는 PDF 구조일 수 있습니다)"
                        .to_string())
                }
            }
        }
    }

    fn load_text(path: &Path) -> Result<(String, &'static str), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("텍스트 파일 읽기 실패: {}", e))?;
        Ok(decode_text_bytes(&bytes))
    }

    pub fn decode_text_bytes(bytes: &[u8]) -> (String, &'static str) {
        if bytes.starts_with(&[0xFF, 0xFE]) {
            let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
            return (cow.into_owned().replace("\r\n", "\n"), "UTF-16 LE");
        }
        if bytes.starts_with(&[0xFE, 0xFF]) {
            let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
            return (cow.into_owned().replace("\r\n", "\n"), "UTF-16 BE");
        }
        if let Some(utf8_slice) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            if let Ok(s) = std::str::from_utf8(utf8_slice) {
                return (s.replace("\r\n", "\n"), "UTF-8 BOM");
            }
        }
        if let Ok(s) = std::str::from_utf8(bytes) {
            return (s.replace("\r\n", "\n"), "UTF-8");
        }
        let (cow, _, _) = encoding_rs::EUC_KR.decode(bytes);
        (cow.into_owned().replace("\r\n", "\n"), "CP949 / EUC-KR")
    }

    // ---------------------------------------------------------------------
    // EPUB 파서 (zip + roxmltree 순수 Rust 구현)
    // ---------------------------------------------------------------------
    fn load_epub(path: &Path, fallback_title: &str) -> Result<LoadedDocument, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("EPUB 파일 열기 실패: {}", e))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("EPUB 압축 해제 실패: {}", e))?;

        let mut book_title = fallback_title.to_string();
        let mut spine_paths: Vec<String> = Vec::new();

        if let Some(container_xml) = read_zip_text(&mut archive, "META-INF/container.xml") {
            let cleaned = container_xml.trim_start_matches('\u{feff}');
            if let Ok(doc) = roxmltree::Document::parse(cleaned) {
                if let Some(opf_path) = doc
                    .descendants()
                    .find(|n| n.has_tag_name("rootfile"))
                    .and_then(|n| n.attribute("full-path"))
                    .map(|s| s.to_string())
                {
                    let opf_dir = match opf_path.rfind('/') {
                        Some(idx) => &opf_path[..=idx],
                        None => "",
                    };

                    if let Some(opf_xml) = read_zip_text(&mut archive, &opf_path) {
                        let cleaned_opf = opf_xml.trim_start_matches('\u{feff}');
                        if let Ok(opf_doc) = roxmltree::Document::parse(cleaned_opf) {
                            if let Some(t) = opf_doc
                                .descendants()
                                .find(|n| n.has_tag_name("title"))
                                .and_then(|n| n.text())
                            {
                                let t = t.trim();
                                if !t.is_empty() {
                                    book_title = t.to_string();
                                }
                            }

                            let mut manifest: HashMap<String, String> = HashMap::new();
                            for item in opf_doc.descendants().filter(|n| n.has_tag_name("item")) {
                                if let (Some(id), Some(href)) =
                                    (item.attribute("id"), item.attribute("href"))
                                {
                                    manifest.insert(id.to_string(), href.to_string());
                                }
                            }

                            for itemref in
                                opf_doc.descendants().filter(|n| n.has_tag_name("itemref"))
                            {
                                if let Some(idref) = itemref.attribute("idref") {
                                    if let Some(href) = manifest.get(idref) {
                                        let decoded_href = percent_decode(href);
                                        let full = normalize_zip_path(opf_dir, &decoded_href);
                                        spine_paths.push(full);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if spine_paths.is_empty() {
            let mut names = Vec::new();
            for i in 0..archive.len() {
                if let Ok(f) = archive.by_index(i) {
                    let name = f.name().to_string();
                    let lower = name.to_ascii_lowercase();
                    if lower.ends_with(".xhtml")
                        || lower.ends_with(".html")
                        || lower.ends_with(".htm")
                    {
                        names.push(name);
                    }
                }
            }
            names.sort();
            spine_paths = names;
        }

        let mut chapters = Vec::new();
        for (idx, entry_path) in spine_paths.iter().enumerate() {
            let Some(html) = read_zip_text(&mut archive, entry_path) else {
                continue;
            };
            let text = html_to_plain_text(&html);
            if text.is_empty() {
                continue;
            }
            let ch_title =
                extract_html_heading(&html).unwrap_or_else(|| format!("챕터 {}", idx + 1));
            chapters.push(BookChapter {
                title: ch_title,
                content: text,
            });
        }

        if chapters.is_empty() {
            return Err(
                "EPUB에서 읽을 수 있는 텍스트를 찾지 못했습니다. (DRM 보호 파일일 수 있습니다)"
                    .to_string(),
            );
        }

        Ok(LoadedDocument {
            title: book_title,
            encoding_name: "EPUB / UTF-8".to_string(),
            chapters,
        })
    }

    fn read_zip_text<R: Read + std::io::Seek>(
        archive: &mut zip::ZipArchive<R>,
        target_path: &str,
    ) -> Option<String> {
        let mut buf = Vec::new();
        if let Ok(mut f) = archive.by_name(target_path) {
            if f.read_to_end(&mut buf).is_ok() {
                return Some(decode_text_bytes(&buf).0);
            }
        }
        let target_norm = target_path.replace('\\', "/").to_ascii_lowercase();
        let mut found_idx = None;
        for i in 0..archive.len() {
            if let Ok(f) = archive.by_index(i) {
                if f.name().replace('\\', "/").to_ascii_lowercase() == target_norm {
                    found_idx = Some(i);
                    break;
                }
            }
        }
        if let Some(i) = found_idx {
            buf.clear();
            if let Ok(mut f) = archive.by_index(i) {
                if f.read_to_end(&mut buf).is_ok() {
                    return Some(decode_text_bytes(&buf).0);
                }
            }
        }
        None
    }

    fn normalize_zip_path(base_dir: &str, rel_href: &str) -> String {
        let clean_href = rel_href.split('#').next().unwrap_or(rel_href);
        let combined = if base_dir.is_empty() || clean_href.starts_with('/') {
            clean_href.trim_start_matches('/').to_string()
        } else {
            format!("{}{}", base_dir, clean_href)
        };

        let mut parts: Vec<&str> = Vec::new();
        let normalized = combined.replace('\\', "/");
        for seg in normalized.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        parts.join("/")
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                        out.push(val);
                        i += 3;
                        continue;
                    }
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    // ---------------------------------------------------------------------
    // MOBI / AZW / PRC 파서 (mobi 크레이트 사용)
    // ---------------------------------------------------------------------
    fn load_mobi(path: &Path, fallback_title: &str) -> Result<LoadedDocument, String> {
        let path_owned = path.to_path_buf();
        let parsed = std::panic::catch_unwind(move || mobi::Mobi::from_path(&path_owned));

        let book = match parsed {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => return Err(format!("MOBI 파일 열기 실패: {:?}", e)),
            Err(_) => {
                return Err(
                    "MOBI 파일 분석 중 오류가 발생했습니다. (DRM 보호 또는 손상된 파일일 수 있습니다)"
                        .to_string(),
                )
            }
        };

        let raw_title = book.title();
        let book_title = if raw_title.trim().is_empty() {
            fallback_title.to_string()
        } else {
            raw_title.trim().to_string()
        };

        let raw_html = book.content_as_string_lossy();
        if raw_html.trim().is_empty() {
            return Err(
                "MOBI 파일에서 텍스트를 추출하지 못했습니다. (DRM이 적용된 전자책일 수 있습니다)"
                    .to_string(),
            );
        }

        let pb_re = Regex::new(r"(?i)<mbp:pagebreak[^>]*/?>").unwrap();
        let raw_sections: Vec<&str> = pb_re.split(&raw_html).collect();

        let mut chapters = Vec::new();
        for section in raw_sections {
            let text = html_to_plain_text(section);
            if text.is_empty() {
                continue;
            }
            let title = extract_html_heading(section)
                .unwrap_or_else(|| format!("섹션 {}", chapters.len() + 1));

            if text.chars().count() > 25_000 {
                let sub_parts = split_long_text(&text, 15_000);
                for (sub_i, part) in sub_parts.into_iter().enumerate() {
                    chapters.push(BookChapter {
                        title: format!("{} ({})", title, sub_i + 1),
                        content: part,
                    });
                }
            } else {
                chapters.push(BookChapter {
                    title,
                    content: text,
                });
            }
        }

        if chapters.is_empty() {
            return Err("MOBI 파일에서 읽을 수 있는 본문을 찾지 못했습니다.".to_string());
        }

        Ok(LoadedDocument {
            title: book_title,
            encoding_name: "MOBI".to_string(),
            chapters,
        })
    }

    fn split_long_text(text: &str, max_chars: usize) -> Vec<String> {
        let mut chunks = Vec::new();
        let mut current = String::new();
        let mut current_len = 0usize;

        for para in text.split("\n\n") {
            let para_len = para.chars().count();
            if current_len > 0 && current_len + para_len > max_chars {
                chunks.push(current.trim().to_string());
                current = String::new();
                current_len = 0;
            }
            if !current.is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(para);
            current_len += para_len + 2;
        }
        if !current.trim().is_empty() {
            chunks.push(current.trim().to_string());
        }
        chunks
    }

    fn extract_html_heading(html: &str) -> Option<String> {
        let heading_re =
            Regex::new(r"(?is)<(?:h1|h2|h3|title)[^>]*>(.*?)</(?:h1|h2|h3|title)>").ok()?;
        for cap in heading_re.captures_iter(html) {
            if let Some(m) = cap.get(1) {
                let clean = html_to_plain_text(m.as_str())
                    .replace('\n', " ")
                    .trim()
                    .to_string();
                if !clean.is_empty() && clean.chars().count() <= 60 {
                    return Some(clean);
                }
            }
        }
        None
    }

    fn html_to_plain_text(html: &str) -> String {
        let strip_blocks =
            Regex::new(r"(?is)<(head|style|script)[^>]*>.*?</(head|style|script)>").unwrap();
        let s = strip_blocks.replace_all(html, "");

        let br_re = Regex::new(r"(?i)<br\s*/?>").unwrap();
        let s = br_re.replace_all(&s, "\n");

        let block_re = Regex::new(
            r"(?i)</?(?:p|div|h[1-6]|li|tr|blockquote|section|article|header|footer|hr|pre)[^>]*>",
        )
        .unwrap();
        let s = block_re.replace_all(&s, "\n");

        let tag_re = Regex::new(r"(?s)<[^>]*>").unwrap();
        let s = tag_re.replace_all(&s, "");

        let decoded = decode_html_entities(&s);

        let mut lines = Vec::new();
        let mut blank_count = 0usize;
        for raw_line in decoded.lines() {
            let trimmed: String = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
            if trimmed.is_empty() {
                blank_count += 1;
                if blank_count == 1 && !lines.is_empty() {
                    lines.push(String::new());
                }
            } else {
                blank_count = 0;
                lines.push(trimmed);
            }
        }

        lines.join("\n").trim().to_string()
    }

    fn decode_html_entities(input: &str) -> String {
        let mut result = String::with_capacity(input.len());
        let mut rest = input;

        while let Some(amp_pos) = rest.find('&') {
            result.push_str(&rest[..amp_pos]);
            let after_amp = &rest[amp_pos + 1..];
            if let Some(semi_pos) = after_amp.find(';') {
                if semi_pos > 0 && semi_pos <= 12 {
                    let entity = &after_amp[..semi_pos];
                    if let Some(decoded) = decode_single_entity(entity) {
                        result.push_str(&decoded);
                        rest = &after_amp[semi_pos + 1..];
                        continue;
                    }
                }
            }
            result.push('&');
            rest = after_amp;
        }
        result.push_str(rest);
        result
    }

    fn decode_single_entity(entity: &str) -> Option<String> {
        if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
            let code = u32::from_str_radix(hex, 16).ok()?;
            return char::from_u32(code).map(|c| c.to_string());
        }
        if let Some(dec) = entity.strip_prefix('#') {
            let code = dec.parse::<u32>().ok()?;
            return char::from_u32(code).map(|c| c.to_string());
        }
        let s = match entity {
            "nbsp" => " ",
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            "mdash" => "—",
            "ndash" => "–",
            "hellip" => "…",
            "lsquo" => "‘",
            "rsquo" => "’",
            "ldquo" => "“",
            "rdquo" => "”",
            "middot" => "·",
            "copy" => "©",
            "trade" => "™",
            _ => return None,
        };
        Some(s.to_string())
    }
}

// =========================================================================
// TextAloud 발음 사전 (XML) 파서 및 텍스트 변환기
// =========================================================================

pub mod pronunciation_dict {
    use regex::{NoExpand, Regex, RegexBuilder};
    use std::path::Path;

    struct DictEntry {
        sequence: i32,
        regex: Regex,
        replacement: String,
    }

    pub struct PronunciationDict {
        pub name: String,
        entries: Vec<DictEntry>,
    }

    impl PronunciationDict {
        pub fn load_from_file(path: &Path) -> Result<Self, String> {
            let raw_bytes =
                std::fs::read(path).map_err(|e| format!("사전 파일 읽기 실패: {}", e))?;
            let xml_content = decode_xml_bytes(&raw_bytes)?;
            let xml_content = xml_content.trim_start_matches('\u{feff}');

            let doc = roxmltree::Document::parse(xml_content)
                .map_err(|e| format!("XML 파싱 실패: {}", e))?;

            let mut dict_names = Vec::new();
            let mut entries = Vec::new();

            for dict_node in doc.descendants().filter(|n| n.has_tag_name("Dictionary")) {
                if !child_text(dict_node, "Enabled")
                    .map(|s| s.eq_ignore_ascii_case("true"))
                    .unwrap_or(true)
                {
                    continue;
                }

                if let Some(name) = child_text(dict_node, "Name") {
                    if !name.is_empty() {
                        dict_names.push(name.to_string());
                    }
                }

                if let Some(entries_node) =
                    dict_node.children().find(|n| n.has_tag_name("Entries"))
                {
                    for entry_node in entries_node.children().filter(|n| n.has_tag_name("Entry")) {
                        let enabled = child_text(entry_node, "Enabled")
                            .map(|s| s.eq_ignore_ascii_case("true"))
                            .unwrap_or(true);
                        if !enabled {
                            continue;
                        }

                        let Some(match_str) = child_text(entry_node, "MatchString") else {
                            continue;
                        };
                        if match_str.is_empty() {
                            continue;
                        }

                        let pron_str = child_text(entry_node, "PronunciationString")
                            .unwrap_or("")
                            .to_string();

                        let sequence: i32 = child_text(entry_node, "Sequence")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);

                        let match_option: i32 = child_text(entry_node, "MatchOption")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);

                        let boundary_opt: i32 = child_text(entry_node, "WordBoundaryOption")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);

                        let case_sensitive = child_text(entry_node, "CaseSensitive")
                            .map(|s| s.eq_ignore_ascii_case("true"))
                            .unwrap_or(false);

                        let core_pattern = if match_option == 1 {
                            match_str.to_string()
                        } else {
                            regex::escape(match_str)
                        };

                        let pattern = match boundary_opt {
                            0 => format!(r"\b{}\b", core_pattern),
                            1 => format!(r"\b{}", core_pattern),
                            2 => format!(r"{}\b", core_pattern),
                            _ => core_pattern,
                        };

                        if let Ok(re) = RegexBuilder::new(&pattern)
                            .case_insensitive(!case_sensitive)
                            .build()
                        {
                            entries.push(DictEntry {
                                sequence,
                                regex: re,
                                replacement: pron_str,
                            });
                        }
                    }
                }
            }

            entries.sort_by_key(|e| e.sequence);

            let name = if dict_names.is_empty() {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Dictionary")
                    .to_string()
            } else {
                dict_names.join(", ")
            };

            Ok(Self { name, entries })
        }

        pub fn len(&self) -> usize {
            self.entries.len()
        }

        pub fn apply(&self, text: &str) -> String {
            let mut result = text.to_string();
            for entry in &self.entries {
                result = entry
                    .regex
                    .replace_all(&result, NoExpand(&entry.replacement))
                    .into_owned();
            }
            result
        }
    }

    fn decode_xml_bytes(bytes: &[u8]) -> Result<String, String> {
        if bytes.starts_with(&[0xFF, 0xFE]) {
            let u16s: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16(&u16s).map_err(|e| format!("UTF-16LE 디코딩 실패: {}", e));
        }
        if bytes.starts_with(&[0xFE, 0xFF]) {
            let u16s: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16(&u16s).map_err(|e| format!("UTF-16BE 디코딩 실패: {}", e));
        }
        String::from_utf8(bytes.to_vec()).map_err(|e| format!("UTF-8 디코딩 실패: {}", e))
    }

    fn child_text<'a, 'input>(node: roxmltree::Node<'a, 'input>, tag: &str) -> Option<&'a str> {
        node.children()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
    }
}

// =========================================================================
// OS 네이티브 파일 선택 대화상자 (windows 크레이트 직접 사용)
// =========================================================================

#[cfg(windows)]
fn pick_file_with_filter(filter_str: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut filter: Vec<u16> = filter_str.encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];

    let mut ofn = OPENFILENAMEW::default();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = PCWSTR(filter.as_mut_ptr());
    ofn.lpstrFile = PWSTR(file_buf.as_mut_ptr());
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if ok {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let os_str = OsString::from_wide(&file_buf[..len]);
        Some(PathBuf::from(os_str))
    } else {
        None
    }
}

#[cfg(windows)]
pub fn pick_xml_file() -> Option<PathBuf> {
    pick_file_with_filter("TextAloud 발음 사전 (*.xml)\0*.xml\0모든 파일 (*.*)\0*.*\0\0")
}

#[cfg(windows)]
pub fn pick_document_file() -> Option<PathBuf> {
    pick_file_with_filter(
        "모든 지원 문서 및 전자책 (*.txt;*.pdf;*.epub;*.mobi;*.azw;*.prc;*.html;*.htm;*.md)\0*.txt;*.pdf;*.epub;*.mobi;*.azw;*.prc;*.html;*.htm;*.md\0전자책 파일 (*.epub;*.mobi;*.azw;*.prc)\0*.epub;*.mobi;*.azw;*.prc\0텍스트 및 PDF (*.txt;*.pdf)\0*.txt;*.pdf\0모든 파일 (*.*)\0*.*\0\0",
    )
}

#[cfg(windows)]
pub fn pick_save_audio_file(default_stem: Option<&str>) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut filter: Vec<u16> = "MP3 오디오 파일 (*.mp3)\0*.mp3\0FLAC 무손실 오디오 (*.flac)\0*.flac\0WAV 오디오 파일 (*.wav)\0*.wav\0모든 지원 오디오 (*.mp3;*.flac;*.wav)\0*.mp3;*.flac;*.wav\0\0"
        .encode_utf16()
        .collect();
    let mut def_ext: Vec<u16> = "mp3\0".encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];

    let sanitized_stem: String = default_stem
        .map(|s| {
            s.chars()
                .map(|c| match c {
                    '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                    _ => c,
                })
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "output".to_string());
    let default_name: Vec<u16> = sanitized_stem.encode_utf16().collect();
    let copy_len = default_name.len().min(file_buf.len() - 1);
    file_buf[..copy_len].copy_from_slice(&default_name[..copy_len]);

    let mut ofn = OPENFILENAMEW::default();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = PCWSTR(filter.as_mut_ptr());
    ofn.nFilterIndex = 1; // 기본 선택: MP3
    ofn.lpstrFile = PWSTR(file_buf.as_mut_ptr());
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrDefExt = PCWSTR(def_ext.as_mut_ptr());
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetSaveFileNameW(&mut ofn).as_bool() };
    if ok {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let os_str = OsString::from_wide(&file_buf[..len]);
        let mut path = PathBuf::from(os_str);

        // 확장자가 없거나 필터와 맞추기 위해 nFilterIndex에 따라 기본 확장자 보정
        let known_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| matches!(s.to_ascii_lowercase().as_str(), "mp3" | "flac" | "wav"))
            .unwrap_or(false);
        if !known_ext {
            let ext = match ofn.nFilterIndex {
                1 => "mp3",
                2 => "flac",
                3 => "wav",
                _ => "mp3",
            };
            path.set_extension(ext);
        }
        Some(path)
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn pick_xml_file() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn pick_document_file() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
pub fn pick_save_audio_file(_default_stem: Option<&str>) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::document_loader::{decode_text_bytes, natural_cmp, numeric_pattern};
    use std::cmp::Ordering;

    #[test]
    fn test_numeric_pattern_and_natural_cmp() {
        assert_eq!(numeric_pattern("book01"), Some("book#".to_string()));
        assert_eq!(numeric_pattern("ch_02_p10"), Some("ch_#_p#".to_string()));
        assert_eq!(numeric_pattern("readme"), None);

        assert_eq!(natural_cmp("text2.txt", "text10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("file01.txt", "file1.txt"), Ordering::Greater);
        assert_eq!(natural_cmp("abc.txt", "ABC.txt"), Ordering::Equal);
    }

    #[test]
    fn test_decode_text_bytes() {
        let (s, enc) = decode_text_bytes(&[0xEF, 0xBB, 0xBF, b'h', b'i']);
        assert_eq!(s, "hi");
        assert_eq!(enc, "UTF-8 BOM");

        let (s, enc) = decode_text_bytes("안녕하세요\r\n".as_bytes());
        assert_eq!(s, "안녕하세요\n");
        assert_eq!(enc, "UTF-8");

        let (s, enc) = decode_text_bytes(&[0xFF, 0xFE, b'A', 0x00, b'B', 0x00]);
        assert_eq!(s, "AB");
        assert_eq!(enc, "UTF-16 LE");
    }
}
