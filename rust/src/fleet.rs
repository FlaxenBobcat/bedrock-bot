//! Many bots in one program. They share the game's data and the parts of the map that look the same to all of them. A few
//! threads look after them, each after several.

use std::cell::RefCell;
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
    /// Told when the bot has ended. Dropped without a word when its thread broke down.
    ended: oneshot::Sender<()>,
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
    workers: RefCell<Vec<Worker>>,
}

impl Default for Fleet {
    fn default() -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)).min(MOST_THREADS);
        Fleet { workers: RefCell::new((0..threads).map(Worker::new).collect()) }
    }
}

impl Fleet {
    /// Starts a bot. The second thing it gives hears when the bot has ended, or fails if its thread broke down.
    pub fn start(&self, settings: Settings, journal: Arc<Journal>) -> (Handle, oneshot::Receiver<()>) {
        let (orders, inbox) = mpsc::channel(ORDERS_WAITING);
        let (ended, hears) = oneshot::channel();
        let handle = Handle { orders, journal: journal.clone() };
        let mut workers = self.workers.borrow_mut();
        for (number, worker) in workers.iter_mut().enumerate().filter(|(_, w)| w.starts.is_closed()) {
            *worker = Worker::new(number);
        }
        let worker = workers.iter().min_by_key(|w| w.bots.load(Ordering::Relaxed)).expect("there's at least one thread");
        worker.bots.fetch_add(1, Ordering::Relaxed);
        let _ = worker.starts.send(Start { settings, journal, orders: inbox, ended });
        (handle, hears)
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
                while let Some(Start { settings, journal, orders, ended }) = waiting.recv().await {
                    let counted = Counted(count.clone());
                    tokio::task::spawn_local(async move {
                        run(Rc::new(Life::new(settings, journal)), orders).await;
                        drop(counted);
                        let _ = ended.send(());
                    });
                }
            });
        };
        std::thread::Builder::new().name(format!("bots {number}")).spawn(work).expect("the system gives us threads");
        Worker { starts, bots }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_broke_down_is_replaced() {
        let gone = || Worker { starts: mpsc::unbounded_channel().0, bots: Arc::default() };
        let fleet = Fleet { workers: RefCell::new(vec![gone(), gone()]) };
        // Nobody listens there, so the bot ends at once.
        let settings = Settings { port: 9, folder: std::env::temp_dir(), ..Default::default() };
        let (_handle, ended) = fleet.start(settings, Journal::new(|_| ()));
        assert_eq!(ended.blocking_recv(), Ok(()));
        assert!(fleet.workers.borrow().iter().all(|w| !w.starts.is_closed()));
    }
}
