use std::sync::atomic::{AtomicBool, Ordering};

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

pub struct DialogGuard;

impl DialogGuard {
    pub fn new() -> Self {
        DIALOG_OPEN.store(true, Ordering::Release);
        Self
    }
}

impl Drop for DialogGuard {
    fn drop(&mut self) {
        DIALOG_OPEN.store(false, Ordering::Release);
    }
}

pub fn is_open() -> bool {
    DIALOG_OPEN.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_tracks_dialog_lifetime() {
        assert!(!is_open());
        {
            let _guard = DialogGuard::new();
            assert!(is_open());
        }
        assert!(!is_open());
    }
}
