use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

include!(concat!(env!("OUT_DIR"), "/embedded_probe.rs"));

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Deserialize)]
pub struct ProbeSensor {
    pub id: String,
    pub name: String,
    pub hw: String,
    pub val: f64,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

#[derive(Deserialize)]
pub struct ProbeReading {
    pub sensors: Vec<ProbeSensor>,
}

struct RunningProbe {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub struct ProbeManager {
    exe_path: Option<PathBuf>,
    job_raw: isize,
    running: Option<RunningProbe>,
    last_spawn_attempt: Option<Instant>,
}

fn create_kill_on_close_job() -> isize {
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else {
            return 0;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job.0 as isize
    }
}

fn ensure_probe_extracted(data_dir: &Path) -> Option<PathBuf> {
    if EMBEDDED_PROBE.is_empty() {
        // Dev fallback: check ../probe/publish/sensr-probe.exe
        let dev = PathBuf::from("probe").join("publish").join("sensr-probe.exe");
        if dev.is_file() {
            return Some(dev);
        }
        return None;
    }

    let bin_dir = data_dir.join("bin");
    let _ = fs::create_dir_all(&bin_dir);
    let target_name = format!("sensr-probe-{EMBEDDED_PROBE_TAG}.exe");
    let target = bin_dir.join(&target_name);

    let needs_write = match fs::metadata(&target) {
        Ok(m) => m.len() != EMBEDDED_PROBE.len() as u64,
        Err(_) => true,
    };

    if needs_write {
        // Remove stale probe binaries from older versions (ignore locked files)
        if let Ok(entries) = fs::read_dir(&bin_dir) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.starts_with("sensr-probe-") && name != target_name {
                    let _ = fs::remove_file(ent.path());
                }
            }
        }
        let tmp = bin_dir.join(format!("{target_name}.tmp"));
        if fs::write(&tmp, EMBEDDED_PROBE).is_ok() {
            let _ = fs::rename(&tmp, &target);
        }
    }

    if target.is_file() {
        Some(target)
    } else {
        None
    }
}

impl ProbeManager {
    pub fn new(data_dir: &Path) -> Self {
        let exe_path = ensure_probe_extracted(data_dir);
        let job_raw = create_kill_on_close_job();
        Self {
            exe_path,
            job_raw,
            running: None,
            last_spawn_attempt: None,
        }
    }

    fn spawn(&mut self) -> Result<(), String> {
        let Some(ref exe) = self.exe_path else {
            return Err("Sensor probe binary not embedded".to_string());
        };
        if let Some(t) = self.last_spawn_attempt {
            if t.elapsed() < Duration::from_secs(3) {
                return Err("Sensor probe restarting...".to_string());
            }
        }
        self.last_spawn_attempt = Some(Instant::now());

        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to start sensor probe: {e}"))?;

        if self.job_raw != 0 {
            unsafe {
                let job = HANDLE(self.job_raw as *mut _);
                let proc_h = HANDLE(child.as_raw_handle() as *mut _);
                let _ = AssignProcessToJobObject(job, proc_h);
            }
        }

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "probe stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "probe stdout unavailable".to_string())?;

        self.running = Some(RunningProbe {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        });
        Ok(())
    }

    fn kill_running(&mut self) {
        if let Some(mut r) = self.running.take() {
            let _ = r.stdin.write_all(b"quit\n");
            let _ = r.stdin.flush();
            drop(r.stdin);
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }

    pub fn poll(&mut self) -> Result<ProbeReading, String> {
        if self.running.is_none() {
            self.spawn()?;
        }

        let res = (|| -> Result<ProbeReading, String> {
            let r = self
                .running
                .as_mut()
                .ok_or_else(|| "probe not running".to_string())?;
            r.stdin
                .write_all(b"poll\n")
                .map_err(|e| format!("probe write: {e}"))?;
            r.stdin.flush().map_err(|e| format!("probe flush: {e}"))?;

            let mut line = String::with_capacity(16 * 1024);
            let n = r
                .stdout
                .read_line(&mut line)
                .map_err(|e| format!("probe read: {e}"))?;
            if n == 0 {
                return Err("probe closed stdout".to_string());
            }
            serde_json::from_str::<ProbeReading>(line.trim())
                .map_err(|e| format!("probe json: {e}"))
        })();

        if res.is_err() {
            self.kill_running();
        }
        res
    }
}

impl Drop for ProbeManager {
    fn drop(&mut self) {
        self.kill_running();
        if self.job_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.job_raw as *mut _));
            }
            self.job_raw = 0;
        }
    }
}
