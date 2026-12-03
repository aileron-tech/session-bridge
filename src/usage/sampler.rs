//! Reads host and process usage from the system with `sysinfo` (REQ-029).
//! One sampler lives as long as the bridge: CPU percentages are the change
//! since its previous reading, so the first reading primes them. Readings are
//! reused for [`LOCAL_SAMPLE_AGE`], so pages and paired bridges that ask at
//! once share one baseline instead of resetting it.
use super::headroom::{Cpu, Reading, disk_free};
use super::{HostUsage, LOCAL_SAMPLE_AGE, Mount, ProcessRow, home_disk, is_app_server};
use anyhow::{Context, Result, anyhow};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use sysinfo::{DiskRefreshKind, Disks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

struct State {
    system: System,
    disks: Disks,
    host: Option<(Instant, HostUsage)>,
    table: Option<(Instant, Arc<Vec<ProcessRow>>)>,
}

#[derive(Clone)]
struct HeadroomSample {
    cpu: Cpu,
    memory_available: u64,
    mounts: Vec<Mount>,
}

type CachedHeadroom = Option<(Instant, Result<HeadroomSample, String>)>;

#[cfg(any(windows, test))]
fn checked_windows_memory(read: impl FnOnce(&mut u64) -> bool) -> std::result::Result<u64, String> {
    let mut available = 0;
    if read(&mut available) {
        Ok(available)
    } else {
        Err(format!(
            "GlobalMemoryStatusEx failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

#[cfg(windows)]
fn windows_available_memory() -> std::result::Result<u64, String> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    checked_windows_memory(|available| {
        // The structure is initialized with its required size and remains valid for the call.
        let success = unsafe { GlobalMemoryStatusEx(&mut memory) } != 0;
        *available = memory.ullAvailPhys;
        success
    })
}

#[cfg(any(windows, test))]
trait CpuMeter {
    fn sample(&mut self) -> f32;
}

#[cfg(any(windows, test))]
impl CpuMeter for System {
    fn sample(&mut self) -> f32 {
        self.refresh_cpu_usage();
        self.global_cpu_usage()
    }
}

#[cfg(any(windows, test))]
struct CpuRing<M> {
    meter: M,
    samples: Vec<(Instant, f32)>,
}

#[cfg(any(windows, test))]
impl<M: CpuMeter> CpuRing<M> {
    fn new(meter: M) -> Self {
        Self {
            meter,
            samples: Vec::new(),
        }
    }
    fn sample(&mut self, now: Instant) {
        self.samples
            .retain(|(at, _)| now.duration_since(*at) <= std::time::Duration::from_secs(60));
        self.samples.push((now, self.meter.sample()));
    }
}

#[derive(Clone)]
pub struct Sampler {
    state: Arc<Mutex<State>>,
    home: Arc<PathBuf>,
    headroom: Arc<tokio::sync::Mutex<CachedHeadroom>>,
    #[cfg(any(windows, test))]
    cpu_history: Arc<Mutex<Vec<(Instant, f32)>>>,
    #[cfg(test)]
    cpu_history_meter_address: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(all(test, target_os = "macos"))]
    vm_stat_program: Option<PathBuf>,
}

impl Sampler {
    /// `home` names the filesystem whose disk is reported.
    pub fn new(home: PathBuf) -> Result<Self> {
        let mut system = System::new().map_err(|e| anyhow!("Cannot read system usage: {e}"))?;
        system.refresh_cpu_usage();
        let disks = Disks::new().map_err(|e| anyhow!("Cannot read disks: {e}"))?;
        let sampler = Self {
            state: Arc::new(Mutex::new(State {
                system,
                disks,
                host: None,
                table: None,
            })),
            home: Arc::new(home),
            headroom: Arc::new(tokio::sync::Mutex::new(None)),
            #[cfg(any(windows, test))]
            cpu_history: Arc::new(Mutex::new(Vec::new())),
            #[cfg(test)]
            cpu_history_meter_address: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            #[cfg(all(test, target_os = "macos"))]
            vm_stat_program: None,
        };
        #[cfg(windows)]
        sampler.start_cpu_history()?;
        Ok(sampler)
    }

    #[cfg(all(test, target_os = "macos"))]
    fn with_vm_stat(mut self, program: PathBuf) -> Self {
        self.vm_stat_program = Some(program);
        self
    }

    #[cfg(any(windows, test))]
    fn start_cpu_history(&self) -> Result<()> {
        let runtime =
            tokio::runtime::Handle::try_current().context("CPU sampling requires a runtime")?;
        let history = Arc::downgrade(&self.cpu_history);
        let mut cpu_system = System::new().context("Cannot create CPU history sampler")?;
        cpu_system.refresh_cpu_usage();
        let mut ring = CpuRing::new(cpu_system);
        #[cfg(test)]
        let meter_address = self.cpu_history_meter_address.clone();
        runtime.spawn(async move {
            let mut tick = tokio::time::interval_at(
                tokio::time::Instant::now() + std::time::Duration::from_secs(5),
                std::time::Duration::from_secs(5),
            );
            loop {
                tick.tick().await;
                let Some(history) = history.upgrade() else {
                    break;
                };
                #[cfg(test)]
                let meter_address = meter_address.clone();
                let result = tokio::task::spawn_blocking(move || {
                    #[cfg(test)]
                    meter_address.store(
                        std::ptr::addr_of!(ring.meter) as usize,
                        std::sync::atomic::Ordering::SeqCst,
                    );
                    ring.sample(Instant::now());
                    *Self::lock(&history) = ring.samples.clone();
                    ring
                })
                .await;
                match result {
                    Ok(updated) => ring = updated,
                    Err(error) => {
                        eprintln!("CPU sampling stopped: {error}");
                        break;
                    }
                }
            }
        });
        Ok(())
    }

    pub async fn headroom(&self, folder: &Path) -> Result<Reading> {
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os("SESSION_BRIDGE_TEST_HEADROOM") {
            let bytes = tokio::fs::read(path)
                .await
                .context("Cannot read headroom fixture")?;
            let raw: serde_json::Value =
                serde_json::from_slice(&bytes).context("Invalid headroom fixture")?;
            if let Some(error) = raw.get("unknown").and_then(serde_json::Value::as_str) {
                anyhow::bail!("{error}");
            }
            let mut reading: Reading =
                serde_json::from_value(raw).context("Invalid headroom reading")?;
            reading.disk_path = folder.to_path_buf();
            return Ok(reading);
        }
        let mut cached = self.headroom.lock().await;
        let sample = match &*cached {
            Some((at, sample)) if at.elapsed() < LOCAL_SAMPLE_AGE => sample.clone(),
            _ => {
                let sample_started = Instant::now();
                let state = self.state.clone();
                let raw = tokio::task::spawn_blocking(move || {
                    let mut state = Self::lock(&state);
                    state.system.refresh_memory();
                    state
                        .disks
                        .refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
                    let mounts = state
                        .disks
                        .iter()
                        .map(|d| Mount {
                            path: d.mount_point().to_path_buf(),
                            total: d.total_space(),
                            available: d.available_space(),
                        })
                        .collect();
                    let cores = state.system.cpus().len() as u32;
                    #[cfg(not(windows))]
                    let load = System::load_average()
                        .map_err(|error| error.to_string())?
                        .one;
                    #[cfg(windows)]
                    let load = 0.0_f64;
                    #[cfg(windows)]
                    let sys_available = windows_available_memory();
                    #[cfg(not(windows))]
                    let sys_available: std::result::Result<u64, String> =
                        Ok(state.system.available_memory());
                    Ok::<_, String>((cores, load, sys_available, mounts))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|result| result);
                let sample = match raw {
                    Ok((cores, load, sys_available, mounts)) if cores > 0 && load.is_finite() => {
                        #[cfg(target_os = "macos")]
                        let available = {
                            #[cfg(test)]
                            let program = self
                                .vm_stat_program
                                .as_deref()
                                .unwrap_or_else(|| Path::new("/usr/bin/vm_stat"));
                            #[cfg(not(test))]
                            let program = Path::new("/usr/bin/vm_stat");
                            Self::vm_stat_from(program, std::time::Duration::from_secs(5)).await
                        };
                        #[cfg(target_os = "linux")]
                        let available = match tokio::fs::read_to_string("/proc/meminfo").await {
                            Ok(text) => super::headroom::parse_mem_available(&text),
                            Err(error) => Err(format!("Cannot read /proc/meminfo: {error}")),
                        };
                        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                        let available = sys_available;
                        #[cfg(any(target_os = "macos", target_os = "linux"))]
                        let _ = sys_available;
                        #[cfg(not(windows))]
                        let cpu = Ok(Cpu::Load { one: load, cores });
                        #[cfg(windows)]
                        let cpu = {
                            let history = Self::lock(&self.cpu_history);
                            let now = Instant::now();
                            let samples: Vec<_> = history
                                .iter()
                                .filter_map(|(at, cpu)| {
                                    let age = now.duration_since(*at).as_secs();
                                    (age <= 60).then(|| (60 - age, *cpu))
                                })
                                .collect();
                            super::headroom::cpu_average(&samples, 60)
                                .map(|(average, window_secs)| Cpu::Percent {
                                    average,
                                    window_secs,
                                })
                                .ok_or_else(|| "CPU history needs two samples".to_owned())
                        };
                        available.and_then(|memory_available| {
                            cpu.map(|cpu| HeadroomSample {
                                cpu,
                                memory_available,
                                mounts,
                            })
                        })
                    }
                    Ok(_) => Err("CPU load or core count unavailable".to_owned()),
                    Err(error) => Err(format!("Resource reading stopped: {error}")),
                };
                let sample = if sample_started.elapsed() >= LOCAL_SAMPLE_AGE && sample.is_ok() {
                    Err("Resource sample became stale during measurement".to_owned())
                } else {
                    sample
                };
                *cached = Some((sample_started, sample.clone()));
                sample
            }
        }
        .map_err(|error| anyhow!(error))?;
        let free = disk_free(folder, &sample.mounts)
            .with_context(|| format!("No disk holds {}", folder.display()))?;
        Ok(Reading {
            cpu: sample.cpu,
            memory_available: sample.memory_available,
            disk_free: free,
            disk_path: folder.to_path_buf(),
        })
    }

    #[cfg(target_os = "macos")]
    async fn vm_stat_from(
        program: &Path,
        timeout: std::time::Duration,
    ) -> std::result::Result<u64, String> {
        let mut command = tokio::process::Command::new(program);
        command.kill_on_drop(true);
        let output = tokio::time::timeout(timeout, command.output())
            .await
            .map_err(|_| "vm_stat timed out".to_owned())?
            .map_err(|error| format!("vm_stat failed: {error}"))?;
        if !output.status.success() {
            return Err(format!("vm_stat exited {}", output.status));
        }
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|error| format!("vm_stat output: {error}"))?;
        super::headroom::parse_vm_stat(text)
    }
    fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
        match state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub async fn host(&self) -> Result<HostUsage> {
        let (state, home) = (self.state.clone(), self.home.clone());
        tokio::task::spawn_blocking(move || {
            let mut state = Self::lock(&state);
            if let Some((at, usage)) = state.host
                && at.elapsed() < LOCAL_SAMPLE_AGE
            {
                return Ok(usage);
            }
            state.system.refresh_cpu_usage();
            state.system.refresh_memory();
            state
                .disks
                .refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
            let mounts: Vec<Mount> = state
                .disks
                .iter()
                .map(|d| Mount {
                    path: d.mount_point().to_path_buf(),
                    total: d.total_space(),
                    available: d.available_space(),
                })
                .collect();
            let (disk_used, disk_total) = home_disk(&home, &mounts)
                .with_context(|| format!("No disk holds {}", home.display()))?;
            let usage = HostUsage {
                cpu_percent: state.system.global_cpu_usage(),
                memory_used: state.system.used_memory(),
                memory_total: state.system.total_memory(),
                disk_used,
                disk_total,
            };
            state.host = Some((Instant::now(), usage));
            Ok(usage)
        })
        .await
        .context("Usage reading stopped")?
    }

    /// Every process of the system with its parent, CPU and memory.
    pub async fn processes(&self) -> Result<Arc<Vec<ProcessRow>>> {
        let state = self.state.clone();
        tokio::task::spawn_blocking(move || {
            let mut state = Self::lock(&state);
            if let Some((at, table)) = &state.table
                && at.elapsed() < LOCAL_SAMPLE_AGE
            {
                return table.clone();
            }
            // The command line is read once per process; dead processes are
            // dropped on each refresh, so a reused pid is read anew unless
            // it is reused between two refreshes (rare, and only the
            // app-server mark could then be stale).
            state.system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .with_cmd(UpdateKind::OnlyIfNotSet),
            );
            let table: Arc<Vec<ProcessRow>> = Arc::new(
                state
                    .system
                    .processes()
                    .values()
                    .map(|process| {
                        let command: Vec<String> = process
                            .cmd()
                            .iter()
                            .map(|a| a.to_string_lossy().into_owned())
                            .collect();
                        ProcessRow {
                            pid: process.pid().as_u32(),
                            parent: process.parent().map(|p| p.as_u32()),
                            cpu_percent: process.cpu_usage(),
                            memory: process.memory(),
                            app_server: is_app_server(&command),
                        }
                    })
                    .collect(),
            );
            state.table = Some((Instant::now(), table.clone()));
            table
        })
        .await
        .context("Usage reading stopped")
    }
}

#[cfg(test)]
#[path = "sampler_tests.rs"]
mod tests;
