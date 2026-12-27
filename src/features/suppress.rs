//! `@Suppress` for kmp-lsp's own warnings: the diagnostics carry the Kotlin suppression
//! name as their `code`; a diagnostic inside a declaration (or file) annotated with
//! `@Suppress("NAME")` is dropped, and a quick-fix adds the annotation.
//!
//! Names follow kotlinc where kotlinc has the check (`NON_EXHAUSTIVE_WHEN_STATEMENT`,
//! `NO_VALUE_FOR_PARAMETER`, `TOO_MANY_ARGUMENTS`) and the IntelliJ inspection otherwise
//! (`UnusedImport`), so the same annotation also silences those tools.

use std::collections::HashMap;

use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, NumberOrString, Position, Range,
    TextEdit, Url, WorkspaceEdit,
};

use crate::indexer::live_tree::LiveDoc;
use crate::queries::{
    KIND_ANNOTATION, KIND_CLASS_DECL, KIND_FUN_DECL, KIND_MODIFIERS, KIND_OBJECT_DECL,
    KIND_PROP_DECL,
};

/// `when` over a sealed/enum type misses branches.
pub(crate) const NON_EXHAUSTIVE_WHEN: &str = "NON_EXHAUSTIVE_WHEN_STATEMENT";
/// Call with fewer arguments than required parameters.
pub(crate) const NO_VALUE_FOR_PARAMETER: &str = "NO_VALUE_FOR_PARAMETER";
/// Call with more arguments than parameters.
pub(crate) const TOO_MANY_ARGUMENTS: &str = "TOO_MANY_ARGUMENTS";
/// Import nothing in the file uses.
pub(crate) const UNUSED_IMPORT: &str = "UnusedImport";

const SUPPRESSIBLE: &[&str] = &[
    NON_EXHAUSTIVE_WHEN,
    NO_VALUE_FOR_PARAMETER,
    TOO_MANY_ARGUMENTS,
    UNUSED_IMPORT,
];

/// Declarations a `@Suppress` can sit on, innermost first when walking up.
const DECLARATION_KINDS: &[&str] = &[
    KIND_FUN_DECL,
    KIND_PROP_DECL,
    KIND_CLASS_DECL,
    KIND_OBJECT_DECL,
];

const FILE_ANNOTATION: &str = "file_annotation";

/// The suppression name of a kmp-lsp diagnostic, when it has one.
pub(crate) fn suppression_name(diagnostic: &Diagnostic) -> Option<&str> {
    match diagnostic.code.as_ref()? {
        NumberOrString::String(code) if SUPPRESSIBLE.contains(&code.as_str()) => Some(code),
        _ => None,
    }
}

/// `diagnostics` without those an enclosing `@Suppress` / `@file:Suppress` silences.
pub(crate) fn without_suppressed(
    diagnostics: Vec<Diagnostic>,
    document: &LiveDoc,
) -> Vec<Diagnostic> {
    diagnostics
        .into_iter()
        .filter(|diagnostic| {
            let Some(name) = suppression_name(diagnostic) else {
                return true;
            };
            !is_suppressed(document, diagnostic.range.start, name)
        })
        .collect()
}

/// Whether `name` is suppressed at `position` by a declaration or file annotation.
pub(crate) fn is_suppressed(document: &LiveDoc, position: Position, name: &str) -> bool {
    let root = document.tree.root_node();
    if file_annotations(root, &document.bytes).any(|text| mentions(&text, name)) {
        return true;
    }
    let point = tree_sitter::Point {
        row: position.line as usize,
        column: position.character as usize,
    };
    let mut node = root.descendant_for_point_range(point, point);
    while let Some(current) = node {
        if DECLARATION_KINDS.contains(&current.kind())
            && declaration_annotations(current, &document.bytes).any(|text| mentions(&text, name))
        {
            return true;
        }
        node = current.parent();
    }
    false
}

fn mentions(annotation: &str, name: &str) -> bool {
    let is_suppress = annotation.contains("Suppress");
    let quoted = format!("\"{name}\"");
    is_suppress && annotation.contains(&quoted)
}

fn file_annotations<'tree>(
    root: tree_sitter::Node<'tree>,
    bytes: &'tree [u8],
) -> impl Iterator<Item = String> + 'tree {
    let mut walker = root.walk();
    let nodes: Vec<_> = root
        .children(&mut walker)
        .filter(|child| child.kind() == FILE_ANNOTATION)
        .collect();
    nodes
        .into_iter()
        .filter_map(move |node| node.utf8_text(bytes).ok().map(str::to_string))
}

fn declaration_annotations<'tree>(
    declaration: tree_sitter::Node<'tree>,
    bytes: &'tree [u8],
) -> impl Iterator<Item = String> + 'tree {
    let mut walker = declaration.walk();
    let modifiers: Vec<_> = declaration
        .children(&mut walker)
        .filter(|child| child.kind() == KIND_MODIFIERS)
        .collect();
    let annotations: Vec<_> = modifiers
        .into_iter()
        .flat_map(|modifier_list| {
            let mut inner = modifier_list.walk();
            modifier_list
                .children(&mut inner)
                .filter(|child| child.kind() == KIND_ANNOTATION)
                .collect::<Vec<_>>()
        })
        .collect();
    annotations
        .into_iter()
        .filter_map(move |node| node.utf8_text(bytes).ok().map(str::to_string))
}

/// Quick-fixes for the suppressible diagnostics in `diagnostics`: on the innermost
/// declaration and for the whole file.
pub(crate) fn suppress_actions(
    document: &LiveDoc,
    uri: &Url,
    diagnostics: &[Diagnostic],
) -> Vec<CodeActionOrCommand> {
    let mut actions = Vec::new();
    for diagnostic in diagnostics {
        let Some(name) = suppression_name(diagnostic) else {
            continue;
        };
        let declaration_is_import = name == UNUSED_IMPORT;
        if !declaration_is_import {
            if let Some(edit) = declaration_edit(document, diagnostic.range.start, name) {
                actions.push(action(
                    format!("Suppress '{name}' for declaration"),
                    uri,
                    edit,
                    diagnostic,
                ));
            }
        }
        actions.push(action(
            format!("Suppress '{name}' in file"),
            uri,
            file_edit(document, name),
            diagnostic,
        ));
    }
    actions
}

fn action(
    title: String,
    uri: &Url,
    edit: TextEdit,
    diagnostic: &Diagnostic,
) -> CodeActionOrCommand {
    CodeActionOrCommand::CodeAction(CodeAction {
        title,
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic.clone()]),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
            ..Default::default()
        }),
        ..Default::default()
    })
}

/// `@Suppress("NAME")` on the innermost declaration around `position`; extends an
/// existing `@Suppress(…)` there (the annotation is not repeatable).
fn declaration_edit(document: &LiveDoc, position: Position, name: &str) -> Option<TextEdit> {
    let point = tree_sitter::Point {
        row: position.line as usize,
        column: position.character as usize,
    };
    let mut node = document
        .tree
        .root_node()
        .descendant_for_point_range(point, point);
    while let Some(current) = node {
        if DECLARATION_KINDS.contains(&current.kind()) {
            return Some(annotate(document, current, name));
        }
        node = current.parent();
    }
    None
}

fn annotate(document: &LiveDoc, declaration: tree_sitter::Node<'_>, name: &str) -> TextEdit {
    let existing = existing_suppress(document, declaration);
    if let Some(open_paren) = existing {
        let position = Position::new(open_paren.row as u32, open_paren.column as u32 + 1);
        return TextEdit {
            range: Range::new(position, position),
            new_text: format!("\"{name}\", "),
        };
    }
    let start = declaration.start_position();
    let line_start = Position::new(start.row as u32, 0);
    let indent = " ".repeat(start.column);
    TextEdit {
        range: Range::new(line_start, line_start),
        new_text: format!("{indent}@Suppress(\"{name}\")\n"),
    }
}

/// Position of the `(` of an existing `@Suppress(` on `declaration`.
fn existing_suppress(
    document: &LiveDoc,
    declaration: tree_sitter::Node<'_>,
) -> Option<tree_sitter::Point> {
    let mut walker = declaration.walk();
    let modifiers = declaration
        .children(&mut walker)
        .find(|child| child.kind() == KIND_MODIFIERS)?;
    let mut inner = modifiers.walk();
    let annotation = modifiers.children(&mut inner).find(|child| {
        child.kind() == KIND_ANNOTATION
            && child
                .utf8_text(&document.bytes)
                .is_ok_and(|text| text.contains("Suppress("))
    })?;
    let text = annotation.utf8_text(&document.bytes).ok()?;
    let offset = text.find('(')?;
    let start = annotation.start_position();
    let on_first_line = !text[..offset].contains('\n');
    on_first_line.then_some(tree_sitter::Point {
        row: start.row,
        column: start.column + offset,
    })
}

/// `@file:Suppress("NAME")` at the top of the file (before `package`); extends an existing one.
fn file_edit(document: &LiveDoc, name: &str) -> TextEdit {
    let root = document.tree.root_node();
    let mut walker = root.walk();
    let existing = root.children(&mut walker).find(|child| {
        child.kind() == FILE_ANNOTATION
            && child
                .utf8_text(&document.bytes)
                .is_ok_and(|text| text.contains("Suppress("))
    });
    if let Some(annotation) = existing {
        let text = annotation.utf8_text(&document.bytes).unwrap_or_default();
        if let Some(offset) = text
            .find('(')
            .filter(|offset| !text[..*offset].contains('\n'))
        {
            let start = annotation.start_position();
            let position = Position::new(start.row as u32, (start.column + offset + 1) as u32);
            return TextEdit {
                range: Range::new(position, position),
                new_text: format!("\"{name}\", "),
            };
        }
    }
    let top = Position::new(0, 0);
    TextEdit {
        range: Range::new(top, top),
        new_text: format!("@file:Suppress(\"{name}\")\n"),
    }
}

#[cfg(test)]
#[path = "suppress_tests.rs"]
mod tests;
