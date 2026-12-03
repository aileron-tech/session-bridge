use super::*;

/* REQ-028: #54's production CPU timer owns a different baseline from host polling. */
#[tokio::test]
async fn production_cpu_timer_uses_an_independent_host_baseline() {
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let sampler = Sampler::new(dir.path().to_path_buf()).unwrap();
    #[cfg(not(windows))]
    sampler.start_cpu_history().unwrap();
    let host_address = {
        let host = Sampler::lock(&sampler.state);
        std::ptr::addr_of!(host.system) as usize
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
    loop {
        sampler.host().await.unwrap();
        if Sampler::lock(&sampler.cpu_history).len() >= 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "CPU timer did not record two samples"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let meter_address = sampler.cpu_history_meter_address.load(Ordering::SeqCst);
    assert_ne!(
        meter_address, 0,
        "production timer did not sample its meter"
    );
    assert_ne!(
        meter_address, host_address,
        "CPU history reused the host baseline"
    );
    let history = Sampler::lock(&sampler.cpu_history);
    assert!(history[1].0.duration_since(history[0].0) >= std::time::Duration::from_secs(4));
    assert!(
        history
            .iter()
            .all(|(_, value)| value.is_finite() && *value >= 0.0)
    );
}

/* REQ-028: #54 can lock the Windows CPU history independently of host state. */
#[test]
fn history_mutex_supports_its_own_value_type() {
    let history = Mutex::new(vec![1u32]);
    Sampler::lock(&history).push(2);
    assert_eq!(*Sampler::lock(&history), vec![1, 2]);
}

/* REQ-028: #54 reports a failed Windows memory API call as unknown, even with zero limits. */
#[test]
fn windows_memory_failure_never_becomes_a_zero_reading() {
    assert!(checked_windows_memory(|_| false).is_err());
    assert_eq!(
        checked_windows_memory(|value| {
            *value = 42;
            true
        })
        .unwrap(),
        42
    );
}

/* REQ-028: #54 must not treat a slow successful memory call as a fresh disk/CPU sample. */
#[cfg(target_os = "macos")]
#[tokio::test]
async fn slow_successful_memory_read_is_not_published_as_fresh() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("slow-vm-stat");
    std::fs::write(&program, "#!/bin/sh\n/bin/sleep 2.2\nprintf 'Mach Virtual Memory Statistics: (page size of 4096 bytes)\\nPages free: 1.\\nPages inactive: 2.\\nPages speculative: 3.\\n'\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sampler = Sampler::new(dir.path().to_path_buf())
        .unwrap()
        .with_vm_stat(program);
    let error = sampler.headroom(dir.path()).await.unwrap_err();
    assert!(format!("{error:#}").contains("stale"), "{error:#}");
}

/* REQ-028: #54 headroom sampling preserves the existing host CPU baseline. */
#[tokio::test]
async fn headroom_does_not_reset_host_cpu_usage() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let sampler = Sampler::new(dir.path().to_path_buf()).unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let active = running.clone();
    let worker = std::thread::spawn(move || {
        while active.load(Ordering::Relaxed) {
            std::hint::black_box(123u64.wrapping_mul(456));
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let host = sampler.host().await.unwrap();
    running.store(false, Ordering::Relaxed);
    worker.join().unwrap();
    assert!(
        host.cpu_percent > 0.0,
        "host CPU sample must observe the worker"
    );
    let headroom = sampler.headroom(dir.path()).await;
    #[cfg(not(windows))]
    assert!(headroom.is_ok(), "{headroom:?}");
    #[cfg(windows)]
    assert!(headroom.is_ok() || headroom.unwrap_err().to_string().contains("CPU history"));
    let cpu_after = Sampler::lock(&sampler.state).system.global_cpu_usage();
    assert_eq!(
        cpu_after, host.cpu_percent,
        "headroom must not reset host CPU history"
    );
}

/* REQ-028: #54's CPU history uses its own baseline even when host usage is polled. */
#[test]
fn host_polling_does_not_reset_cpu_history_baseline() {
    use std::{cell::Cell, rc::Rc};
    struct Meter {
        cumulative: Rc<Cell<u32>>,
        baseline: u32,
    }
    impl CpuMeter for Meter {
        fn sample(&mut self) -> f32 {
            let current = self.cumulative.get();
            let delta = current - self.baseline;
            self.baseline = current;
            delta as f32
        }
    }
    let activity = Rc::new(Cell::new(0));
    let mut history = CpuRing::new(Meter {
        cumulative: activity.clone(),
        baseline: 0,
    });
    let mut host = Meter {
        cumulative: activity.clone(),
        baseline: 0,
    };
    let start = Instant::now();
    activity.set(4);
    assert_eq!(host.sample(), 4.0);
    activity.set(5);
    history.sample(start + std::time::Duration::from_secs(5));
    activity.set(10);
    history.sample(start + std::time::Duration::from_secs(10));
    assert_eq!(
        history
            .samples
            .iter()
            .map(|(_, cpu)| *cpu)
            .collect::<Vec<_>>(),
        vec![5.0, 5.0]
    );
}

/* REQ-028: #54 treats failed, malformed and timed-out macOS memory reads as unknown. */
#[cfg(target_os = "macos")]
#[tokio::test]
async fn vm_stat_failures_return_reasons() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let bad_exit = make("bad-exit", "exit 7");
    let malformed = make("malformed", "printf 'broken\\n'");
    let slow = make("slow", "exec /bin/sleep 1");
    assert!(
        Sampler::vm_stat_from(&bad_exit, std::time::Duration::from_secs(2))
            .await
            .unwrap_err()
            .contains("exited")
    );
    assert!(
        Sampler::vm_stat_from(&malformed, std::time::Duration::from_secs(2))
            .await
            .is_err()
    );
    assert!(
        Sampler::vm_stat_from(&slow, std::time::Duration::from_millis(50))
            .await
            .unwrap_err()
            .contains("timed out")
    );
}

/* REQ-028: #54 coalesces concurrent memory reads and refreshes the cache after expiry. */
#[cfg(target_os = "macos")]
#[tokio::test]
async fn concurrent_headroom_calls_share_one_vm_stat_reading() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("vm-stat");
    let success = "#!/bin/sh\nprintf 'x\\n' >> \"$0.count\"\n/bin/sleep 0.1\nprintf 'Mach Virtual Memory Statistics: (page size of 4096 bytes)\\nPages free: 1.\\nPages inactive: 2.\\nPages speculative: 3.\\n'\n";
    std::fs::write(&program, success).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sampler = Sampler::new(dir.path().to_path_buf())
        .unwrap()
        .with_vm_stat(program.clone());
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let (a, b, c) = tokio::join!(
        sampler.headroom(dir.path()),
        sampler.headroom(&project),
        sampler.headroom(dir.path())
    );
    assert!(a.is_ok() && c.is_ok());
    assert_eq!(b.unwrap().disk_path, project);
    let count = dir.path().join("vm-stat.count");
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
    tokio::time::sleep(LOCAL_SAMPLE_AGE + std::time::Duration::from_millis(50)).await;
    assert!(sampler.headroom(dir.path()).await.is_ok());
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 2);
    std::fs::write(&program, "#!/bin/sh\nexit 7\n").unwrap();
    tokio::time::sleep(LOCAL_SAMPLE_AGE + std::time::Duration::from_millis(50)).await;
    assert!(sampler.headroom(dir.path()).await.is_err());
    std::fs::write(&program, success).unwrap();
    assert!(
        sampler.headroom(dir.path()).await.is_err(),
        "failed sample is cached"
    );
    tokio::time::sleep(LOCAL_SAMPLE_AGE + std::time::Duration::from_millis(50)).await;
    assert!(
        sampler.headroom(dir.path()).await.is_ok(),
        "a later sample recovers"
    );
}

/* REQ-029: This machine's usage is read: some memory and a home disk, and
this test's own process with its memory and parent; a second reading
within the sample age is the same reading. */
#[tokio::test]
async fn reads_this_machine_and_process() {
    let sampler = Sampler::new(std::env::temp_dir()).unwrap();
    let host = sampler.host().await.unwrap();
    assert!(host.memory_total > 0 && host.memory_used <= host.memory_total);
    assert!(host.disk_total > 0 && host.disk_used <= host.disk_total);
    assert!((0.0..=100.0).contains(&host.cpu_percent), "{host:?}");
    assert_eq!(sampler.host().await.unwrap(), host);
    let own = std::process::id();
    let table = sampler.processes().await.unwrap();
    let row = table.iter().find(|r| r.pid == own).expect("own process");
    assert!(row.memory > 0 && !row.app_server);
    assert!(row.parent.is_some());
    assert!(Arc::ptr_eq(&table, &sampler.processes().await.unwrap()));
}
