import csv
import io
import os
import shutil
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

os.environ["TEL_API_TOKEN"] = "123456789:" + "A" * 35
os.environ.pop("TEL_API_BASE_URL", None)
os.environ.pop("TEL_PROXY", None)

import requests
from src import app


class FakeResponse:
    def __init__(self, status_code=200, text="", content=b""):
        self.status_code = status_code
        self.text = text
        self.content = content

    def raise_for_status(self):
        if self.status_code >= 400:
            raise requests.HTTPError(str(self.status_code))


class FakeTag:
    def __init__(self, index):
        self.index = index
        self.href = f"/poem/{index}"
        self.text = f"Poem {index}"

    def get(self, key):
        return self.href


class FakeDoc:
    def __init__(self, fail=False):
        self.fail = fail
        self.generate_tex_calls = 0

    def generate_tex(self, filename):
        self.generate_tex_calls += 1
        if self.fail:
            raise RuntimeError("latex failed")
        Path(str(filename) + ".tex").write_text("tex")


class CsvTests(unittest.TestCase):
    def test_write_and_read_roundtrip(self):
        poems = [
            app.Poem("https://stihi.ru/0", "Poem 0", "Text 0", date="27.11.2026"),
            app.Poem("https://stihi.ru/1", "Poem 1", "Text 1", date="28.11.2026"),
        ]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "poems.csv"
            app.write_poems_csv(poems, str(path))
            result = app.read_poems_csv(str(path))

        self.assertEqual(result, poems)

    def test_read_accepts_utf8_bom_and_optional_url(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "poems.csv"
            path.write_text("\ufefftitle,poem\nPoem,Text\n", encoding="utf-8")

            result = app.read_poems_csv(str(path))

        self.assertEqual(result, [app.Poem("", "Poem", "Text")])

    def test_read_rejects_missing_required_columns(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "poems.csv"
            path.write_text("title\nPoem\n", encoding="utf-8")

            with self.assertRaises(ValueError):
                app.read_poems_csv(str(path))


class FileNameTests(unittest.TestCase):
    def test_author_name_is_sanitized_for_filesystem_paths(self):
        self.assertEqual(app.safe_author_name("../Escape / Name"), "Escape_Name")
        self.assertEqual(app.safe_author_name("..."), "author")


class CollectBooksTests(unittest.TestCase):
    def test_reuses_first_page_and_fetches_only_following_pages(self):
        author_url = "https://stihi.ru/avtor/test"
        first_html = (
            '<a class="poemlink" href="/poem/0">Poem 0</a>'
            '<a class="poemlink" href="/poem/1">Poem 1</a>'
        )
        next_html = '<a class="poemlink" href="/poem/2">Poem 2</a>'

        with patch.object(app, "get_books", side_effect=[app.parse_books(next_html), []]) as get_books:
            books = app.collect_books(author_url, first_html)

        self.assertEqual([book.text for book in books], ["Poem 0", "Poem 1", "Poem 2"])
        self.assertEqual(
            get_books.call_args_list,
            [call(author_url + "&s=2"), call(author_url + "&s=3")],
        )


class DateExtractionTests(unittest.TestCase):
    def test_extracts_date_from_book_metadata(self):
        html = (
            '<a class="poemlink" href="/2026/11/27/8713">Poem</a> '
            '<small>- авторская песня, 27.11.2026 21:46</small>'
        )
        book = app.parse_books(html)[0]

        self.assertEqual(app.extract_book_date(book), "27.11.2026")

    def test_missing_or_invalid_date_returns_empty_string(self):
        without_date = app.parse_books('<a class="poemlink" href="/poem">Poem</a>')[0]
        invalid_date = app.parse_books(
            '<a class="poemlink" href="/poem">Poem</a> <small>- без даты</small>'
        )[0]

        self.assertEqual(app.extract_book_date(without_date), "")
        self.assertEqual(app.extract_book_date(invalid_date), "")


class MarkdownTests(unittest.TestCase):
    def test_date_is_rendered_as_a_modest_line_under_title(self):
        poems = [app.Poem("", "Poem", "Text", date="27.11.2026")]

        markdown = "".join(app.make_markdown(poems, "Author", ""))

        self.assertIn("## Poem\n\n*27.11.2026*\n\nText", markdown)


class ErrorLogTests(unittest.TestCase):
    def test_builds_readable_error_log(self):
        poems = [
            app.Poem("https://stihi.ru/poem/0", "Poem 0"),
            app.Poem("https://stihi.ru/poem/1", "Poem 1"),
        ]
        failures = [
            {"index": 1, "attempts": 5, "error": "SSLError: EOF"},
        ]

        log = app.build_error_log(poems, "Test Author", failures)

        self.assertIn("Автор: Test Author", log)
        self.assertIn("Всего произведений: 2", log)
        self.assertIn("Успешно: 1", log)
        self.assertIn("Poem 1", log)
        self.assertIn("https://stihi.ru/poem/1", log)
        self.assertIn("Попыток: 5", log)
        self.assertIn("SSLError: EOF", log)


class DownloadPoemsTests(unittest.TestCase):
    def setUp(self):
        for patcher in (
            patch.object(app, "print"),
            patch.object(app.traceback, "format_exc", return_value=""),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_failed_poem_is_queued_and_skipped_after_five_attempts(self):
        urls = [f"https://stihi.ru/poem/{i}" for i in range(4)]
        attempts = Counter()
        progress = []

        def fake_get_poem(url):
            index = int(url.rsplit("/", 1)[1])
            attempts[index] += 1
            if index == 1 or (index == 0 and attempts[index] < 3):
                raise requests.exceptions.SSLError("EOF")
            return f"poem {index}"

        with (
            patch.object(app, "get_poem", side_effect=fake_get_poem),
            patch.object(app.time, "sleep"),
            patch.object(app.random, "randint", side_effect=lambda a, b: b),
        ):
            poems, failures = app.download_poems(
                urls, on_progress=lambda *args: progress.append(args)
            )

        self.assertEqual(attempts[0], 3)
        self.assertEqual(attempts[1], 5)
        self.assertEqual(poems, ["poem 0", "", "poem 2", "poem 3"])
        self.assertEqual([failure["index"] for failure in failures], [1])
        self.assertEqual(progress[-1], (4, 4, 3, 1))

    def test_single_poem_failure_does_not_loop_forever(self):
        with (
            patch.object(
                app,
                "get_poem",
                side_effect=requests.exceptions.ConnectionError("down"),
            ),
            patch.object(app.time, "sleep"),
        ):
            poems, failures = app.download_poems(["https://stihi.ru/poem/0"])

        self.assertEqual(poems, [""])
        self.assertEqual(len(failures), 1)
        self.assertEqual(failures[0]["attempts"], 5)


class GetUrlTests(unittest.TestCase):
    def test_retries_ssl_errors_with_backoff(self):
        response = FakeResponse(text="ok")
        with (
            patch.object(
                app.SESSION,
                "get",
                side_effect=[
                    requests.exceptions.SSLError("EOF"),
                    requests.exceptions.SSLError("EOF"),
                    response,
                ],
            ),
            patch.object(app.time, "sleep") as sleep,
            patch.object(app, "print"),
        ):
            result = app.get_url("https://stihi.ru/test", {})

        self.assertIs(result, response)
        self.assertEqual(sleep.call_count, 2)

    def test_reuses_one_http_session(self):
        session = Mock()
        session.get.side_effect = [FakeResponse(text="one"), FakeResponse(text="two")]

        with (
            patch.object(app, "SESSION", session, create=True),
            patch.object(
                app.requests,
                "get",
                side_effect=AssertionError("requests.get must not be used"),
            ),
        ):
            self.assertEqual(app.get_url("https://stihi.ru/one", {}).text, "one")
            self.assertEqual(app.get_url("https://stihi.ru/two", {}).text, "two")

        self.assertEqual(session.get.call_count, 2)


class GetPoemTests(unittest.TestCase):
    def test_returns_empty_text_when_poem_block_is_missing(self):
        with patch.object(
            app.SESSION, "get", return_value=FakeResponse(text="<html>no poem</html>")
        ):
            self.assertEqual(app.get_poem("https://stihi.ru/poem/0"), "")


class StartAndMainTests(unittest.TestCase):
    def test_start_replies_with_csv_instructions(self):
        message = SimpleNamespace(chat=SimpleNamespace(id=123))
        with patch.object(app.bot, "send_message") as send_message:
            app.start(message)

        text = send_message.call_args.kwargs["text"]
        self.assertIn("CSV", text)
        self.assertNotIn("Excel", text)

    def test_main_retries_polling_after_error(self):
        with (
            patch.object(
                app.bot,
                "polling",
                side_effect=[RuntimeError("network"), KeyboardInterrupt()],
            ) as polling,
            patch.object(app.time, "sleep"),
            patch.object(app, "print"),
            patch.object(app.traceback, "format_exc", return_value=""),
        ):
            with self.assertRaises(KeyboardInterrupt):
                app.main()

        self.assertEqual(polling.call_count, 2)


class PdfGenerationTests(unittest.TestCase):
    def test_document_does_not_require_unused_lastpage_package(self):
        poems = [app.Poem("", "Poem", "Text", date="27.11.2026")]
        document = app.create_latex_doc(poems, author_name="Author")
        latex = document.dumps()

        self.assertNotIn("lastpage", latex)
        self.assertIn(r"\textit{27.11.2026}", latex)
        self.assertIn(r"\centering", latex)

    @unittest.skipUnless(shutil.which("pdflatex"), "pdflatex is required")
    def test_creates_real_pdf_from_poems(self):
        poems = [
            app.Poem("", "Poem 0", "First poem", date="01.01.2026"),
            app.Poem("", "Poem 1", "Second poem", date="02.01.2026"),
            app.Poem("", "Empty", ""),
        ]
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "book"
            document = app.create_latex_doc(
                poems, author_name="Test Author", font_size=10
            )
            app.generate_pdf(document, str(base))

            self.assertTrue(base.with_suffix(".pdf").exists())
            self.assertTrue(base.with_suffix(".pdf").read_bytes().startswith(b"%PDF"))
            self.assertFalse(base.with_suffix(".tex").exists())

    def test_repeats_pdflatex_until_toc_stabilizes(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "book"
            document = Mock()
            document.generate_tex.side_effect = lambda filename: Path(
                str(filename) + ".tex"
            ).write_text("tex")
            toc_versions = iter([b"version 1", b"version 2", b"version 2"])

            def fake_run(command, **kwargs):
                Path(str(base) + ".toc").write_bytes(next(toc_versions))
                Path(str(base) + ".pdf").write_bytes(b"%PDF")
                return SimpleNamespace(returncode=0)

            run = Mock(side_effect=fake_run)
            with patch.object(app.subprocess, "run", run):
                app.generate_pdf(document, str(base))

            self.assertEqual(run.call_count, 3)
            self.assertFalse(base.with_suffix(".toc").exists())
            self.assertFalse(base.with_suffix(".tex").exists())

    def test_pdf_generation_fails_if_toc_never_stabilizes(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "book"
            document = Mock()
            document.generate_tex.side_effect = lambda filename: Path(
                str(filename) + ".tex"
            ).write_text("tex")
            counter = iter(range(100))

            def fake_run(command, **kwargs):
                Path(str(base) + ".toc").write_text(str(next(counter)))
                return SimpleNamespace(returncode=0)

            run = Mock(side_effect=fake_run)
            with patch.object(app.subprocess, "run", run):
                with self.assertRaises(RuntimeError):
                    app.generate_pdf(document, str(base))

            self.assertEqual(run.call_count, app.MAX_LATEX_PASSES)
            self.assertFalse(base.with_suffix(".toc").exists())

    def test_runs_pdflatex_twice_and_cleans_temporary_files(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "book"
            document = Mock()
            document.generate_tex.side_effect = lambda filename: Path(
                str(filename) + ".tex"
            ).write_text("tex")
            run = Mock(
                side_effect=lambda *args, **kwargs: Path(
                    str(base) + ".pdf"
                ).write_bytes(b"%PDF")
            )

            with patch.object(app.subprocess, "run", run, create=True):
                app.generate_pdf(document, str(base))

            self.assertEqual(run.call_count, 2)
            self.assertTrue(base.with_suffix(".pdf").exists())
            self.assertFalse(base.with_suffix(".tex").exists())
            for command in run.call_args_list:
                self.assertEqual(command.args[0][0], "pdflatex")
                self.assertEqual(command.kwargs["cwd"], directory)


class FailureAndExportTests(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.base = Path(self.tempdir.name)
        self.sent_files = {}
        patchers = [
            patch.object(app, "BASE_DIR", str(self.base)),
            patch.object(app, "print"),
            patch.object(app.traceback, "format_exc", return_value=""),
            patch.object(app.time, "sleep"),
            patch.object(app, "send_file", side_effect=self._capture_file),
            patch.object(app.bot, "send_message"),
            patch.object(app.bot, "edit_message_text"),
        ]
        for patcher in patchers:
            patcher.start()
            self.addCleanup(patcher.stop)

    def tearDown(self):
        self.tempdir.cleanup()

    def _capture_file(self, file, chat_id):
        path = Path(file)
        self.sent_files[path.name] = path.read_bytes()

    def test_filters_failed_rows_and_sends_error_log(self):
        poems = [
            app.Poem("https://stihi.ru/0", "Poem 0", "Text 0"),
            app.Poem("https://stihi.ru/1", "Poem 1", ""),
            app.Poem("https://stihi.ru/2", "Poem 2", "Text 2"),
        ]
        failures = [{"index": 1, "attempts": 5, "error": "SSLError: EOF"}]

        result = app.filter_failures(poems, "Test Author", failures, 123)

        self.assertEqual([poem.title for poem in result], ["Poem 0", "Poem 2"])
        error_log = next(
            content
            for name, content in self.sent_files.items()
            if name.endswith("_errors.txt")
        ).decode("utf-8")
        self.assertIn("Poem 1", error_log)
        self.assertIn("SSLError: EOF", error_log)

    def test_pdf_failure_sends_notification(self):
        poems = [app.Poem("https://stihi.ru/0", "Poem 0", "Text 0")]
        progress_message = SimpleNamespace(
            chat=SimpleNamespace(id=123), message_id=456
        )

        with (
            patch.object(app, "create_latex_doc", return_value=FakeDoc(fail=True)),
            patch.object(
                app.subprocess,
                "run",
                side_effect=lambda *args, **kwargs: Path(args[0][-1]).with_suffix(".pdf").write_bytes(b"%PDF"),
            ),
        ):
            app.export_author_files(
                poems,
                "Test Author",
                "https://stihi.ru/avtor/test",
                123,
                progress_message,
            )

        app.bot.send_message.assert_called_once()
        self.assertIn("PDF", app.bot.send_message.call_args.kwargs["text"])
        self.assertFalse(list(self.base.iterdir()))


class HandlerTests(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.base = Path(self.tempdir.name)
        self.sent_files = {}
        self.sent_messages = []
        self.progress_message = SimpleNamespace(
            chat=SimpleNamespace(id=123), message_id=456
        )
        self.message = SimpleNamespace(
            chat=SimpleNamespace(id=123),
            text="https://stihi.ru/avtor/test",
        )

    def tearDown(self):
        self.tempdir.cleanup()

    def _patch_common(self):
        patches = [
            patch.object(app, "BASE_DIR", str(self.base)),
            patch.object(app, "print"),
            patch.object(app.traceback, "format_exc", return_value=""),
            patch.object(app.time, "sleep"),
            patch.object(app, "send_file", side_effect=self._capture_file),
            patch.object(app.bot, "send_message", side_effect=self._send_message),
            patch.object(app.bot, "edit_message_text"),
            patch.object(app.bot, "reply_to"),
            patch.object(app.subprocess, "run", side_effect=self._fake_run),
        ]
        started = [patcher.start() for patcher in patches]
        self.addCleanup(lambda: [patcher.stop() for patcher in patches])
        return started

    def _fake_run(self, command, **kwargs):
        tex_path = Path(command[-1])
        tex_path.with_suffix(".pdf").write_bytes(b"%PDF-test")
        return SimpleNamespace(returncode=0)

    def _capture_file(self, file, chat_id):
        path = Path(file)
        self.sent_files[path.name] = path.read_bytes()

    def _send_message(self, chat_id, text, **kwargs):
        self.sent_messages.append(text)
        return self.progress_message

    def test_invalid_url_is_rejected_without_http_request(self):
        self._patch_common()
        message = SimpleNamespace(chat=SimpleNamespace(id=123), text="https://example.com")

        with patch.object(app, "get_url") as get_url:
            app.default_mesage(message)

        get_url.assert_not_called()
        self.assertTrue(self.sent_messages)

    def test_missing_author_page_is_reported(self):
        self._patch_common()
        with patch.object(app, "get_url", return_value=FakeResponse(status_code=404)):
            app.default_mesage(self.message)

        self.assertTrue(any("страница не найдена" in text for text in self.sent_messages))

    def test_missing_author_header_is_reported(self):
        self._patch_common()
        with patch.object(app, "get_url", return_value=FakeResponse(text="<html></html>")):
            app.default_mesage(self.message)

        self.assertTrue(any("автор не найден" in text for text in self.sent_messages))

    def test_author_without_poems_is_reported(self):
        self._patch_common()
        response = FakeResponse(text="<html><h1>Test Author</h1></html>")
        with (
            patch.object(app, "get_url", return_value=response),
            patch.object(app, "get_books") as get_books,
        ):
            app.default_mesage(self.message)

        get_books.assert_not_called()
        self.assertIn(
            "не найдено произведений",
            app.bot.edit_message_text.call_args.kwargs["text"],
        )

    def test_author_page_is_not_downloaded_twice_and_pdf_is_compiled_once(self):
        self._patch_common()
        author_url = self.message.text
        response = FakeResponse(
            text=(
                '<html><h1>Test Author</h1>'
                '<a class="poemlink" href="/poem/0">Poem 0</a> '
                '<small>- жанр, 01.02.2024 10:00</small>'
                '<a class="poemlink" href="/poem/1">Poem 1</a> '
                '<small>- жанр, 02.02.2024 11:00</small>'
                "</html>"
            )
        )
        books = [FakeTag(0), FakeTag(1)]
        document = FakeDoc()

        def fake_get_books(url):
            return books if url == author_url else []

        with (
            patch.object(app, "get_url", return_value=response) as get_url,
            patch.object(app, "get_books", side_effect=fake_get_books) as get_books,
            patch.object(
                app,
                "download_poems",
                return_value=(["Text 0", "Text 1"], []),
            ),
            patch.object(app, "create_latex_doc", return_value=document) as create_doc,
        ):
            app.default_mesage(self.message)

        self.assertEqual(get_url.call_count, 1)
        self.assertEqual(get_books.call_args_list, [call(author_url + "&s=2")])
        self.assertEqual(create_doc.call_count, 1)
        self.assertEqual(document.generate_tex_calls, 1)
        self.assertIn("Test_Author.csv", self.sent_files)
        self.assertIn("Test_Author.pdf", self.sent_files)
        rows = list(
            csv.DictReader(io.StringIO(self.sent_files["Test_Author.csv"].decode("utf-8")))
        )
        self.assertEqual([row["title"] for row in rows], ["Poem 0", "Poem 1"])
        self.assertEqual([row["poem"] for row in rows], ["Text 0", "Text 1"])
        self.assertEqual([row["date"] for row in rows], ["01.02.2024", "02.02.2024"])

    def test_csv_document_generates_pdf_once(self):
        self._patch_common()
        document = FakeDoc()
        csv_data = b"title,poem\nPoem 0,Text 0\n"
        message = SimpleNamespace(
            chat=SimpleNamespace(id=123),
            document=SimpleNamespace(
                file_id="file-id",
                file_name="book.csv",
                mime_type="text/csv",
            ),
        )

        with (
            patch.object(
                app.bot,
                "get_file",
                return_value=SimpleNamespace(file_path="documents/book.csv"),
            ),
            patch.object(app.bot, "download_file", return_value=csv_data),
            patch.object(app, "create_latex_doc", return_value=document) as create_doc,
        ):
            app.get_document(message)

        self.assertEqual(create_doc.call_count, 1)
        self.assertEqual(create_doc.call_args.kwargs["author_name"], "Book")
        self.assertEqual(document.generate_tex_calls, 1)
        self.assertTrue(any(name.endswith(".pdf") for name in self.sent_files))
        self.assertFalse(list(self.base.glob("*.md")))

    def test_missing_document_is_ignored(self):
        self._patch_common()
        message = SimpleNamespace(chat=SimpleNamespace(id=123), document=None)

        app.get_document(message)

        app.bot.reply_to.assert_not_called()

    def test_excel_document_is_rejected_cleanly(self):
        self._patch_common()
        message = SimpleNamespace(
            chat=SimpleNamespace(id=123),
            document=SimpleNamespace(
                file_id="file-id",
                file_name="book.xls",
                mime_type="application/vnd.ms-excel",
            ),
        )

        with patch.object(
            app.bot,
            "get_file",
            side_effect=AssertionError("unsupported files must not be downloaded"),
        ):
            app.get_document(message)

        app.bot.reply_to.assert_called_once()
        self.assertIn("CSV", app.bot.reply_to.call_args.kwargs["text"])

    def test_invalid_csv_is_reported_and_temp_file_is_removed(self):
        self._patch_common()
        message = SimpleNamespace(
            chat=SimpleNamespace(id=123),
            document=SimpleNamespace(
                file_id="file-id",
                file_name="book.csv",
                mime_type="text/csv",
            ),
        )

        with (
            patch.object(
                app.bot,
                "get_file",
                return_value=SimpleNamespace(file_path="documents/book.csv"),
            ),
            patch.object(app.bot, "download_file", return_value=b""),
        ):
            app.get_document(message)

        app.bot.reply_to.assert_called_once()
        self.assertFalse(list(self.base.iterdir()))

    def test_pdf_error_uses_valid_html_parse_mode(self):
        self._patch_common()
        document = FakeDoc(fail=True)
        message = SimpleNamespace(
            chat=SimpleNamespace(id=123),
            document=SimpleNamespace(
                file_id="file-id",
                file_name="book.csv",
                mime_type="text/csv",
            ),
        )
        reply_to = app.bot.reply_to

        with (
            patch.object(
                app.bot,
                "get_file",
                return_value=SimpleNamespace(file_path="documents/book.csv"),
            ),
            patch.object(
                app.bot, "download_file", return_value=b"title,poem\nPoem 0,Text 0\n"
            ),
            patch.object(app, "create_latex_doc", return_value=document),
        ):
            app.get_document(message)

        self.assertEqual(reply_to.call_args.kwargs["parse_mode"], "HTML")


if __name__ == "__main__":
    unittest.main()
