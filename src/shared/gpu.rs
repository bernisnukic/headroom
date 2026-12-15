use crate::collect::{GIB, Insight, Level, fmt_kib};

pub const HISTORY_POINTS: usize = 90; // 3 min at 2 s
pub const APP_POINTS: usize = 60; // 2 min at 2 s

#[derive(Clone, Default, Debug)]
pub struct GpuEngine {
    pub name: String,
    pub busy: f32,
}

#[derive(Clone, Default, Debug)]
pub struct GpuDevice {
    pub name: String,
    /// PCI address, used as a stable key.
    pub pdev: String,
    /// Busiest engine, percent.
    pub busy: f32,
    pub engines: Vec<GpuEngine>,
    pub freq_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    /// KiB; dedicated VRAM (NVIDIA) or None for shared-memory iGPUs.
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    /// Runtime-suspended: not queried, drawing (almost) no power.
    pub asleep: bool,
    pub history: Vec<f32>,
    pub pushes: u64,
}

#[derive(Clone, Default, Debug)]
pub struct GpuApp {
    pub name: String,
    pub pids: Vec<i32>,
    /// Busy % per device, same order as `GpuSnap::devices`.
    pub busy: Vec<f32>,
    /// The highest of `busy`.
    pub max_busy: f32,
    /// KiB of graphics memory (i915 GEM objects + NVIDIA allocations).
    pub mem: u64,
    pub spark: Vec<f32>,
    pub age_s: u64,
}

#[derive(Clone, Default, Debug)]
pub struct GpuSnap {
    pub devices: Vec<GpuDevice>,
    pub apps: Vec<GpuApp>,
    pub measuring: bool,
}

impl GpuSnap {
    /// Busy % of `app` on its busiest device, for the CPU tab's GPU column.
    pub fn app_busy(&self, name: &str) -> Option<f32> {
        self.apps
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.max_busy)
    }
}

pub fn insights(s: &GpuSnap) -> Vec<Insight> {
    let mut v = Vec::new();
    for (i, d) in s.devices.iter().enumerate() {
        if d.asleep {
            continue;
        }
        if d.busy >= 80.0 {
            let top = s
                .apps
                .iter()
                .filter(|a| a.busy.get(i).copied().unwrap_or(0.0) >= 1.0)
                .max_by(|a, b| a.busy[i].total_cmp(&b.busy[i]));
            let mut text = format!("The {} is {:.0}% busy.", d.name, d.busy);
            if let Some(a) = top {
                text.push_str(&format!(
                    " {} accounts for {:.0}% of it.",
                    a.name, a.busy[i]
                ));
                if a.name == "gnome-shell" {
                    text.push_str(
                        " That covers everything the desktop draws, including extensions such as animated wallpapers.",
                    );
                }
            }
            v.push(Insight {
                level: if d.busy >= 95.0 {
                    Level::Bad
                } else {
                    Level::Warn
                },
                text,
            });
        }
        if d.temp_c.is_some_and(|t| t >= 85.0) {
            v.push(Insight {
                level: Level::Warn,
                text: format!("The {} is at {:.0} °C.", d.name, d.temp_c.unwrap()),
            });
        }
        if let (Some(u), Some(t)) = (d.mem_used, d.mem_total) {
            if u * 10 >= t * 9 && t > GIB {
                v.push(Insight {
                    level: Level::Warn,
                    text: format!(
                        "The {} has {} of {} video memory in use.",
                        d.name,
                        fmt_kib(u),
                        fmt_kib(t)
                    ),
                });
            }
        }
    }
    if v.is_empty() {
        let parts: Vec<String> = s
            .devices
            .iter()
            .map(|d| {
                if d.asleep {
                    format!("{} asleep", d.name)
                } else {
                    format!("{} {:.0}% busy", d.name, d.busy)
                }
            })
            .collect();
        v.push(Insight {
            level: Level::Info,
            text: format!("Nothing needs attention. {}.", parts.join(", ")),
        });
    }
    v
}

/// The board's "near the GPU" sensor and the second fan belong to the
/// discrete card, never to the iGPU.
pub fn is_discrete(d: &GpuDevice) -> bool {
    d.name.starts_with("NVIDIA") || d.mem_total.is_some()
}
