use std::os::windows::process::CommandExt;
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

static VOICE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy)]
pub enum VoicePrompt {
    MatrixCountdown,
    MatrixRetry,
    MatrixQuadTopLeft,
    MatrixQuadTopRight,
    MatrixQuadBottomRight,
    MatrixQuadBottomLeft,
    MatrixQuadComplete,
}

impl VoicePrompt {
    fn wav(self) -> &'static [u8] {
        match self {
            Self::MatrixCountdown => include_bytes!("../assets/voice/matrix_countdown.wav"),
            Self::MatrixRetry => include_bytes!("../assets/voice/matrix_retry.wav"),
            Self::MatrixQuadTopLeft => {
                include_bytes!("../assets/voice/matrix_quad_top_left.wav")
            }
            Self::MatrixQuadTopRight => {
                include_bytes!("../assets/voice/matrix_quad_top_right.wav")
            }
            Self::MatrixQuadBottomRight => {
                include_bytes!("../assets/voice/matrix_quad_bottom_right.wav")
            }
            Self::MatrixQuadBottomLeft => {
                include_bytes!("../assets/voice/matrix_quad_bottom_left.wav")
            }
            Self::MatrixQuadComplete => {
                include_bytes!("../assets/voice/matrix_quad_complete.wav")
            }
        }
    }
}

fn slow_pcm_wav(wav: &[u8]) -> Option<Vec<u8>> {
    const RATE_FACTOR: f32 = 0.85;
    if wav.get(0..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }

    let mut slowed = wav.to_vec();
    let mut chunk_offset = 12usize;
    while chunk_offset.checked_add(8)? <= slowed.len() {
        let chunk_size = u32::from_le_bytes(
            slowed
                .get(chunk_offset + 4..chunk_offset + 8)?
                .try_into()
                .ok()?,
        ) as usize;
        let data_offset = chunk_offset + 8;
        let chunk_end = data_offset.checked_add(chunk_size)?;
        if chunk_end > slowed.len() {
            return None;
        }
        if slowed.get(chunk_offset..chunk_offset + 4)? == b"fmt " {
            if chunk_size < 16
                || u16::from_le_bytes(slowed.get(data_offset..data_offset + 2)?.try_into().ok()?)
                    != 1
            {
                return None;
            }
            let sample_rate = u32::from_le_bytes(
                slowed
                    .get(data_offset + 4..data_offset + 8)?
                    .try_into()
                    .ok()?,
            );
            let block_align = u16::from_le_bytes(
                slowed
                    .get(data_offset + 12..data_offset + 14)?
                    .try_into()
                    .ok()?,
            ) as u32;
            let slower_rate = (sample_rate as f32 * RATE_FACTOR).round() as u32;
            let byte_rate = slower_rate.checked_mul(block_align)?;
            slowed[data_offset + 4..data_offset + 8].copy_from_slice(&slower_rate.to_le_bytes());
            slowed[data_offset + 8..data_offset + 12].copy_from_slice(&byte_rate.to_le_bytes());
            return Some(slowed);
        }
        chunk_offset = chunk_end.checked_add(chunk_size & 1)?;
    }
    None
}

fn voice_lock() -> MutexGuard<'static, ()> {
    VOICE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn play(prompt: VoicePrompt) {
    std::thread::spawn(move || play_blocking(prompt));
}

pub fn play_blocking(prompt: VoicePrompt) {
    let _guard = voice_lock();
    let bytes = slow_pcm_wav(prompt.wav()).unwrap_or_else(|| prompt.wav().to_vec());
    let sound = PCWSTR(bytes.as_ptr() as *const u16);
    unsafe {
        let _ = PlaySoundW(sound, None, SND_MEMORY | SND_NODEFAULT);
    }
}

pub fn announce_blocking(text: impl Into<String>) {
    let _guard = voice_lock();
    let text = text.into().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $v=New-Object System.Speech.Synthesis.SpeechSynthesizer; $v.Rate=-3; $v.Speak('{text}')"
    );
    let _ = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(0x08000000)
        .status();
}
