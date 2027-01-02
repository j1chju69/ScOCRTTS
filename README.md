# ScOCRTTS v1.3.0

**Produced by Chun Jong-Un**

Windows 화면 영역 OCR과 다중 TTS 음성(32비트 SAPI5 / NeoSpeech / Natural / Online / OneCore)을 결합한 Rust(`egui`/`eframe`) 기반 데스크톱 리더 애플리케이션입니다.

## 소개 및 사용 안내

- 기능 구상, 화면 design, coding, 수정 등에 가장 많은 시간이 들어간 application입니다. text, pdf, epub, mobi 형식 등의 문서파일을 읽어 들인 다음, 혹은 스크린(특히 web surfing을 하시던 도중 web page들)의 특정 부분을 사각형으로 선택한 다음에 Windows에 내장된 OCR 및 TTS 기능을 빌려서 소리 내어 읽어주는 프로그램입니다.
- 특히 크기가 큰 pdf 파일이나 긴 text file의 경우 기존의 book reader 프로그램에서는 OCR로 인식한 다음에 TTS 프로그램으로 읽으려면 시간이 오래 걸리는 경우가 많았습니다. ScOCRTTS에서는 큰 pdf 파일도 일단 loading을 한 다음에 **‘분할 OCR 보기’**를 선택하면 좌측에는 읽어 들인 페이지의 화면을 보여주는데, 이 때에 **‘영역 선택 OCR’** 기능을 이용해서 자신이 원하시는 부분만 사각형으로 선택하여 OCR 텍스트로 인식한 다음에 소리 내어 읽을 수 있기 때문에 책을 읽을 때에 획기적으로 시간을 단축할 수 있고, 편하게 사용하실 수 있습니다.
- 함께 첨부된 `My Dictionary.xml` 파일의 경우 제 직업과 관련되어 주로 Neurology 관련 의학논문을 읽을 때, 의학논문의 특성상 약자가 많아 제대로 발음되지 않는 점을 개선하기 위하여 만든 사전 파일입니다. 상용으로 판매되는 TextAloud라는 프로그램용의 발음사전 파일과 호환되는 형식으로 XML 파일로 만들어졌기 때문에, 사용하시는 분들이 자신에 맞게 자유롭게 고치셔서 사용하셔도 됩니다.
- Windows 10/11에 기본으로 내장된 음성은 한국어판의 경우 **‘Microsoft Heami Desktop(한국어)’**, **‘Microsoft Zira Desktop(영어)’** 두 가지밖에 없을 것입니다. 추가로 음성을 설치하려면 **`Windows 설정 > 시간 및 언어 > 음성`**으로 이동해 **‘음성 추가’**를 누르고 원하는 언어를 설치하시면 영어나 한국어뿐만 아니라 일본어, 중국어, 독어, 불어 등 원하시는 외국어 음성을 마음대로 골라서 추가하실 수 있습니다.
- 추가로 GitHub에서 내려받을 수 있는 공개 음성 어댑터인 [NaturalVoiceSAPIAdapter](https://github.com/gexgd0419/NaturalVoiceSAPIAdapter)의 최신 릴리스 압축 파일을 받아 `C:\Program Files` 등 고정된 영문 경로에 압축을 풉니다. 이후 폴더 내 `Installer.exe`를 실행해 32비트 및 64비트용 어댑터를 모두 등록하시면 Microsoft의 자연스러운 신경망(Neural) 음성을 연동하여 사용하실 수 있습니다.
- 출력 sound device가 하나인 경우에는 **‘출력 장치’**를 **‘시스템 기본 출력 장치’**로 맞추어도 큰 문제가 없겠지만, USB DAC를 추가로 연결하여서 기본 출력 장치가 바뀌거나, 블루투스 이어폰/헤드폰 등을 pairing하여 들으시려는 경우에는 사용자가 원하시는 sound device로 소리가 나오지 않을 수도 있으니 그 때에는 **‘출력 장치’** 항목에 들어가셔서 본인이 듣고 싶으신 출력 장치를 선택하시도록 하세요.
- Windows의 시작과 함께 시스템 트레이에 실행하여서 시스템 트레이에 상주시켜 놓고 사용하실 수도 있고, 필요할 때에만 실행하여서 책을 읽거나 스크린을 선택하여 소리 내어 읽으실 수 있습니다.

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
