use crate::model::{safe_author_name, Poem};
use anyhow::{Context, Result};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub fn write_markdown(poems: &[Poem], author: &str, author_url: &str, path: &Path) -> Result<()> {
    std::fs::write(path, crate::model::make_markdown(poems, author, author_url))?;
    Ok(())
}

pub fn create_zip(poems: &[Poem], base_path: &Path) -> Result<()> {
    let zip_path = std::path::PathBuf::from(format!("{}.zip", base_path.display()));
    let file = File::create(&zip_path).context("cannot create ZIP")?;
    let mut writer = ZipWriter::new(file);
    let options = FileOptions::<()>::default().compression_method(CompressionMethod::Deflated);
    for (index, poem) in poems.iter().enumerate() {
        let title = safe_author_name(&poem.title);
        let name = format!("{index}_{title}.txt");
        writer.start_file(name, options)?;
        writer.write_all(poem.poem.as_bytes())?;
    }
    writer.finish()?;
    Ok(())
}

pub fn read_zip_text(path: &Path, name: &str) -> Result<String> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive.by_name(name)?;
    let mut text = String::new();
    entry.read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn zip_contains_sanitized_text_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("book");
        let poems = vec![
            Poem {
                url: String::new(),
                title: "../Poem 0".into(),
                poem: "Text 0".into(),
            },
            Poem {
                url: String::new(),
                title: "Poem 1".into(),
                poem: "Text 1\nline 2".into(),
            },
        ];
        create_zip(&poems, &base).unwrap();
        let zip_path = PathBuf::from(format!("{}.zip", base.display()));
        assert_eq!(read_zip_text(&zip_path, "0_Poem_0.txt").unwrap(), "Text 0");
        assert_eq!(
            read_zip_text(&zip_path, "1_Poem_1.txt").unwrap(),
            "Text 1\nline 2"
        );
    }
}
