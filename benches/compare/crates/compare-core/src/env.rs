//! The environment block of every results file (BENCHMARKS.md §9). Recorded as found: the harness never changes
//! the governor, turbo, or anything else.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sys::{command_output, cpu_temps, loadavg};

/// The label every output of this harness carries.
pub const LABEL: &str = "internal, single desktop, not publishable";

/// What the machine was when the results were taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Env {
    /// [`LABEL`].
    pub label: String,
    /// CPU model name.
    pub cpu_model: String,
    /// Sockets, cores per socket, threads per core, logical CPUs.
    pub cpu_topology: String,
    /// Physical cores.
    pub cores: u32,
    /// Logical CPUs online.
    pub threads: u32,
    /// Minimum and maximum frequency in MHz (`lscpu`).
    pub cpu_mhz: String,
    /// Every distinct `scaling_governor` across CPUs, as found.
    pub governor: Vec<String>,
    /// `cpufreq/boost` or `intel_pstate/no_turbo`, as found.
    pub turbo: String,
    /// SMT state (`/sys/devices/system/cpu/smt/control`).
    pub smt: String,
    /// `MemTotal` in kB.
    pub ram_kb: u64,
    /// The data directory's device, model, rotational flag, filesystem and mount options.
    pub disk: String,
    /// `PRETTY_NAME` from `/etc/os-release`.
    pub os: String,
    /// `uname -r`.
    pub kernel: String,
    /// `systemd-detect-virt` (`none` is bare metal).
    pub virtualization: String,
    /// `rustc -V` of the toolchain that built the harness.
    pub rustc: String,
    /// Persia git SHA, with `-dirty` when the tree has changes.
    pub git_sha: String,
    /// Load averages at capture.
    pub load: Option<[f64; 3]>,
    /// CPU temperatures at capture.
    pub temps_c: Vec<(String, f64)>,
    /// `uptime` at capture.
    pub uptime: String,
    /// The latency clock.
    pub clock: String,
}

/// Captures the environment. `data_dir` is where indexes are written; `repo` is the persia checkout.
pub fn capture(data_dir: &Path, repo: &Path) -> Env {
    let lscpu = command_output("lscpu", &[]).unwrap_or_default();
    let field = |name: &str| {
        lscpu
            .lines()
            .find_map(|l| {
                l.strip_prefix(name)?
                    .strip_prefix(':')
                    .map(|v| v.trim().to_owned())
            })
            .unwrap_or_default()
    };
    let num = |s: String| s.parse::<u32>().unwrap_or(0);
    let sockets = num(field("Socket(s)"));
    let per_socket = num(field("Core(s) per socket"));
    let per_core = num(field("Thread(s) per core"));
    let threads = num(field("CPU(s)"));
    let read = |p: &str| std::fs::read_to_string(p).map(|s| s.trim().to_owned()).ok();
    Env {
        label: LABEL.to_owned(),
        cpu_model: field("Model name"),
        cpu_topology: format!(
            "{sockets} socket(s) x {per_socket} core(s) x {per_core} thread(s) = {threads} logical"
        ),
        cores: sockets.max(1) * per_socket,
        threads,
        cpu_mhz: format!("min {} max {}", field("CPU min MHz"), field("CPU max MHz")),
        governor: governors(),
        turbo: read("/sys/devices/system/cpu/cpufreq/boost")
            .map(|b| format!("cpufreq/boost={b}"))
            .or_else(|| {
                read("/sys/devices/system/cpu/intel_pstate/no_turbo")
                    .map(|t| format!("no_turbo={t}"))
            })
            .unwrap_or_else(|| "unknown".to_owned()),
        smt: read("/sys/devices/system/cpu/smt/control").unwrap_or_else(|| "unknown".to_owned()),
        ram_kb: read("/proc/meminfo")
            .and_then(|m| {
                m.lines().find_map(|l| {
                    l.strip_prefix("MemTotal:")?
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                })
            })
            .unwrap_or(0),
        disk: disk_of(data_dir),
        os: read("/etc/os-release")
            .and_then(|s| {
                s.lines().find_map(|l| {
                    l.strip_prefix("PRETTY_NAME=")
                        .map(|v| v.trim_matches('"').to_owned())
                })
            })
            .unwrap_or_default(),
        kernel: command_output("uname", &["-r"]).unwrap_or_default(),
        virtualization: command_output("systemd-detect-virt", &[])
            .unwrap_or_else(|| "none".to_owned()),
        rustc: command_output("rustc", &["-V"]).unwrap_or_default(),
        git_sha: git_sha(repo),
        load: loadavg(),
        temps_c: cpu_temps(),
        uptime: command_output("uptime", &[]).unwrap_or_default(),
        clock: "std::time::Instant (CLOCK_MONOTONIC), harness side".to_owned(),
    }
}

/// Every distinct governor across CPUs.
pub fn governors() -> Vec<String> {
    let mut out: Vec<String> = (0..1024)
        .map_while(|i| {
            std::fs::read_to_string(format!(
                "/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_governor"
            ))
            .ok()
        })
        .map(|g| g.trim().to_owned())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn disk_of(dir: &Path) -> String {
    let d = dir.to_string_lossy();
    let mount = command_output("findmnt", &["-n", "-T", &d, "-o", "SOURCE,FSTYPE,OPTIONS"])
        .unwrap_or_default();
    let source = mount
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    let parent = command_output("lsblk", &["-no", "PKNAME", &source]).unwrap_or_default();
    let dev = if parent.is_empty() {
        source.clone()
    } else {
        format!("/dev/{}", parent.lines().next().unwrap_or(""))
    };
    let model = command_output("lsblk", &["-dno", "MODEL,ROTA,TRAN", &dev]).unwrap_or_default();
    format!("{mount} | device {dev}: {model} (ROTA 1 = rotational)")
}

fn git_sha(repo: &Path) -> String {
    let r = repo.to_string_lossy();
    let sha = command_output("git", &["-C", &r, "rev-parse", "HEAD"])
        .unwrap_or_else(|| "unknown".to_owned());
    let dirty = command_output(
        "git",
        &["-C", &r, "status", "--porcelain", "--untracked-files=no"],
    )
    .is_some_and(|s| !s.is_empty());
    if dirty { format!("{sha}-dirty") } else { sha }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_the_basics() {
        let e = capture(Path::new("."), Path::new("."));
        assert_eq!(e.label, LABEL);
        assert!(e.threads > 0);
        assert!(e.ram_kb > 0);
        assert_ne!(e.kernel, "");
    }
}
