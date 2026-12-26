//! Quick-fix "Implement members": stubs for the functions of the interfaces (and
//! the `abstract` functions of the classes) a Kotlin class extends that the class
//! does not declare yet. Inserted before the class's closing brace.

use std::collections::{HashMap, HashSet};

use tower_lsp::lsp_types::*;

use crate::indexer::Indexer;
use crate::types::SymbolEntry;
use crate::StrExt;

const INDENT: &str = "    ";

/// One function to implement, as written in its declaring type.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MissingMember {
    pub name: String,
    pub params: String,
    pub return_type: Option<String>,
}

/// The action for the class enclosing `range`, or `None` when nothing is missing.
pub(crate) fn implement_members_action(
    indexer: &Indexer,
    uri: &Url,
    range: Range,
) -> Option<CodeAction> {
    let row = range.start.line;
    let class_name = indexer.enclosing_class_at(uri, row)?;
    let symbols = indexer.file_symbols(uri);
    let class_symbol = symbols
        .iter()
        .find(|symbol| is_class_named(symbol, &class_name))?;
    let declared: HashSet<String> = symbols
        .iter()
        .filter(|symbol| symbol.container.as_deref() == Some(class_name.as_str()))
        .map(|symbol| symbol.name.clone())
        .collect();
    let supers = crate::features::definition::super_names_at(indexer, uri, row);
    let missing: Vec<MissingMember> = supers
        .iter()
        .flat_map(|super_name| members_to_implement(indexer, &base_name(super_name)))
        .filter(|member| !declared.contains(&member.name))
        .collect();
    let missing = deduplicated(missing);
    if missing.is_empty() {
        return None;
    }
    let edit = stub_edit(class_symbol, &missing);
    Some(CodeAction {
        title: format!("Implement members ({})", missing.len()),
        kind: Some(CodeActionKind::QUICKFIX),
        edit: Some(WorkspaceEdit {
            changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn is_class_named(symbol: &SymbolEntry, name: &str) -> bool {
    let is_type = matches!(
        symbol.kind,
        SymbolKind::CLASS | SymbolKind::OBJECT | SymbolKind::ENUM
    );
    is_type && symbol.name == name
}

/// `Repository<User>()` / `com.example.Repository` → `Repository`.
fn base_name(super_name: &str) -> String {
    super_name
        .bare_type_name()
        .map(|name| name.last_segment().to_string())
        .unwrap_or_default()
}

/// Functions of `type_name` an implementing class must provide: every function of an
/// interface, the `abstract` ones of a class.
fn members_to_implement(indexer: &Indexer, type_name: &str) -> Vec<MissingMember> {
    let mut members = Vec::new();
    for location in indexer.definition_locations(type_name) {
        let symbols = indexer.file_symbols(&location.uri);
        let Some(declaring) = symbols.iter().find(|symbol| symbol.name == type_name) else {
            continue;
        };
        let is_interface = declaring.kind == SymbolKind::INTERFACE;
        members.extend(
            symbols
                .iter()
                .filter(|symbol| symbol.container.as_deref() == Some(type_name))
                .filter(|symbol| matches!(symbol.kind, SymbolKind::FUNCTION | SymbolKind::METHOD))
                .filter(|symbol| is_interface || symbol.detail.contains("abstract "))
                .map(missing_member),
        );
        if !members.is_empty() {
            break;
        }
    }
    members
}

fn missing_member(symbol: &SymbolEntry) -> MissingMember {
    MissingMember {
        name: symbol.name.clone(),
        params: symbol.params.clone(),
        return_type: return_type_of(&symbol.detail),
    }
}

/// `fun load(id: Int): User?` → `User?`; `None` for `Unit`/no return type.
pub(crate) fn return_type_of(detail: &str) -> Option<String> {
    let after_params = detail.rsplit_once(')')?.1.trim();
    let return_type = after_params.strip_prefix(':')?.trim();
    let is_unit = return_type.is_empty() || return_type == "Unit";
    (!is_unit).then(|| return_type.to_string())
}

fn deduplicated(members: Vec<MissingMember>) -> Vec<MissingMember> {
    let mut seen = HashSet::new();
    members
        .into_iter()
        .filter(|member| seen.insert((member.name.clone(), member.params.clone())))
        .collect()
}

/// Parameters as an override must write them: without default values.
pub(crate) fn override_params(params: &str) -> String {
    crate::indexer::split_params_at_depth_zero(params)
        .into_iter()
        .map(|param| {
            param
                .split_once('=')
                .map_or(param, |(head, _)| head)
                .trim()
                .to_string()
        })
        .filter(|param| !param.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The stub text for `member` at `indent`.
pub(crate) fn stub(member: &MissingMember, indent: &str) -> String {
    let return_part = member
        .return_type
        .as_ref()
        .map(|return_type| format!(": {return_type}"))
        .unwrap_or_default();
    format!(
        "{indent}override fun {}({}){return_part} {{\n{indent}{INDENT}TODO(\"Not yet implemented\")\n{indent}}}\n",
        member.name,
        override_params(&member.params),
    )
}

fn stub_edit(class_symbol: &SymbolEntry, missing: &[MissingMember]) -> TextEdit {
    let indent = format!(
        "{}{INDENT}",
        " ".repeat(class_symbol.range.start.character as usize)
    );
    let body: String = missing
        .iter()
        .map(|member| stub(member, &indent))
        .collect::<Vec<_>>()
        .join("\n");
    let insert_at = Position::new(class_symbol.range.end.line, 0);
    TextEdit {
        range: Range::new(insert_at, insert_at),
        new_text: format!("\n{body}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_types() {
        assert_eq!(
            return_type_of("fun load(id: Int): User?"),
            Some("User?".to_string())
        );
        assert_eq!(return_type_of("fun save(user: User)"), None);
        assert_eq!(return_type_of("fun clear(): Unit"), None);
    }

    #[test]
    fn override_params_drop_defaults() {
        assert_eq!(
            override_params("id: Int, name: String = \"a\""),
            "id: Int, name: String"
        );
        assert_eq!(override_params(""), "");
    }

    #[test]
    fn stub_text() {
        let member = MissingMember {
            name: "load".into(),
            params: "id: Int".into(),
            return_type: Some("User".into()),
        };
        assert_eq!(
            stub(&member, "    "),
            "    override fun load(id: Int): User {\n        TODO(\"Not yet implemented\")\n    }\n"
        );
    }

    #[test]
    fn offers_missing_interface_functions_only() {
        let uri = Url::parse("file:///test/r.kt").unwrap();
        let indexer = Indexer::new();
        let source = "interface Repo {\n    fun load(id: Int): String\n    fun save(value: String)\n}\nclass Impl : Repo {\n    override fun save(value: String) {}\n}";
        indexer.index_content(&uri, source);
        let action = implement_members_action(
            &indexer,
            &uri,
            Range::new(Position::new(5, 4), Position::new(5, 4)),
        )
        .expect("load is missing");
        assert_eq!(action.title, "Implement members (1)");
        let edits = action.edit.unwrap().changes.unwrap().remove(&uri).unwrap();
        assert!(
            edits[0]
                .new_text
                .contains("override fun load(id: Int): String"),
            "{edits:?}"
        );
        assert!(
            !edits[0].new_text.contains("save"),
            "save is already implemented"
        );
    }
}
