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
    let bytes = prompt.wav();
    let sound = PCWSTR(bytes.as_ptr() as *const u16);
    unsafe {
        let _ = PlaySoundW(sound, None, SND_MEMORY | SND_NODEFAULT);
    }
}

pub fn announce_blocking(text: impl Into<String>) {
    let _guard = voice_lock();
    let text = text.into().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $v=New-Object System.Speech.Synthesis.SpeechSynthesizer; $v.Speak('{text}')"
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
