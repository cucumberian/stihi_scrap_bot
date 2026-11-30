use anyhow::{Context, Result};
use std::path::PathBuf;
use stihi_scrap_bot::model::{write_poems_csv, Poem};
use stihi_scrap_bot::scrape::{parse_author, parse_books, parse_poem};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let html_dir = PathBuf::from(args.next().context("HTML directory is required")?);
    let output = PathBuf::from(args.next().context("output CSV is required")?);
    let limit: usize = args.next().unwrap_or_else(|| "5".into()).parse()?;

    let author_html = std::fs::read_to_string(html_dir.join("author.html"))?;
    let author = parse_author(&author_html).unwrap_or_default();
    let books = parse_books(&author_html);
    let mut poems = Vec::new();
    for (index, book) in books.into_iter().take(limit).enumerate() {
        let poem_html = std::fs::read_to_string(html_dir.join(format!("poem-{index}.html")))?;
        poems.push(Poem {
            url: format!("https://stihi.ru{}", book.href),
            title: book.title,
            poem: parse_poem(&poem_html),
        });
    }
    write_poems_csv(&poems, &output)?;
    println!("{author}");
    Ok(())
}
