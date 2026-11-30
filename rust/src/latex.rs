use crate::model::Poem;
use anyhow::{bail, Context, Result};
use chrono::{Datelike, Local};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MAX_LATEX_PASSES: usize = 5;

pub fn escape_latex(input: &str) -> String {
    let mut escaped = String::new();
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str(r"\&"),
            '%' => escaped.push_str(r"\%"),
            '$' => escaped.push_str(r"\$"),
            '#' => escaped.push_str(r"\#"),
            '_' => escaped.push_str(r"\_"),
            '{' => escaped.push_str(r"\{"),
            '}' => escaped.push_str(r"\}"),
            '~' => escaped.push_str(r"\textasciitilde{}"),
            '^' => escaped.push_str(r"\^{}"),
            '\\' => escaped.push_str(r"\textbackslash{}"),
            '\n' => escaped.push_str("\\newline%\n"),
            '-' => escaped.push_str("{-}"),
            '\u{00a0}' => escaped.push('~'),
            '[' => escaped.push_str("{[}"),
            ']' => escaped.push_str("{]}"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn normalize_poem_text(text: &str) -> String {
    escape_latex(text.trim().replace('-', "- ").as_str())
}

pub fn render_latex(poems: &[Poem], author_name: &str, font_size: u8) -> String {
    let author = escape_latex(author_name);
    let year = Local::now().year();
    let mut latex = format!(
        r#"\documentclass[{font_size}pt, a5paper]{{book}}%
\usepackage[T1, T2A]{{fontenc}}%
\usepackage[utf8]{{inputenc}}%
\usepackage{{lmodern}}%
\usepackage{{textcomp}}%
\usepackage{{fancyhdr}}%
%
\usepackage[russian]{{babel}}%
\usepackage{{cmap}}%
\usepackage{{extsizes}}%
\usepackage{{geometry}}%
\geometry{{top=25mm}}%
\geometry{{bottom=35mm}}%
\geometry{{left=20mm}}%
\geometry{{right=25mm}}%
\usepackage{{setspace}}%
\title{{{author}}}%
\date{{{year}}}%
\setcounter{{tocdepth}}{{4}}%
\fancypagestyle{{header}}{{%
\renewcommand{{\headrulewidth}}{{0pt}}%
\renewcommand{{\footrulewidth}}{{0pt}}%
\fancyhead{{%
}}%
\fancyfoot{{%
}}%
\fancyhead[L]{{%
}}%
\fancyhead[C]{{%
}}%
\fancyhead[R]{{%
}}%
\fancyfoot[L]{{%
}}%
\fancyfoot[C]{{%
\thepage%
}}%
\fancyfoot[R]{{%
}}%
}}%
%
\begin{{document}}%
\pagestyle{{empty}}%
\normalsize%
\pagestyle{{plain}}%
\maketitle%
\newpage%
\tableofcontents%
\clearpage%
"#
    );

    let mut poem_written = false;
    for poem in poems.iter().rev() {
        if poem.poem.is_empty() {
            continue;
        }
        if poem_written {
            latex.push_str("\\vspace*{1.5em}%\n");
        }
        let title = escape_latex(&poem.title);
        latex.push_str(&format!(
            "\\section*{{{title}}}%\n\\addcontentsline{{toc}}{{subsection}}{{{title}}}%\n{}\n\n%\n",
            normalize_poem_text(&poem.poem)
        ));
        poem_written = true;
    }
    latex.push_str("\\end{document}");
    latex
}

fn suffixed(base: &Path, extension: &str) -> PathBuf {
    PathBuf::from(format!("{}.{}", base.display(), extension))
}

fn run_pdflatex(tex_path: &Path, directory: &Path) -> Result<()> {
    let output = Command::new("pdflatex")
        .args([
            "-interaction=nonstopmode",
            "-halt-on-error",
            tex_path.to_str().context("non-UTF8 TeX path")?,
        ])
        .current_dir(directory)
        .output()
        .context("cannot start pdflatex")?;
    if !output.status.success() {
        bail!(
            "pdflatex failed:\n{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    Ok(())
}

pub fn compile_pdf_with<F>(
    latex: &str,
    filename: &Path,
    max_passes: usize,
    mut run: F,
) -> Result<()>
where
    F: FnMut(&Path, &Path) -> Result<()>,
{
    let base = if filename.is_absolute() {
        filename.to_path_buf()
    } else {
        std::env::current_dir()?.join(filename)
    };
    let directory = base.parent().context("PDF path has no parent")?;
    std::fs::create_dir_all(directory)?;
    let tex_path = suffixed(&base, "tex");
    std::fs::write(&tex_path, latex)?;

    let result: Result<()> = (|| {
        let mut previous_toc = None;
        let mut stabilized = false;
        for pass_number in 1..=max_passes.max(1) {
            run(&tex_path, directory)?;
            let current_toc = std::fs::read(suffixed(&base, "toc")).ok();
            if pass_number >= 2 && current_toc == previous_toc {
                stabilized = true;
                break;
            }
            previous_toc = current_toc;
        }
        if !stabilized {
            bail!(
                "LaTeX TOC did not stabilize after {} passes",
                max_passes.max(1)
            );
        }
        if !suffixed(&base, "pdf").exists() {
            bail!("pdflatex did not produce a PDF");
        }
        Ok(())
    })();

    for extension in ["aux", "log", "out", "toc", "fls", "fdb_latexmk", "tex"] {
        let _ = std::fs::remove_file(suffixed(&base, extension));
    }
    result
}

pub fn compile_pdf(latex: &str, filename: &Path, max_passes: usize) -> Result<()> {
    compile_pdf_with(latex, filename, max_passes, run_pdflatex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_special_and_unicode_characters() {
        let escaped = escape_latex("100% # $ & _ { } \\ ~ ^ < > “Don’t” — …");
        assert!(escaped.contains(r"\%"));
        assert!(escaped.contains(r"\#"));
        assert!(escaped.contains(r"\textbackslash{}"));
        assert!(escaped.contains("“Don’t” — …"));
        assert_eq!(
            escape_latex("a-b\nc\u{00a0}d[e]"),
            "a{-}b\\newline%\nc~d{[}e{]}"
        );
    }

    #[test]
    fn renders_reversed_poems_with_book_styling() {
        let poems = vec![
            Poem {
                url: String::new(),
                title: "Poem 0".into(),
                poem: "First - poem\nSecond line".into(),
            },
            Poem {
                url: String::new(),
                title: "Poem 1".into(),
                poem: "Second poem".into(),
            },
            Poem {
                url: String::new(),
                title: "Empty".into(),
                poem: String::new(),
            },
        ];
        let latex = render_latex(&poems, "Author", 10);
        assert!(latex.contains(r"\documentclass[10pt, a5paper]{book}"));
        assert!(latex.contains(r"\section*{Poem 1}"));
        assert!(latex.contains(r"\section*{Poem 0}"));
        assert!(!latex.contains(r"\section*{Empty}"));
        assert!(latex.contains(r"\vspace*{1.5em}"));
        assert!(latex.contains("First {-}  poem"));
        assert!(latex.contains(r"\newline%"));
        assert!(!latex.contains("lastpage"));
        assert!(
            latex.find(r"\section*{Poem 1}").unwrap() < latex.find(r"\section*{Poem 0}").unwrap()
        );
    }

    #[test]
    fn compilation_fails_if_toc_never_stabilizes() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("book");
        let counter = std::cell::RefCell::new(0usize);
        let result = compile_pdf_with("tex", &base, 3, |_tex_path, _directory| {
            let value = format!("v{}", *counter.borrow());
            *counter.borrow_mut() += 1;
            std::fs::write(suffixed(&base, "toc"), value)?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(*counter.borrow(), 3);
        assert!(!suffixed(&base, "toc").exists());
        assert!(!suffixed(&base, "tex").exists());
    }

    #[test]
    fn compiles_multilingual_pdf_when_pdflatex_is_available() {
        if Command::new("pdflatex").arg("--version").output().is_err() {
            eprintln!("pdflatex is not installed; skipping real PDF test");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("book");
        let poems = vec![
            Poem {
                url: String::new(),
                title: "English poem".into(),
                poem: "The woods are lovely, dark and deep,\n“Don’t wait,” she said — …".into(),
            },
            Poem {
                url: String::new(),
                title: "Deutsches Gedicht".into(),
                poem: "Über allen Gipfeln ist Ruh,\nin allen Wipfeln spürest du kaum einen Hauch."
                    .into(),
            },
        ];
        let latex = render_latex(&poems, "Multilingual", 10);
        compile_pdf(&latex, &base, MAX_LATEX_PASSES).unwrap();
        assert!(suffixed(&base, "pdf").exists());
    }

    #[test]
    fn compilation_repeats_until_toc_stabilizes() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("book");
        let toc_versions =
            std::cell::RefCell::new(vec![b"v1".to_vec(), b"v2".to_vec(), b"v2".to_vec()]);
        let calls = std::cell::RefCell::new(0usize);
        compile_pdf_with("tex", &base, MAX_LATEX_PASSES, |_tex_path, _directory| {
            *calls.borrow_mut() += 1;
            let version = toc_versions.borrow_mut().remove(0);
            std::fs::write(suffixed(&base, "toc"), version)?;
            std::fs::write(suffixed(&base, "pdf"), b"%PDF")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(*calls.borrow(), 3);
        assert!(!suffixed(&base, "toc").exists());
        assert!(!suffixed(&base, "tex").exists());
        assert!(suffixed(&base, "pdf").exists());
    }
}
