use std::sync::{OnceLock, mpsc};

fn feedback(frequency: u32, duration: u32) {
    static FEEDBACK: OnceLock<mpsc::SyncSender<(u32, u32)>> = OnceLock::new();
    let sender = FEEDBACK.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            while let Ok((frequency, duration)) = receiver.recv() {
                let _ = unsafe {
                    windows::Win32::System::Diagnostics::Debug::Beep(frequency, duration)
                };
            }
        });
        sender
    });
    let _ = sender.try_send((frequency, duration));
}

pub fn key_feedback() {
    feedback(1050, 35);
}

pub fn error_feedback() {
    feedback(360, 90);
}
