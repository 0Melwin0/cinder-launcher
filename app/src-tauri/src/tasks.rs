//! Background tasks (installs, runtime downloads) shown on the Downloads page.
//! The UI polls snapshots (ADR-4); the backend only emits a "tasks-changed"
//! nudge when a task starts or ends.

use launcher_download::{Progress, SpeedMeter};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Running,
    Done,
    Failed,
}

struct Task {
    id: u64,
    title: String,
    instance_id: Option<String>,
    progress: Arc<Progress>,
    state: TaskState,
    error: Option<String>,
    started: Instant,
    elapsed: Option<Duration>,
    meter: SpeedMeter,
    speed: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskView {
    pub id: u64,
    pub title: String,
    pub instance_id: Option<String>,
    pub state: TaskState,
    pub error: Option<String>,
    pub total_files: u64,
    pub finished_files: u64,
    pub downloaded_files: u64,
    pub failed_files: u64,
    pub bytes: u64,
    pub expected_bytes: u64,
    pub speed_bps: f64,
    pub elapsed_ms: u64,
}

#[derive(Default)]
pub struct Tasks {
    next: AtomicU64,
    list: Mutex<Vec<Task>>,
}

impl Tasks {
    pub fn start(&self, title: impl Into<String>, instance_id: Option<String>) -> (u64, Arc<Progress>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let progress = Arc::new(Progress::new());
        self.list.lock().unwrap().push(Task {
            id,
            title: title.into(),
            instance_id,
            progress: progress.clone(),
            state: TaskState::Running,
            error: None,
            started: Instant::now(),
            elapsed: None,
            meter: SpeedMeter::new(0),
            speed: 0.0,
        });
        (id, progress)
    }

    pub fn finish(&self, id: u64, result: Result<(), String>) {
        let mut list = self.list.lock().unwrap();
        if let Some(t) = list.iter_mut().find(|t| t.id == id) {
            t.elapsed = Some(t.started.elapsed());
            t.speed = 0.0;
            match result {
                Ok(()) => t.state = TaskState::Done,
                Err(e) => {
                    t.state = TaskState::Failed;
                    t.error = Some(e);
                }
            }
        }
    }

    pub fn snapshot(&self) -> Vec<TaskView> {
        let mut list = self.list.lock().unwrap();
        list.iter_mut()
            .rev()
            .map(|t| {
                let s = t.progress.snapshot();
                if t.state == TaskState::Running {
                    t.speed = t.meter.sample(s.bytes);
                }
                TaskView {
                    id: t.id,
                    title: t.title.clone(),
                    instance_id: t.instance_id.clone(),
                    state: t.state,
                    error: t.error.clone(),
                    total_files: s.total_files,
                    finished_files: s.finished_files(),
                    downloaded_files: s.downloaded_files,
                    failed_files: s.failed_files,
                    bytes: s.bytes,
                    expected_bytes: s.expected_bytes,
                    speed_bps: t.speed,
                    elapsed_ms: t.elapsed.unwrap_or_else(|| t.started.elapsed()).as_millis() as u64,
                }
            })
            .collect()
    }

    pub fn clear_finished(&self) {
        self.list.lock().unwrap().retain(|t| t.state == TaskState::Running);
    }

    pub fn running_titled(&self, title: &str) -> bool {
        self.list.lock().unwrap().iter().any(|t| t.state == TaskState::Running && t.title == title)
    }

    pub fn any_running(&self) -> bool {
        self.list.lock().unwrap().iter().any(|t| t.state == TaskState::Running)
    }

    pub fn running_for(&self, instance_id: &str) -> bool {
        self.list
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.state == TaskState::Running && t.instance_id.as_deref() == Some(instance_id))
    }
}
