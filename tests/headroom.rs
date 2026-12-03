use proptest::prelude::*;
use session_bridge::spawn::{SpawnSettings, load_settings};
use session_bridge::usage::Mount;
use session_bridge::usage::headroom::{
    Cpu, Headroom, Reading, Thresholds, check_thresholds, cpu_average, decide, disk_free,
    parse_mem_available, parse_vm_stat, reason, view,
};
use std::path::PathBuf;

/* REQ-028: #54 reports all resource shortfalls and accepts exact memory and disk limits. */
#[test]
fn decision_reports_every_shortfall_and_respects_boundaries() {
    let thresholds = Thresholds::default();
    let reading = Reading {
        cpu: Cpu::Load {
            one: 12.0,
            cores: 8,
        },
        memory_available: thresholds.memory_available - 1,
        disk_free: thresholds.disk_free - 1,
        disk_path: PathBuf::from("/project"),
    };
    let Headroom::Short(_, first, rest) = decide(reading.clone(), &thresholds) else {
        panic!("expected three shortfalls");
    };
    assert_eq!(1 + rest.len(), 3, "{first:?} {rest:?}");
    let passing = Reading {
        cpu: Cpu::Load {
            one: 11.9,
            cores: 8,
        },
        memory_available: thresholds.memory_available,
        disk_free: thresholds.disk_free,
        ..reading
    };
    assert!(matches!(decide(passing, &thresholds), Headroom::Passes(_)));
}

/* REQ-028: #54 does not substitute other Linux memory fields when MemAvailable is missing. */
#[test]
fn linux_available_memory_requires_kernel_value() {
    assert_eq!(
        parse_mem_available("MemFree: 10 kB\nMemAvailable: 25 kB\n"),
        Ok(25 * 1024)
    );
    assert!(parse_mem_available("MemFree: 10 kB\n").is_err());
    assert!(parse_mem_available("MemAvailable: bad kB\n").is_err());
}

/* REQ-028: #54 reports unknown measurements as not passing, with their reason. */
#[test]
fn unknown_headroom_is_visible_and_cannot_pass() {
    let result = serde_json::to_value(view(
        Headroom::Unknown("measurement failed".to_owned()),
        Thresholds::default(),
    ))
    .unwrap();
    assert_eq!(result["unknown"], "measurement failed");
    assert_eq!(result["passes"], false);
    assert_eq!(result["thresholds"]["cpu_percent"], 90);
}

/* REQ-028: #54 names numerical shortfalls and validates editable CPU limits. */
#[test]
fn reasons_explain_shortfalls_and_invalid_thresholds_are_rejected() {
    let thresholds = Thresholds::default();
    let reading = Reading {
        cpu: Cpu::Percent {
            average: 95.0,
            window_secs: 55,
        },
        memory_available: 1,
        disk_free: 2,
        disk_path: PathBuf::from("/project"),
    };
    let Headroom::Short(_, first, rest) = decide(reading, &thresholds) else {
        panic!("expected shortfalls")
    };
    let text = reason(&std::iter::once(first).chain(rest).collect::<Vec<_>>());
    assert!(
        text.contains("95") && text.contains("55") && text.contains("90"),
        "{text}"
    );
    assert!(text.contains("memory") && text.contains("disk"), "{text}");
    assert!(
        text.contains("1 B")
            && text.contains("4.0 GiB")
            && text.contains("2 B")
            && text.contains("20.0 GiB"),
        "{text}"
    );
    let almost = session_bridge::usage::headroom::Shortfall::Memory {
        available: thresholds.memory_available - 1,
        required: thresholds.memory_available,
    };
    let exact = reason(&[almost]);
    assert!(
        exact.contains(&(thresholds.memory_available - 1).to_string())
            && exact.contains(&thresholds.memory_available.to_string()),
        "{exact}"
    );
    assert!(check_thresholds(&thresholds).is_ok());
    assert!(
        check_thresholds(&Thresholds {
            load_percent: 0,
            ..thresholds.clone()
        })
        .is_err()
    );
    assert!(
        check_thresholds(&Thresholds {
            cpu_percent: 101,
            ..thresholds
        })
        .is_err()
    );
}

/* REQ-028: #54 keeps existing saved Run settings and supplies default thresholds. */
#[test]
fn saved_settings_keep_headroom_defaults_and_round_trip_thresholds() {
    let settings = load_settings(
        Some(serde_json::json!({"terminal": "terminal"})),
        false,
        false,
    )
    .unwrap();
    assert_eq!(settings.headroom, Thresholds::default());
    let adjusted = SpawnSettings {
        headroom: Thresholds {
            disk_free: 7,
            ..settings.headroom.clone()
        },
        ..settings
    };
    let saved = serde_json::to_value(&adjusted).unwrap();
    assert_eq!(load_settings(Some(saved), false, false).unwrap(), adjusted);
}

/* REQ-028: #54 computes macOS available pages and rejects incomplete readings. */
#[test]
fn vm_stat_requires_all_available_page_categories() {
    let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 10.\nPages inactive: 20.\nPages speculative: 3.\n";
    assert_eq!(parse_vm_stat(vm), Ok(33 * 16384));
    assert!(
        parse_vm_stat(
            "Mach Virtual Memory Statistics: (page size of 4096 bytes)\nPages free: 10.\n"
        )
        .is_err()
    );
}

/* REQ-028: #54 computes CPU average only when at least two fresh samples exist. */
#[test]
fn cpu_window_excludes_old_samples_and_reports_actual_duration() {
    assert_eq!(
        cpu_average(&[(39, 100.0), (50, 20.0), (100, 40.0)], 100),
        Some((30.0, 50))
    );
    assert_eq!(cpu_average(&[(39, 10.0), (100, 40.0)], 100), None);
}

/* REQ-028: #54 selects free space of the most specific project mount. */
#[test]
fn project_disk_uses_longest_containing_mount() {
    let mounts = vec![
        Mount {
            path: PathBuf::from("/"),
            total: 100,
            available: 20,
        },
        Mount {
            path: PathBuf::from("/work"),
            total: 100,
            available: 80,
        },
    ];
    assert_eq!(
        disk_free(std::path::Path::new("/work/project"), &mounts),
        Some(80)
    );
    assert_eq!(
        disk_free(std::path::Path::new("/workspace"), &mounts),
        Some(20)
    );
    let unreadable = [Mount {
        path: PathBuf::from("/"),
        total: 0,
        available: 0,
    }];
    assert_eq!(disk_free(std::path::Path::new("/work"), &unreadable), None);
}

/* REQ-028: #54 matches canonical Windows paths to their normal mount names. */
#[cfg(windows)]
#[test]
fn project_disk_accepts_windows_verbatim_paths() {
    let mounts = vec![Mount {
        path: PathBuf::from(r"C:\"),
        total: 100,
        available: 30,
    }];
    assert_eq!(
        disk_free(std::path::Path::new(r"\\?\C:\work\repo"), &mounts),
        Some(30)
    );
}

proptest! {
    /* REQ-028: #54 passes exactly when all four configured limits are met. */
    #[test]
    fn decision_agrees_with_threshold_predicate(load in 0u32..3000, memory in 0u64..10000, disk in 0u64..10000) {
        let thresholds = Thresholds { load_percent: 150, cpu_percent: 90, memory_available: 5000, disk_free: 4000 };
        let reading = Reading { cpu: Cpu::Load { one: f64::from(load) / 100.0, cores: 4 }, memory_available: memory, disk_free: disk, disk_path: PathBuf::from("/project") };
        let expected = load < 600 && memory >= 5000 && disk >= 4000;
        prop_assert_eq!(matches!(decide(reading, &thresholds), Headroom::Passes(_)), expected);
    }
}
