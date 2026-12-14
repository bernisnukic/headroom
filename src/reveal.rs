use std::path::PathBuf;

#[cfg(target_os = "macos")]
fn target(pid: i32) -> Option<PathBuf> {
    let path = crate::collect::executable_path(pid)?;
    Some(crate::collect::app_bundle(&path).unwrap_or(&path).into())
}

#[cfg(target_os = "linux")]
fn target(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// A process in the group may have exited since the last sample.
pub fn location(pids: &[i32]) -> Option<PathBuf> {
    pids.iter().copied().filter_map(target).find(|path| path.is_absolute() && path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_missing_processes() {
        assert_eq!(location(&[]), None);
        assert_eq!(location(&[-1]), None);
        let pid = std::process::id() as i32;
        assert_eq!(location(&[-1, pid]), Some(std::env::current_exe().unwrap()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reveals_outer_bundle_for_nested_helpers() {
        let path = "/Applications/My App.app/Contents/Helpers/Helper.app/Contents/MacOS/Helper";
        assert_eq!(crate::collect::app_bundle(path), Some("/Applications/My App.app"));
        assert_eq!(crate::collect::app_bundle("/usr/bin/tool"), None);
    }
}
