use anyhow::{bail, Result};
use encoding_rs::{Encoding, UTF_8, WINDOWS_1251};
use reqwest::blocking::{Client, Response};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Proxy, StatusCode};
use std::thread;
use std::time::Duration;

pub const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.9; rv:45.0) Gecko/20100101 Firefox/45.0";

#[derive(Clone)]
pub struct HttpClient {
    client: Client,
}

impl HttpClient {
    pub fn new(proxy: Option<&str>) -> Result<Self> {
        let mut builder = Client::builder().user_agent(USER_AGENT);
        if let Some(proxy) = proxy.filter(|value| !value.is_empty()) {
            builder = builder.proxy(Proxy::all(proxy)?);
        }
        Ok(Self {
            client: builder.build()?,
        })
    }

    pub fn get_text(
        &self,
        url: &str,
        retries: usize,
        timeout_secs: u64,
    ) -> Result<(StatusCode, String)> {
        let mut last_error = None;
        for attempt in 0..retries.max(1) {
            let result = self
                .client
                .get(url)
                .timeout(Duration::from_secs(timeout_secs))
                .send();
            match result {
                Ok(response) => {
                    let status = response.status();
                    if status.as_u16() < 500 && status != StatusCode::TOO_MANY_REQUESTS {
                        return decode_response(response, url);
                    }
                    last_error = Some(format!("HTTP {status} for {url}"));
                }
                Err(error) => {
                    last_error = Some(format!("{error} for {url}"));
                }
            }

            if attempt + 1 < retries.max(1) {
                let delay = (2_u64.pow(attempt as u32)).min(10) + rand::random::<u64>() % 1_000;
                thread::sleep(Duration::from_millis(delay));
            }
        }
        bail!(last_error.unwrap_or_else(|| format!("request failed for {url}")))
    }
}

fn decode_response(response: Response, url: &str) -> Result<(StatusCode, String)> {
    let status = response.status();
    let charset = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            value.split(';').skip(1).find_map(|part| {
                let (key, value) = part.trim().split_once('=')?;
                key.eq_ignore_ascii_case("charset")
                    .then(|| value.trim().trim_matches('"').to_string())
            })
        });
    let bytes = response.bytes()?;
    Ok((status, decode_bytes(&bytes, charset.as_deref(), url)))
}

fn decode_bytes(bytes: &[u8], charset: Option<&str>, url: &str) -> String {
    let fallback = if url.contains("stihi.ru") {
        WINDOWS_1251
    } else {
        UTF_8
    };
    let encoding = charset
        .and_then(|label| Encoding::for_label(label.as_bytes()))
        .unwrap_or(fallback);
    encoding.decode(bytes).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_windows_1251_using_content_type() {
        let (encoded, _, _) = WINDOWS_1251.encode("Привет");
        let text = decode_bytes(&encoded, Some("windows-1251"), "https://stihi.ru/");
        assert_eq!(text, "Привет");
    }

    #[test]
    fn falls_back_to_windows_1251_for_stihi() {
        let (encoded, _, _) = WINDOWS_1251.encode("Привет");
        let text = decode_bytes(&encoded, None, "https://stihi.ru/");
        assert_eq!(text, "Привет");
    }
}
