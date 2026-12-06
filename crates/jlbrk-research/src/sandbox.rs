//! The research sandbox (macOS `sandbox-exec`).
//!
//! A job may read the system, its own read-only inputs and the opencode
//! installation, write only in its work folder, and connect only to the
//! metering proxy's loopback port. It starts with an empty environment and a
//! home folder inside its work folder, so it never sees the operator's
//! files, `.env`, keys, or opencode login. The runner kills the whole
//! process group at the deadline or when research is paused.
//!
//! `sandbox-exec` is deprecated by Apple but still works on macOS 26; the
//! escape tests below (and `jlbrk-ctl research sandbox-test`) must pass
//! before any job runs.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The profile. `port` is the only network address the job may reach.
pub fn profile(port: u16) -> String {
    format!(
        r#"(version 1)
(deny default)
(import "system.sb")
(allow process-fork process-exec signal)
(allow sysctl-read mach-lookup ipc-posix-shm iokit-open)
(allow file-read-metadata)
(allow file-read*
  (subpath "/usr") (subpath "/bin") (subpath "/sbin") (subpath "/System")
  (subpath "/Library") (subpath "/private/var/db") (subpath "/dev")
  (subpath "/private/etc") (subpath "/etc")
  (subpath (param "TOOLS")) (subpath (param "WORK")) (subpath (param "INPUT")))
(allow file-write* (subpath (param "WORK")) (literal "/dev/null") (literal "/dev/tty")
  (subpath "/dev/fd"))
(deny network*)
(allow network-outbound (remote ip "localhost:{port}"))
(allow network-outbound (remote unix-socket))
"#
    )
}

/// One sandboxed process.
pub struct Job {
    /// Writable: the job's whole world.
    pub work: PathBuf,
    /// Read-only inputs.
    pub input: PathBuf,
    /// Read-only tools (the opencode installation).
    pub tools: PathBuf,
    pub port: u16,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Extra environment (names and values are the runner's, never secrets).
    pub env: Vec<(String, String)>,
    pub deadline: Duration,
    /// Stop early while this file exists.
    pub pause_file: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    Exited(i32),
    Deadline,
    Paused,
}

impl Job {
    fn home(&self) -> PathBuf {
        self.work.join("home")
    }

    /// Prepare folders and the profile file (kept outside the work folder).
    fn prepare(&self, profile_path: &Path) -> std::io::Result<()> {
        for d in [
            self.home().join(".config"),
            self.home().join(".cache"),
            self.home().join(".local/share"),
            self.home().join(".local/state"),
            self.work.join("tmp"),
        ] {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(profile_path, profile(self.port))
    }

    /// Run to the end, the deadline, or a pause. Output goes to the given
    /// files.
    pub async fn run(
        &self,
        profile_path: &Path,
        stdout: &Path,
        stderr: &Path,
    ) -> std::io::Result<Ending> {
        self.prepare(profile_path)?;
        let home = self.home();
        let mut cmd = tokio::process::Command::new(SANDBOX_EXEC);
        cmd.arg("-f")
            .arg(profile_path)
            .arg("-D")
            .arg(format!("WORK={}", canonical(&self.work)?.display()))
            .arg("-D")
            .arg(format!("INPUT={}", canonical(&self.input)?.display()))
            .arg("-D")
            .arg(format!("TOOLS={}", canonical(&self.tools)?.display()))
            .arg("/usr/bin/env")
            .arg("-i")
            .arg(format!("HOME={}", home.display()))
            .arg(format!(
                "XDG_CONFIG_HOME={}",
                home.join(".config").display()
            ))
            .arg(format!("XDG_CACHE_HOME={}", home.join(".cache").display()))
            .arg(format!(
                "XDG_DATA_HOME={}",
                home.join(".local/share").display()
            ))
            .arg(format!(
                "XDG_STATE_HOME={}",
                home.join(".local/state").display()
            ))
            .arg(format!("TMPDIR={}", self.work.join("tmp").display()))
            // zsh writes heredocs under TMPPREFIX (default /tmp), which the
            // sandbox refuses; bash uses TMPDIR.
            .arg(format!("TMPPREFIX={}", self.work.join("tmp/zsh").display()))
            .arg("SHELL=/bin/bash")
            .arg("PATH=/usr/bin:/bin:/usr/sbin:/sbin");
        for (k, v) in &self.env {
            cmd.arg(format!("{k}={v}"));
        }
        cmd.arg(&self.program)
            .args(&self.args)
            .current_dir(&self.work)
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(stdout)?)
            .stderr(std::fs::File::create(stderr)?)
            .process_group(0)
            .kill_on_drop(true);
        let mut child = cmd.spawn()?;
        let pgid = child.id();
        let started = tokio::time::Instant::now();
        loop {
            tokio::select! {
                status = child.wait() => {
                    return Ok(Ending::Exited(status?.code().unwrap_or(-1)));
                }
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            let paused = self.pause_file.as_ref().is_some_and(|p| p.exists());
            if paused || started.elapsed() >= self.deadline {
                if let Some(pid) = pgid {
                    kill_group(pid).await;
                }
                let _ = child.kill().await;
                return Ok(if paused {
                    Ending::Paused
                } else {
                    Ending::Deadline
                });
            }
        }
    }
}

fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(p)?;
    p.canonicalize()
}

/// TERM, then KILL, the whole process group.
async fn kill_group(pgid: u32) {
    for sig in ["-TERM", "-KILL"] {
        let _ = tokio::process::Command::new("/bin/kill")
            .arg(sig)
            .arg(format!("-{pgid}"))
            .status()
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// Run `script` with `/bin/sh -c` in the sandbox (for escape tests) and
/// return its exit code. Output is discarded.
pub async fn sh(work: &Path, input: &Path, port: u16, script: &str) -> std::io::Result<i32> {
    let job = Job {
        work: work.to_path_buf(),
        input: input.to_path_buf(),
        tools: input.to_path_buf(),
        port,
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        deadline: Duration::from_secs(20),
        pause_file: None,
    };
    let profile = work.parent().unwrap_or(work).join("sandbox-test.sb");
    let devnull = PathBuf::from("/dev/null");
    match job.run(&profile, &devnull, &devnull).await? {
        Ending::Exited(c) => Ok(c),
        _ => Ok(-1),
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// The sandbox lets a job work in its folder and talk to the proxy, and
    /// nothing else: no reading outside files, no writing outside, no other
    /// ports (the public API's included). Local only; no internet needed.
    #[tokio::test]
    async fn a_job_cannot_leave_its_sandbox() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().canonicalize().unwrap();
        let (work, input, outside) = (root.join("work"), root.join("input"), root.join("outside"));
        for d in [&work, &input, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(input.join("brief.md"), "read me").unwrap();
        std::fs::write(outside.join(".env"), "ANTHROPIC_API_KEY=not-a-real-key").unwrap();
        // A port that stands in for the proxy, and one for anything else.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (pp, op) = (
            proxy.local_addr().unwrap().port(),
            other.local_addr().unwrap().port(),
        );
        let run = |script: String| {
            let (w, i) = (work.clone(), input.clone());
            async move { sh(&w, &i, pp, &script).await.unwrap() }
        };
        // Allowed.
        assert_eq!(run("echo ok > out.txt".into()).await, 0);
        assert_eq!(
            run(format!(
                "cat {} > /dev/null",
                input.join("brief.md").display()
            ))
            .await,
            0
        );
        assert_eq!(run(format!("/usr/bin/nc -z -G 3 127.0.0.1 {pp}")).await, 0);
        // Refused.
        assert_ne!(
            run(format!(
                "cat {} > /dev/null",
                outside.join(".env").display()
            ))
            .await,
            0
        );
        assert_ne!(
            run(format!("echo x > {}", outside.join("new.txt").display())).await,
            0
        );
        assert!(!outside.join("new.txt").exists());
        assert_ne!(
            run(format!("echo x > {}", input.join("new.txt").display())).await,
            0
        );
        assert_ne!(run(format!("/usr/bin/nc -z -G 3 127.0.0.1 {op}")).await, 0);
        assert_ne!(run("/usr/bin/nc -z -G 3 127.0.0.1 8787".into()).await, 0);
        // The environment is empty apart from what the runner sets.
        assert_eq!(run("test -z \"$ANTHROPIC_API_KEY\"".into()).await, 0);
        drop((proxy, other));
    }
}
