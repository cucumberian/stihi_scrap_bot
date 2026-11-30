# Stihi scrap bot — Rust branch

Telegram-бот для загрузки стихов авторов с [stihi.ru](https://stihi.ru). Сохраняет CSV, Markdown, TXT, ZIP и генерирует книгу в PDF через LaTeX.

## Сборка и запуск

Создайте `.env` рядом с `compose.yaml`:

```shell
TEL_API_TOKEN="TELEGRAM BOT TOKEN FROM @BotFather"
# Необязательный HTTPS-шлюз к Telegram API:
TEL_API_BASE_URL="https://telegram-gateway.example:443"
# Либо обычный HTTP/HTTPS/SOCKS-прокси:
# TEL_PROXY="http://proxy.example:8080"
# Настройки задержек между запросами к stihi.ru:
POEM_DELAY_MAX=1
PAGE_PAUSE_MAX=1
```

Запуск:

```bash
docker compose up -d --build
```

## Локальная разработка

```bash
cargo test --manifest-path rust/Cargo.toml
cargo run --manifest-path rust/Cargo.toml
```

Для запуска нужны `TEL_API_TOKEN` и установленный `pdflatex`.

## Загрузка

Отправьте боту ссылку на автора вида `https://stihi.ru/avtor/автор` или CSV-файл со столбцами `title` и `poem`.
