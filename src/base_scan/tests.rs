use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

static ROOT: AtomicUsize = AtomicUsize::new(0);
static TRANSIENT: AtomicUsize = AtomicUsize::new(0);

#[test]
fn paths_survive_process_restart_and_drop_transient_matches() {
    let _exclusive = crate::TEST_EXE_LOCK.lock().unwrap();
    const FIXTURE: &str = "HACK_STUDIO_LOCATOR_FIXTURE";
    if let Ok(stage) = std::env::var(FIXTURE) {
        let xyz = Box::new([0usize, 42]);
        let owner = Box::new([0usize, xyz.as_ptr() as usize]);
        ROOT.store(owner.as_ptr() as usize, Ordering::SeqCst);
        if stage == "first" {
            TRANSIENT.store(xyz.as_ptr() as usize, Ordering::SeqCst);
        }
        println!(
            "FIXTURE {} {} {}",
            &xyz[1] as *const _ as usize,
            &ROOT as *const _ as usize,
            &TRANSIENT as *const _ as usize
        );
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        std::hint::black_box((owner, xyz));
        return;
    }

    let mut settings = BaseFinderSettings {
        max_depth: 2,
        max_offset: WORD as u32,
        ..Default::default()
    };
    for stage in ["first", "second"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "base_scan::tests::paths_survive_process_restart_and_drop_transient_matches",
                "--nocapture",
            ])
            .env(FIXTURE, stage)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("FIXTURE ") {
            line.clear();
            assert_ne!(
                stdout.read_line(&mut line).unwrap(),
                0,
                "fixture exited early"
            );
        }
        let fields: Vec<usize> = line
            .split_once("FIXTURE ")
            .unwrap()
            .1
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        let (target, root, transient) = (fields[0], fields[1], fields[2]);
        let pid = child.id();
        let modules = hack::enumerate_modules(pid);
        let module = modules
            .iter()
            .find(|m| (m.base..m.base + m.size).contains(&root))
            .unwrap();
        let stable = BasePath {
            module: module.name.clone(),
            rva: root - module.base,
            offsets: vec![WORD, WORD],
        };
        let temporary = BasePath {
            module: module.name.clone(),
            rva: transient - module.base,
            offsets: vec![WORD],
        };
        settings.address = target as u64;
        if stage == "second" {
            assert!(settings.paths.contains(&stable));
            assert_eq!(preview(pid, &stable).unwrap(), target);
            assert!(preview(pid, &temporary).is_err());
        }
        let found = if stage == "first" {
            run(pid, &settings, &Progress::default()).unwrap()
        } else {
            use super::rescan::{Criterion, DataType, Filter, rescan};
            let mut filter = Filter {
                criterion: Criterion::Address(target),
                kind: DataType::Int,
                root_range: None,
                prefix: vec![],
                suffix: vec![],
            };
            let apply = |f: &Filter| rescan(pid, &settings.paths, f, &Progress::default()).unwrap();
            let found = apply(&filter);
            filter.criterion = Criterion::Unreadable;
            assert!(apply(&filter).contains(&temporary));
            filter.criterion = Criterion::Readable {
                exclude_zero: false,
            };
            assert!(!apply(&filter).contains(&temporary));
            filter.criterion = Criterion::Value(DataType::Int.parse("42").unwrap());
            filter.prefix = vec![WORD];
            filter.suffix = vec![WORD];
            filter.root_range = Some((root, root));
            assert_eq!(apply(&filter), vec![stable.clone()]);
            filter.suffix = vec![WORD + 1];
            assert!(apply(&filter).is_empty());
            found
        };
        assert!(found.contains(&stable));
        assert_eq!(found.contains(&temporary), stage == "first");
        settings.paths = found.into();
        settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }
}

#[test]
fn static_target_needs_no_dereference_and_cancellation_stops_scan() {
    let pid = std::process::id();
    let address = &ROOT as *const _ as usize;
    let settings = BaseFinderSettings {
        address: address as u64,
        ..Default::default()
    };
    let progress = Progress::default();
    let found = run(pid, &settings, &progress).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].offsets.is_empty());
    assert_eq!(preview(pid, &found[0]).unwrap(), address);
    assert_eq!(progress.scanned.load(Ordering::Relaxed), 0);
    progress.cancel.store(true, Ordering::Relaxed);
    assert_eq!(run(pid, &settings, &progress).unwrap_err(), CANCELLED);
}
