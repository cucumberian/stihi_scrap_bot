use anyhow::Result;
use std::path::Path;
use stihi_scrap_bot::export::{create_zip, write_markdown};
use stihi_scrap_bot::http::HttpClient;
use stihi_scrap_bot::latex::{compile_pdf, render_latex, MAX_LATEX_PASSES};
use stihi_scrap_bot::model::{write_poems_csv, Poem};
use stihi_scrap_bot::scrape::{collect_books, download_poems, parse_author, parse_poem};

fn main() -> Result<()> {
    let http = HttpClient::new(None)?;
    let author_url = "https://stihi.ru/avtor/anri220";
    let (_, html) = http.get_text(author_url, 5, 30)?;
    let author = parse_author(&html).unwrap_or_else(|| "Author".to_string());
    let books = collect_books(&http, author_url, &html, 0.0)?;
    let books: Vec<_> = books.into_iter().take(3).collect();
    let urls: Vec<String> = books
        .iter()
        .map(|book| format!("https://stihi.ru{}", book.href))
        .collect();
    let (texts, failures) = download_poems(
        &urls,
        5,
        0.0,
        &mut rand::rng(),
        |url| {
            let (_, page) = http.get_text(url, 1, 30)?;
            Ok(parse_poem(&page))
        },
        |_, _, _, _| {},
    );
    anyhow::ensure!(failures.is_empty(), "some poems failed: {failures:?}");
    let poems: Vec<Poem> = books
        .into_iter()
        .zip(texts)
        .map(|(book, text)| Poem {
            url: format!("https://stihi.ru{}", book.href),
            title: book.title,
            poem: text,
        })
        .collect();

    let out = Path::new("/tmp/opencode/rust-author-smoke");
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    std::fs::create_dir_all(out)?;
    write_poems_csv(&poems, out.join("book.csv"))?;
    write_markdown(&poems, &author, author_url, &out.join("book.md"))?;
    create_zip(&poems, &out.join("book"))?;
    let latex = render_latex(&poems, &author, 10);
    compile_pdf(&latex, &out.join("book"), MAX_LATEX_PASSES)?;
    println!("author: {author}, poems: {}", poems.len());
    println!("output: {}", out.display());
    Ok(())
}
