//! Mistakes in this program: they end what a bot was doing, not the bot, and not the other bots.

use std::cell::RefCell;
use std::future::{Future, poll_fn};
use std::panic::{self, AssertUnwindSafe};
use std::pin::pin;
use std::task::Poll;

thread_local! {
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Keeps what went wrong for whoever deals with it, besides printing it as usual.
pub fn keep_account() {
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |what| {
        LAST.with(|last| last.replace(Some(what.to_string().split_whitespace().collect::<Vec<_>>().join(" "))));
        usual(what);
    }));
}

/// Does something. If the program makes a mistake in it, says which.
pub fn catch<T>(what: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(what)).map_err(|_| {
        let account = LAST.with(RefCell::take);
        account.map_or("a mistake in my program".into(), |what| format!("a mistake in my program: {what}"))
    })
}

pub async fn catch_in<T>(task: impl Future<Output = T>) -> Result<T, String> {
    let mut task = pin!(task);
    poll_fn(|context| match catch(|| task.as_mut().poll(context)) {
        Ok(Poll::Pending) => Poll::Pending,
        Ok(Poll::Ready(result)) => Poll::Ready(Ok(result)),
        Err(why) => Poll::Ready(Err(why)),
    })
    .await
}
