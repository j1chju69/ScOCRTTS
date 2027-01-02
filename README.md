# ScOCRTTS v1.3.0

**Produced by Chun Jong-Un**

Windows 화면 영역 OCR과 다중 TTS 음성(32비트 SAPI5 / NeoSpeech / Natural / Online / OneCore)을 결합한 Rust(`egui`/`eframe`) 기반 데스크톱 리더 애플리케이션입니다.

## 다운로드

- 릴리스 페이지: [GitHub Releases (v1.3.0)](https://github.com/j1chju69/ScOCRTTS/releases/tag/v1.3.0)
- 실행 파일: [ScOCRTTS.exe (Windows 32-bit, 3.12 MB)](https://github.com/j1chju69/ScOCRTTS/releases/download/v1.3.0/ScOCRTTS.exe)
- 발음 사전: [My Dictionary.xml (48.9 KB)](https://github.com/j1chju69/ScOCRTTS/releases/download/v1.3.0/My.Dictionary.xml) *(내려받을 때 `My.Dictionary.xml`로 저장되면 `My Dictionary.xml`로 이름을 바꿔 `ScOCRTTS.exe`와 같은 폴더에 두면 자동 로드됩니다.)*

> 32비트 SAPI5 음성(`VW Junwoo`, `VW Yumi` 등) 호환을 위해 `i686-pc-windows-msvc` / `LARGE_ADDRESS_AWARE` 포터블 실행 파일로 제공됩니다.

## 스크린샷

| 다크 모드 (Dark Mode) | 라이트 모드 (Light Mode) |
| :---: | :---: |
| ![ScOCRTTS Dark Mode](docs/preview_dark.png) | ![ScOCRTTS Light Mode](docs/preview_light.png) |

## 주요 기능

- **멀티모니터 화면 영역 캡처 및 OCR (`Ctrl+Shift+S`)**: 듀얼/트리플 확장 데스크탑 전체 영역을 캡처(음수 좌표·타일 분할 지원)하고 Windows 내장 OCR로 즉시 텍스트를 추출합니다.
- **스캔/이미지 PDF 좌우 분할 지연 OCR**: 전체 페이지를 미리 변환하지 않고 현재 페이지만 좌측 원본 이미지 / 우측 OCR 텍스트로 표시하며, 좌측 이미지에서 원하는 영역만 드래그해 부분 OCR로 읽을 수 있습니다.
- **다양한 문서 및 전자책 지원**: `TXT`, `PDF`, `EPUB`, `MOBI`, `HTML`, `MD` 파일과 다중 챕터 네비게이션, TextAloud XML 발음 사전을 지원합니다.
- **32비트 SAPI5 + OneCore TTS**: `WOW6432Node`의 32비트 NeoSpeech 음성(`VW Junwoo`, `VW Yumi` 등)을 포함해 SAPI5, Natural/Online, OneCore 음성을 모두 지원합니다.
- **사운드 출력 장치 선택**: Windows 기본 출력 장치를 바꾸지 않고도 앱 내에서 HDMI, Realtek, USB-DAC 등 원하는 출력 장치를 선택·새로고침·저장할 수 있으며, 재생 중 전환 및 오디오 파일 저장 후 자동 복원을 지원합니다.
- **오디오 파일 다중 형식 저장**: `MP3`(청크 스트리밍 LAME 인코딩), `FLAC`(무손실), `WAV` 저장을 지원합니다. NeoSpeech 등 단일 인스턴스 엔진 호환을 위해 단일 `SpVoice`를 재사용합니다.
- **Windows 전체 글꼴 선택기 및 UI 편의성**: 설치된 모든 글꼴 실시간 미리보기(저메모리 지연 로딩) 및 `8~120pt` 크기 직접 지정, 다크/라이트 컬러 테마, 창 위치/크기 자동 기억, 시스템 트레이 및 전역 단축키(`Ctrl+Shift+S/P/X`)를 제공합니다.

## 빌드 및 테스트

32비트 SAPI5 음성(`VW Junwoo`, `VW Yumi` 등)을 모두 인식하기 위해 `.cargo/config.toml`에서 기본 빌드 타깃이 `i686-pc-windows-msvc`로 설정되어 있습니다.

```powershell
# 32비트 Windows 타깃 설치 (최초 1회)
rustup target add i686-pc-windows-msvc

# 테스트 실행
cargo test -- --nocapture

# 릴리스 빌드 (target\i686-pc-windows-msvc\release\screen_ocr_tts.exe)
cargo build --release
```

> `build.rs`는 32비트 x86 빌드 시 `/LARGEADDRESSAWARE` 링커 옵션과 `assets/icon.ico` 리소스를 적용합니다.

## 모듈 구조

```text
src/
├── main.rs          # egui/eframe UI, PDF 분할/영역 OCR 화면, 오디오/폰트/트레이 연동
├── tts.rs           # 32비트 SAPI5 + OneCore 워커, 출력 장치 라우팅, 단일 SpVoice 파일 저장
├── audio_export.rs  # WAV 파싱 및 MP3(LAME 청크 스트리밍) / FLAC 인코딩
├── capture.rs       # 멀티모니터 확장 데스크탑 GDI 캡처 및 타일 분할
├── ocr.rs           # 페이지별 지연 PDF 렌더링, 이미지 캐시 및 영역 OCR 워커
├── fonts.rs         # Windows 설치 글꼴 스캔 및 ab_glyph 지연 미리보기 워커
├── doc_loader.rs    # TXT/PDF/EPUB/MOBI/HTML 로더, XML 발음 사전, 네이티브 파일 대화상자
├── config.rs        # ScOCRTTS.ini 설정 저장/복원 (음성, 출력 장치, 글꼴, 창 위치/크기 등)
├── theme.rs         # 다크/라이트 컬러 팔레트, 로고 및 벡터 아이콘
└── tray.rs          # 시스템 트레이 아이콘, 전역 단축키, 오버레이 창 배치
```
