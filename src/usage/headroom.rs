//! Pure resource threshold decisions for session starts.
use super::Mount;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thresholds {
    /// 150 means 1.5 times the logical cores.
    pub load_percent: u32,
    pub cpu_percent: u8,
    pub memory_available: u64,
    pub disk_free: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            load_percent: 150,
            cpu_percent: 90,
            memory_available: 4 * 1024 * 1024 * 1024,
            disk_free: 20 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Cpu {
    Load { one: f64, cores: u32 },
    Percent { average: f32, window_secs: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub cpu: Cpu,
    pub memory_available: u64,
    pub disk_free: u64,
    pub disk_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shortfall {
    Load {
        one: f64,
        cores: u32,
        limit: f64,
    },
    Cpu {
        average: f32,
        window_secs: u32,
        limit: u8,
    },
    Memory {
        available: u64,
        required: u64,
    },
    Disk {
        free: u64,
        required: u64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Headroom {
    Passes(Reading),
    Short(Reading, Shortfall, Vec<Shortfall>),
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadroomView {
    pub thresholds: Thresholds,
    pub passes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cores: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_available: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_free: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortfalls: Option<Vec<String>>,
}

pub fn view(headroom: Headroom, thresholds: Thresholds) -> HeadroomView {
    let (reading, shortfalls, unknown) = match headroom {
        Headroom::Passes(reading) => (Some(reading), Some(Vec::new()), None),
        Headroom::Short(reading, first, rest) => {
            let shortfalls = std::iter::once(first)
                .chain(rest)
                .map(|item| reason(&[item]))
                .collect();
            (Some(reading), Some(shortfalls), None)
        }
        Headroom::Unknown(error) => (None, None, Some(error)),
    };
    let passes = shortfalls.as_ref().is_some_and(Vec::is_empty);
    let (load, cores, cpu_percent, window_secs) = match reading.as_ref().map(|r| &r.cpu) {
        Some(Cpu::Load { one, cores }) => (Some(*one), Some(*cores), None, None),
        Some(Cpu::Percent {
            average,
            window_secs,
        }) => (None, None, Some(*average), Some(*window_secs)),
        None => (None, None, None, None),
    };
    HeadroomView {
        thresholds,
        passes,
        unknown,
        load,
        cores,
        cpu_percent,
        window_secs,
        memory_available: reading.as_ref().map(|r| r.memory_available),
        disk_free: reading.as_ref().map(|r| r.disk_free),
        disk_path: reading.map(|r| r.disk_path),
        shortfalls,
    }
}

pub fn check_thresholds(thresholds: &Thresholds) -> Result<(), String> {
    if !(1..=10_000).contains(&thresholds.load_percent) {
        return Err("load_percent must be between 1 and 10000".to_owned());
    }
    if !(1..=100).contains(&thresholds.cpu_percent) {
        return Err("cpu_percent must be between 1 and 100".to_owned());
    }
    Ok(())
}

pub fn reason(shortfalls: &[Shortfall]) -> String {
    let amounts = |actual: u64, required: u64| {
        let actual_text = super::bytes(actual);
        let required_text = super::bytes(required);
        if actual_text == required_text && actual != required {
            (format!("{actual} B"), format!("{required} B"))
        } else {
            (actual_text, required_text)
        }
    };
    shortfalls
        .iter()
        .map(|shortfall| match shortfall {
            Shortfall::Load { one, cores, limit } => {
                format!("load {one:.2} on {cores} cores, needs below {limit:.2}")
            }
            Shortfall::Cpu {
                average,
                window_secs,
                limit,
            } => format!("CPU {average:.1}% over {window_secs}s, needs below {limit}%"),
            Shortfall::Memory {
                available,
                required,
            } => {
                let (available, required) = amounts(*available, *required);
                format!("memory {available} available, needs {required}")
            }
            Shortfall::Disk { free, required } => {
                let (free, required) = amounts(*free, *required);
                format!("disk {free} free, needs {required}")
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn decide(reading: Reading, thresholds: &Thresholds) -> Headroom {
    let mut shortfalls = Vec::new();
    match reading.cpu {
        Cpu::Load { one, cores } => {
            let limit = f64::from(cores) * f64::from(thresholds.load_percent) / 100.0;
            if one >= limit {
                shortfalls.push(Shortfall::Load { one, cores, limit });
            }
        }
        Cpu::Percent {
            average,
            window_secs,
        } => {
            if average >= f32::from(thresholds.cpu_percent) {
                shortfalls.push(Shortfall::Cpu {
                    average,
                    window_secs,
                    limit: thresholds.cpu_percent,
                });
            }
        }
    }
    if reading.memory_available < thresholds.memory_available {
        shortfalls.push(Shortfall::Memory {
            available: reading.memory_available,
            required: thresholds.memory_available,
        });
    }
    if reading.disk_free < thresholds.disk_free {
        shortfalls.push(Shortfall::Disk {
            free: reading.disk_free,
            required: thresholds.disk_free,
        });
    }
    let mut shortfalls = shortfalls.into_iter();
    match shortfalls.next() {
        Some(first) => Headroom::Short(reading, first, shortfalls.collect()),
        None => Headroom::Passes(reading),
    }
}

pub fn cpu_average(samples: &[(u64, f32)], now: u64) -> Option<(f32, u32)> {
    let recent: Vec<_> = samples
        .iter()
        .filter(|(at, _)| *at <= now && now - *at <= 60)
        .collect();
    if recent.len() < 2 {
        return None;
    }
    let average = recent.iter().map(|(_, cpu)| cpu).sum::<f32>() / recent.len() as f32;
    let first = recent.iter().map(|(at, _)| *at).min()?;
    let last = recent.iter().map(|(at, _)| *at).max()?;
    Some((average, (last - first) as u32))
}

pub fn disk_free(folder: &Path, mounts: &[Mount]) -> Option<u64> {
    #[cfg(windows)]
    let normalized = {
        let text = folder.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{unc}"))
        } else if let Some(path) = text.strip_prefix(r"\\?\") {
            PathBuf::from(path)
        } else {
            folder.to_path_buf()
        }
    };
    #[cfg(windows)]
    let folder = normalized.as_path();
    mounts
        .iter()
        .filter(|mount| folder.starts_with(&mount.path))
        .max_by_key(|mount| mount.path.components().count())
        .and_then(|mount| {
            (mount.total > 0 && mount.available <= mount.total).then_some(mount.available)
        })
}

pub fn parse_vm_stat(text: &str) -> Result<u64, String> {
    let page_size = text
        .lines()
        .next()
        .and_then(|line| line.split("page size of ").nth(1))
        .and_then(|tail| tail.split_whitespace().next())
        .and_then(|size| size.parse::<u64>().ok())
        .ok_or("Missing page size")?;
    let pages = ["Pages free", "Pages inactive", "Pages speculative"];
    let mut total = 0u64;
    for label in pages {
        let count = text
            .lines()
            .find_map(|line| {
                line.strip_prefix(label)
                    .and_then(|value| value.strip_prefix(':'))
                    .and_then(|value| value.trim().trim_end_matches('.').parse::<u64>().ok())
            })
            .ok_or_else(|| format!("Missing or invalid {label}"))?;
        total = total.checked_add(count).ok_or("Page count overflow")?;
    }
    total
        .checked_mul(page_size)
        .ok_or_else(|| "Memory size overflow".to_owned())
}

pub fn parse_mem_available(text: &str) -> Result<u64, String> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))
        .ok_or_else(|| "MemAvailable missing".to_owned())?;
    let mut fields = value.split_whitespace();
    let amount = fields
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| "Invalid MemAvailable".to_owned())?;
    if fields.next() != Some("kB") || fields.next().is_some() {
        return Err("Invalid MemAvailable units".to_owned());
    }
    amount
        .checked_mul(1024)
        .ok_or_else(|| "MemAvailable overflow".to_owned())
}
