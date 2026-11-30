use chrono::Datelike;
use stihi_scrap_bot::latex::render_latex;
use stihi_scrap_bot::model::Poem;

#[test]
fn rust_latex_matches_python_canonical_output() {
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/python_poems.json")).unwrap();
    let poems: Vec<Poem> = rows
        .into_iter()
        .map(|row| Poem {
            url: row["url"].as_str().unwrap().to_string(),
            title: row["title"].as_str().unwrap().to_string(),
            poem: row["poem"].as_str().unwrap().to_string(),
        })
        .collect();
    let expected = include_str!("fixtures/python_book.tex")
        .replace("YEAR", &chrono::Local::now().year().to_string());
    let actual = render_latex(&poems, "Андрей Шинкарев Дорон", 10);
    assert_eq!(actual, expected);
}
