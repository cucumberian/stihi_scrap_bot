use anyhow::{bail, Context, Result};
use reqwest::blocking::multipart::{Form, Part};
use reqwest::blocking::Client;
use reqwest::Proxy;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub message_id: i64,
    pub chat: Chat,
    pub text: Option<String>,
    pub document: Option<Document>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Chat {
    pub id: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Document {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiResponse<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
    error_code: Option<i64>,
}

#[derive(Clone)]
pub struct TelegramClient {
    client: Client,
    token: String,
    api_base: String,
}

impl TelegramClient {
    pub fn new(token: &str, api_base: Option<&str>, proxy: Option<&str>) -> Result<Self> {
        let mut builder = Client::builder().user_agent(crate::http::USER_AGENT);
        if let Some(proxy) = proxy.filter(|value| !value.is_empty()) {
            builder = builder.proxy(Proxy::all(proxy)?);
        }
        let api_base = api_base
            .filter(|value| !value.is_empty())
            .unwrap_or("https://api.telegram.org")
            .trim_end_matches('/')
            .to_string();
        Ok(Self {
            client: builder.build()?,
            token: token.to_string(),
            api_base,
        })
    }

    pub fn bot_url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.api_base, self.token, method)
    }

    pub fn file_url(&self, path: &str) -> String {
        format!("{}/file/bot{}/{}", self.api_base, self.token, path)
    }

    fn call<T: for<'de> Deserialize<'de>>(
        &self,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> Result<T> {
        let response = self
            .client
            .post(self.bot_url(method))
            .json(&params)
            .timeout(Duration::from_secs(timeout_secs))
            .send()
            .with_context(|| format!("Telegram {method} request failed"))?;
        let api: ApiResponse<T> = response
            .json()
            .with_context(|| format!("Telegram {method} returned invalid JSON"))?;
        if !api.ok {
            bail!(
                "Telegram {method} error {}: {}",
                api.error_code.unwrap_or_default(),
                api.description.unwrap_or_default()
            );
        }
        api.result.context("Telegram response has no result")
    }

    pub fn get_me(&self) -> Result<Value> {
        self.call("getMe", json!({}), 20)
    }

    pub fn get_updates(&self, offset: i64, timeout: u64) -> Result<Vec<Update>> {
        self.call(
            "getUpdates",
            json!({"offset": offset, "timeout": timeout, "limit": 100}),
            timeout + 10,
        )
    }

    pub fn send_message(
        &self,
        chat_id: i64,
        text: &str,
        parse_mode: Option<&str>,
    ) -> Result<Message> {
        let mut params = json!({"chat_id": chat_id, "text": text});
        if let Some(parse_mode) = parse_mode {
            params["parse_mode"] = Value::String(parse_mode.to_string());
        }
        self.call("sendMessage", params, 30)
    }

    pub fn edit_message_text(
        &self,
        chat_id: i64,
        message_id: i64,
        text: &str,
        parse_mode: Option<&str>,
    ) -> Result<Message> {
        let mut params = json!({"chat_id": chat_id, "message_id": message_id, "text": text});
        if let Some(parse_mode) = parse_mode {
            params["parse_mode"] = Value::String(parse_mode.to_string());
        }
        self.call("editMessageText", params, 30)
    }

    pub fn send_document(&self, chat_id: i64, path: &Path) -> Result<Message> {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("document")
            .to_string();
        let form = Form::new()
            .text("chat_id", chat_id.to_string())
            .part("document", Part::bytes(bytes).file_name(file_name));
        let response = self
            .client
            .post(self.bot_url("sendDocument"))
            .multipart(form)
            .timeout(Duration::from_secs(120))
            .send()
            .context("Telegram sendDocument request failed")?;
        let api: ApiResponse<Message> = response.json()?;
        if !api.ok {
            bail!(
                "Telegram sendDocument error {}: {}",
                api.error_code.unwrap_or_default(),
                api.description.unwrap_or_default()
            );
        }
        api.result
            .context("Telegram sendDocument response has no result")
    }

    pub fn get_file(&self, file_id: &str) -> Result<Value> {
        self.call("getFile", json!({"file_id": file_id}), 30)
    }

    pub fn download_file(&self, file_path: &str) -> Result<Vec<u8>> {
        let response = self
            .client
            .get(self.file_url(file_path))
            .timeout(Duration::from_secs(120))
            .send()
            .context("Telegram file download failed")?;
        Ok(response.error_for_status()?.bytes()?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn builds_gateway_urls() {
        let client =
            TelegramClient::new("123:token", Some("https://gateway.example:4443/"), None).unwrap();
        assert_eq!(
            client.bot_url("getMe"),
            "https://gateway.example:4443/bot123:token/getMe"
        );
        assert_eq!(
            client.file_url("documents/file.csv"),
            "https://gateway.example:4443/file/bot123:token/documents/file.csv"
        );
    }

    #[test]
    fn send_document_uses_multipart_and_parses_response() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.pdf");
        std::fs::write(&path, b"%PDF-test").unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr();
        let handle = thread::spawn(move || {
            let mut request = server.recv().unwrap();
            assert_eq!(request.method(), &tiny_http::Method::Post);
            assert_eq!(request.url(), "/bot123:token/sendDocument");
            assert!(request.headers().iter().any(|header| header
                .field
                .as_str()
                .as_bytes()
                .eq_ignore_ascii_case(b"Content-Type")
                && header.value.as_str().starts_with("multipart/form-data;")));
            let mut body = Vec::new();
            request.as_reader().read_to_end(&mut body).unwrap();
            assert!(body.windows(4).any(|window| window == b"%PDF"));
            let response = tiny_http::Response::from_string(
                r#"{"ok":true,"result":{"message_id":1,"chat":{"id":7}}}"#,
            )
            .with_header(
                "Content-Type: application/json"
                    .parse::<tiny_http::Header>()
                    .unwrap(),
            );
            request.respond(response).unwrap();
        });
        let client =
            TelegramClient::new("123:token", Some(&format!("http://{address}")), None).unwrap();
        let message = client.send_document(7, &path).unwrap();
        assert_eq!(message.message_id, 1);
        assert_eq!(message.chat.id, 7);
        handle.join().unwrap();
    }

    #[test]
    fn get_me_uses_bot_api_and_parses_response() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = server.server_addr();
        let handle = thread::spawn(move || {
            let request = server.recv().unwrap();
            assert_eq!(request.method(), &tiny_http::Method::Post);
            assert_eq!(request.url(), "/bot123:token/getMe");
            let response = tiny_http::Response::from_string(
                r#"{"ok":true,"result":{"id":42,"username":"test_bot"}}"#,
            )
            .with_header(
                "Content-Type: application/json"
                    .parse::<tiny_http::Header>()
                    .unwrap(),
            );
            request.respond(response).unwrap();
        });
        let client =
            TelegramClient::new("123:token", Some(&format!("http://{address}")), None).unwrap();
        let result = client.get_me().unwrap();
        assert_eq!(result["username"], "test_bot");
        handle.join().unwrap();
    }
}
