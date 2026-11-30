use anyhow::Result;
use std::path::Path;
use stihi_scrap_bot::bot::Config;
use stihi_scrap_bot::http::HttpClient;
use stihi_scrap_bot::latex::{compile_pdf, render_latex, MAX_LATEX_PASSES};
use stihi_scrap_bot::model::Poem;
use stihi_scrap_bot::scrape::parse_poem;

fn main() -> Result<()> {
    let config = Config::from_env()?;
    let http = HttpClient::new(config.proxy.as_deref())?;
    let token = config.token.clone();
    let api_base = config.api_base.clone();
    let proxy = config.proxy.clone();
    let telegram = stihi_scrap_bot::telegram::TelegramClient::new(
        &token,
        api_base.as_deref(),
        proxy.as_deref(),
    )?;
    let me = telegram.get_me()?;
    println!("getMe: @{}", me["username"].as_str().unwrap_or("unknown"));

    let (_, html) = http.get_text("https://stihi.ru/2018/08/19/4280", 5, 30)?;
    let text = parse_poem(&html);
    anyhow::ensure!(!text.trim().is_empty(), "poem text is empty");
    let poems = vec![Poem {
        url: "https://stihi.ru/2018/08/19/4280".into(),
        title: "Smoke poem".into(),
        poem: text,
    }];
    let latex = render_latex(&poems, "Rust Smoke", 10);
    let base = Path::new("/tmp/opencode/rust-smoke/book");
    compile_pdf(&latex, base, MAX_LATEX_PASSES)?;
    println!("PDF: {}", base.with_extension("pdf").display());
    Ok(())
}
