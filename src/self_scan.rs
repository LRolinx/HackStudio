use crate::hack::{FloatCandidate, FloatComparison, UnknownFloatScan};
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};

pub enum SelfScanCommand {
    Scan,
    Filter(FloatComparison),
    Candidates,
    Stop,
}

pub enum SelfScanEvent {
    Scanned(usize),
    Filtered(usize),
    Candidates(Vec<FloatCandidate>),
    Failed(String),
}

pub struct SelfScanWorker {
    sender: mpsc::Sender<SelfScanCommand>,
    receiver: mpsc::Receiver<SelfScanEvent>,
    pub cancel: Arc<AtomicBool>,
    pub count: Arc<AtomicUsize>,
    disconnected: bool,
}

impl SelfScanWorker {
    pub fn start(pid: u32) -> Self {
        let (sender, commands) = mpsc::channel();
        let (events, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let worker_cancel = Arc::clone(&cancel);
        let worker_count = Arc::clone(&count);
        std::thread::spawn(move || {
            let mut scan: Option<UnknownFloatScan> = None;
            while let Ok(command) = commands.recv() {
                if worker_cancel.load(Ordering::Acquire) {
                    return;
                }
                let result = match command {
                    SelfScanCommand::Scan => {
                        UnknownFloatScan::scan(pid, Arc::clone(&worker_cancel), |count| {
                            worker_count.store(count, Ordering::Release);
                        })
                        .map(|next| {
                            let count = next.candidate_count();
                            scan = Some(next);
                            SelfScanEvent::Scanned(count)
                        })
                    }
                    SelfScanCommand::Filter(comparison) => scan
                        .as_mut()
                        .ok_or_else(|| "请先完成未知单浮点扫描".to_owned())
                        .and_then(|scan| scan.filter_comparison(comparison))
                        .map(SelfScanEvent::Filtered),
                    SelfScanCommand::Candidates => scan
                        .as_mut()
                        .ok_or_else(|| "初筛数据已失效，请重新开始".to_owned())
                        .and_then(UnknownFloatScan::active_float_candidates)
                        .map(SelfScanEvent::Candidates),
                    SelfScanCommand::Stop => return,
                };
                if worker_cancel.load(Ordering::Acquire) {
                    return;
                }
                if let Some(scan) = scan.as_ref() {
                    worker_count.store(scan.candidate_count(), Ordering::Release);
                } else {
                    worker_count.store(0, Ordering::Release);
                }
                if events
                    .send(result.unwrap_or_else(SelfScanEvent::Failed))
                    .is_err()
                {
                    return;
                }
            }
        });
        Self {
            sender,
            receiver,
            cancel,
            count,
            disconnected: false,
        }
    }

    pub fn send(&self, command: SelfScanCommand) -> Result<(), String> {
        self.sender
            .send(command)
            .map_err(|_| "自身坐标扫描线程已结束，请重新开始".to_owned())
    }

    pub fn try_take(&mut self) -> Option<SelfScanEvent> {
        if self.disconnected {
            return None;
        }
        match self.receiver.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.disconnected = true;
                Some(SelfScanEvent::Failed(
                    "自身坐标扫描线程已结束，请重新开始".to_owned(),
                ))
            }
        }
    }
}

impl Drop for SelfScanWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.sender.send(SelfScanCommand::Stop);
    }
}

pub fn half_lock_range(count: usize, upper: bool) -> Range<usize> {
    let split = count.div_ceil(2);
    if upper { 0..split } else { split..count }
}

pub fn retained_half_range(count: usize, upper: bool) -> Range<usize> {
    if count <= 2 {
        return 0..count;
    }
    let half = count.div_ceil(2);
    let keep = half + (half % 2);
    if upper { 0..keep } else { count - keep..count }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_half_rounds_up_to_even_without_inventing_candidates() {
        for (count, keep) in [
            (3, 2),
            (4, 2),
            (5, 4),
            (6, 4),
            (7, 4),
            (8, 4),
            (9, 6),
            (10, 6),
            (11, 6),
            (13, 8),
        ] {
            for upper in [true, false] {
                let range = retained_half_range(count, upper);
                assert_eq!(range.len(), keep);
                assert_eq!(range.len() % 2, 0);
                assert!(range.end <= count);
                assert!(range.len() < count);
            }
        }
        assert_eq!(retained_half_range(2, true), 0..2);
        assert_eq!(retained_half_range(1, false), 0..1);
    }

    #[test]
    fn locking_halves_partition_all_z_addresses() {
        for count in 0..20 {
            let upper = half_lock_range(count, true);
            let lower = half_lock_range(count, false);
            assert_eq!(upper.end, lower.start);
            assert_eq!(upper.len() + lower.len(), count);
        }
    }
}
