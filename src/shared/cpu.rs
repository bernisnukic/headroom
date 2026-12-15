use crate::collect::{Insight, Level};

pub const HISTORY_POINTS: usize = 90; // 3 min at 2 s
pub const APP_POINTS: usize = 60; // 2 min at 2 s

#[derive(Clone, Default, Debug)]
pub struct CpuApp {
    pub name: String,
    pub pids: Vec<i32>,
    /// Percent of one core (top-style: 200% = two cores busy).
    pub pct: f32,
    pub spark: Vec<f32>,
    pub cpu_secs: u64,
    pub threads: u32,
    pub age_s: u64,
}

#[derive(Clone, Default, Debug)]
pub struct CpuSnap {
    /// Percent of the whole machine.
    pub total: f32,
    pub cores: Vec<f32>,
    pub load: [f32; 3],
    pub psi_some10: f32,
    pub freq_mhz: u32,
    pub max_mhz: u32,
    pub temp_c: Option<f32>,
    /// One value per sample, oldest first.
    pub history: Vec<f32>,
    /// Counts pushes, so the UI can tell a new bar arrived and slide the chart.
    pub pushes: u64,
    pub apps: Vec<CpuApp>,
    pub measuring_apps: bool,
}

pub fn insights(s: &CpuSnap) -> Vec<Insight> {
    let mut v = Vec::new();
    let ncpu = s.cores.len().max(1) as f32;
    if let Some(t) = s.temp_c {
        if t >= 95.0 {
            v.push(Insight {
                level: Level::Bad,
                text: format!("The CPU is at {t:.0} °C and is throttling to protect itself."),
            });
        } else if t >= 85.0 {
            v.push(Insight {
                level: Level::Warn,
                text: format!("The CPU is at {t:.0} °C, close to where it starts throttling."),
            });
        }
    }
    if s.psi_some10 >= 40.0 {
        v.push(Insight {
            level: if s.psi_some10 >= 70.0 { Level::Bad } else { Level::Warn },
            text: format!(
                "CPU pressure is {:.0}%: something was waiting for a free core {:.0}% of the last 10 s.",
                s.psi_some10, s.psi_some10
            ),
        });
    }
    if s.load[0] > ncpu * 1.5 {
        v.push(Insight {
            level: Level::Warn,
            text: format!(
                "Load is {:.1} on {} threads, so work is queuing up.",
                s.load[0], ncpu as u32
            ),
        });
    }
    for a in s.apps.iter().take(5) {
        let recent = &a.spark[a.spark.len().saturating_sub(15)..];
        if recent.len() >= 15 && recent.iter().all(|p| *p >= 80.0) {
            let avg = recent.iter().sum::<f32>() / recent.len() as f32;
            v.push(Insight {
                level: Level::Warn,
                text: format!(
                    "{} has kept about {:.1} cores busy for the last 30 s ({:.0}% CPU).",
                    a.name,
                    avg / 100.0,
                    avg
                ),
            });
        }
    }
    if v.is_empty() {
        let temp = s
            .temp_c
            .map(|t| format!(" at {t:.0} °C"))
            .unwrap_or_default();
        v.push(Insight {
            level: Level::Info,
            text: format!(
                "Nothing needs attention. CPU is {:.0}% busy{temp}.",
                s.total
            ),
        });
    }
    v
}
