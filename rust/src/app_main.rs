//! `BotConsole.exe`, the program to double-click.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    bedrock_bot::app::open();
}

#[cfg(not(windows))]
fn main() {
    println!("This one is for Windows. Run bedrock-bot instead.");
}
