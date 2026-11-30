use crate::export::{create_zip, write_markdown};
use crate::http::HttpClient;
use crate::latex::{compile_pdf, render_latex, MAX_LATEX_PASSES};
use crate::model::{
    build_error_log, read_poems_csv, safe_author_name, write_poems_csv, Failure, Poem,
};
use crate::scrape::{collect_books, download_poems, parse_author, parse_poem};
use crate::telegram::{Document, Message, TelegramClient, Update};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use url::Url;

pub const START_TEXT: &str = "Бот качает стихи авторов с сайта stihi.ru\nПришлите боту ссылку на автора вида <code>https://stihi.ru/avtor/автор</code>\nИли пришлите боту CSV файл со столбцами 'title' и 'poem', чтобы бот сгенерировал книжку в pdf.";

pub struct Config {
    pub token: String,
    pub api_base: Option<String>,
    pub proxy: Option<String>,
    pub base_dir: PathBuf,
    pub poem_delay_max: f64,
    pub page_pause_max: f64,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let token = std::env::var("TEL_API_TOKEN").context("TEL_API_TOKEN is required")?;
        if token.trim().is_empty() {
            bail!("TEL_API_TOKEN is empty");
        }
        Ok(Self {
            token,
            api_base: std::env::var("TEL_API_BASE_URL")
                .ok()
                .filter(|value| !value.is_empty()),
            proxy: std::env::var("TEL_PROXY")
                .ok()
                .filter(|value| !value.is_empty()),
            base_dir: std::env::var("BASE_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/tmp")),
            poem_delay_max: env_f64("POEM_DELAY_MAX", 1.0)?,
            page_pause_max: env_f64("PAGE_PAUSE_MAX", 1.0)?,
        })
    }
}

fn env_f64(name: &str, default: f64) -> Result<f64> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value.parse()?),
        _ => Ok(default),
    }
}

pub struct Bot {
    telegram: TelegramClient,
    http: HttpClient,
    base_dir: PathBuf,
    poem_delay_max: f64,
    page_pause_max: f64,
}

impl Bot {
    pub fn new(config: Config) -> Result<Self> {
        std::fs::create_dir_all(&config.base_dir)?;
        Ok(Self {
            telegram: TelegramClient::new(
                &config.token,
                config.api_base.as_deref(),
                config.proxy.as_deref(),
            )?,
            http: HttpClient::new(config.proxy.as_deref())?,
            base_dir: config.base_dir,
            poem_delay_max: config.poem_delay_max,
            page_pause_max: config.page_pause_max,
        })
    }

    pub fn telegram(&self) -> &TelegramClient {
        &self.telegram
    }

    pub fn handle_update(&self, update: Update) -> Result<()> {
        if let Some(message) = update.message {
            let result = if let Some(document) = &message.document {
                self.handle_document(message.chat.id, document)
            } else if let Some(text) = &message.text {
                self.handle_text(message.chat.id, message.message_id, text)
            } else {
                Ok(())
            };
            if let Err(error) = result {
                tracing::error!(?error, "message handling failed");
                let _ = self.telegram.send_message(
                    message.chat.id,
                    "Произошла ошибка при обработке запроса. Попробуйте ещё раз.",
                    None,
                );
            }
        }
        Ok(())
    }

    fn handle_text(&self, chat_id: i64, message_id: i64, text: &str) -> Result<()> {
        let command = text.split_whitespace().next().unwrap_or_default();
        if command == "/start"
            || command == "/help"
            || command.starts_with("/start@")
            || command.starts_with("/help@")
        {
            self.telegram
                .send_message(chat_id, START_TEXT, Some("HTML"))?;
            return Ok(());
        }
        if !is_stihi_url(text) {
            self.telegram
                .send_message(chat_id, START_TEXT, Some("HTML"))?;
            return Ok(());
        }
        self.handle_author(chat_id, text, message_id)
    }

    fn handle_author(&self, chat_id: i64, author_url: &str, _message_id: i64) -> Result<()> {
        let (status, html) = self.http.get_text(author_url, 5, 30)?;
        if status.as_u16() != 200 {
            self.telegram.send_message(
                chat_id,
                &format!("{} - страница не найдена", html_escape(author_url)),
                Some("HTML"),
            )?;
            return Ok(());
        }

        let progress = self.telegram.send_message(chat_id, "Ищу автора", None)?;
        let Some(author) = parse_author(&html) else {
            self.telegram.send_message(
                chat_id,
                &format!("{} - автор не найден", html_escape(author_url)),
                Some("HTML"),
            )?;
            return Ok(());
        };

        self.telegram.edit_message_text(
            progress.chat.id,
            progress.message_id,
            &format!(
                "Найден автор <b>{}</b> <a href='{}'>…</a>\nПолучаю список произведений...",
                html_escape(&author),
                html_escape(author_url)
            ),
            Some("HTML"),
        )?;

        let books = collect_books(&self.http, author_url, &html, self.page_pause_max)?;
        self.telegram.edit_message_text(
            progress.chat.id,
            progress.message_id,
            &format!(
                "Найден автор <b>{}</b>\nУ автора {} произведений",
                html_escape(&author),
                books.len()
            ),
            Some("HTML"),
        )?;
        if books.is_empty() {
            self.telegram.edit_message_text(
                progress.chat.id,
                progress.message_id,
                &format!(
                    "У автора <b>{}</b> не найдено произведений",
                    html_escape(&author)
                ),
                Some("HTML"),
            )?;
            return Ok(());
        }

        let rows: Vec<Poem> = books
            .iter()
            .map(|book| {
                let url = Url::parse("https://stihi.ru")?
                    .join(&book.href)?
                    .to_string();
                Ok(Poem {
                    url,
                    title: book.title.clone(),
                    poem: String::new(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let download_message = self.telegram.send_message(
            chat_id,
            &format!("0/{} произведений получено", rows.len()),
            None,
        )?;
        let mut last_progress = Instant::now();
        let urls: Vec<String> = rows.iter().map(|poem| poem.url.clone()).collect();
        let (texts, failures) = download_poems(
            &urls,
            5,
            self.poem_delay_max,
            &mut rand::rng(),
            |url| {
                let (_, page) = self.http.get_text(url, 1, 30)?;
                Ok(parse_poem(&page))
            },
            |completed, total, successful, failed| {
                if last_progress.elapsed() >= Duration::from_secs(10) {
                    last_progress = Instant::now();
                    if let Err(error) = self.telegram.edit_message_text(
                        download_message.chat.id,
                        download_message.message_id,
                        &format!(
                            "{successful}/{total} получено, {failed} пропущено ({:.2}% обработано)",
                            completed as f64 / total as f64 * 100.0
                        ),
                        None,
                    ) {
                        tracing::warn!(?error, "cannot update progress");
                    }
                }
            },
        );
        self.telegram.edit_message_text(
            download_message.chat.id,
            download_message.message_id,
            "Загрузка завершена.",
            None,
        )?;

        let poems: Vec<Poem> = rows
            .into_iter()
            .zip(texts)
            .map(|(mut poem, text)| {
                poem.poem = text;
                poem
            })
            .collect();
        let poems = self.filter_failures(chat_id, &author, poems, &failures)?;
        if poems.is_empty() {
            self.telegram.send_message(
                chat_id,
                "Не удалось скачать ни одного произведения.",
                None,
            )?;
            return Ok(());
        }
        self.export_author_files(chat_id, &author, author_url, &poems, &download_message)
    }

    fn filter_failures(
        &self,
        chat_id: i64,
        author: &str,
        poems: Vec<Poem>,
        failures: &[Failure],
    ) -> Result<Vec<Poem>> {
        if failures.is_empty() {
            return Ok(poems);
        }
        let failed: std::collections::HashSet<usize> =
            failures.iter().map(|failure| failure.index).collect();
        let log_path = self
            .base_dir
            .join(format!("{}_errors.txt", safe_author_name(author)));
        std::fs::write(&log_path, build_error_log(&poems, author, failures))?;
        self.send_file(chat_id, &log_path);
        remove_if_exists(&log_path);
        self.telegram.send_message(
            chat_id,
            &format!(
                "Пропущено произведений: {}. Лог ошибок отправлен отдельным файлом.",
                failures.len()
            ),
            None,
        )?;
        Ok(poems
            .into_iter()
            .enumerate()
            .filter_map(|(index, poem)| (!failed.contains(&index)).then_some(poem))
            .collect())
    }

    fn handle_document(&self, chat_id: i64, document: &Document) -> Result<()> {
        if document.mime_type.as_deref() != Some("text/csv") {
            self.telegram.send_message(
                chat_id,
                &format!(
                    "файл <b>{}</b> не является <code>CSV файлом</code>.\nПришлите файл, который отправлял вам бот.",
                    html_escape(&document.file_name)
                ),
                Some("HTML"),
            )?;
            return Ok(());
        }

        let file_info = self.telegram.get_file(&document.file_id)?;
        let file_path = file_info["file_path"]
            .as_str()
            .context("Telegram getFile returned no file_path")?;
        let bytes = self.telegram.download_file(file_path)?;
        let input_path = self.base_dir.join(safe_author_name(file_path));
        std::fs::write(&input_path, bytes)?;
        let poems = match read_poems_csv(&input_path) {
            Ok(poems) => poems,
            Err(error) => {
                remove_if_exists(&input_path);
                self.telegram.send_message(
                    chat_id,
                    &format!(
                        "не удалось преобразовать <code>{}</code> в список произведений.\nПопробуйте другой файл.",
                        html_escape(&input_path.display().to_string())
                    ),
                    Some("HTML"),
                )?;
                tracing::error!(?error, "cannot parse uploaded CSV");
                return Ok(());
            }
        };
        remove_if_exists(&input_path);

        let purename = Path::new(&document.file_name)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("book");
        let author_name = title_case(purename);
        let file_base = safe_author_name(purename).to_lowercase();
        let markdown_path = self.base_dir.join(format!("{file_base}.md"));
        write_markdown(&poems, &author_name, "", &markdown_path)?;
        self.send_file(chat_id, &markdown_path);

        let pdf_base = self.base_dir.join(&file_base);
        let latex = render_latex(&poems, &author_name, 10);
        if let Err(error) = compile_pdf(&latex, &pdf_base, MAX_LATEX_PASSES) {
            remove_if_exists(&markdown_path);
            self.telegram.send_message(
                chat_id,
                &format!(
                    "Не удалось сконвертировать файл <code>{}</code> в <code>pdf</code>",
                    html_escape(&document.file_name)
                ),
                Some("HTML"),
            )?;
            tracing::error!(?error, "PDF generation failed");
            return Ok(());
        }
        let pdf_path = PathBuf::from(format!("{}.pdf", pdf_base.display()));
        self.send_file(chat_id, &pdf_path);
        remove_if_exists(&pdf_path);
        remove_if_exists(&markdown_path);
        Ok(())
    }

    fn export_author_files(
        &self,
        chat_id: i64,
        author: &str,
        author_url: &str,
        poems: &[Poem],
        progress_message: &Message,
    ) -> Result<()> {
        let file_base = safe_author_name(author);
        let csv_path = self.base_dir.join(format!("{file_base}.csv"));
        write_poems_csv(poems, &csv_path)?;
        self.send_file(chat_id, &csv_path);

        let markdown_path = self.base_dir.join(format!("{file_base}.md"));
        write_markdown(poems, author, author_url, &markdown_path)?;
        self.send_file(chat_id, &markdown_path);

        let archive_base = self.base_dir.join(&file_base);
        create_zip(poems, &archive_base)?;
        let zip_path = PathBuf::from(format!("{}.zip", archive_base.display()));

        self.telegram.edit_message_text(
            progress_message.chat.id,
            progress_message.message_id,
            "Генерирую pdf",
            None,
        )?;
        let latex = render_latex(poems, author, 10);
        if let Err(error) = compile_pdf(&latex, &archive_base, MAX_LATEX_PASSES) {
            for path in [&csv_path, &markdown_path, &zip_path] {
                remove_if_exists(path);
            }
            self.telegram.send_message(
                chat_id,
                "Не удалось сгенерировать PDF. Остальные файлы уже отправлены.",
                None,
            )?;
            tracing::error!(?error, "PDF generation failed");
            return Ok(());
        }
        let pdf_path = PathBuf::from(format!("{}.pdf", archive_base.display()));
        self.send_file(chat_id, &pdf_path);
        self.send_file(chat_id, &zip_path);
        for path in [&csv_path, &zip_path, &pdf_path, &markdown_path] {
            remove_if_exists(path);
        }
        Ok(())
    }

    fn send_file(&self, chat_id: i64, path: &Path) {
        if let Err(error) = self.telegram.send_document(chat_id, path) {
            tracing::error!(?error, path = %path.display(), "cannot send document");
        }
    }
}

fn remove_if_exists(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(?error, path = %path.display(), "cannot delete file");
        }
    }
}

fn is_stihi_url(text: &str) -> bool {
    Url::parse(text)
        .map(|url| url.host_str() == Some("stihi.ru"))
        .unwrap_or(false)
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn title_case(value: &str) -> String {
    value
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_stihi_urls() {
        assert!(is_stihi_url("https://stihi.ru/avtor/test"));
        assert!(!is_stihi_url("https://example.com/avtor/test"));
        assert!(!is_stihi_url("not a url"));
    }

    #[test]
    fn escapes_html_and_title_cases_names() {
        assert_eq!(html_escape("<a & 'b'>"), "&lt;a &amp; &#39;b&#39;&gt;");
        assert_eq!(title_case("my book name"), "My Book Name");
    }
}
