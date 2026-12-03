//! The environment block of every results file (BENCHMARKS.md §9). Recorded as found: the harness never changes
//! the governor, turbo, or anything else.

use std::path::Path;
use std::process::Command;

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
    /// Persia git SHA, with `-dirty` when a tracked file differs from it (docs included).
    pub git_sha: String,
    /// The tracked paths behind `-dirty`, staged or not (a rename lists both paths), so a reader can tell a docs
    /// edit from a code change (ROADMAP 15.2.36). Empty on a clean tree, and in results files written before it.
    #[serde(default)]
    pub dirty_paths: Vec<String>,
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
    let (git_sha, dirty_paths) = git_state(repo);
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
        git_sha,
        dirty_paths,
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

/// The SHA (`-dirty` when a tracked file differs) and the paths that differ, from one `git status`.
fn git_state(repo: &Path) -> (String, Vec<String>) {
    let r = repo.to_string_lossy();
    let sha = command_output("git", &["-C", &r, "rev-parse", "HEAD"])
        .unwrap_or_else(|| "unknown".to_owned());
    // Not `command_output`: its trim would eat the first entry's leading status space.
    let paths = Command::new("git")
        .args([
            "-C",
            &r,
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| porcelain_paths(&o.stdout))
        .unwrap_or_default();
    let sha = if paths.is_empty() {
        sha
    } else {
        format!("{sha}-dirty")
    };
    (sha, paths)
}

/// The paths of `git status --porcelain=v1 -z`: entries `XY <path>` separated by NUL, a rename or copy followed by
/// its source path as the next field.
fn porcelain_paths(out: &[u8]) -> Vec<String> {
    let mut fields = out.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut paths = Vec::new();
    while let Some(entry) = fields.next() {
        let (Some(status), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        paths.push(String::from_utf8_lossy(path).into_owned());
        if status.iter().any(|s| matches!(s, b'R' | b'C'))
            && let Some(source) = fields.next()
        {
            paths.push(String::from_utf8_lossy(source).into_owned());
        }
    }
    paths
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

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    /// ROADMAP 15.2.36: a dirty tree's paths are in `env`, a docs edit told apart from a code change, and untracked
    /// files do not count.
    #[test]
    fn a_dirty_trees_paths_are_recorded() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path();
        git(repo, &["init", "-q"]);
        std::fs::create_dir(repo.join("docs")).unwrap();
        std::fs::write(repo.join("docs/note.md"), "a\n").unwrap();
        std::fs::write(repo.join("lib.rs"), "a\n").unwrap();
        std::fs::write(repo.join("old.rs"), "a\nb\nc\n").unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", "c"]);

        let (sha, paths) = git_state(repo);
        assert!(!sha.ends_with("-dirty"), "{sha}");
        assert_eq!(sha.len(), 40);
        assert!(paths.is_empty(), "{paths:?}");

        std::fs::write(repo.join("docs/note.md"), "b\n").unwrap();
        std::fs::write(repo.join("untracked.rs"), "a\n").unwrap();
        let e = capture(repo, repo);
        assert_eq!(e.git_sha, format!("{sha}-dirty"));
        assert_eq!(e.dirty_paths, ["docs/note.md"]);

        std::fs::write(repo.join("lib.rs"), "b\n").unwrap();
        git(repo, &["mv", "old.rs", "new.rs"]);
        let (_, mut paths) = git_state(repo);
        paths.sort();
        assert_eq!(paths, ["docs/note.md", "lib.rs", "new.rs", "old.rs"]);
    }

    #[test]
    fn porcelain_fields_are_parsed() {
        assert_eq!(porcelain_paths(b""), Vec::<String>::new());
        assert_eq!(
            porcelain_paths(b" M a b.md\0M  src/x.rs\0R  new.rs\0old.rs\0"),
            ["a b.md", "src/x.rs", "new.rs", "old.rs"]
        );
        // A truncated entry is skipped, not a panic.
        assert_eq!(porcelain_paths(b"M\0 M ok\0"), ["ok"]);
    }

    /// Results files written before `dirty_paths` still read.
    #[test]
    fn an_env_without_dirty_paths_reads() {
        let mut v = serde_json::to_value(capture(Path::new("."), Path::new("."))).unwrap();
        v.as_object_mut().unwrap().remove("dirty_paths");
        let e: Env = serde_json::from_value(v).unwrap();
        assert_eq!(e.dirty_paths, Vec::<String>::new());
    }
}
