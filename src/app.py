import telebot
from telebot import apihelper
from telebot.types import Message
import requests
from bs4 import BeautifulSoup
from urllib.parse import urlparse

from pylatex import (
    Document,
    Subsection,
    Command,
    Package,
    NewPage,
    Head,
    PageStyle,
    Foot,
)
from pylatex.utils import italic

import csv
import re
import datetime
import shutil
import os
import random
import time
import subprocess

import traceback
from collections import deque
from collections.abc import Callable
from dataclasses import dataclass
from werkzeug.utils import secure_filename

URL: str = "https://stihi.ru"
BASE_DIR: str = "/tmp"
MAX_POEM_ATTEMPTS: int = 5
MAX_LATEX_PASSES: int = 5
SESSION = requests.Session()


@dataclass
class Poem:
    url: str
    title: str
    poem: str = ""
    date: str = ""


def read_poems_csv(path: str) -> list[Poem]:
    with open(path, newline="", encoding="utf-8-sig") as f:
        reader = csv.DictReader(f)
        if not reader.fieldnames or not {"title", "poem"}.issubset(reader.fieldnames):
            raise ValueError("CSV must contain title and poem columns")
        return [
            Poem(
                url=row.get("url") or "",
                title=row.get("title") or "",
                poem=row.get("poem") or "",
                date=row.get("date") or "",
            )
            for row in reader
        ]


def write_poems_csv(poems: list[Poem], path: str) -> None:
    with open(path, "w", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=["url", "title", "date", "poem"])
        writer.writeheader()
        writer.writerows(
            {
                "url": poem.url,
                "title": poem.title,
                "date": poem.date,
                "poem": poem.poem,
            }
            for poem in poems
        )


def safe_author_name(value: str) -> str:
    candidate = secure_filename("_".join(value.split()))
    candidate = re.sub(r"_+", "_", candidate).strip("_")
    return candidate or "author"


def make_markdown(poems: list[Poem], header: str, author_url: str):
    md_texts: list[str] = [f"# {header}", f"\n{author_url}\n"]
    for poem in poems:
        md_texts.extend([f"\n## {poem.title}", "\n\n"])
        if poem.date:
            md_texts.extend([f"*{poem.date}*", "\n\n"])
        md_texts.append(poem.poem)
    return md_texts


def build_error_log(
    poems: list[Poem],
    author_header: str,
    failures: list[dict[str, int | str]],
) -> str:
    log_lines = [
        f"Дата: {datetime.datetime.now().isoformat(timespec='seconds')}",
        f"Автор: {author_header}",
        f"Всего произведений: {len(poems)}",
        f"Успешно: {len(poems) - len(failures)}",
        f"Пропущено после {MAX_POEM_ATTEMPTS} попыток: {len(failures)}",
        "",
    ]
    for failure in failures:
        i = int(failure["index"])
        log_lines.extend(
            [
                f"{i}. {poems[i].title}",
                f"   URL: {poems[i].url}",
                f"   Попыток: {failure['attempts']}",
                f"   Ошибка: {failure['error']}",
                "",
            ]
        )
    return "\n".join(log_lines)


def del_file(file: str):
    """
    delete file if exist or print exception
    """
    try:
        os.remove(file)
    except Exception:
        print(f"cant delete file {file}:\n", traceback.format_exc())


def send_file(file: str, chat_id: int):
    # отправляет файл с именем file в чат c chat_id в телеграм
    try:
        with open(file=file, mode="rb") as f:
            bot.send_document(chat_id=chat_id, document=f)
    except Exception:
        print(f"cant send file {file}\n", traceback.format_exc())


def get_url(
    url: str,
    headers: dict[str, str],
    retries: int = 5,
    timeout: int = 30,
) -> requests.Response:
    for attempt in range(retries):
        try:
            response = SESSION.get(url=url, headers=headers, timeout=timeout)
            if response.status_code < 500 and response.status_code != 429:
                return response
        except requests.RequestException as exc:
            if attempt == retries - 1:
                raise
            print(
                f"request failed for {url}: {type(exc).__name__}; "
                f"retry {attempt + 1}/{retries - 1}"
            )
        else:
            if attempt == retries - 1:
                response.raise_for_status()
            print(
                f"request returned HTTP {response.status_code} for {url}; "
                f"retry {attempt + 1}/{retries - 1}"
            )

        time.sleep(min(2**attempt, 10) + random.random())


def parse_books(html: str) -> list:
    parsed = BeautifulSoup(html, "html.parser")
    return parsed.find_all(name="a", attrs={"class": "poemlink"})


def extract_book_date(book) -> str:
    metadata = book.find_next_sibling("small")
    if metadata is None and book.parent is not None:
        metadata = book.parent.find("small")
    if metadata is None:
        return ""
    match = re.search(r"\b(\d{2}\.\d{2}\.\d{4})\b", metadata.get_text(" ", strip=True))
    return match.group(1) if match else ""


def get_books(
    url: str,
    headers: dict[str, str] = {
        "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.9; rv:45.0) Gecko/20100101 Firefox/45.0"
    },
):
    """
    возвращает список элементов класса BeautifulSoup.Tag, которые содержат ссылки на книги
    """
    return parse_books(get_url(url=url, headers=headers).text)


def collect_books(author_url: str, first_html: str) -> list:
    books = parse_books(first_html)
    current_books = books
    counter = 0

    while current_books:
        time.sleep(random.random() / 3)
        counter += len(current_books)
        current_books = get_books(f"{author_url}&s={counter}")
        books.extend(current_books)

    return books


def get_poem(
    url: str,
    headers: dict[str, str] = {
        "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.9; rv:45.0) Gecko/20100101 Firefox/45.0"
    },
    retries: int = 1,
):
    """
    Взвращает элемент класса BeautifulSoup.Tag содержащий текст стихотворения
    """
    html = get_url(url=url, headers=headers, retries=retries).text
    parsed = BeautifulSoup(html, "html.parser")
    poem = parsed.find(name="div", attrs={"class": "text"})

    return poem.text if poem else ""


def download_poems(
    poem_urls: list[str],
    max_attempts: int = MAX_POEM_ATTEMPTS,
    on_progress: Callable[[int, int, int, int], None] | None = None,
) -> tuple[list[str], list[dict[str, int | str]]]:
    poems: list[str] = [""] * len(poem_urls)
    pending = deque(range(len(poem_urls)))
    attempts = [0] * len(poem_urls)
    failures: list[dict[str, int | str]] = []
    successful = 0

    while pending:
        i = pending.popleft()
        attempts[i] += 1
        print(f"downloading {i}, attempt {attempts[i]}/{max_attempts}")
        time.sleep(random.random())

        try:
            poems[i] = get_poem(poem_urls[i])
        except requests.RequestException as exc:
            print(traceback.format_exc())
            if attempts[i] < max_attempts:
                position = random.randint(1, len(pending)) if pending else 0
                pending.insert(position, i)
                print(f"poem {i} queued at position {position}/{len(pending)}")
            else:
                failures.append(
                    {
                        "index": i,
                        "attempts": attempts[i],
                        "error": f"{type(exc).__name__}: {exc}",
                    }
                )
                print(f"poem {i} skipped after {attempts[i]} attempts")
        else:
            successful += 1

        completed = len(poem_urls) - len(pending)
        if on_progress:
            on_progress(completed, len(poem_urls), successful, len(failures))

    return poems, failures


def create_latex_doc(
    poems: list[Poem],
    author_name: str = "",
    author_title: str = "",
    font_size: int = 10,
):
    date = datetime.date.today()
    year = date.strftime("%Y")

    def add_poem(poem_title, poem_text, poem_date=""):
        with doc.create(Subsection(poem_title, numbering=False, label=False)):
            doc.append(
                Command(
                    command="addcontentsline",
                    arguments=["toc", "subsection", poem_title],
                )
            )
            if poem_date:
                doc.append(Command("centering"))
                doc.append(Command("small"))
                doc.append(italic(poem_date))
                doc.append(Command("par"))
                doc.append(Command("normalsize"))
                doc.append(Command("raggedright"))
            doc.append(poem_text)

    doc = Document(
        document_options=f"{font_size}pt, a5paper",
        documentclass="book",
        fontenc="T1, T2A",
        lmodern=True,
        page_numbers=False,
    )
    doc.preamble.append(Package(name="babel", options="russian"))
    doc.preamble.append(Package(name="cmap"))

    doc.preamble.append(Package(name="extsizes"))
    # doc.preamble.append(Package(name='indentfirst'))

    doc.preamble.append(Package(name="geometry"))
    doc.preamble.append(Command(command="geometry", arguments="top=25mm"))
    doc.preamble.append(Command(command="geometry", arguments="bottom=35mm"))
    doc.preamble.append(Command(command="geometry", arguments="left=20mm"))
    doc.preamble.append(Command(command="geometry", arguments="right=25mm"))

    doc.preamble.append(Package(name="setspace"))

    # doc.preamble.append(Package(name='soul'))
    # doc.preamble.append(Package(name='hyperref'))

    doc.preamble.append(Command("title", author_name))
    # doc.preamble.append(Command('author', author_name))
    doc.preamble.append(Command("date", year))

    doc.preamble.append(Command(command="setcounter", arguments=["tocdepth", "4"]))
    # doc.preamble.append(Command(command='renewcommand', arguments=[r'\chaptername', ' ']))

    # doc.preamble.append(Package(name='tocvsec2'))
    # doc.append(Command(command='settocdepth', arguments='2'))

    # https://jeltef.github.io/PyLaTeX/current/examples/header.html
    # https://mydebianblog.blogspot.com/2011/05/latex.html
    # Add document header
    header = PageStyle("header")
    # Create left header
    with header.create(Head("L")):
        header.append("")
    # Create center header
    with header.create(Head("C")):
        header.append("")
    # Create right header
    with header.create(Head("R")):
        header.append("")
    # Create left footer
    with header.create(Foot("L")):
        header.append("")
    # Create center footer
    with header.create(Foot("C")):
        header.append(
            Command(command="thepage")
        )  # внизу по центру заишем омер страницы
    # Create right footer
    with header.create(Foot("R")):
        header.append("")

    doc.preamble.append(header)
    doc.change_document_style("plain")

    doc.append(Command("maketitle"))
    doc.append(NewPage())
    doc.append(Command("tableofcontents"))
    doc.append(Command(command="clearpage"))
    # doc.append(NewPage())

    print("цикл по произведениям...")
    for poem in reversed(poems):
        if not poem.poem:
            continue
        poem_text = re.sub(
            "-", "- ", poem.poem.strip()
        )  # добавляю пробелы после - чтобы не было ошибок
        add_poem(poem.title, poem_text, poem.date)

    return doc


def generate_pdf(document, filename: str) -> None:
    filename = os.path.abspath(filename)
    directory = os.path.dirname(filename)
    os.makedirs(directory, exist_ok=True)
    document.generate_tex(filename)
    command = [
        "pdflatex",
        "-interaction=nonstopmode",
        "-halt-on-error",
        filename + ".tex",
    ]

    try:
        previous_toc = None
        for pass_number in range(1, MAX_LATEX_PASSES + 1):
            subprocess.run(
                command,
                cwd=directory,
                check=True,
                capture_output=True,
                text=True,
            )
            try:
                with open(filename + ".toc", "rb") as f:
                    current_toc = f.read()
            except FileNotFoundError:
                current_toc = None

            if pass_number >= 2 and current_toc == previous_toc:
                break
            previous_toc = current_toc
        else:
            raise RuntimeError(
                f"LaTeX TOC did not stabilize after {MAX_LATEX_PASSES} passes"
            )
    finally:
        for extension in ("aux", "log", "out", "toc", "fls", "fdb_latexmk", "tex"):
            try:
                os.remove(f"{filename}.{extension}")
            except FileNotFoundError:
                pass


def filter_failures(
    poems: list[Poem],
    author_header: str,
    failures: list[dict[str, int | str]],
    chat_id: int,
) -> list[Poem]:
    if not failures:
        return poems

    failed_indices = {int(failure["index"]) for failure in failures}
    errors_filename = os.path.join(
        BASE_DIR, f"{safe_author_name(author_header)}_errors.txt"
    )
    with open(errors_filename, "w", encoding="utf-8") as f:
        f.write(build_error_log(poems, author_header, failures))
    send_file(file=errors_filename, chat_id=chat_id)
    del_file(file=errors_filename)
    bot.send_message(
        chat_id=chat_id,
        text=(
            f"Пропущено произведений: {len(failures)}. "
            "Лог ошибок отправлен отдельным файлом."
        ),
    )
    return [poem for i, poem in enumerate(poems) if i not in failed_indices]


def export_author_files(
    poems: list[Poem],
    author_header: str,
    author_url: str,
    chat_id: int,
    progress_message,
) -> None:
    file_base = safe_author_name(author_header)
    poems_filename = os.path.join(BASE_DIR, f"{file_base}.csv")
    write_poems_csv(poems, poems_filename)
    send_file(file=poems_filename, chat_id=chat_id)

    markdown_file_name = os.path.join(BASE_DIR, f"{file_base}.md")
    with open(markdown_file_name, "w", encoding="utf-8") as f:
        f.writelines(make_markdown(poems, header=author_header, author_url=author_url))
    send_file(file=markdown_file_name, chat_id=chat_id)

    directory = os.path.join(BASE_DIR, file_base)
    os.makedirs(name=directory, exist_ok=True)
    for i, poem in enumerate(poems):
        title = secure_filename(poem.title) or str(i)
        with open(
            os.path.join(directory, f"{i}_{title}.txt"),
            mode="wt",
            encoding="utf-8",
        ) as f:
            if poem.date:
                f.write(f"{poem.date}\n\n")
            f.write(poem.poem)

    filename = os.path.join(BASE_DIR, file_base)
    try:
        shutil.make_archive(filename, "zip", directory)
        shutil.rmtree(directory)
    except Exception as exc:
        print(f"cant create archive {filename} or delete {directory}: {exc}")

    bot.edit_message_text(
        chat_id=progress_message.chat.id,
        message_id=progress_message.message_id,
        text="Генерирую pdf",
    )
    pdf_filename = os.path.join(BASE_DIR, file_base)
    doc = create_latex_doc(poems=poems, author_name=author_header, font_size=10)
    try:
        generate_pdf(doc, pdf_filename)
    except Exception:
        print("Exception during pdf generation: \n", traceback.format_exc())
        for path in (poems_filename, markdown_file_name, f"{filename}.zip"):
            if os.path.exists(path):
                del_file(path)
        bot.send_message(
            chat_id=chat_id,
            text="Не удалось сгенерировать PDF. Остальные файлы уже отправлены.",
        )
        return

    send_file(file=f"{pdf_filename}.pdf", chat_id=chat_id)
    send_file(file=f"{filename}.zip", chat_id=chat_id)
    del_file(file=poems_filename)
    del_file(file=f"{filename}.zip")
    del_file(file=f"{pdf_filename}.pdf")
    del_file(file=markdown_file_name)


headers = {
    "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.9; rv:45.0) Gecko/20100101 Firefox/45.0"
}
API_KEY: str = os.environ["TEL_API_TOKEN"]
TEL_API_BASE_URL: str = os.environ.get("TEL_API_BASE_URL", "").rstrip("/")
TEL_PROXY: str = os.environ.get("TEL_PROXY", "").strip()

if TEL_API_BASE_URL:
    apihelper.API_URL = f"{TEL_API_BASE_URL}/bot{{0}}/{{1}}"
    apihelper.FILE_URL = f"{TEL_API_BASE_URL}/file/bot{{0}}/{{1}}"
if TEL_PROXY:
    apihelper.proxy = {"http": TEL_PROXY, "https": TEL_PROXY}

bot = telebot.TeleBot(token=API_KEY)
print("bot started")


@bot.message_handler(commands=["start", "help"])
def start(message: Message):
    bot.send_message(
        chat_id=message.chat.id,
        text="Бот качает стихи авторов с сайта stihi.ru\nПришлите боту ссылку на автора вида <code>https://stihi.ru/avtor/автор</code>"
        + "\nИли пришлите боту CSV файл со столбцами 'title' и 'poem', чтобы бот сгенерировал книжку в pdf.",
        parse_mode="html",
    )


# обрабатывем сообщение от пользователя (с ссылкой)
@bot.message_handler(content_types=["text"])
def default_mesage(message: Message):
    text = message.text
    parse_result = urlparse(text)
    # print(parse_result)

    # если не упоминвется сайт stihi.ru - то выходим
    if parse_result.netloc != "stihi.ru":
        bot.send_message(
            chat_id=message.chat.id,
            text="Бот качает стихи авторов с сайта stihi.ru\nПришлите боту ссылку на автора  вида <code>https://stihi.ru/avtor/автор</code>",
            parse_mode="html",
        )
        return

    response = get_url(url=text, headers=headers)

    # если страницы автора нет - выходим
    if not response.status_code == 200:
        bot.send_message(
            chat_id=message.chat.id,
            text=f"""<a href="{text}">{text}</a> - страница не найдена""",
            parse_mode="HTML",
        )
        return

    msg = bot.send_message(chat_id=message.chat.id, text="Ищу автора")

    author_url = text

    html = response.text
    parsed = BeautifulSoup(html, "html.parser")
    author_header = parsed.find(
        name="h1"
    )  # получам имя автора из заголовка на странице (fj\\по ссылке его никнейм)

    # если заголовок с именем автора не найден, то ошибка и выходим
    if author_header is None:
        bot.send_message(
            chat_id=message.chat.id,
            text=f"""<a href="{text}">{text}</a> - автор не найден""",
            parse_mode="HTML",
        )
        return

    author_header = author_header.text

    bot.edit_message_text(
        chat_id=msg.chat.id,
        message_id=msg.message_id,
        text=f"Найден автор <b>{author_header}</b> <a href='{author_url}'>{author_url}</a>\nПолучаю список произведений...",
        parse_mode="HTML",
    )

    books = collect_books(author_url, html)

    bot.edit_message_text(
        chat_id=msg.chat.id,
        message_id=msg.message_id,
        text=f"Найден автор <b>{author_header}</b> <a href='{author_url}'>{author_url}</a>\nУ автора {len(books)} произведений",
        parse_mode="HTML",
    )

    # смотрим сколько книг нашлось на страниц автора, и если их не нашлось, то выводим сообщение и выходим
    if len(books) == 0:
        bot.edit_message_text(
            chat_id=msg.chat.id,
            message_id=msg.message_id,
            text=f"У автора <b>{author_header}</b> <a href='{author_url}'>{author_url}</a> не найдено произведений",
            parse_mode="HTML",
        )
        return

    book_rows = [
        Poem(
            url=f"{URL}{book.get('href')}",
            title=book.text,
            date=extract_book_date(book),
        )
        for book in books
    ]

    msg_get = bot.send_message(
        chat_id=msg.chat.id, text=f"{0}/{len(book_rows)} произведений получено"
    )

    time_countdown = time.time()

    def update_progress(completed: int, total: int, successful: int, failed: int):
        nonlocal time_countdown
        if (time.time() - time_countdown) > 10:
            time_countdown = time.time()
            bot.edit_message_text(
                chat_id=msg_get.chat.id,
                message_id=msg_get.message_id,
                text=(
                    f"{successful}/{total} получено, {failed} пропущено "
                    f"({completed / total * 100:3.2f}% обработано)"
                ),
            )

    poem_urls = [poem.url for poem in book_rows]
    downloaded_texts, failures = download_poems(
        poem_urls, on_progress=update_progress
    )
    bot.edit_message_text(
        chat_id=msg_get.chat.id,
        message_id=msg_get.message_id,
        text="Загрузка завершена.",
    )

    poems = [
        Poem(url=row.url, title=row.title, poem=text, date=row.date)
        for row, text in zip(book_rows, downloaded_texts)
    ]
    poems = filter_failures(poems, author_header, failures, message.chat.id)

    if not poems:
        bot.send_message(
            chat_id=message.chat.id,
            text="Не удалось скачать ни одного произведения.",
        )
        return

    export_author_files(
        poems,
        author_header,
        author_url,
        message.chat.id,
        msg_get,
    )


@bot.message_handler(content_types=["document"])
def get_document(message: Message):
    if message.document is None:
        return
    allowed_types = ["text/csv"]
    file_id = message.document.file_id
    file_name = message.document.file_name
    file_type = message.document.mime_type
    basename = os.path.basename(file_name)
    purename = os.path.splitext(basename)[0]
    print(f"{file_id = }, {file_name = }, {file_type = }, {basename = }, {purename = }")
    print()

    allowed = file_type in allowed_types  # файл правильного типа
    if not allowed:
        bot.reply_to(
            message=message,
            text=f"файл <b>{file_name}</b> не является <code>CSV файлом</code>.\n Пришлите пожалуйста файл, который отправлял вам бот.",
            parse_mode="HTML",
        )
        return

    # сохраняем файл
    file_info = bot.get_file(file_id=file_id)
    downloaded_file = bot.download_file(file_info.file_path)
    secure_file_name = os.path.join(BASE_DIR, secure_filename(file_info.file_path))
    print(f"{file_info.file_path = }, {secure_file_name = }\n")
    with open(file=secure_file_name, mode="wb") as f:
        f.write(downloaded_file)

    try:
        poems = read_poems_csv(secure_file_name)
    except Exception:
        del_file(file=secure_file_name)
        bot.reply_to(
            message=message,
            text=f"не удалось преобразовать <code>{secure_file_name}</code>-файл в список произведений.\nПопробуйте другой файл.",
            parse_mode="HTML",
        )
        print(traceback.format_exc())
        return

    print(f"Загружено произведений: {len(poems)}")

    del_file(file=secure_file_name)  # удаляю файл

    author_name = " ".join(part.capitalize() for part in purename.split())
    file_base = safe_author_name(purename).lower()
    markdown_file_name = os.path.join(BASE_DIR, f"{file_base}.md")
    markdown_strings = make_markdown(poems, header=author_name, author_url="")
    with open(markdown_file_name, "w", encoding="utf-8") as f:
        f.writelines(markdown_strings)
    send_file(markdown_file_name, message.chat.id)

    pdf_filename = os.path.join(BASE_DIR, file_base)
    print(f"\n{author_name = }, {pdf_filename = }\n")

    doc = create_latex_doc(poems=poems, author_name=author_name, font_size=10)
    try:
        generate_pdf(doc, pdf_filename)
    except Exception:
        print("Exception during pdf generation: \n", traceback.format_exc())
        del_file(file=markdown_file_name)
        bot.reply_to(
            message=message,
            text=f"Не удалось сконвертировать файл <code>{file_name}</code> в <code>pdf</code>",
            parse_mode="HTML",
        )
        return

    pdf_fullname = f"{pdf_filename}.pdf"  # pdf имя файла для отправки
    send_file(file=pdf_fullname, chat_id=message.chat.id)
    time.sleep(0.2)
    del_file(file=pdf_fullname)  # удаляю отправленный pdf
    del_file(file=markdown_file_name)


def main():
    while True:
        try:
            bot.polling(none_stop=True, interval=2, timeout=20)
        except Exception as e:
            print(traceback.format_exc(), str(e))
            time.sleep(5)


if __name__ == "__main__":
    main()
