use super::*;
use crate::indexer::live_tree::{lang_for_path, parse_live};

#[test]
fn finds_plain_and_qualified_callees_in_range() {
    let source = "fun a() {\n    b()\n    repo.load(1)\n}\nfun c() { d() }";
    let document = parse_live(source, lang_for_path("/x.kt").unwrap()).unwrap();
    let body = Range::new(Position::new(0, 0), Position::new(3, 1));
    let sites = call_sites_in(&document.tree, &document.bytes, body);
    assert_eq!(
        sites,
        vec![
            Range::new(Position::new(1, 4), Position::new(1, 5)),
            Range::new(Position::new(2, 9), Position::new(2, 13)),
        ],
        "`d()` lies outside the range"
    );
}
