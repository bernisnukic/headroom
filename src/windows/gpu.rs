//! WDDM exposes a counter per process and hardware engine. Sum processes
//! on one engine before taking the busiest engine, as Task Manager does.
#[path = "../shared/gpu.rs"]
mod shared;
pub use shared::*;

use crate::collect::{App, push};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ptr::{null, null_mut};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows_sys::Win32::System::Performance::*;

struct Query {
    handle: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    dedicated: PDH_HCOUNTER,
}

// PDH queries are not thread-affine. Collector owns the query and all
// collection, reads and destruction are serialized by its mutex.
unsafe impl Send for Query {}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}

impl Query {
    fn open() -> Option<Self> {
        let mut handle = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            return None;
        }
        let add = |path: &str| {
            let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let mut counter = null_mut();
            unsafe {
                PdhAddEnglishCounterW(handle, path.as_ptr(), 0, &mut counter);
            }
            counter
        };
        let q = Self {
            handle,
            engines: add(r"\GPU Engine(*)\Utilization Percentage"),
            memory: add(r"\GPU Process Memory(*)\Total Committed"),
            dedicated: add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
        };
        (!q.engines.is_null()).then_some(q)
    }

    fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
        if counter.is_null() {
            return vec![];
        }
        let (mut size, mut count) = (0, 0);
        let read = |size: &mut u32, count: &mut u32, ptr| unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, size, count, ptr)
        };
        if read(&mut size, &mut count, null_mut()) != PDH_MORE_DATA {
            return vec![];
        }
        // PDH stores the item array and all its UTF-16 names in one buffer.
        type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
        let mut data = vec![Item::default(); (size as usize).div_ceil(size_of::<Item>())];
        if read(&mut size, &mut count, data.as_mut_ptr()) != 0 {
            return vec![];
        }
        data.iter()
            .take(count as usize)
            .filter_map(|item| {
                if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                    return None;
                }
                let name = unsafe { windows::core::PCWSTR(item.szName).to_string().ok()? };
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                value.is_finite().then_some((name, value.max(0.)))
            })
            .collect()
    }
}

fn adapters() -> HashMap<String, (String, u64, bool)> {
    let mut result = HashMap::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return result;
    };
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let id = desc.AdapterLuid;
        let key = format!("0x{:08X}_0x{:08X}", id.HighPart, id.LowPart);
        let len = desc
            .Description
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(desc.Description.len());
        result.insert(
            key,
            (
                String::from_utf16_lossy(&desc.Description[..len]),
                desc.DedicatedVideoMemory as u64 / 1024,
                desc.Flags & 2 != 0, // DXGI_ADAPTER_FLAG_SOFTWARE
            ),
        );
    }
    result
}

fn pid(key: &str) -> Option<i32> {
    key.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

fn adapter(key: &str) -> Option<String> {
    let id = key.split_once("luid_")?.1.split_once("_phys_")?.0;
    let (hi, lo) = id.split_once('_')?;
    let parse = |s: &str| u32::from_str_radix(s.strip_prefix("0x")?, 16).ok();
    Some(format!("0x{:08X}_0x{:08X}", parse(hi)?, parse(lo)?))
}

#[derive(Default)]
pub struct GpuCollector {
    query: Option<Query>,
    names: HashMap<String, (String, u64, bool)>,
    history: HashMap<String, VecDeque<f32>>,
    apps: HashMap<String, VecDeque<f32>>,
    pushes: u64,
}

impl GpuCollector {
    pub fn sample(&mut self, apps: &[App]) -> GpuSnap {
        if self.query.is_none() {
            self.names = adapters();
            self.query = Query::open();
        }
        let Some(q) = &self.query else {
            return GpuSnap::default();
        };
        if unsafe { PdhCollectQueryData(q.handle) } != 0 {
            return GpuSnap::default();
        }
        self.pushes += 1;
        let mut devices = BTreeMap::<String, BTreeMap<String, f32>>::new();
        let mut usage = HashMap::<(i32, String), HashMap<String, f32>>::new();
        for (key, value) in Query::values(q.engines) {
            let (Some(id), Some(pid), Some((_, engine))) =
                (adapter(&key), pid(&key), key.split_once("_eng_"))
            else {
                continue;
            };
            if self.names.get(&id).is_some_and(|info| info.2) {
                continue;
            }
            let label = engine.replace("_engtype_", " · ");
            *devices
                .entry(id.clone())
                .or_default()
                .entry(label.clone())
                .or_default() += value as f32;
            *usage
                .entry((pid, id))
                .or_default()
                .entry(label)
                .or_default() += value as f32;
        }
        let mut memory = HashMap::<i32, u64>::new();
        for (key, value) in Query::values(q.memory) {
            if adapter(&key).is_some_and(|id| self.names.get(&id).is_some_and(|info| info.2)) {
                continue;
            }
            if let Some(pid) = pid(&key) {
                *memory.entry(pid).or_default() += value as u64 / 1024;
            }
        }
        let mut dedicated = HashMap::new();
        for (key, value) in Query::values(q.dedicated) {
            if let Some(id) = adapter(&key) {
                dedicated.insert(id, value as u64 / 1024);
            }
        }
        let devices: Vec<_> = devices
            .into_iter()
            .enumerate()
            .map(|(i, (id, engines))| {
                let (name, capacity, _) = self
                    .names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| (i.to_string(), 0, false));
                let busy = engines.values().copied().fold(0., f32::max).min(100.);
                GpuDevice {
                    name,
                    pdev: id.clone(),
                    busy,
                    engines: engines
                        .into_iter()
                        .map(|(name, busy)| GpuEngine {
                            name,
                            busy: busy.min(100.),
                        })
                        .collect(),
                    mem_used: dedicated.get(&id).copied(),
                    mem_total: (capacity > 0).then_some(capacity),
                    history: push(self.history.entry(id).or_default(), busy, HISTORY_POINTS),
                    pushes: self.pushes,
                    ..Default::default()
                }
            })
            .collect();
        let mut rows = vec![];
        for a in apps {
            let mem = a.pids.iter().filter_map(|p| memory.get(p)).sum();
            let busy: Vec<_> = devices
                .iter()
                .map(|d| {
                    let mut sums = HashMap::<&str, f32>::new();
                    for p in &a.pids {
                        if let Some(values) = usage.get(&(*p, d.pdev.clone())) {
                            for (k, v) in values {
                                *sums.entry(k).or_default() += v;
                            }
                        }
                    }
                    sums.into_values().fold(0., f32::max).min(100.)
                })
                .collect();
            let max_busy = busy.iter().copied().fold(0., f32::max);
            if max_busy == 0. && mem == 0 {
                continue;
            }
            rows.push(GpuApp {
                name: a.name.clone(),
                pids: a.pids.clone(),
                busy,
                max_busy,
                mem,
                age_s: a.age_s,
                spark: push(
                    self.apps.entry(a.name.clone()).or_default(),
                    max_busy,
                    APP_POINTS,
                ),
            });
        }
        self.apps
            .retain(|name, _| rows.iter().any(|a| a.name == *name));
        rows.sort_by(|a, b| b.max_busy.total_cmp(&a.max_busy).then(b.mem.cmp(&a.mem)));
        GpuSnap {
            devices,
            apps: rows,
            measuring: self.pushes == 1,
        }
    }
}

#[test]
fn parses_wddm_instances() {
    let key = "pid_123_luid_0x00000000_0x000123ab_phys_0_eng_1_engtype_3D";
    assert_eq!(pid(key), Some(123));
    assert_eq!(adapter(key), Some("0x00000000_0x000123AB".into()));
    assert_eq!(pid("_Total"), None);
    assert_eq!(adapter("_Total"), None);
}
