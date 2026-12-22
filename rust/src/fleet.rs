//! Many bots in one program. They share the game's data and the parts of the map that look the same to all of them. A few
//! threads look after them, each after several.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{mpsc, oneshot};
use tokio::task::LocalSet;

use crate::bot::life::{Journal, Life, Settings};
use crate::bot::run::{Order, run};
use crate::panel::Handle;

/// More threads than this are no use for as many bots as a server takes.
const MOST_THREADS: usize = 8;
const ORDERS_WAITING: usize = 16;

struct Start {
    settings: Settings,
    journal: Arc<Journal>,
    orders: mpsc::Receiver<Order>,
    /// Dropped when the bot has ended.
    running: oneshot::Sender<()>,
}

struct Worker {
    starts: mpsc::UnboundedSender<Start>,
    bots: Arc<AtomicUsize>,
}

/// Counts a bot for as long as it runs.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Fleet {
    workers: Vec<Worker>,
}

impl Default for Fleet {
    fn default() -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)).min(MOST_THREADS);
        Fleet { workers: (0..threads).map(Worker::new).collect() }
    }
}

impl Fleet {
    /// Starts a bot. The second thing it gives ends when the bot does.
    pub fn start(&self, settings: Settings, journal: Arc<Journal>) -> (Handle, oneshot::Receiver<()>) {
        let (orders, inbox) = mpsc::channel(ORDERS_WAITING);
        let (running, ended) = oneshot::channel();
        let handle = Handle { orders, journal: journal.clone() };
        let worker = self.workers.iter().min_by_key(|w| w.bots.load(Ordering::Relaxed)).expect("there's at least one thread");
        worker.bots.fetch_add(1, Ordering::Relaxed);
        // If the thread is gone, `running` is dropped right here, and the bot counts as ended.
        let _ = worker.starts.send(Start { settings, journal, orders: inbox, running });
        (handle, ended)
    }
}

impl Worker {
    fn new(number: usize) -> Worker {
        let (starts, mut waiting) = mpsc::unbounded_channel::<Start>();
        let bots = Arc::new(AtomicUsize::new(0));
        let count = bots.clone();
        let work = move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("the system lets us wait for things");
            LocalSet::new().block_on(&runtime, async {
                while let Some(Start { settings, journal, orders, running }) = waiting.recv().await {
                    let counted = Counted(count.clone());
                    tokio::task::spawn_local(async move {
                        run(Rc::new(Life::new(settings, journal)), orders).await;
                        drop((counted, running));
                    });
                }
            });
        };
        std::thread::Builder::new().name(format!("bots {number}")).spawn(work).expect("the system gives us threads");
        Worker { starts, bots }
    }
}
