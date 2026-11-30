use anyhow::Result;
use std::thread;
use std::time::Duration;
use stihi_scrap_bot::bot::{Bot, Config};

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = Config::from_env()?;
    let bot = Bot::new(config)?;
    let me = bot.telegram().get_me()?;
    tracing::info!(
        "bot started: @{}",
        me["username"].as_str().unwrap_or("unknown")
    );
    if std::env::args().any(|argument| argument == "--check") {
        println!("Telegram API: OK");
        print_rss();
        return Ok(());
    }

    let mut offset = 0_i64;
    loop {
        match bot.telegram().get_updates(offset, 20) {
            Ok(updates) => {
                for update in updates {
                    offset = offset.max(update.update_id + 1);
                    if let Err(error) = bot.handle_update(update) {
                        tracing::error!(?error, "cannot handle update");
                    }
                }
            }
            Err(error) => {
                tracing::error!(?error, "polling failed");
                thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

fn print_rss() {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if line.starts_with("VmRSS:") {
                println!("{line}");
                break;
            }
        }
    }
}
