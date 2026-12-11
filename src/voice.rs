use std::os::windows::process::CommandExt;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

#[derive(Clone, Copy)]
pub enum VoicePrompt {
    MatrixRotateStart,
    MatrixRetry,
    MatrixAnchorTopLeft,
    MatrixAnchorTopRight,
    MatrixAnchorBottomRight,
    MatrixAnchorBottomLeft,
    MatrixQuadStart,
    MatrixFilterDone,
    MatrixMoveAuto,
}

impl VoicePrompt {
    fn wav(self) -> &'static [u8] {
        match self {
            Self::MatrixRotateStart => {
                include_bytes!("../assets/voice/matrix_rotate_start.wav")
            }
            Self::MatrixRetry => include_bytes!("../assets/voice/matrix_retry.wav"),
            Self::MatrixAnchorTopLeft => {
                include_bytes!("../assets/voice/matrix_anchor_topleft.wav")
            }
            Self::MatrixAnchorTopRight => {
                include_bytes!("../assets/voice/matrix_anchor_topright.wav")
            }
            Self::MatrixAnchorBottomRight => {
                include_bytes!("../assets/voice/matrix_anchor_bottomright.wav")
            }
            Self::MatrixAnchorBottomLeft => {
                include_bytes!("../assets/voice/matrix_anchor_bottomleft.wav")
            }
            Self::MatrixQuadStart => include_bytes!("../assets/voice/matrix_quad_start.wav"),
            Self::MatrixFilterDone => {
                include_bytes!("../assets/voice/matrix_filter_done.wav")
            }
            Self::MatrixMoveAuto => include_bytes!("../assets/voice/matrix_move_auto.wav"),
        }
    }
}

pub fn play(prompt: VoicePrompt) {
    let bytes = prompt.wav();
    let sound = PCWSTR(bytes.as_ptr() as *const u16);
    unsafe {
        let _ = PlaySoundW(sound, None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

pub fn announce(text: impl Into<String>) {
    let text = text.into().replace('\'', "''");
    std::thread::spawn(move || {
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
            .spawn();
    });
}
