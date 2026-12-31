// =========================================================================
// OS별 TTS 백엔드 (Windows: SAPI 5 + OneCore) 및 전용 워커 스레드
// =========================================================================

use crate::audio_export::{self, AudioFormat};
use eframe::egui;
use std::path::PathBuf;
use std::sync::{atomic::Ordering, Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SaveAudioOutcome {
    pub path: PathBuf,
    pub format: AudioFormat,
    pub file_bytes: u64,
    pub duration_secs: f64,
    pub warning: Option<String>,
}

/// SAPI5 `BSTR`/C 문자열 API가 NUL(`\0`)에서 텍스트를 조기 절단하지 않도록 제거합니다.
pub fn sanitize_speech_text(text: &str) -> String {
    if text.contains('\0') {
        text.replace('\0', "")
    } else {
        text.to_string()
    }
}

#[cfg(windows)]
mod tts_backend {
    use std::path::Path;
    use windows::core::{Interface, BSTR};
    use windows::Win32::Foundation::VARIANT_FALSE;
    use windows::Win32::Media::Speech::{
        ISpeechBaseStream, ISpeechFileStream, ISpeechObjectToken, ISpeechObjectTokenCategory,
        ISpeechVoice, SpFileStream, SpObjectTokenCategory, SpVoice, SpeechVoiceSpeakFlags,
        SRSEIsSpeaking, SSFMCreateForWrite, SVSFIsNotXML, SVSFPurgeBeforeSpeak, SVSFlagsAsync,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };

    pub struct VoiceItem {
        pub name: String,
        token: ISpeechObjectToken,
    }

    pub struct AudioOutputItem {
        pub id: String,
        pub name: String,
        token: ISpeechObjectToken,
    }

    pub struct SystemTts {
        voice: ISpeechVoice,
        voices: Vec<VoiceItem>,
        audio_outputs: Vec<AudioOutputItem>,
        selected_output_idx: Option<usize>,
        is_paused: bool,
    }

    impl SystemTts {
        fn enumerate_audio_outputs(voice: &ISpeechVoice) -> Vec<AudioOutputItem> {
            let mut outputs = Vec::new();
            let empty = BSTR::new();
            unsafe {
                if let Ok(tokens) = voice.GetAudioOutputs(&empty, &empty) {
                    if let Ok(count) = tokens.Count() {
                        for i in 0..count {
                            if let Ok(token) = tokens.Item(i) {
                                let name = token
                                    .GetDescription(0)
                                    .map(|b| b.to_string())
                                    .unwrap_or_else(|_| format!("Audio Output #{}", i));
                                let id = token
                                    .Id()
                                    .map(|b| b.to_string())
                                    .unwrap_or_else(|_| name.clone());
                                outputs.push(AudioOutputItem { id, name, token });
                            }
                        }
                    }
                }
            }
            outputs
        }

        pub fn new() -> Result<Self, String> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

                let voice: ISpeechVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)
                    .map_err(|e| format!("SAPI5 SpVoice 생성 실패: {}", e))?;

                let mut voices = Vec::new();
                let empty = BSTR::new();

                // 1. 표준 SAPI 5 음성 로드
                if let Ok(tokens) = voice.GetVoices(&empty, &empty) {
                    if let Ok(count) = tokens.Count() {
                        for i in 0..count {
                            if let Ok(token) = tokens.Item(i) {
                                let name = token
                                    .GetDescription(0)
                                    .map(|b| b.to_string())
                                    .unwrap_or_else(|_| format!("SAPI5 Voice #{}", i));
                                voices.push(VoiceItem {
                                    name: format!("[SAPI5] {}", name),
                                    token,
                                });
                            }
                        }
                    }
                }

                // 2. OneCore 음성 추가 로드 (Windows 10/11 기본 음성)
                if let Ok(cat) = CoCreateInstance::<_, ISpeechObjectTokenCategory>(
                    &SpObjectTokenCategory,
                    None,
                    CLSCTX_ALL,
                ) {
                    let onecore_path = BSTR::from(
                        r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech_OneCore\Voices",
                    );
                    if cat.SetId(&onecore_path, VARIANT_FALSE).is_ok() {
                        if let Ok(tokens) = cat.EnumerateTokens(&empty, &empty) {
                            if let Ok(count) = tokens.Count() {
                                for i in 0..count {
                                    if let Ok(token) = tokens.Item(i) {
                                        let name = token
                                            .GetDescription(0)
                                            .map(|b| b.to_string())
                                            .unwrap_or_else(|_| format!("OneCore Voice #{}", i));
                                        voices.push(VoiceItem {
                                            name: format!("[OneCore] {}", name),
                                            token,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                let audio_outputs = Self::enumerate_audio_outputs(&voice);

                Ok(Self {
                    voice,
                    voices,
                    audio_outputs,
                    selected_output_idx: None,
                    is_paused: false,
                })
            }
        }

        pub fn audio_output_devices(&self) -> Vec<super::AudioOutputDevice> {
            self.audio_outputs
                .iter()
                .map(|d| super::AudioOutputDevice {
                    id: d.id.clone(),
                    name: d.name.clone(),
                })
                .collect()
        }

        #[cfg(test)]
        pub fn current_audio_output_id(&self) -> Option<String> {
            unsafe {
                self.voice
                    .AudioOutput()
                    .ok()
                    .and_then(|t| t.Id().ok())
                    .map(|b| b.to_string())
            }
        }

        fn apply_audio_output(&mut self, output_idx: Option<usize>) -> Result<(), String> {
            self.selected_output_idx = output_idx.filter(|&i| i < self.audio_outputs.len());
            unsafe {
                match self.selected_output_idx {
                    Some(i) => self
                        .voice
                        .putref_AudioOutput(&self.audio_outputs[i].token)
                        .map_err(|e| format!("오디오 출력 장치 설정 실패: {}", e)),
                    None => self
                        .voice
                        .putref_AudioOutput(None)
                        .map_err(|e| format!("기본 오디오 출력 장치 복원 실패: {}", e)),
                }
            }
        }

        pub fn set_audio_output(&mut self, output_idx: Option<usize>) -> Result<(), String> {
            unsafe {
                if self.is_paused {
                    let _ = self.voice.Resume();
                    self.is_paused = false;
                }
                let stop_flags = SpeechVoiceSpeakFlags(SVSFlagsAsync.0 | SVSFPurgeBeforeSpeak.0);
                let _ = self.voice.Speak(&BSTR::new(), stop_flags);
                let _ = self.voice.WaitUntilDone(1500);
            }
            self.apply_audio_output(output_idx)
        }

        pub fn refresh_audio_outputs(&mut self) -> (Vec<super::AudioOutputDevice>, Option<usize>) {
            let prev_id = self
                .selected_output_idx
                .and_then(|i| self.audio_outputs.get(i))
                .map(|d| d.id.clone());
            self.audio_outputs = Self::enumerate_audio_outputs(&self.voice);
            let new_idx = prev_id
                .as_deref()
                .and_then(|id| self.audio_outputs.iter().position(|d| d.id == id));
            if prev_id.is_some() && new_idx.is_none() {
                let _ = self.set_audio_output(None);
            } else {
                self.selected_output_idx = new_idx;
            }
            (self.audio_output_devices(), self.selected_output_idx)
        }

        pub fn voice_names(&self) -> Vec<String> {
            self.voices.iter().map(|v| v.name.clone()).collect()
        }

        pub fn voice_name(&self, voice_idx: usize) -> String {
            self.voices
                .get(voice_idx)
                .map(|v| v.name.clone())
                .unwrap_or_else(|| format!("Voice #{}", voice_idx))
        }

        pub fn speak(
            &mut self,
            voice_idx: usize,
            rate: i32,
            volume: i32,
            text: &str,
        ) -> Result<(), String> {
            unsafe {
                if let Some(item) = self.voices.get(voice_idx) {
                    self.voice
                        .putref_Voice(&item.token)
                        .map_err(|e| format!("음성 변경 실패: {}", e))?;
                }
                if self.is_paused {
                    let _ = self.voice.Resume();
                    self.is_paused = false;
                }
                let _ = self.voice.SetRate(rate.clamp(-10, 10));
                let _ = self.voice.SetVolume(volume.clamp(0, 100));
                let clean = super::sanitize_speech_text(text);
                let flags = SpeechVoiceSpeakFlags(
                    SVSFlagsAsync.0 | SVSFPurgeBeforeSpeak.0 | SVSFIsNotXML.0,
                );
                self.voice
                    .Speak(&BSTR::from(clean.as_str()), flags)
                    .map_err(|e| format!("음성 재생 실패: {}", e))?;
                Ok(())
            }
        }

        pub fn stop(&mut self) {
            unsafe {
                let flags = SpeechVoiceSpeakFlags(SVSFlagsAsync.0 | SVSFPurgeBeforeSpeak.0);
                let _ = self.voice.Speak(&BSTR::new(), flags);
                if self.is_paused {
                    let _ = self.voice.Resume();
                    self.is_paused = false;
                }
            }
        }

        pub fn toggle_pause(&mut self) -> bool {
            unsafe {
                if self.is_paused {
                    let _ = self.voice.Resume();
                    self.is_paused = false;
                } else {
                    let (speaking, _, _) = self.reading_status();
                    if speaking {
                        let _ = self.voice.Pause();
                        self.is_paused = true;
                    }
                }
                self.is_paused
            }
        }

        pub fn reading_status(&self) -> (bool, usize, usize) {
            unsafe {
                if let Ok(status) = self.voice.Status() {
                    let speaking = status
                        .RunningState()
                        .map(|s| s == SRSEIsSpeaking)
                        .unwrap_or(false);
                    let pos = status.InputWordPosition().unwrap_or(0).max(0) as usize;
                    let len = status.InputWordLength().unwrap_or(0).max(0) as usize;
                    return (speaking, pos, len);
                }
                (false, 0, 0)
            }
        }

        pub fn save_wav(
            &mut self,
            voice_idx: usize,
            rate: i32,
            volume: i32,
            text: &str,
            path: &Path,
        ) -> Result<(), String> {
            unsafe {
                // NeoSpeech(VW Yumi/Junwoo) 등은 프로세스 내 단일 인스턴스만 허용하므로
                // 별도의 SpVoice를 생성하지 않고 기존 self.voice를 재사용합니다.
                if self.is_paused {
                    let _ = self.voice.Resume();
                    self.is_paused = false;
                }
                let stop_flags = SpeechVoiceSpeakFlags(SVSFlagsAsync.0 | SVSFPurgeBeforeSpeak.0);
                let _ = self.voice.Speak(&BSTR::new(), stop_flags);
                let _ = self.voice.WaitUntilDone(3000);

                if let Some(item) = self.voices.get(voice_idx) {
                    self.voice
                        .putref_Voice(&item.token)
                        .map_err(|e| format!("음성 설정 실패: {}", e))?;
                }
                let _ = self.voice.SetRate(rate.clamp(-10, 10));
                let _ = self.voice.SetVolume(volume.clamp(0, 100));

                let file_stream: ISpeechFileStream =
                    CoCreateInstance(&SpFileStream, None, CLSCTX_ALL)
                        .map_err(|e| format!("SpFileStream 생성 실패: {}", e))?;

                let path_str = path.to_string_lossy();
                file_stream
                    .Open(&BSTR::from(path_str.as_ref()), SSFMCreateForWrite, VARIANT_FALSE)
                    .map_err(|e| format!("WAV 파일 열기 실패: {}", e))?;

                let base_stream: ISpeechBaseStream = match file_stream.cast() {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = file_stream.Close();
                        return Err(format!("오디오 스트림 변환 실패: {}", e));
                    }
                };

                if let Err(e) = self.voice.putref_AudioOutputStream(&base_stream) {
                    let _ = file_stream.Close();
                    drop(base_stream);
                    drop(file_stream);
                    return Err(format!("출력 스트림 연결 실패: {}", e));
                }

                let clean = super::sanitize_speech_text(text);
                let flags = SpeechVoiceSpeakFlags(SVSFIsNotXML.0);
                let speak_res = self
                    .voice
                    .Speak(&BSTR::from(clean.as_str()), flags)
                    .map_err(|e| format!("WAV 음성 생성 실패: {}", e));

                let _ = self.voice.putref_AudioOutputStream(None);
                let _ = file_stream.Close();
                drop(base_stream);
                drop(file_stream);
                // SAPI5는 AudioOutputStream(None) 호출 시 AudioOutput을 기본 장치로 되돌리므로 복원
                let _ = self.apply_audio_output(self.selected_output_idx);
                speak_res?;
                Ok(())
            }
        }
    }
}

#[cfg(not(windows))]
mod tts_backend {
    use tts::{Tts, Voice};

    pub struct SystemTts {
        engine: Tts,
        voices: Vec<Voice>,
    }

    impl SystemTts {
        pub fn new() -> Result<Self, String> {
            let engine = Tts::default().map_err(|e| format!("TTS 초기화 실패: {}", e))?;
            let voices = engine.voices().unwrap_or_default();
            Ok(Self { engine, voices })
        }

        pub fn voice_names(&self) -> Vec<String> {
            self.voices.iter().map(|v| v.name()).collect()
        }

        pub fn audio_output_devices(&self) -> Vec<super::AudioOutputDevice> {
            Vec::new()
        }

        pub fn set_audio_output(&mut self, _output_idx: Option<usize>) -> Result<(), String> {
            Ok(())
        }

        pub fn refresh_audio_outputs(&mut self) -> (Vec<super::AudioOutputDevice>, Option<usize>) {
            (Vec::new(), None)
        }

        pub fn voice_name(&self, voice_idx: usize) -> String {
            self.voices
                .get(voice_idx)
                .map(|v| v.name())
                .unwrap_or_else(|| format!("Voice #{}", voice_idx))
        }

        pub fn speak(
            &mut self,
            voice_idx: usize,
            rate: i32,
            volume: i32,
            text: &str,
        ) -> Result<(), String> {
            if let Some(voice) = self.voices.get(voice_idx) {
                let _ = self.engine.set_voice(voice);
            }
            let norm_rate = (rate.clamp(-10, 10) + 10) as f32 / 20.0;
            let min_r = self.engine.min_rate();
            let max_r = self.engine.max_rate();
            let _ = self.engine.set_rate(min_r + (max_r - min_r) * norm_rate);

            let norm_vol = volume.clamp(0, 100) as f32 / 100.0;
            let min_v = self.engine.min_volume();
            let max_v = self.engine.max_volume();
            let _ = self.engine.set_volume(min_v + (max_v - min_v) * norm_vol);

            self.engine
                .speak(text, true)
                .map_err(|e| format!("음성 재생 실패: {}", e))?;
            Ok(())
        }

        pub fn stop(&mut self) {
            let _ = self.engine.stop();
        }

        pub fn toggle_pause(&mut self) -> bool {
            false
        }

        pub fn reading_status(&self) -> (bool, usize, usize) {
            (false, 0, 0)
        }

        pub fn save_wav(
            &mut self,
            _voice_idx: usize,
            _rate: i32,
            _volume: i32,
            _text: &str,
            _path: &std::path::Path,
        ) -> Result<(), String> {
            Err("WAV 파일 저장은 Windows(SAPI 5) 환경에서만 지원됩니다.".to_string())
        }
    }
}

pub enum TtsCommand {
    Speak {
        voice_idx: usize,
        rate: i32,
        volume: i32,
        text: String,
    },
    UpdateAudio {
        voice_idx: usize,
        rate: i32,
        volume: i32,
    },
    SetPreparedText(String),
    SetAudioOutput(Option<usize>),
    RefreshAudioOutputs {
        result_tx: std::sync::mpsc::Sender<(Vec<AudioOutputDevice>, Option<usize>)>,
    },
    Replay,
    TogglePause,
    Stop,
    SaveAudio {
        voice_idx: usize,
        rate: i32,
        volume: i32,
        text: String,
        path: PathBuf,
        format: AudioFormat,
        result_tx: std::sync::mpsc::Sender<Result<SaveAudioOutcome, String>>,
        ctx: egui::Context,
    },
    Shutdown,
}

#[derive(Clone)]
pub struct TtsHandle {
    tx: std::sync::mpsc::Sender<TtsCommand>,
    is_paused: Arc<std::sync::atomic::AtomicBool>,
    is_speaking: Arc<std::sync::atomic::AtomicBool>,
    has_text: Arc<std::sync::atomic::AtomicBool>,
    natural_finish: Arc<std::sync::atomic::AtomicBool>,
    word_pos_utf16: Arc<std::sync::atomic::AtomicUsize>,
    word_len_utf16: Arc<std::sync::atomic::AtomicUsize>,
}

impl TtsHandle {
    pub fn spawn(ctx: egui::Context) -> Result<(Self, Vec<String>, Vec<AudioOutputDevice>), String> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<TtsCommand>();
        let (init_tx, init_rx) =
            std::sync::mpsc::channel::<Result<(Vec<String>, Vec<AudioOutputDevice>), String>>();
        let is_paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let is_speaking = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let has_text = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let natural_finish = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let word_pos_utf16 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let word_len_utf16 = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let is_paused_worker = Arc::clone(&is_paused);
        let is_speaking_worker = Arc::clone(&is_speaking);
        let has_text_worker = Arc::clone(&has_text);
        let natural_finish_worker = Arc::clone(&natural_finish);
        let word_pos_worker = Arc::clone(&word_pos_utf16);
        let word_len_worker = Arc::clone(&word_len_utf16);

        std::thread::spawn(move || {
            let mut engine = match tts_backend::SystemTts::new() {
                Ok(e) => {
                    let names = e.voice_names();
                    let outputs = e.audio_output_devices();
                    let _ = init_tx.send(Ok((names, outputs)));
                    e
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };

            let mut cur_voice_idx: usize = 0;
            let mut cur_rate: i32 = 0;
            let mut cur_volume: i32 = 100;
            let mut last_text: String = String::new();

            let mut last_reported_pos: usize = usize::MAX;
            let mut last_reported_speaking: bool = false;
            let mut speak_grace_until: Option<std::time::Instant> = None;

            loop {
                match cmd_rx.recv_timeout(std::time::Duration::from_millis(80)) {
                    Ok(cmd) => match cmd {
                        TtsCommand::Speak {
                            voice_idx,
                            rate,
                            volume,
                            text,
                        } => {
                            cur_voice_idx = voice_idx;
                            cur_rate = rate;
                            cur_volume = volume;
                            last_text = text.clone();
                            has_text_worker.store(!last_text.trim().is_empty(), Ordering::SeqCst);
                            natural_finish_worker.store(false, Ordering::SeqCst);
                            is_paused_worker.store(false, Ordering::SeqCst);
                            is_speaking_worker.store(true, Ordering::SeqCst);
                            word_pos_worker.store(0, Ordering::SeqCst);
                            word_len_worker.store(0, Ordering::SeqCst);
                            last_reported_pos = usize::MAX;
                            last_reported_speaking = true;
                            speak_grace_until = Some(
                                std::time::Instant::now()
                                    + std::time::Duration::from_millis(350),
                            );
                            let _ = engine.speak(cur_voice_idx, cur_rate, cur_volume, &text);
                            ctx.request_repaint();
                        }
                        TtsCommand::UpdateAudio {
                            voice_idx,
                            rate,
                            volume,
                        } => {
                            cur_voice_idx = voice_idx;
                            cur_rate = rate;
                            cur_volume = volume;
                        }
                        TtsCommand::SetPreparedText(text) => {
                            last_text = text;
                            has_text_worker.store(!last_text.trim().is_empty(), Ordering::SeqCst);
                        }
                        TtsCommand::SetAudioOutput(output_idx) => {
                            natural_finish_worker.store(false, Ordering::SeqCst);
                            is_paused_worker.store(false, Ordering::SeqCst);
                            is_speaking_worker.store(false, Ordering::SeqCst);
                            word_pos_worker.store(0, Ordering::SeqCst);
                            word_len_worker.store(0, Ordering::SeqCst);
                            last_reported_pos = usize::MAX;
                            last_reported_speaking = false;
                            speak_grace_until = None;
                            let _ = engine.set_audio_output(output_idx);
                            ctx.request_repaint();
                        }
                        TtsCommand::RefreshAudioOutputs { result_tx } => {
                            let refreshed = engine.refresh_audio_outputs();
                            let _ = result_tx.send(refreshed);
                        }
                        TtsCommand::Replay => {
                            if !last_text.trim().is_empty() {
                                is_paused_worker.store(false, Ordering::SeqCst);
                                is_speaking_worker.store(true, Ordering::SeqCst);
                                word_pos_worker.store(0, Ordering::SeqCst);
                                word_len_worker.store(0, Ordering::SeqCst);
                                last_reported_pos = usize::MAX;
                                last_reported_speaking = true;
                                speak_grace_until = Some(
                                    std::time::Instant::now()
                                        + std::time::Duration::from_millis(350),
                                );
                                let _ =
                                    engine.speak(cur_voice_idx, cur_rate, cur_volume, &last_text);
                                ctx.request_repaint();
                            }
                        }
                        TtsCommand::TogglePause => {
                            let cur_paused = is_paused_worker.load(Ordering::SeqCst);
                            let cur_speaking = is_speaking_worker.load(Ordering::SeqCst);
                            if !cur_paused && !cur_speaking {
                                if !last_text.trim().is_empty() {
                                    natural_finish_worker.store(false, Ordering::SeqCst);
                                    is_paused_worker.store(false, Ordering::SeqCst);
                                    is_speaking_worker.store(true, Ordering::SeqCst);
                                    word_pos_worker.store(0, Ordering::SeqCst);
                                    word_len_worker.store(0, Ordering::SeqCst);
                                    last_reported_pos = usize::MAX;
                                    last_reported_speaking = true;
                                    speak_grace_until = Some(
                                        std::time::Instant::now()
                                            + std::time::Duration::from_millis(350),
                                    );
                                    let _ = engine.speak(
                                        cur_voice_idx,
                                        cur_rate,
                                        cur_volume,
                                        &last_text,
                                    );
                                }
                            } else {
                                if !cur_paused {
                                    let (speaking, pos, len) = engine.reading_status();
                                    if speaking {
                                        word_pos_worker.store(pos, Ordering::SeqCst);
                                        word_len_worker.store(len, Ordering::SeqCst);
                                    }
                                }
                                let paused = engine.toggle_pause();
                                is_paused_worker.store(paused, Ordering::SeqCst);
                                if !paused {
                                    speak_grace_until = Some(
                                        std::time::Instant::now()
                                            + std::time::Duration::from_millis(250),
                                    );
                                }
                            }
                            ctx.request_repaint();
                        }
                        TtsCommand::Stop => {
                            natural_finish_worker.store(false, Ordering::SeqCst);
                            is_paused_worker.store(false, Ordering::SeqCst);
                            is_speaking_worker.store(false, Ordering::SeqCst);
                            word_pos_worker.store(0, Ordering::SeqCst);
                            word_len_worker.store(0, Ordering::SeqCst);
                            last_reported_pos = usize::MAX;
                            last_reported_speaking = false;
                            speak_grace_until = None;
                            engine.stop();
                            ctx.request_repaint();
                        }
                        TtsCommand::SaveAudio {
                            voice_idx,
                            rate,
                            volume,
                            text,
                            path,
                            format,
                            result_tx,
                            ctx,
                        } => {
                            // save_wav가 self.voice 재생을 중지하고 파일 스트림으로 전환하므로
                            // 워커 상태 폴링이 natural_finish로 오판하지 않도록 먼저 초기화합니다.
                            natural_finish_worker.store(false, Ordering::SeqCst);
                            is_paused_worker.store(false, Ordering::SeqCst);
                            is_speaking_worker.store(false, Ordering::SeqCst);
                            word_pos_worker.store(0, Ordering::SeqCst);
                            word_len_worker.store(0, Ordering::SeqCst);
                            last_reported_pos = usize::MAX;
                            last_reported_speaking = false;
                            speak_grace_until = None;

                            let vname = engine.voice_name(voice_idx);
                            let clean = sanitize_speech_text(&text);
                            let text_chars = clean.chars().filter(|c| !c.is_whitespace()).count();
                            let tmp_wav = if format == AudioFormat::Wav {
                                None
                            } else {
                                Some(std::env::temp_dir().join(format!(
                                    "scocrtts_tmp_{}.wav",
                                    std::process::id()
                                )))
                            };
                            let wav_target = tmp_wav.as_deref().unwrap_or(&path);

                            let res = engine
                                .save_wav(voice_idx, rate, volume, &clean, wav_target)
                                .and_then(|()| {
                                    audio_export::convert_wav_file_to_format(
                                        wav_target, &path, format,
                                    )
                                })
                                .map_err(|e| {
                                    if e.contains("비어 있습니다") {
                                        format!(
                                            "{} (음성: '{}'). 한글 문서는 한국어 음성을 선택했는지, Online 음성은 네트워크 연결을 확인해 주세요.",
                                            e, vname
                                        )
                                    } else {
                                        e
                                    }
                                })
                                .map(|info| {
                                    let warning = if text_chars >= 20
                                        && (info.duration_secs < 0.5
                                            || (format == AudioFormat::Mp3
                                                && info.file_bytes < 2048))
                                    {
                                        Some(format!(
                                            "문서 {}자에 비해 오디오가 매우 짧습니다 ({:.2}초, {}B, 음성: '{}'). 영어 전용 음성으로 한글 문서를 저장했거나 온라인 음성이 중단되었을 수 있습니다.",
                                            text_chars, info.duration_secs, info.file_bytes, vname
                                        ))
                                    } else {
                                        None
                                    };
                                    SaveAudioOutcome {
                                        path,
                                        format,
                                        file_bytes: info.file_bytes,
                                        duration_secs: info.duration_secs,
                                        warning,
                                    }
                                });

                            if let Some(tw) = tmp_wav {
                                let _ = std::fs::remove_file(&tw);
                            }
                            let _ = result_tx.send(res);
                            ctx.request_repaint();
                        }
                        TtsCommand::Shutdown => {
                            engine.stop();
                            break;
                        }
                    },
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if !is_paused_worker.load(Ordering::SeqCst) {
                            let (speaking, pos, len) = engine.reading_status();
                            let in_grace = speak_grace_until
                                .map(|t| std::time::Instant::now() < t)
                                .unwrap_or(false);
                            if speaking {
                                speak_grace_until = None;
                                is_speaking_worker.store(true, Ordering::SeqCst);
                                word_pos_worker.store(pos, Ordering::SeqCst);
                                word_len_worker.store(len, Ordering::SeqCst);
                            } else if !in_grace {
                                let was_speaking =
                                    is_speaking_worker.swap(false, Ordering::SeqCst);
                                if was_speaking {
                                    natural_finish_worker.store(true, Ordering::SeqCst);
                                }
                            }
                            let effective_speaking = is_speaking_worker.load(Ordering::SeqCst);
                            if effective_speaking != last_reported_speaking
                                || (effective_speaking && pos != last_reported_pos)
                            {
                                last_reported_speaking = effective_speaking;
                                last_reported_pos = pos;
                                ctx.request_repaint();
                            }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        let (voice_names, audio_outputs) = init_rx
            .recv()
            .map_err(|_| "TTS 워커 스레드 초기화 응답 실패".to_string())??;

        Ok((
            Self {
                tx: cmd_tx,
                is_paused,
                is_speaking,
                has_text,
                natural_finish,
                word_pos_utf16,
                word_len_utf16,
            },
            voice_names,
            audio_outputs,
        ))
    }

    pub fn speak(&self, voice_idx: usize, rate: i32, volume: i32, text: String) {
        let _ = self.tx.send(TtsCommand::Speak {
            voice_idx,
            rate,
            volume,
            text,
        });
    }

    pub fn update_audio(&self, voice_idx: usize, rate: i32, volume: i32) {
        let _ = self.tx.send(TtsCommand::UpdateAudio {
            voice_idx,
            rate,
            volume,
        });
    }

    pub fn replay(&self) {
        let _ = self.tx.send(TtsCommand::Replay);
    }

    pub fn toggle_pause(&self) {
        let _ = self.tx.send(TtsCommand::TogglePause);
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::SeqCst)
    }

    pub fn set_prepared_text(&self, text: String) {
        let _ = self.tx.send(TtsCommand::SetPreparedText(text));
    }

    pub fn has_text(&self) -> bool {
        self.has_text.load(Ordering::SeqCst)
    }

    pub fn take_natural_finish(&self) -> bool {
        self.natural_finish.swap(false, Ordering::SeqCst)
    }

    pub fn is_speaking(&self) -> bool {
        self.is_speaking.load(Ordering::SeqCst)
    }

    pub fn reading_position(&self) -> (usize, usize) {
        (
            self.word_pos_utf16.load(Ordering::SeqCst),
            self.word_len_utf16.load(Ordering::SeqCst),
        )
    }

    pub fn stop(&self) {
        let _ = self.tx.send(TtsCommand::Stop);
    }

    pub fn set_audio_output(&self, output_idx: Option<usize>) {
        let _ = self.tx.send(TtsCommand::SetAudioOutput(output_idx));
    }

    pub fn refresh_audio_outputs(&self) -> Option<(Vec<AudioOutputDevice>, Option<usize>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.tx
            .send(TtsCommand::RefreshAudioOutputs { result_tx: tx })
            .ok()?;
        rx.recv_timeout(std::time::Duration::from_secs(3)).ok()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_audio(
        &self,
        voice_idx: usize,
        rate: i32,
        volume: i32,
        text: String,
        path: PathBuf,
        format: AudioFormat,
        result_tx: std::sync::mpsc::Sender<Result<SaveAudioOutcome, String>>,
        ctx: egui::Context,
    ) {
        let _ = self.tx.send(TtsCommand::SaveAudio {
            voice_idx,
            rate,
            volume,
            text,
            path,
            format,
            result_tx,
            ctx,
        });
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(TtsCommand::Shutdown);
    }
}

/// SAPI 5의 UTF-16 단어 오프셋을 화면의 `recognized_text` 문자 인덱스(시작, 끝)로 변환합니다.
pub fn map_spoken_utf16_to_char_range(
    recognized_text: &str,
    spoken_text: &str,
    utf16_pos: usize,
    utf16_len: usize,
) -> (usize, usize) {
    let orig_chars = recognized_text.chars().count();
    if orig_chars == 0 {
        return (0, 0);
    }

    if recognized_text == spoken_text {
        let mut u16_acc = 0usize;
        let mut start_char = orig_chars;
        let mut end_char = orig_chars;
        let target_end = utf16_pos.saturating_add(utf16_len);

        for (char_idx, ch) in recognized_text.chars().enumerate() {
            if start_char == orig_chars && u16_acc >= utf16_pos {
                start_char = char_idx;
            }
            u16_acc += ch.len_utf16();
            if end_char == orig_chars && u16_acc >= target_end {
                end_char = char_idx + 1;
                break;
            }
        }
        if start_char >= orig_chars {
            start_char = orig_chars.saturating_sub(1);
        }
        if end_char < start_char {
            end_char = (start_char + 1).min(orig_chars);
        }
        (start_char, end_char.min(orig_chars))
    } else {
        let spoken_u16_total: usize = spoken_text.encode_utf16().count().max(1);
        let ratio_start = (utf16_pos as f64 / spoken_u16_total as f64).clamp(0.0, 1.0);
        let ratio_end =
            ((utf16_pos.saturating_add(utf16_len.max(1))) as f64 / spoken_u16_total as f64)
                .clamp(ratio_start, 1.0);
        let start_char = ((ratio_start * orig_chars as f64) as usize).min(orig_chars);
        let end_char = ((ratio_end * orig_chars as f64).ceil() as usize)
            .max(start_char + 1)
            .min(orig_chars);
        (start_char, end_char)
    }
}

#[cfg(test)]
mod tests {
    use super::map_spoken_utf16_to_char_range;

    #[test]
    fn test_utf16_exact_mapping() {
        let s = "Hello 가나다 world";
        // "가나다" starts at UTF-16 offset 6, length 3
        let (start, end) = map_spoken_utf16_to_char_range(s, s, 6, 3);
        assert_eq!((start, end), (6, 9));
    }

    #[test]
    fn test_utf16_surrogate_pair_mapping() {
        let s = "A😀B";
        // 'A' = 1 u16, '😀' = 2 u16, 'B' = 1 u16 (char idx 2)
        let (start, end) = map_spoken_utf16_to_char_range(s, s, 3, 1);
        assert_eq!((start, end), (2, 3));
    }

    #[test]
    fn test_utf16_ratio_mapping_when_dict_applied() {
        let orig = "TTS 프로그램";
        let spoken = "티티에스 프로그램";
        let (start, end) = map_spoken_utf16_to_char_range(orig, spoken, 0, 4);
        assert!(start < end);
        assert!(end <= orig.chars().count());
    }

    #[cfg(windows)]
    #[test]
    fn test_system_tts_lists_voices() {
        let tts = super::tts_backend::SystemTts::new().expect("SystemTts 초기화 성공해야 함");
        let names = tts.voice_names();
        println!("Loaded TTS voices ({}):", names.len());
        for n in &names {
            println!("  - {}", n);
        }
        assert!(!names.is_empty(), "시스템 TTS 음성이 1개 이상 로드되어야 함");
    }

    #[cfg(windows)]
    #[test]
    fn test_sapi5_export_mp3_and_flac() {
        let mut tts = super::tts_backend::SystemTts::new().expect("SystemTts 초기화 성공해야 함");
        let dir = std::env::temp_dir().join("scocrtts_sapi_export_test");
        let _ = std::fs::create_dir_all(&dir);
        let tmp_wav = dir.join("sample.wav");
        let mp3_out = dir.join("sample.mp3");
        let flac_out = dir.join("sample.flac");

        tts.save_wav(0, 0, 100, "안녕하세요. 오디오 저장 테스트입니다.", &tmp_wav)
            .expect("SAPI5 WAV 생성 성공해야 함");
        let wav_size = std::fs::metadata(&tmp_wav).unwrap().len();

        crate::audio_export::convert_wav_file_to_format(
            &tmp_wav,
            &mp3_out,
            crate::audio_export::AudioFormat::Mp3,
        )
        .expect("SAPI5 WAV -> MP3 변환 성공해야 함");
        let mp3_bytes = std::fs::read(&mp3_out).unwrap();
        assert!(mp3_bytes.len() > 2000);
        assert!(mp3_bytes[0] == 0xFF && (mp3_bytes[1] & 0xE0) == 0xE0);

        crate::audio_export::convert_wav_file_to_format(
            &tmp_wav,
            &flac_out,
            crate::audio_export::AudioFormat::Flac,
        )
        .expect("SAPI5 WAV -> FLAC 변환 성공해야 함");
        let flac_bytes = std::fs::read(&flac_out).unwrap();
        assert!(flac_bytes.starts_with(b"fLaC"));

        println!(
            "Real SAPI5 export OK: WAV={}B, MP3={}B, FLAC={}B",
            wav_size,
            mp3_bytes.len(),
            flac_bytes.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn test_neospeech_speak_then_save_mp3() {
        let mut tts = super::tts_backend::SystemTts::new().expect("SystemTts 초기화 성공해야 함");
        let names = tts.voice_names();
        let targets: Vec<(usize, String)> = names
            .into_iter()
            .enumerate()
            .filter(|(_, n)| n.contains("VW Yumi") || n.contains("VW Junwoo"))
            .collect();

        if targets.is_empty() {
            println!("No NeoSpeech VW Yumi/Junwoo voices installed; skipping regression test.");
            return;
        }

        let dir = std::env::temp_dir().join("scocrtts_neospeech_regression");
        let _ = std::fs::create_dir_all(&dir);

        for (idx, name) in targets {
            let wav_path = dir.join(format!("neo_{}.wav", idx));
            let mp3_path = dir.join(format!("neo_{}.mp3", idx));
            let _ = std::fs::remove_file(&wav_path);
            let _ = std::fs::remove_file(&mp3_path);

            tts.speak(idx, 0, 100, "안녕하세요. 읽기 후 오디오 저장 테스트입니다.")
                .expect("저장 전 NeoSpeech 재생 성공해야 함");
            std::thread::sleep(std::time::Duration::from_millis(250));

            tts.save_wav(
                idx,
                0,
                100,
                "안녕하세요. 네오스피치 음성으로 읽기 후 MP3 파일로 저장하는 회귀 테스트입니다.",
                &wav_path,
            )
            .expect("NeoSpeech WAV 저장 성공해야 함");
            let wav_size = std::fs::metadata(&wav_path).unwrap().len();

            let info = crate::audio_export::convert_wav_file_to_format(
                &wav_path,
                &mp3_path,
                crate::audio_export::AudioFormat::Mp3,
            )
            .expect("NeoSpeech WAV -> MP3 변환 성공해야 함");
            println!(
                "NeoSpeech regression OK [{}] {}: WAV={}B, MP3={}B, dur={:.2}s",
                idx, name, wav_size, info.file_bytes, info.duration_secs
            );
            assert!(
                info.duration_secs > 1.5,
                "{}: 재생시간이 너무 짧습니다 ({:.2}s)",
                name,
                info.duration_secs
            );
            assert!(
                info.file_bytes > 20_000,
                "{}: MP3 크기가 너무 작습니다 ({}B)",
                name,
                info.file_bytes
            );

            // 저장 후 스피커 재생이 정상 복구되었는지 확인
            tts.speak(idx, 0, 100, "저장 후 재재생 확인")
                .expect("저장 후 NeoSpeech 재재생 성공해야 함");
            std::thread::sleep(std::time::Duration::from_millis(200));
            tts.stop();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn test_audio_output_devices_and_routing() {
        let mut tts = super::tts_backend::SystemTts::new().expect("SystemTts 초기화 성공해야 함");
        let devices = tts.audio_output_devices();
        println!("Audio output devices ({}):", devices.len());
        for (i, d) in devices.iter().enumerate() {
            println!("  [{}] {} | id={}", i, d.name, d.id);
        }
        assert!(!devices.is_empty(), "오디오 출력 장치가 1개 이상 있어야 함");

        let target_idx = devices
            .iter()
            .position(|d| {
                let upper = d.name.to_ascii_uppercase();
                upper.contains("TEAC") || upper.contains("USB")
            })
            .unwrap_or(devices.len() - 1);
        let target_id = devices[target_idx].id.clone();
        let target_name = devices[target_idx].name.clone();

        tts.set_audio_output(Some(target_idx))
            .expect("오디오 출력 장치 전환 성공해야 함");
        assert_eq!(
            tts.current_audio_output_id().as_deref(),
            Some(target_id.as_str()),
            "선택한 출력 장치가 활성화되어야 함"
        );

        // 낮은 음량으로 기본 음성 및 VW Yumi(설치 시) 출력 테스트
        tts.speak(0, 0, 5, "테스트")
            .expect("선택한 출력 장치에서 기본 음성 재생 성공해야 함");
        std::thread::sleep(std::time::Duration::from_millis(200));
        tts.stop();

        if let Some(yumi_idx) = tts.voice_names().iter().position(|n| n.contains("VW Yumi")) {
            tts.speak(yumi_idx, 0, 5, "테스트")
                .expect("선택한 출력 장치에서 VW Yumi 재생 성공해야 함");
            std::thread::sleep(std::time::Duration::from_millis(200));
            tts.stop();
        }

        // WAV 저장 후에도 선택한 출력 장치가 기본 장치로 초기화되지 않고 유지되는지 검증
        let tmp_wav = std::env::temp_dir().join("scocrtts_output_routing_test.wav");
        let _ = std::fs::remove_file(&tmp_wav);
        tts.save_wav(0, 0, 100, "출력 장치 유지 테스트입니다.", &tmp_wav)
            .expect("WAV 저장 성공해야 함");
        let wav_size = std::fs::metadata(&tmp_wav).unwrap().len();
        let _ = std::fs::remove_file(&tmp_wav);
        assert!(wav_size > 10_000, "WAV 크기가 충분해야 함: {}B", wav_size);
        assert_eq!(
            tts.current_audio_output_id().as_deref(),
            Some(target_id.as_str()),
            "save_wav 이후에도 선택한 출력 장치({})가 유지되어야 함",
            target_name
        );

        // 기본 출력 장치 복귀 및 새로고침 검증
        tts.set_audio_output(None)
            .expect("시스템 기본 출력 장치 복원 성공해야 함");
        let (refreshed, sel_after) = tts.refresh_audio_outputs();
        assert!(!refreshed.is_empty());
        assert_eq!(sel_after, None);
    }

    #[test]
    fn test_sanitize_speech_text() {
        assert_eq!(super::sanitize_speech_text("안녕\0하세요"), "안녕하세요");
        assert_eq!(super::sanitize_speech_text("hello world"), "hello world");
    }
}
