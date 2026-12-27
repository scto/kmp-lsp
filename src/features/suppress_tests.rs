use super::*;
use crate::indexer::live_tree::{lang_for_path, parse_live};

fn document(source: &str) -> LiveDoc {
    parse_live(source, lang_for_path("/x.kt").unwrap()).unwrap()
}

fn diagnostic(line: u32, column: u32, code: &str) -> Diagnostic {
    Diagnostic {
        range: Range::new(Position::new(line, column), Position::new(line, column + 4)),
        code: Some(NumberOrString::String(code.into())),
        source: Some("kmp-lsp".into()),
        message: "m".into(),
        ..Default::default()
    }
}

#[test]
fn declaration_suppress_hides_only_its_body() {
    let source = "@Suppress(\"NON_EXHAUSTIVE_WHEN_STATEMENT\")\nfun a(s: S) { when (s) { } }\nfun b(s: S) { when (s) { } }";
    let doc = document(source);
    let kept = without_suppressed(
        vec![
            diagnostic(1, 14, NON_EXHAUSTIVE_WHEN),
            diagnostic(2, 14, NON_EXHAUSTIVE_WHEN),
        ],
        &doc,
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].range.start.line, 2);
}

#[test]
fn file_suppress_hides_everywhere_and_other_names_stay() {
    let source = "@file:Suppress(\"UnusedImport\")\npackage p\nimport a.B\nfun f() { g(1) }";
    let doc = document(source);
    let kept = without_suppressed(
        vec![
            diagnostic(2, 0, UNUSED_IMPORT),
            diagnostic(3, 10, TOO_MANY_ARGUMENTS),
        ],
        &doc,
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(suppression_name(&kept[0]), Some(TOO_MANY_ARGUMENTS));
}

#[test]
fn quick_fix_adds_or_extends_annotation() {
    let uri = Url::parse("file:///test/x.kt").unwrap();
    let fresh = document("class A {\n    fun f() { g(1) }\n}");
    let actions = suppress_actions(&fresh, &uri, &[diagnostic(1, 14, TOO_MANY_ARGUMENTS)]);
    let edit = first_edit(&actions[0]);
    assert_eq!(edit.new_text, "    @Suppress(\"TOO_MANY_ARGUMENTS\")\n");
    assert_eq!(edit.range.start, Position::new(1, 0));

    let annotated = document("@Suppress(\"X\")\nfun f() { g(1) }");
    let actions = suppress_actions(&annotated, &uri, &[diagnostic(1, 10, TOO_MANY_ARGUMENTS)]);
    let edit = first_edit(&actions[0]);
    assert_eq!(edit.new_text, "\"TOO_MANY_ARGUMENTS\", ");
    assert_eq!(edit.range.start, Position::new(0, 10));
}

#[test]
fn unused_import_offers_only_file_level() {
    let uri = Url::parse("file:///test/x.kt").unwrap();
    let doc = document("import a.B\nfun f() {}");
    let actions = suppress_actions(&doc, &uri, &[diagnostic(0, 0, UNUSED_IMPORT)]);
    assert_eq!(actions.len(), 1);
    assert_eq!(
        first_edit(&actions[0]).new_text,
        "@file:Suppress(\"UnusedImport\")\n"
    );
}

fn first_edit(action: &CodeActionOrCommand) -> TextEdit {
    let CodeActionOrCommand::CodeAction(action) = action else {
        panic!("code action expected")
    };
    action
        .edit
        .clone()
        .unwrap()
        .changes
        .unwrap()
        .into_values()
        .next()
        .unwrap()
        .remove(0)
}
