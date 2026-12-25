use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct TaskGate {
    semaphore: Arc<Semaphore>,
    waiting: Arc<AtomicU64>,
    tokens: Arc<Mutex<HashMap<i64, CancellationToken>>>,
    consecutive_failures: Arc<AtomicU64>,
}

pub struct TaskGrant {
    pub wait_ms: i64,
    pub initial_position: u64,
    pub cancel_token: CancellationToken,
    _permit: OwnedSemaphorePermit,
    task_id: i64,
    tokens: Arc<Mutex<HashMap<i64, CancellationToken>>>,
}

impl Drop for TaskGrant {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.tokens.lock() {
            guard.remove(&self.task_id);
        }
    }
}

impl Default for TaskGate {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskGate {
    pub fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(1)),
            waiting: Arc::new(AtomicU64::new(0)),
            tokens: Arc::new(Mutex::new(HashMap::new())),
            consecutive_failures: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn register_cancel_token(&self, task_id: i64) -> CancellationToken {
        let token = CancellationToken::new();
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(task_id, token.clone());
        }
        token
    }

    pub fn cancel_task(&self, task_id: i64) -> bool {
        if let Ok(guard) = self.tokens.lock() {
            if let Some(tok) = guard.get(&task_id) {
                tok.cancel();
                return true;
            }
        }
        false
    }

    pub async fn acquire(&self, task_id: i64) -> TaskGrant {
        let token = self.register_cancel_token(task_id);
        let initial_position = self.waiting.fetch_add(1, Ordering::SeqCst) + 1;
        let started = Instant::now();
        let permit = self
            .semaphore
            .clone()
            .acquire_owned()
            .await
            .expect("task gate semaphore closed");
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        TaskGrant {
            wait_ms: started.elapsed().as_millis() as i64,
            initial_position,
            cancel_token: token,
            _permit: permit,
            task_id,
            tokens: self.tokens.clone(),
        }
    }

    pub fn record_success(&self) {
        self.consecutive_failures.store(0, Ordering::SeqCst);
    }

    pub fn record_infra_failure(&self) -> u64 {
        self.consecutive_failures.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn consecutive_failures(&self) -> u64 {
        self.consecutive_failures.load(Ordering::SeqCst)
    }

    pub fn set_consecutive_failures(&self, n: u64) {
        self.consecutive_failures.store(n, Ordering::SeqCst);
    }
}
