use anyhow::{bail, Context, Result};
use chrono::Local;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poem {
    pub url: String,
    pub title: String,
    pub poem: String,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub index: usize,
    pub attempts: usize,
    pub error: String,
}

pub fn safe_author_name(value: &str) -> String {
    let mut candidate = String::new();
    for ch in value.chars() {
        if ch.is_alphanumeric() || ch == '-' {
            candidate.push(ch);
        } else {
            candidate.push('_');
        }
    }
    while candidate.contains("__") {
        candidate = candidate.replace("__", "_");
    }
    candidate = candidate.trim_matches('_').to_string();
    if candidate.is_empty() {
        "author".to_string()
    } else {
        candidate
    }
}

pub fn read_poems_csv(path: impl AsRef<Path>) -> Result<Vec<Poem>> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(path)
        .context("cannot open CSV")?;
    let headers = reader.headers()?.clone();
    let has_title = headers.iter().any(|header| header == "title");
    let has_poem = headers.iter().any(|header| header == "poem");
    if !has_title || !has_poem {
        bail!("CSV must contain title and poem columns");
    }

    let title_index = headers.iter().position(|header| header == "title").unwrap();
    let poem_index = headers.iter().position(|header| header == "poem").unwrap();
    let url_index = headers.iter().position(|header| header == "url");

    let mut poems = Vec::new();
    for record in reader.records() {
        let record = record?;
        poems.push(Poem {
            url: url_index
                .and_then(|index| record.get(index))
                .unwrap_or_default()
                .to_string(),
            title: record.get(title_index).unwrap_or_default().to_string(),
            poem: record.get(poem_index).unwrap_or_default().to_string(),
        });
    }
    Ok(poems)
}

pub fn write_poems_csv(poems: &[Poem], path: impl AsRef<Path>) -> Result<()> {
    let mut writer = csv::WriterBuilder::new().from_path(path)?;
    writer.write_record(["url", "title", "poem"])?;
    for poem in poems {
        writer.write_record([&poem.url, &poem.title, &poem.poem])?;
    }
    writer.flush()?;
    Ok(())
}

pub fn make_markdown(poems: &[Poem], header: &str, author_url: &str) -> String {
    let mut markdown = format!("# {header}\n\n{author_url}\n");
    for poem in poems {
        markdown.push_str(&format!("\n## {}\n\n{}\n", poem.title, poem.poem));
    }
    markdown
}

pub fn build_error_log(poems: &[Poem], author: &str, failures: &[Failure]) -> String {
    let mut lines = vec![
        format!(
            "Дата: {}",
            Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
        ),
        format!("Автор: {author}"),
        format!("Всего произведений: {}", poems.len()),
        format!("Успешно: {}", poems.len().saturating_sub(failures.len())),
        format!("Пропущено после 5 попыток: {}", failures.len()),
        String::new(),
    ];
    for failure in failures {
        if let Some(poem) = poems.get(failure.index) {
            lines.extend([
                format!("{}. {}", failure.index, poem.title),
                format!("   URL: {}", poem.url),
                format!("   Попыток: {}", failure.attempts),
                format!("   Ошибка: {}", failure.error),
                String::new(),
            ]);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn csv_roundtrip_preserves_poems() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poems.csv");
        let poems = vec![
            Poem {
                url: "https://stihi.ru/0".into(),
                title: "Poem 0".into(),
                poem: "Text 0\nline 2".into(),
            },
            Poem {
                url: "https://stihi.ru/1".into(),
                title: "Poem 1".into(),
                poem: "Text 1".into(),
            },
        ];
        write_poems_csv(&poems, &path).unwrap();
        assert_eq!(read_poems_csv(&path).unwrap(), poems);
    }

    #[test]
    fn csv_accepts_bom_and_optional_url() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poems.csv");
        let mut file = std::fs::File::create(&path).unwrap();
        write!(&mut file, "\u{feff}title,poem\nPoem,Text\n").unwrap();
        assert_eq!(
            read_poems_csv(path).unwrap(),
            vec![Poem {
                url: String::new(),
                title: "Poem".into(),
                poem: "Text".into(),
            }]
        );
    }

    #[test]
    fn csv_rejects_missing_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poems.csv");
        std::fs::write(&path, "title\nPoem\n").unwrap();
        assert!(read_poems_csv(path).is_err());
    }

    #[test]
    fn author_name_is_safe_and_readable() {
        assert_eq!(safe_author_name("../Escape / Name"), "Escape_Name");
        assert_eq!(
            safe_author_name("Андрей Шинкарев Дорон"),
            "Андрей_Шинкарев_Дорон"
        );
        assert_eq!(safe_author_name("..."), "author");
    }

    #[test]
    fn markdown_contains_titles_and_text() {
        let poems = vec![Poem {
            url: String::new(),
            title: "Poem".into(),
            poem: "Text".into(),
        }];
        let markdown = make_markdown(&poems, "Author", "");
        assert!(markdown.contains("## Poem\n\nText"));
    }

    #[test]
    fn error_log_contains_failed_poem_details() {
        let poems = vec![
            Poem {
                url: "https://stihi.ru/0".into(),
                title: "Poem 0".into(),
                poem: "Text 0".into(),
            },
            Poem {
                url: "https://stihi.ru/1".into(),
                title: "Poem 1".into(),
                poem: String::new(),
            },
        ];
        let failures = vec![Failure {
            index: 1,
            attempts: 5,
            error: "SSLError: EOF".into(),
        }];
        let log = build_error_log(&poems, "Author", &failures);
        assert!(log.contains("Poem 1"));
        assert!(log.contains("https://stihi.ru/1"));
        assert!(log.contains("Попыток: 5"));
        assert!(log.contains("SSLError: EOF"));
    }
}
