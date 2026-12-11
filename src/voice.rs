use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

#[derive(Clone, Copy)]
pub enum VoicePrompt {
    MatrixRotateStart,
    MatrixValidate,
    MatrixSuccess,
    MatrixRetry,
    MatrixAnchorTopLeft,
    MatrixAnchorTopRight,
    MatrixAnchorCenter,
    MatrixAnchorBottomRight,
    MatrixAnchorBottomLeft,
}

impl VoicePrompt {
    fn wav(self) -> &'static [u8] {
        match self {
            Self::MatrixRotateStart => {
                include_bytes!("../assets/voice/matrix_rotate_start.wav")
            }
            Self::MatrixValidate => include_bytes!("../assets/voice/matrix_validate.wav"),
            Self::MatrixSuccess => include_bytes!("../assets/voice/matrix_success.wav"),
            Self::MatrixRetry => include_bytes!("../assets/voice/matrix_retry.wav"),
            Self::MatrixAnchorTopLeft => {
                include_bytes!("../assets/voice/matrix_anchor_topleft.wav")
            }
            Self::MatrixAnchorTopRight => {
                include_bytes!("../assets/voice/matrix_anchor_topright.wav")
            }
            Self::MatrixAnchorCenter => {
                include_bytes!("../assets/voice/matrix_anchor_center.wav")
            }
            Self::MatrixAnchorBottomRight => {
                include_bytes!("../assets/voice/matrix_anchor_bottomright.wav")
            }
            Self::MatrixAnchorBottomLeft => {
                include_bytes!("../assets/voice/matrix_anchor_bottomleft.wav")
            }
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
