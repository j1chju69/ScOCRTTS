// =========================================================================
// 오디오 파일 다중 형식 변환 / 저장 (WAV / MP3 LAME / FLAC 무손실 순수 Rust)
// =========================================================================

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioFormat {
    Wav,
    Mp3,
    Flac,
}

impl AudioFormat {
    pub fn from_path(path: &Path) -> Self {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("mp3") => Self::Mp3,
            Some("flac") => Self::Flac,
            _ => Self::Wav,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Mp3 => "MP3",
            Self::Flac => "FLAC",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PcmAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl PcmAudio {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / self.sample_rate as f64
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncodedAudioInfo {
    pub file_bytes: u64,
    pub duration_secs: f64,
}

/// RIFF/WAVE 바이트에서 PCM 오디오(8/16/24/32비트)를 안전하게 파싱해 interleaved i16으로 반환합니다.
pub fn parse_pcm_wav(bytes: &[u8]) -> Result<PcmAudio, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("올바른 WAV 파일 헤더가 아닙니다.".to_string());
    }

    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;

        let end = pos.saturating_add(chunk_size).min(bytes.len());
        let chunk = &bytes[pos..end];

        if chunk_id == b"fmt " && chunk.len() >= 16 {
            let fmt_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
            channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
            // WAVE_FORMAT_EXTENSIBLE (0xFFFE) 인 경우 SubFormat GUID 첫 2바이트 확인
            audio_format = if fmt_tag == 0xFFFE && chunk.len() >= 26 {
                Some(u16::from_le_bytes([chunk[24], chunk[25]]))
            } else {
                Some(fmt_tag)
            };
        } else if chunk_id == b"data" {
            data_slice = Some(chunk);
        }

        // RIFF 청크는 짝수 바이트 경계로 정렬됨
        pos = end + (chunk_size & 1);
    }

    let fmt = audio_format.ok_or_else(|| "WAV fmt 청크를 찾지 못했습니다.".to_string())?;
    if fmt != 1 && fmt != 3 {
        return Err(format!("지원되지 않는 WAV 압축 형식입니다. (format={})", fmt));
    }
    if channels == 0 || sample_rate == 0 {
        return Err("WAV 샘플레이트 또는 채널 정보가 올바르지 않습니다.".to_string());
    }
    let data = data_slice.ok_or_else(|| "WAV data 청크를 찾지 못했습니다.".to_string())?;

    let samples: Vec<i16> = match (fmt, bits_per_sample) {
        (1, 8) => data
            .iter()
            .map(|&b| ((b as i16) - 128) * 256)
            .collect(),
        (1, 16) => data
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect(),
        (1, 24) => data
            .chunks_exact(3)
            .map(|c| {
                let raw = ((c[0] as i32) | ((c[1] as i32) << 8) | ((c[2] as i32) << 16)) << 8;
                (raw >> 16) as i16
            })
            .collect(),
        (1, 32) => data
            .chunks_exact(4)
            .map(|c| (i32::from_le_bytes([c[0], c[1], c[2], c[3]]) >> 16) as i16)
            .collect(),
        (3, 32) => data
            .chunks_exact(4)
            .map(|c| {
                let f = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).clamp(-1.0, 1.0);
                (f * i16::MAX as f32).round() as i16
            })
            .collect(),
        _ => {
            return Err(format!(
                "지원되지 않는 WAV 비트 심도입니다. (format={}, bits={})",
                fmt, bits_per_sample
            ));
        }
    };

    if samples.is_empty() {
        return Err("생성된 오디오 샘플이 비어 있습니다.".to_string());
    }

    Ok(PcmAudio {
        sample_rate,
        channels,
        samples,
    })
}

pub fn encode_mp3(pcm: &PcmAudio, out_path: &Path) -> Result<EncodedAudioInfo, String> {
    use mp3lame_encoder::{Bitrate, Builder, FlushGap, InterleavedPcm, MonoPcm, Quality};
    use std::io::{BufWriter, Write};

    if pcm.channels == 0 || pcm.channels > 2 {
        return Err(format!("MP3는 모노/스테레오만 지원합니다. (현재 {}채널)", pcm.channels));
    }
    if pcm.samples.is_empty() {
        return Err("생성된 오디오 샘플이 비어 있습니다.".to_string());
    }

    let mut builder = Builder::new().ok_or_else(|| "MP3 인코더 초기화 실패".to_string())?;
    builder
        .set_num_channels(pcm.channels as u8)
        .map_err(|e| format!("MP3 채널 설정 실패: {:?}", e))?;
    builder
        .set_sample_rate(pcm.sample_rate)
        .map_err(|e| format!("MP3 샘플레이트 설정 실패: {:?}", e))?;
    builder
        .set_brate(Bitrate::Kbps192)
        .map_err(|e| format!("MP3 비트레이트 설정 실패: {:?}", e))?;
    builder
        .set_quality(Quality::Best)
        .map_err(|e| format!("MP3 음질 설정 실패: {:?}", e))?;

    let mut encoder = builder
        .build()
        .map_err(|e| format!("MP3 인코더 생성 실패: {:?}", e))?;

    // 장시간 문서(수십 분~수 시간)에서도 32비트 메모리 부담이 없도록 청크 단위로 스트리밍 인코딩합니다.
    const CHUNK_FRAMES: usize = 1152 * 64; // 73,728 프레임 (~3.3초 @ 22.05kHz)
    let channels = pcm.channels as usize;
    let chunk_samples = CHUNK_FRAMES * channels;
    let chunk_buf_cap = mp3lame_encoder::max_required_buffer_size(CHUNK_FRAMES).max(32_768);
    let mut mp3_chunk = Vec::with_capacity(chunk_buf_cap);

    let file = std::fs::File::create(out_path)
        .map_err(|e| format!("MP3 파일 생성 실패: {}", e))?;
    let mut writer = BufWriter::with_capacity(128 * 1024, file);
    let mut total_written: u64 = 0;

    for slice in pcm.samples.chunks(chunk_samples) {
        mp3_chunk.clear();
        let written = if pcm.channels == 1 {
            encoder
                .encode_to_vec(MonoPcm(slice), &mut mp3_chunk)
                .map_err(|e| format!("MP3 인코딩 실패: {:?}", e))?
        } else {
            encoder
                .encode_to_vec(InterleavedPcm(slice), &mut mp3_chunk)
                .map_err(|e| format!("MP3 인코딩 실패: {:?}", e))?
        };
        if written > 0 {
            writer
                .write_all(&mp3_chunk[..written])
                .map_err(|e| format!("MP3 파일 쓰기 실패: {}", e))?;
            total_written += written as u64;
        }
    }

    mp3_chunk.clear();
    mp3_chunk.reserve(16_384);
    let flushed = encoder
        .flush_to_vec::<FlushGap>(&mut mp3_chunk)
        .map_err(|e| format!("MP3 플러시 실패: {:?}", e))?;
    if flushed > 0 {
        writer
            .write_all(&mp3_chunk[..flushed])
            .map_err(|e| format!("MP3 파일 쓰기 실패: {}", e))?;
        total_written += flushed as u64;
    }

    writer
        .flush()
        .map_err(|e| format!("MP3 파일 마무리 실패: {}", e))?;

    if total_written == 0 {
        let _ = std::fs::remove_file(out_path);
        return Err("MP3 인코딩 결과가 비어 있습니다.".to_string());
    }

    Ok(EncodedAudioInfo {
        file_bytes: total_written,
        duration_secs: pcm.duration_secs(),
    })
}

pub fn encode_flac(pcm: &PcmAudio, out_path: &Path) -> Result<EncodedAudioInfo, String> {
    use flacenc::bitsink::ByteSink;
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    use flacenc::source::MemSource;

    if pcm.samples.is_empty() {
        return Err("생성된 오디오 샘플이 비어 있습니다.".to_string());
    }

    let samples_i32: Vec<i32> = pcm.samples.iter().map(|&s| s as i32).collect();
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|(_, e)| format!("FLAC 인코더 설정 오류: {:?}", e))?;
    let source = MemSource::from_samples(
        &samples_i32,
        pcm.channels as usize,
        16,
        pcm.sample_rate as usize,
    );
    let flac_stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("FLAC 인코딩 실패: {:?}", e))?;

    let mut sink = ByteSink::new();
    flac_stream
        .write(&mut sink)
        .map_err(|e| format!("FLAC 비트스트림 기록 실패: {:?}", e))?;

    let bytes = sink.as_slice();
    if bytes.is_empty() {
        return Err("FLAC 인코딩 결과가 비어 있습니다.".to_string());
    }
    std::fs::write(out_path, bytes).map_err(|e| format!("FLAC 파일 저장 실패: {}", e))?;
    Ok(EncodedAudioInfo {
        file_bytes: bytes.len() as u64,
        duration_secs: pcm.duration_secs(),
    })
}

pub fn convert_wav_file_to_format(
    wav_path: &Path,
    out_path: &Path,
    format: AudioFormat,
) -> Result<EncodedAudioInfo, String> {
    let wav_bytes = std::fs::read(wav_path).map_err(|e| format!("임시 WAV 읽기 실패: {}", e))?;
    let pcm = parse_pcm_wav(&wav_bytes)?;
    match format {
        AudioFormat::Wav => {
            if wav_path != out_path {
                std::fs::copy(wav_path, out_path)
                    .map_err(|e| format!("WAV 파일 복사 실패: {}", e))?;
            }
            Ok(EncodedAudioInfo {
                file_bytes: wav_bytes.len() as u64,
                duration_secs: pcm.duration_secs(),
            })
        }
        AudioFormat::Mp3 => encode_mp3(&pcm, out_path),
        AudioFormat::Flac => encode_flac(&pcm, out_path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sine_wav(sample_rate: u32, seconds: f32) -> Vec<u8> {
        let num_samples = (sample_rate as f32 * seconds) as usize;
        let data_len = (num_samples * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // Mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn test_wav_mp3_flac_encoding() {
        let wav = make_sine_wav(22050, 0.5);
        let pcm = parse_pcm_wav(&wav).expect("WAV 파싱 성공해야 함");
        assert_eq!(pcm.sample_rate, 22050);
        assert_eq!(pcm.channels, 1);

        let dir = std::env::temp_dir().join("scocrtts_audio_test");
        let _ = std::fs::create_dir_all(&dir);
        let mp3_path = dir.join("test.mp3");
        let flac_path = dir.join("test.flac");

        encode_mp3(&pcm, &mp3_path).expect("MP3 인코딩 성공해야 함");
        let mp3_bytes = std::fs::read(&mp3_path).unwrap();
        assert!(mp3_bytes.len() > 1000, "MP3 출력 크기가 충분해야 함");
        // MPEG Audio 프레임 동기 비트 (0xFF 0xE0 마스크) 확인
        assert!(
            mp3_bytes[0] == 0xFF && (mp3_bytes[1] & 0xE0) == 0xE0,
            "유효한 MPEG 프레임 헤더여야 함: {:02X} {:02X}",
            mp3_bytes[0],
            mp3_bytes[1]
        );

        encode_flac(&pcm, &flac_path).expect("FLAC 인코딩 성공해야 함");
        let flac_bytes = std::fs::read(&flac_path).unwrap();
        assert!(flac_bytes.starts_with(b"fLaC"), "유효한 FLAC 매직 헤더여야 함");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_chunked_mp3_and_empty_wav_rejected() {
        let dir = std::env::temp_dir().join("scocrtts_audio_chunk_test");
        let _ = std::fs::create_dir_all(&dir);

        // 46바이트 헤더만 있는 빈 WAV는 거부되어야 함
        let empty_wav = make_sine_wav(22050, 0.0);
        assert!(parse_pcm_wav(&empty_wav).is_err());

        // 여러 청크(CHUNK_FRAMES = 73,728)에 걸치는 10초 오디오 검증
        let wav_10s = make_sine_wav(22050, 10.0);
        let pcm_10s = parse_pcm_wav(&wav_10s).unwrap();
        let mp3_10s = dir.join("chunked_10s.mp3");
        let info = encode_mp3(&pcm_10s, &mp3_10s).expect("청크 MP3 인코딩 성공해야 함");
        assert!(info.file_bytes > 150_000, "10초 MP3는 150KB 이상이어야 함: {}", info.file_bytes);
        assert!((info.duration_secs - 10.0).abs() < 0.05);
        let b = std::fs::read(&mp3_10s).unwrap();
        assert_eq!(b.len() as u64, info.file_bytes);
        assert!(b[0] == 0xFF && (b[1] & 0xE0) == 0xE0);

        // 매우 짧은 클립도 정상 인코딩 및 FlushGap 종료 확인
        let wav_short = make_sine_wav(22050, 0.05);
        let pcm_short = parse_pcm_wav(&wav_short).unwrap();
        let mp3_short = dir.join("short.mp3");
        let sinfo = encode_mp3(&pcm_short, &mp3_short).expect("짧은 MP3 인코딩 성공해야 함");
        assert!(sinfo.file_bytes > 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
