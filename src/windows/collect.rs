//! Windows reports physical availability and system commit separately.
//! A working set includes shared pages, so never sum it to estimate RAM in use.
#[path = "../shared/memory.rs"]
#[allow(dead_code)]
mod shared;
pub use shared::*;

use crate::cpu::{self, CpuApp, CpuSnap};
use crate::gpu::GpuCollector;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};

fn memory() -> Option<MemInfo> {
    let mut p = PERFORMANCE_INFORMATION::default();
    if unsafe { GetPerformanceInfo(&mut p, size_of::<PERFORMANCE_INFORMATION>() as u32) } == 0 {
        return None;
    }
    let kib = |pages: usize| (pages as u64) * (p.PageSize as u64) / 1024;
    Some(MemInfo {
        total: kib(p.PhysicalTotal),
        available: kib(p.PhysicalAvailable),
        // The Windows view labels these fields "Commit", including the limit.
        swap_used: kib(p.CommitTotal),
        swap_total: kib(p.CommitLimit),
        ..Default::default()
    })
}

pub fn critical(m: &MemInfo) -> bool {
    (m.total > 0 && m.available * 20 < m.total)
        || (m.swap_total > 0 && m.swap_used * 100 >= m.swap_total * 95)
}

pub fn insights(s: &Snapshot, _: OomdPolicy) -> Vec<Insight> {
    let m = &s.mem;
    let mut v = Vec::new();
    if m.total == 0 {
        v.push(Insight {
            level: Level::Warn,
            text: "Windows memory counters are unavailable.".into(),
        });
    } else if critical(m) || m.available * 10 < m.total {
        v.push(Insight {
            level: if critical(m) { Level::Bad } else { Level::Warn },
            text: format!(
                "{} RAM available, {} of commit left. Closing unused apps can free memory.",
                fmt_kib(m.available),
                fmt_kib(m.swap_total.saturating_sub(m.swap_used))
            ),
        });
    }
    for a in s.apps.iter().filter(|a| a.steady_growth()).take(3) {
        v.push(Insight {
            level: Level::Warn,
            text: format!(
                "{} has gained {:.0} MB in {:.0} minutes.",
                a.name, a.gained_mb, a.span_min
            ),
        });
    }
    if v.is_empty() {
        v.push(Insight {
            level: Level::Info,
            text: "Working sets include shared pages. Their sum can exceed physical RAM in use."
                .into(),
        });
    }
    v
}

pub struct Collector {
    system: System,
    history: HashMap<String, VecDeque<(Instant, u64)>>,
    cpu: VecDeque<f32>,
    pushes: u64,
    apps: HashMap<String, VecDeque<f32>>,
    gpu: GpuCollector,
    last: Option<Snapshot>,
}

pub fn push(history: &mut VecDeque<f32>, value: f32, capacity: usize) -> Vec<f32> {
    if history.len() >= capacity {
        history.pop_front();
    }
    history.push_back(value);
    history.iter().copied().collect()
}

impl Collector {
    pub fn new() -> Self {
        Self {
            system: System::new(),
            history: Default::default(),
            cpu: Default::default(),
            pushes: 0,
            apps: Default::default(),
            gpu: Default::default(),
            last: None,
        }
    }

    fn system_cpu(&mut self) -> CpuSnap {
        self.system.refresh_cpu_usage();
        let total = self.system.global_cpu_usage().clamp(0., 100.);
        self.pushes += 1;
        CpuSnap {
            total,
            cores: self
                .system
                .cpus()
                .iter()
                .map(|c| c.cpu_usage().clamp(0., 100.))
                .collect(),
            history: push(&mut self.cpu, total, cpu::HISTORY_POINTS),
            pushes: self.pushes,
            ..Default::default()
        }
    }

    pub fn collect(&mut self, want_cpu: bool, want_gpu: bool) -> Snapshot {
        let start = Instant::now();
        let mut cpu = self.system_cpu();
        let mut kind = ProcessRefreshKind::nothing().with_memory();
        if want_cpu {
            kind = kind.with_cpu();
        }
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let mut apps = HashMap::<String, App>::new();
        let mut usage = HashMap::<String, CpuApp>::new();
        for (pid, p) in self.system.processes() {
            let pid = pid.as_u32() as i32;
            if pid <= 0 {
                continue;
            }
            let name = p.name().to_string_lossy().into_owned();
            let a = apps.entry(name.clone()).or_insert_with(|| App {
                name: name.clone(),
                ..Default::default()
            });
            a.pids.push(pid);
            a.pss += p.memory() / 1024;
            a.age_s = a.age_s.max(p.run_time());
            if want_cpu {
                let c = usage.entry(name.clone()).or_insert_with(|| CpuApp {
                    name,
                    ..Default::default()
                });
                c.pids.push(pid);
                c.pct += p.cpu_usage();
                c.cpu_secs += p.accumulated_cpu_time() / 1000;
                c.age_s = a.age_s;
            }
        }
        cpu.measuring_apps = want_cpu && self.apps.is_empty();
        self.apps.retain(|name, _| usage.contains_key(name));
        cpu.apps = usage
            .into_values()
            .map(|mut a| {
                a.spark = push(
                    self.apps.entry(a.name.clone()).or_default(),
                    a.pct,
                    cpu::APP_POINTS,
                );
                a
            })
            .collect();
        cpu.apps
            .sort_by(|a, b| b.pct.total_cmp(&a.pct).then(b.cpu_secs.cmp(&a.cpu_secs)));
        let apps = rank_apps(&mut self.history, apps);
        let gpu = if want_gpu {
            self.gpu.sample(&apps)
        } else {
            self.gpu = Default::default();
            Default::default()
        };
        let snap = Snapshot {
            mem: memory().unwrap_or_default(),
            apps,
            cpu,
            gpu,
            took: start.elapsed(),
            ..Default::default()
        };
        self.last = Some(snap.clone());
        snap
    }

    pub fn collect_light(&mut self, _: bool) -> Snapshot {
        let Some(mut s) = self.last.clone() else {
            return self.collect(false, false);
        };
        if let Some(mem) = memory() {
            s.mem = mem;
        }
        s.cpu = self.system_cpu();
        s
    }
}

pub fn oomd_policy() -> OomdPolicy {
    OomdPolicy {
        limit_pct: 100.,
        duration_s: 0,
    }
}
pub fn kills() -> Vec<Kill> {
    vec![]
}
pub fn watch_kills(_: impl Fn(Kill) + Send + 'static) {}

pub fn dump() {
    let mut c = Collector::new();
    c.collect(true, true);
    std::thread::sleep(Duration::from_secs(1));
    report(&c.collect(true, true));
}

pub fn report(s: &Snapshot) {
    let m = &s.mem;
    println!(
        "RAM {} of {} in use, {} available. Commit {} of {}.",
        fmt_kib(m.used()),
        fmt_kib(m.total),
        fmt_kib(m.available),
        fmt_kib(m.swap_used),
        fmt_kib(m.swap_total)
    );
    println!(
        "CPU {:.1}% across {} logical processors",
        s.cpu.total,
        s.cpu.cores.len()
    );
    for d in &s.gpu.devices {
        println!(
            "GPU {} {:.1}% ({} engines)",
            d.name,
            d.busy,
            d.engines.len()
        );
    }
    println!("{} apps by working set", s.apps.len());
    for a in s.apps.iter().take(15) {
        println!(
            "{:>10}  {} ({} processes)",
            fmt_kib(a.pss),
            a.name,
            a.pids.len()
        );
    }
}

pub fn bench() {
    let mut c = Collector::new();
    c.collect(false, false);
    for full in [true, false] {
        let t = Instant::now();
        for _ in 0..20 {
            if full {
                c.collect(false, false);
            } else {
                c.collect_light(false);
            }
        }
        println!(
            "{} mean {:?}",
            if full { "Full scan" } else { "Tray refresh" },
            t.elapsed() / 20
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_accounts_for_commit_and_physical_limits() {
        let mut m = MemInfo {
            total: 100,
            available: 30,
            swap_total: 200,
            swap_used: 100,
            ..Default::default()
        };
        assert!(!critical(&m));
        m.swap_used = 190;
        assert!(critical(&m));
        m.swap_used = 100;
        m.available = 4;
        assert!(critical(&m));
        assert!(!critical(&MemInfo::default()));
    }

    #[test]
    fn live_scan_and_tray_refresh() {
        let mut c = Collector::new();
        let s = c.collect(true, false);
        assert!(s.mem.total > 0 && s.mem.available <= s.mem.total);
        assert!(s.mem.swap_total > 0 && !s.cpu.cores.is_empty());
        assert!(
            s.apps
                .iter()
                .any(|a| a.pids.contains(&(std::process::id() as i32)))
        );
        let t = c.collect_light(false);
        assert_eq!(s.apps.len(), t.apps.len());
        assert_eq!(s.cpu.pushes + 1, t.cpu.pushes);
    }
}
