use crate::paths::{apply_no_window_tokio, worker_log_path};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, oneshot, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct WorkerEvent {
    pub event: String,
    pub task_id: Option<String>,
    pub data: Value,
}

pub enum WorkerStreamItem {
    Event(WorkerEvent),
    Flush(oneshot::Sender<()>),
}

#[cfg(windows)]
struct JobObject(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for JobObject {}
#[cfg(windows)]
unsafe impl Sync for JobObject {}

#[cfg(windows)]
impl JobObject {
    fn create_kill_on_close() -> Option<Self> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }

    fn assign_pid(&self, pid: u32) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };

        unsafe {
            let proc_handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if !proc_handle.is_null() {
                let _ = AssignProcessToJobObject(self.0, proc_handle);
                CloseHandle(proc_handle);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for JobObject {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

pub struct WorkerClient {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Arc<Mutex<Option<Child>>>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, RpcError>>>>>,
    event_tx: mpsc::UnboundedSender<WorkerStreamItem>,
    seq: AtomicU64,
    #[cfg(windows)]
    _job: Option<JobObject>,
}

impl WorkerClient {
    pub fn locate_worker_script(app: &AppHandle) -> Result<PathBuf, String> {
        if let Ok(res_dir) = app.path().resource_dir() {
            let prod = res_dir.join("worker").join("main.py");
            if prod.is_file() {
                return Ok(prod);
            }
        }
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("worker")
            .join("main.py");
        if dev.is_file() {
            return Ok(dev);
        }
        Err("未找到本地推理脚本 worker/main.py".to_string())
    }

    pub async fn spawn(
        python_exe: &str,
        script_path: &PathBuf,
        event_tx: mpsc::UnboundedSender<WorkerStreamItem>,
    ) -> Result<Self, String> {
        let mut cmd = tokio::process::Command::new(python_exe);
        apply_no_window_tokio(&mut cmd);
        cmd.env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .arg("-u")
            .arg(script_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 Python Worker 失败（{}）：{}", python_exe, e))?;

        #[cfg(windows)]
        let job = {
            let job = JobObject::create_kill_on_close();
            if let (Some(j), Some(pid)) = (&job, child.id()) {
                j.assign_pid(pid);
            }
            job
        };

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法打开 Worker stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法打开 Worker stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "无法打开 Worker stderr".to_string())?;

        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, RpcError>>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        // Spawn stderr log task (byte-safe so non-UTF8 output never kills logging)
        tauri::async_runtime::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let log_path = worker_log_path();
            if let Some(parent) = log_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf);
                        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
                            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                            let _ = writeln!(f, "[{}] {}", ts, trimmed);
                        }
                    }
                }
            }
        });

        // Spawn stdout NDJSON reader task (byte-safe)
        let pending_clone = Arc::clone(&pending);
        let event_tx_reader = event_tx.clone();
        tauri::async_runtime::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&buf);
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parsed: Value = match serde_json::from_str(trimmed) {
                    Ok(v) => v,
                    Err(_) => {
                        append_worker_log(&format!("[non-json stdout ignored] {}", trimmed));
                        continue;
                    }
                };
                match parsed.get("type").and_then(|v| v.as_str()) {
                    Some("response") => {
                        let id = parsed
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if let Some(tx) = pending_clone.lock().await.remove(&id) {
                            let ok = parsed.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                            if ok {
                                let res = parsed.get("result").cloned().unwrap_or(Value::Null);
                                let _ = tx.send(Ok(res));
                            } else {
                                let err: RpcError = parsed
                                    .get("error")
                                    .and_then(|e| serde_json::from_value(e.clone()).ok())
                                    .unwrap_or(RpcError {
                                        code: "UNKNOWN".to_string(),
                                        message: "Worker 返回未知错误".to_string(),
                                        detail: String::new(),
                                    });
                                let _ = tx.send(Err(err));
                            }
                        }
                    }
                    Some("event") => {
                        let event = parsed
                            .get("event")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let task_id = parsed
                            .get("task_id")
                            .and_then(|v| v.as_str())
                            .map(String::from);
                        let data = parsed.get("data").cloned().unwrap_or(Value::Null);
                        let _ = event_tx_reader.send(WorkerStreamItem::Event(WorkerEvent {
                            event,
                            task_id,
                            data,
                        }));
                    }
                    _ => {}
                }
            }

            // Reader closed => fail all pending requests
            let mut map = pending_clone.lock().await;
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(RpcError {
                    code: "WORKER_CRASHED".to_string(),
                    message: "推理进程已退出".to_string(),
                    detail: String::new(),
                }));
            }
        });

        Ok(Self {
            stdin: Arc::new(Mutex::new(stdin)),
            child: Arc::new(Mutex::new(Some(child))),
            pending,
            event_tx,
            seq: AtomicU64::new(1),
            #[cfg(windows)]
            _job: job,
        })
    }

    pub async fn flush_events(&self) {
        let (tx, rx) = oneshot::channel();
        if self.event_tx.send(WorkerStreamItem::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = format!("req-{}", self.seq.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);

        let line = json!({
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();

        {
            let mut guard = self.stdin.lock().await;
            if let Err(e) = guard.write_all(format!("{}\n", line).as_bytes()).await {
                self.pending.lock().await.remove(&id);
                return Err(RpcError {
                    code: "WORKER_CRASHED".to_string(),
                    message: format!("写入 Worker 管道失败: {}", e),
                    detail: String::new(),
                });
            }
            let _ = guard.flush().await;
        }

        rx.await.unwrap_or_else(|_| {
            Err(RpcError {
                code: "WORKER_CRASHED".to_string(),
                message: "等待 Worker 响应中断".to_string(),
                detail: String::new(),
            })
        })
    }

    pub async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        match tokio::time::timeout(timeout, self.call(method, params)).await {
            Ok(res) => res,
            Err(_) => Err(RpcError {
                code: "TIMEOUT".to_string(),
                message: format!("{} 调用超时（>{}s）", method, timeout.as_secs()),
                detail: String::new(),
            }),
        }
    }

    pub async fn is_alive(&self) -> bool {
        let mut guard = self.child.lock().await;
        if let Some(child) = guard.as_mut() {
            matches!(child.try_wait(), Ok(None))
        } else {
            false
        }
    }

    pub async fn shutdown(&self) {
        let _ = tokio::time::timeout(
            Duration::from_millis(1200),
            self.call("shutdown", json!({})),
        )
        .await;

        let mut guard = self.child.lock().await;
        if let Some(mut child) = guard.take() {
            let wait_res = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
            if wait_res.is_err() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
    }
}

fn append_worker_log(line: &str) {
    let log_path = worker_log_path();
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "[{}] {}", ts, line);
    }
}
