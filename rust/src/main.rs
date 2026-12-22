use std::path::PathBuf;
use std::rc::Rc;

use bedrock_bot::bot::life::{Journal, Life, Settings};
use bedrock_bot::bot::run::{Order, run};
use tokio::sync::mpsc;

/// Windows wakes sleepers up to 16 ms late unless asked to be more precise. A tick has only 50.
#[cfg(windows)]
fn keep_precise_time() {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: it takes a plain number, and lasts until the program ends.
    unsafe { timeBeginPeriod(1) };
}

#[cfg(not(windows))]
fn keep_precise_time() {}

fn main() {
    let folder = std::env::var_os("BOT_COMMANDS").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let file = std::env::var_os("BOT_CONFIG").map_or_else(|| folder.join("config.json"), PathBuf::from);
    let settings = match Settings::read(&file, folder) {
        Ok(settings) => settings,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(1);
        }
    };
    keep_precise_time();
    str0m::crypto::from_feature_flags().install_process_default();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("the system lets us wait for things");
    runtime.block_on(async {
        let (orders, inbox) = mpsc::channel(16);
        let life = Rc::new(Life::new(settings, Journal::new(|line| println!("{line}"))));
        tokio::select! {
            () = run(life, inbox) => {}
            () = async {
                let _ = tokio::signal::ctrl_c().await;
                let _ = orders.send(Order::Leave).await;
                std::future::pending::<()>().await
            } => {}
        }
    });
}
