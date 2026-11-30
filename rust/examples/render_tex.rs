use anyhow::{Context, Result};
use std::path::PathBuf;
use stihi_scrap_bot::{latex::render_latex, model::read_poems_csv};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(args.next().context("input CSV is required")?);
    let output = PathBuf::from(args.next().context("output TEX is required")?);
    let author = args.next().context("author name is required")?;
    let poems = read_poems_csv(input)?;
    std::fs::write(output, render_latex(&poems, &author, 10))?;
    Ok(())
}
