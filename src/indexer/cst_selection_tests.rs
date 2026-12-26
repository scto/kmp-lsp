use super::*;

#[test]
fn expands_from_identifier_outward() {
    let uri = Url::parse("file:///test/s.kt").unwrap();
    let indexer = Indexer::new();
    let source = "fun main() {\n    val total = price * count\n}";
    indexer.store_live_tree(&uri, source);
    indexer.set_live_lines(&uri, source);
    let ranges = cst_selection_ranges(&indexer, &uri, &[Position::new(1, 17)]).unwrap();
    let mut chain = Vec::new();
    let mut current = Some(&ranges[0]);
    while let Some(selection) = current {
        chain.push(selection.range);
        current = selection.parent.as_deref();
    }
    assert_eq!(
        chain[0],
        Range::new(Position::new(1, 16), Position::new(1, 21)),
        "first: `price`"
    );
    assert!(
        chain.windows(2).all(|pair| pair[0] != pair[1]),
        "every step grows: {chain:?}"
    );
    assert_eq!(
        chain.last().unwrap().start,
        Position::new(0, 0),
        "last: whole file"
    );
}
