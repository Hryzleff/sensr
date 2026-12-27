use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::platform::ProbeReading;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

include!(concat!(env!("OUT_DIR"), "/embedded_probe.rs"));

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROBE_POLL_TIMEOUT: Duration = Duration::from_secs(5);

struct RunningProbe {
    child: Child,
    stdin: ChildStdin,
    lines_rx: mpsc::Receiver<Result<String, String>>,
    last_stderr: Arc<Mutex<Option<String>>>,
}

pub struct ProbeManager {
    exe_path: Option<PathBuf>,
    dotnet_extract_dir: Option<PathBuf>,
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

fn resolve_probe_bin_dir(data_dir: &Path) -> PathBuf {
    // When elevated from an admin-ACL Program Files install, NEVER extract the elevated probe
    // into user-writable %APPDATA% or through an NTFS junction — use the canonical Program Files exe_dir\bin.
    if crate::tray::is_elevated() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(canonical_exe) = crate::tray::protected_program_files_exe(&exe) {
                if let Some(dir) = canonical_exe.parent() {
                    return dir.join("bin");
                }
            }
        }
    }
    data_dir.join("bin")
}

fn ensure_probe_extracted(data_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if EMBEDDED_PROBE.is_empty() {
        let dev = PathBuf::from("probe").join("publish").join("sensr-probe.exe");
        if dev.is_file() {
            return Some((dev, data_dir.join("bin").join("dotnet")));
        }
        return None;
    }

    let bin_dir = resolve_probe_bin_dir(data_dir);
    let extract_dir = bin_dir.join("dotnet");
    let _ = fs::create_dir_all(&extract_dir);
    let target_name = format!("sensr-probe-{EMBEDDED_PROBE_TAG}.exe");
    let target = bin_dir.join(&target_name);

    // Full byte-for-byte verification (never length-only); fail closed if write/rename fails
    let already_exact = fs::read(&target)
        .map(|existing| existing.as_slice() == EMBEDDED_PROBE)
        .unwrap_or(false);

    if !already_exact {
        if let Ok(entries) = fs::read_dir(&bin_dir) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.starts_with("sensr-probe-") && name != target_name {
                    let _ = fs::remove_file(ent.path());
                }
            }
        }
        let tmp = bin_dir.join(format!("{target_name}.{}.tmp", std::process::id()));
        if fs::write(&tmp, EMBEDDED_PROBE).is_err() {
            let _ = fs::remove_file(&tmp);
            return None;
        }
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::remove_file(&target);
            if fs::rename(&tmp, &target).is_err() {
                let _ = fs::remove_file(&tmp);
                return None;
            }
        }
    }

    if target.is_file() {
        Some((target, extract_dir))
    } else {
        None
    }
}

impl ProbeManager {
    pub fn new(data_dir: &Path) -> Self {
        let (exe_path, dotnet_extract_dir) = match ensure_probe_extracted(data_dir) {
            Some((exe, ext)) => (Some(exe), Some(ext)),
            None => (None, None),
        };
        let job_raw = create_kill_on_close_job();
        Self {
            exe_path,
            dotnet_extract_dir,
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

        let mut cmd = Command::new(exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        // Keep .NET single-file native DLL extraction inside the same protected directory (never %TEMP%)
        if let Some(ref ext_dir) = self.dotnet_extract_dir {
            let _ = fs::create_dir_all(ext_dir);
            cmd.env("DOTNET_BUNDLE_EXTRACT_BASE_DIR", ext_dir);
        }
        let mut child = cmd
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
        let stderr = child.stderr.take();

        // Dedicated reader thread enables bounded recv_timeout so a hung LHM driver cannot wedge poller
        let (lines_tx, lines_rx) = mpsc::sync_channel::<Result<String, String>>(2);
        let _ = thread::Builder::new()
            .name("probe-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = String::with_capacity(16 * 1024);
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            let _ = lines_tx.send(Err("probe closed stdout".to_string()));
                            break;
                        }
                        Ok(_) => {
                            if lines_tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = lines_tx.send(Err(format!("probe read: {e}")));
                            break;
                        }
                    }
                }
            });

        let last_stderr: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        if let Some(err_pipe) = stderr {
            let err_store = Arc::clone(&last_stderr);
            let _ = thread::Builder::new()
                .name("probe-stderr".into())
                .spawn(move || {
                    let mut reader = BufReader::new(err_pipe);
                    let mut buf = String::new();
                    while let Ok(n) = reader.read_line(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        let trimmed = buf.trim();
                        if !trimmed.is_empty() {
                            let capped: String = trimmed.chars().take(240).collect();
                            *err_store.lock().unwrap_or_else(|e| e.into_inner()) = Some(capped);
                        }
                        buf.clear();
                    }
                });
        }

        self.running = Some(RunningProbe {
            child,
            stdin,
            lines_rx,
            last_stderr,
        });
        Ok(())
    }

    fn kill_running(&mut self) {
        if let Some(mut r) = self.running.take() {
            let _ = r.stdin.write_all(b"quit\n");
            let _ = r.stdin.flush();
            drop(r.stdin);
            // Allow up to 300ms for probe computer.Close() to release PawnIO/NVAPI handles cleanly
            let mut exited = false;
            for _ in 0..6 {
                if matches!(r.child.try_wait(), Ok(Some(_))) {
                    exited = true;
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            if !exited {
                let _ = r.child.kill();
                let _ = r.child.wait();
            }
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

            let line = match r.lines_rx.recv_timeout(PROBE_POLL_TIMEOUT) {
                Ok(Ok(l)) => l,
                Ok(Err(e)) => {
                    let stderr_note = r
                        .last_stderr
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    return Err(match stderr_note {
                        Some(msg) => format!("{e} ({msg})"),
                        None => e,
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err("probe poll timed out after 5s".to_string());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("probe stdout reader disconnected".to_string());
                }
            };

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
