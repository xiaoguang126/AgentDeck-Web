use crate::config::AppConfig;
use crate::supervisor::{LogLine, ProcEntry};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, RwLock};

pub const MAX_LOG_LINES: usize = 4000;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<RwLock<AppConfig>>,
    pub procs: Arc<Mutex<HashMap<String, ProcEntry>>>,
    pub logs: Arc<Mutex<HashMap<String, VecDeque<LogLine>>>>,
    pub client: reqwest::Client,
    pub events: broadcast::Sender<Value>,
    pub relay_running: Arc<AtomicBool>,
}

impl AppState {
    pub fn new(cfg: AppConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("failed to build HTTP client");
        let (events, _) = broadcast::channel(1024);
        Self {
            config: Arc::new(RwLock::new(cfg)),
            procs: Arc::new(Mutex::new(HashMap::new())),
            logs: Arc::new(Mutex::new(HashMap::new())),
            client,
            events,
            relay_running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn emit(&self, event: Value) {
        let _ = self.events.send(event);
    }

    pub fn push_log(&self, project_id: &str, stream: &str, line: String) {
        let at = chrono::Local::now().format("%H:%M:%S").to_string();
        let entry = LogLine {
            at: at.clone(),
            stream: stream.to_string(),
            line: line.clone(),
        };
        if let Ok(mut logs) = self.logs.lock() {
            let buf = logs
                .entry(project_id.to_string())
                .or_insert_with(VecDeque::new);
            buf.push_back(entry);
            while buf.len() > MAX_LOG_LINES {
                buf.pop_front();
            }
        }
        self.emit(serde_json::json!({
            "type": "engine-log",
            "project_id": project_id,
            "stream": stream,
            "line": line,
            "at": at,
        }));
    }

    pub fn is_running(&self, project_id: &str) -> bool {
        self.procs
            .lock()
            .map(|p| p.contains_key(project_id))
            .unwrap_or(false)
    }
}
