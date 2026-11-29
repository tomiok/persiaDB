//! Linux facts the protocol needs: sizes, page-cache eviction, RSS, load, the quiet-machine check. Read from
//! `/proc` and `/sys` or from coreutils, never changed: the harness does not use root and does not tune the system.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Sum of the lengths of every regular file under `dir`.
pub fn dir_size(dir: &Path) -> Result<u64> {
    let mut total = 0u64;
    for f in files_under(dir) {
        total += std::fs::metadata(&f)
            .with_context(|| format!("stat {}", f.display()))?
            .len();
    }
    Ok(total)
}

/// Every regular file under `dir`, sorted.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(t) if t.is_file() => out.push(p),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// How the cold condition's OS-cache drop went (BENCHMARKS.md §3.8: the record says whether it succeeded).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheDrop {
    /// The method used.
    pub method: String,
    /// Files the eviction was requested for.
    pub files: usize,
    /// Files whose request failed.
    pub failed: usize,
    /// Whether residency was checked afterwards (no: neither `fincore` nor root `drop_caches` is used).
    pub verified: bool,
}

/// Asks the kernel to drop the page cache of each file: `dd iflag=nocache count=0`, which is
/// `posix_fadvise(POSIX_FADV_DONTNEED)` over the whole file. No root needed; clean pages only, so callers close
/// (and so sync) the index first. `/proc/sys/vm/drop_caches` needs root and is not used.
pub fn evict_page_cache(files: &[PathBuf]) -> CacheDrop {
    let mut failed = 0;
    for f in files {
        let ok = Command::new("dd")
            .arg(format!("if={}", f.display()))
            .args(["iflag=nocache", "count=0", "status=none"])
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            failed += 1;
        }
    }
    CacheDrop {
        method: "dd iflag=nocache count=0 (posix_fadvise DONTNEED) per index file; drop_caches not used (root)"
            .to_owned(),
        files: files.len(),
        failed,
        verified: false,
    }
}

/// A `kB` field of `/proc/self/status` (`VmHWM`, `VmRSS`).
pub fn self_status_kb(field: &str) -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    s.lines()
        .find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
}

/// Resets this process's `VmHWM` to its current RSS (`/proc/self/clear_refs` value 5, Linux ≥ 4.0, no root), so
/// a peak can be taken per phase. Returns whether the kernel accepted it.
pub fn reset_peak_rss() -> bool {
    std::fs::write("/proc/self/clear_refs", "5").is_ok()
}

/// The 1, 5 and 15 minute load averages.
pub fn loadavg() -> Option<[f64; 3]> {
    let s = std::fs::read_to_string("/proc/loadavg").ok()?;
    let mut it = s.split_whitespace().map(|x| x.parse::<f64>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

/// Other processes that would disturb a timing run: cargo, rustc, and other benchmark binaries.
pub fn competing_processes() -> Vec<String> {
    let me = std::process::id();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) else {
            continue;
        };
        let comm = comm.trim();
        if matches!(comm, "cargo" | "rustc" | "rust-analyzer" | "clippy-driver")
            || comm.starts_with("adapter-")
        {
            out.push(format!("{pid} {comm}"));
        }
    }
    out.sort();
    out
}

/// Temperatures in °C from `hwmon` sensors (`k10temp` and `coretemp` report the CPU), for the record and the
/// throttle check. Empty when the machine exposes none.
pub fn cpu_temps() -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/hwmon") else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = std::fs::read_to_string(p.join("name"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !matches!(name.as_str(), "k10temp" | "coretemp" | "zenpower") {
            continue;
        }
        for i in 1..=16 {
            let Ok(v) = std::fs::read_to_string(p.join(format!("temp{i}_input"))) else {
                continue;
            };
            if let Ok(milli) = v.trim().parse::<f64>() {
                let label = std::fs::read_to_string(p.join(format!("temp{i}_label")))
                    .map_or_else(|_| format!("temp{i}"), |l| l.trim().to_owned());
                out.push((format!("{name}/{label}"), milli / 1000.0));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The quiet-machine check of the run protocol (README.md): load below `max_load` and no competing process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quiet {
    /// Load averages when checked.
    pub load: Option<[f64; 3]>,
    /// Competing processes found.
    pub competing: Vec<String>,
    /// Whether the check passed.
    pub passed: bool,
}

/// Checks the machine once.
pub fn quiet_now(max_load: f64) -> Quiet {
    let load = loadavg();
    let competing = competing_processes();
    let passed = load.is_some_and(|l| l[0] < max_load) && competing.is_empty();
    Quiet {
        load,
        competing,
        passed,
    }
}

/// Busy CPU time of the whole machine, in clock ticks (`/proc/stat` `cpu` line: everything but idle and iowait).
pub fn system_busy_ticks() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    let line = s.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    let total: u64 = v.iter().take(8).sum();
    let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
    Some(total.saturating_sub(idle))
}

/// User plus system CPU time of a process and its waited-for children, in clock ticks (`/proc/<pid>/stat`
/// fields 14–17).
pub fn process_ticks(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may hold spaces: split after the last `)`.
    let rest = s.rsplit_once(')')?.1;
    let f: Vec<u64> = rest
        .split_whitespace()
        .skip(11)
        .take(4)
        .filter_map(|x| x.parse().ok())
        .collect();
    (f.len() == 4).then(|| f.iter().sum())
}

/// Clock ticks per second (`getconf CLK_TCK`; 100 on Linux unless the kernel was built otherwise).
pub fn ticks_per_second() -> f64 {
    command_output("getconf", &["CLK_TCK"])
        .and_then(|s| s.parse().ok())
        .unwrap_or(100.0)
}

/// Command output, trimmed; `None` when the command is missing or fails.
pub fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("a"), b"abc").unwrap();
        std::fs::write(d.path().join("sub/b"), b"de").unwrap();
        assert_eq!(dir_size(d.path()).unwrap(), 5);
        assert_eq!(files_under(d.path()).len(), 2);
        let drop = evict_page_cache(&files_under(d.path()));
        assert_eq!((drop.files, drop.failed), (2, 0));
    }

    #[test]
    fn proc_readers() {
        assert!(self_status_kb("VmHWM").is_some_and(|k| k > 0));
        assert!(self_status_kb("VmRSS").is_some_and(|k| k > 0));
        assert!(loadavg().is_some());
        assert!(system_busy_ticks().is_some());
        assert!(process_ticks(std::process::id()).is_some());
        assert!(ticks_per_second() > 0.0);
    }
}
