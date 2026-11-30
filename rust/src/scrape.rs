use crate::http::HttpClient;
use crate::model::Failure;
use anyhow::Result;
use rand::Rng;
use scraper::{Html, Selector};
use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub href: String,
    pub title: String,
}

pub fn parse_books(html: &str) -> Vec<Book> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("a.poemlink").unwrap();
    document
        .select(&selector)
        .filter_map(|element| {
            element.value().attr("href").map(|href| Book {
                href: href.to_string(),
                title: element.text().collect(),
            })
        })
        .collect()
}

pub fn parse_author(html: &str) -> Option<String> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("h1").unwrap();
    document
        .select(&selector)
        .next()
        .map(|element| element.text().collect())
}

pub fn parse_poem(html: &str) -> String {
    let document = Html::parse_document(html);
    let selector = Selector::parse("div.text").unwrap();
    let mut text: String = document
        .select(&selector)
        .next()
        .map(|element| element.text().collect())
        .unwrap_or_default();
    if text.ends_with("\n\n") {
        text.pop();
    }
    text
}

pub fn get_books(client: &HttpClient, url: &str) -> Result<Vec<Book>> {
    let (_, html) = client.get_text(url, 5, 30)?;
    Ok(parse_books(&html))
}

pub fn collect_books_with<F>(
    author_url: &str,
    first_html: &str,
    mut fetch: F,
    pause_secs: f64,
) -> Result<Vec<Book>>
where
    F: FnMut(&str) -> Result<String>,
{
    let mut books = parse_books(first_html);
    let mut current_len = books.len();
    let mut counter = 0usize;

    while current_len > 0 {
        if pause_secs > 0.0 {
            thread::sleep(Duration::from_secs_f64(
                rand::random::<f64>() * pause_secs / 3.0,
            ));
        }
        counter += current_len;
        let html = fetch(&format!("{author_url}&s={counter}"))?;
        let next = parse_books(&html);
        current_len = next.len();
        books.extend(next);
    }
    Ok(books)
}

pub fn collect_books(
    client: &HttpClient,
    author_url: &str,
    first_html: &str,
    pause_secs: f64,
) -> Result<Vec<Book>> {
    collect_books_with(
        author_url,
        first_html,
        |url| Ok(client.get_text(url, 5, 30)?.1),
        pause_secs,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn download_poems<F, P, R>(
    poem_urls: &[String],
    max_attempts: usize,
    delay_max_secs: f64,
    rng: &mut R,
    mut fetch: F,
    mut on_progress: P,
) -> (Vec<String>, Vec<Failure>)
where
    F: FnMut(&str) -> Result<String>,
    P: FnMut(usize, usize, usize, usize),
    R: Rng + ?Sized,
{
    let mut poems = vec![String::new(); poem_urls.len()];
    let mut pending: VecDeque<usize> = (0..poem_urls.len()).collect();
    let mut attempts = vec![0usize; poem_urls.len()];
    let mut failures = Vec::new();
    let mut successful = 0usize;

    while let Some(index) = pending.pop_front() {
        attempts[index] += 1;
        tracing::info!(
            "downloading {}, attempt {}/{}",
            index,
            attempts[index],
            max_attempts
        );
        if delay_max_secs > 0.0 {
            thread::sleep(Duration::from_secs_f64(
                rng.random_range(0.0..delay_max_secs),
            ));
        }

        match fetch(&poem_urls[index]) {
            Ok(text) => {
                poems[index] = text;
                successful += 1;
            }
            Err(error) => {
                tracing::warn!(?error, "poem {} download failed", index);
                if attempts[index] < max_attempts {
                    let position = if pending.is_empty() {
                        0
                    } else {
                        rng.random_range(1..=pending.len())
                    };
                    pending.insert(position, index);
                    tracing::info!(
                        "poem {} queued at position {}/{}",
                        index,
                        position,
                        pending.len()
                    );
                } else {
                    failures.push(Failure {
                        index,
                        attempts: attempts[index],
                        error: format!("{error:#}"),
                    });
                    tracing::warn!("poem {} skipped after {} attempts", index, attempts[index]);
                }
            }
        }

        let completed = poem_urls.len() - pending.len();
        on_progress(completed, poem_urls.len(), successful, failures.len());
    }

    (poems, failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[test]
    fn parses_author_books_and_poem_text() {
        let html = r#"
            <h1>Author</h1>
            <a class="poemlink" href="/poem/0">Poem 0</a>
            <a class="poemlink" href="/poem/1">Poem 1</a>
            <div class="text">First line
Second line
</div>
        "#;
        assert_eq!(parse_author(html).as_deref(), Some("Author"));
        assert_eq!(
            parse_books(html),
            vec![
                Book {
                    href: "/poem/0".into(),
                    title: "Poem 0".into(),
                },
                Book {
                    href: "/poem/1".into(),
                    title: "Poem 1".into(),
                },
            ]
        );
        assert_eq!(parse_poem(html), "First line\nSecond line\n");
    }

    #[test]
    fn matches_beautifulsoup_trailing_newline_after_br() {
        let html = r#"<div class="text">line<br/>
</div>"#;
        assert_eq!(parse_poem(html), "line\n");
    }

    #[test]
    fn collects_following_pages_without_refetching_first_page() {
        let first =
            r#"<a class="poemlink" href="/0">Poem 0</a><a class="poemlink" href="/1">Poem 1</a>"#;
        let second = r#"<a class="poemlink" href="/2">Poem 2</a>"#;
        let calls = RefCell::new(Vec::new());
        let books = collect_books_with(
            "https://stihi.ru/avtor/test",
            first,
            |url| {
                calls.borrow_mut().push(url.to_string());
                if url.ends_with("&s=2") {
                    Ok(second.to_string())
                } else {
                    Ok(String::new())
                }
            },
            0.0,
        )
        .unwrap();
        assert_eq!(books.len(), 3);
        assert_eq!(
            *calls.borrow(),
            vec![
                "https://stihi.ru/avtor/test&s=2".to_string(),
                "https://stihi.ru/avtor/test&s=3".to_string(),
            ]
        );
    }

    #[test]
    fn failed_poems_are_queued_and_skipped_after_five_attempts() {
        let urls: Vec<String> = (0..4)
            .map(|index| format!("https://stihi.ru/{index}"))
            .collect();
        let attempts = RefCell::new(HashMap::<usize, usize>::new());
        let mut rng = StdRng::seed_from_u64(7);
        let progress = RefCell::new(Vec::new());
        let (poems, failures) = download_poems(
            &urls,
            5,
            0.0,
            &mut rng,
            |url| {
                let index = url.rsplit('/').next().unwrap().parse::<usize>().unwrap();
                *attempts.borrow_mut().entry(index).or_default() += 1;
                let attempt = attempts.borrow()[&index];
                if index == 1 || (index == 0 && attempt < 3) {
                    anyhow::bail!("EOF")
                }
                Ok(format!("poem {index}"))
            },
            |completed, total, successful, failed| {
                progress
                    .borrow_mut()
                    .push((completed, total, successful, failed));
            },
        );

        assert_eq!(attempts.borrow()[&0], 3);
        assert_eq!(attempts.borrow()[&1], 5);
        assert_eq!(poems, vec!["poem 0", "", "poem 2", "poem 3"]);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].index, 1);
        assert_eq!(progress.borrow().last().copied(), Some((4, 4, 3, 1)));
    }
}
