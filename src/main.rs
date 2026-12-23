//! `bedrock-bot` opens the console: all the bots on one page. `bedrock-bot bot` runs a single bot in this window.

use std::process::ExitCode;

use bedrock_bot::bot::life::Settings;
use bedrock_bot::{alone, console, start_up};

const HELP: &str = "bedrock-bot        opens the console, to run bots and give them jobs on a web page
bedrock-bot bot    runs one bot, as config.json says";

fn main() -> ExitCode {
    let result = match std::env::args().nth(1).as_deref() {
        None | Some("console") => {
            start_up();
            console::Setup::from_environment().and_then(|setup| console::run(setup, |_, _| ()))
        }
        Some("bot") => Settings::from_environment().and_then(|settings| {
            start_up();
            alone::open(settings)
        }),
        Some(_) => {
            println!("{HELP}");
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
