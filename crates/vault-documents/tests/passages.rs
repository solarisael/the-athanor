use vault_documents::{CHUNK_CHARS, Format, parse, text};

#[test]
fn markdown_metadata_and_parents_do_not_bleed_between_sections() {
    let mut sections = Vec::new();
    let input = "---\r\ntitle: Atlas\r\ntags:\r\n - coastal\r\n---\r\n# East\n## Port\nPier\n# West\nHarbor";
    parse(Format::Markdown, input, |p| {
        sections.push((
            p.title.to_owned(),
            p.heading.to_owned(),
            p.tags.trim().to_owned(),
            p.body.to_owned(),
        ))
    });
    assert_eq!(sections.len(), 3);
    assert_eq!(sections[0].2, "coastal");
    assert_eq!(sections[1].1, "East > Port");
    assert_eq!(sections[1].3, "Pier");
    assert_eq!(
        sections[2],
        (
            "Atlas".into(),
            "West".into(),
            String::new(),
            "Harbor".into()
        )
    );
}

#[test]
fn crossing_a_unicode_chunk_boundary_preserves_the_complete_identifier() {
    let source = format!(
        "{} lake-tide-72 {}",
        "á".repeat(CHUNK_CHARS - 6),
        "水".repeat(1100)
    );
    let mut passages = Vec::new();
    parse(Format::Text, &source, |p| passages.push(p.body.to_owned()));
    assert_eq!(passages.len(), 2);
    assert!(passages[1].contains("lake-tide-72"));
    let excerpt = text::excerpt(&source, &["lake-tide-72".into()]);
    assert!(excerpt.starts_with('…') && excerpt.ends_with('…'));
    assert!(excerpt.contains("lake-tide-72"));
    assert!(excerpt.chars().count() <= 900);
}
