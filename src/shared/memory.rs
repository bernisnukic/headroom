use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

pub const KIB: u64 = 1;
pub const MIB: u64 = 1024 * KIB;
pub const GIB: u64 = 1024 * MIB;

/// All sizes in KiB.
#[derive(Clone, Default, Debug)]
pub struct MemInfo {
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub anon: u64,
    pub shmem: u64,
    pub file_cache: u64,
    pub kernel: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

impl MemInfo {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Psi {
    pub some10: f32,
    pub full10: f32,
    pub full60: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct OomdPolicy {
    pub limit_pct: f32,
    pub duration_s: u32,
}

#[derive(Clone, Default, Debug)]
pub struct App {
    pub name: String,
    pub pids: Vec<i32>,
    pub pss: u64,
    pub swap: u64,
    pub gpu: u64,
    pub age_s: u64,
    /// Least-squares slope over the history window, MB per hour.
    pub growth_mb_h: Option<f32>,
    /// How well a straight line fits the history (0..1).
    pub growth_r2: f32,
    /// Minutes of history behind the slope, and MB gained over it.
    pub span_min: f32,
    pub gained_mb: f32,
    pub spark: Vec<u64>,
}

impl App {
    pub fn total(&self) -> u64 {
        self.pss + self.swap + self.gpu
    }

    pub fn steady_growth(&self) -> bool {
        self.span_min >= 45.0 && self.gained_mb >= 500.0 && self.growth_r2 >= 0.7
    }
}

#[derive(Clone, Debug)]
pub struct Kill {
    pub when: String,
    pub sort: String,
    pub name: String,
    pub how: &'static str,
    pub detail: String,
}

#[derive(Clone, Default, Debug)]
pub struct Snapshot {
    pub mem: MemInfo,
    pub psi: Psi,
    pub user_psi: Psi,
    pub tmpfs: u64,
    pub gpu_total: u64,
    pub apps: Vec<App>,
    pub hidden_procs: usize,
    pub took: Duration,
    pub cpu: crate::cpu::CpuSnap,
    pub gpu: crate::gpu::GpuSnap,
    /// Board temperatures and fans, refreshed every 10 s while the window is open.
    pub board: crate::sensors::Board,
}

const HISTORY: Duration = Duration::from_secs(60 * 60);
const SAMPLE_EVERY: Duration = Duration::from_secs(30);
pub const SPARK_POINTS: usize = 40;

pub fn fmt_kib(k: u64) -> String {
    if k >= GIB {
        format!("{:.1} GB", k as f64 / GIB as f64)
    } else if k >= MIB {
        format!("{:.0} MB", k as f64 / MIB as f64)
    } else {
        format!("{k} KB")
    }
}

pub fn fmt_age(s: u64) -> String {
    if s >= 86400 {
        format!("{}d {}h", s / 86400, s % 86400 / 3600)
    } else if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m", s / 60)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Info,
    Warn,
    Bad,
}

#[derive(Clone, Debug)]
pub struct Insight {
    pub level: Level,
    pub text: String,
}

pub fn rank_apps(
    history: &mut HashMap<String, VecDeque<(Instant, u64)>>,
    apps: HashMap<String, App>,
) -> Vec<App> {
    let now = Instant::now();
    let mut apps: Vec<App> = apps.into_values().collect();
    for a in &mut apps {
        let h = history.entry(a.name.clone()).or_default();
        if h.back()
            .is_none_or(|(t, _)| now.duration_since(*t) >= SAMPLE_EVERY)
        {
            h.push_back((now, a.total()));
        } else if let Some(last) = h.back_mut() {
            // keep the newest value in the open bucket
            last.1 = a.total();
        }
        while h
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > HISTORY)
        {
            h.pop_front();
        }
        if let (Some((t0, _)), Some((t1, _))) = (h.front(), h.back()) {
            let span = t1.duration_since(*t0).as_secs_f32();
            // a rate needs 15 min of samples; less is just warm-up noise
            if span >= 900.0 && h.len() >= 10 {
                let pts: Vec<(f32, f32)> = h
                    .iter()
                    .map(|(t, v)| {
                        (
                            t.duration_since(*t0).as_secs_f32() / 3600.0,
                            *v as f32 / 1024.0,
                        )
                    })
                    .collect();
                let n = pts.len() as f32;
                let mx = pts.iter().map(|p| p.0).sum::<f32>() / n;
                let my = pts.iter().map(|p| p.1).sum::<f32>() / n;
                let sxy: f32 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
                let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
                let syy: f32 = pts.iter().map(|p| (p.1 - my).powi(2)).sum();
                if sxx > 0.0 {
                    let slope = sxy / sxx;
                    a.growth_mb_h = Some(slope);
                    a.growth_r2 = if syy > 0.0 {
                        (sxy * sxy) / (sxx * syy)
                    } else {
                        0.0
                    };
                    a.span_min = span / 60.0;
                    a.gained_mb = slope * span / 3600.0;
                }
            }
        }
        a.spark = h
            .iter()
            .rev()
            .take(SPARK_POINTS)
            .map(|(_, v)| *v)
            .collect::<Vec<_>>();
        a.spark.reverse();
    }
    apps.sort_by(|a, b| b.total().cmp(&a.total()));
    history.retain(|k, _| apps.iter().any(|a| &a.name == k));

    apps
}
