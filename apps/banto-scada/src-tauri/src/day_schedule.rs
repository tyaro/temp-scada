use crate::{auth::AuthState, RecordingRuntime};
use scada_host::committed_day::schedule::Schedule;
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::{watch, Mutex};

pub struct Worker {
    stop: watch::Sender<bool>,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let Some(setting) = std::env::var_os("SCADA_COMMITTED_DAY_SCHEDULE") else {
        return;
    };
    let Ok(schedule) = Schedule::parse(&setting.to_string_lossy()) else {
        eprintln!(
            "[banto-scada] invalid SCADA_COMMITTED_DAY_SCHEDULE; automatic day sealing disabled"
        );
        return;
    };
    let (stop, receiver) = watch::channel(false);
    let handle = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let auth = handle.state::<AuthState>();
        let Some(gate) = auth.get().ok().and_then(|auth| auth.recording_gate()) else {
            return;
        };
        let runtime = handle.state::<RecordingRuntime>();
        let (_, cleanup) = tokio::join!(
            schedule.run(receiver.clone(), |date| {
                runtime.check_scheduled_day(gate, &schedule, date)
            }),
            runtime.run_scheduled_cleanup(&schedule, receiver)
        );
        if let Err(error) = cleanup {
            eprintln!("[banto-scada] committed-day cleanup stopped: {error}");
        }
    });
    app.manage(Worker {
        stop,
        task: Mutex::new(Some(task)),
    });
}

impl Worker {
    pub fn request_stop(&self) {
        self.stop.send_replace(true);
    }
    pub async fn join(&self) {
        if let Some(task) = self.task.lock().await.take() {
            if let Err(error) = task.await {
                eprintln!("[banto-scada] day sealing worker stopped: {error}");
            }
        }
    }
}
