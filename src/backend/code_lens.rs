//! Code lens: "N references" above classes, functions and properties. The list is
//! cheap (from the file's symbols); the count is computed on `codeLens/resolve`, so
//! editors only pay for lenses they show.

use serde_json::json;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;
use crate::types::SymbolEntry;

/// Command a client maps to "show references" (CodeForge matches `references`).
pub(crate) const SHOW_REFERENCES: &str = "kmp-lsp.showReferences";

impl Backend {
    pub(super) async fn code_lens_impl(
        &self,
        params: CodeLensParams,
    ) -> Result<Option<Vec<CodeLens>>> {
        let uri = params.text_document.uri;
        let lenses: Vec<CodeLens> = self
            .indexer
            .file_symbols(&uri)
            .iter()
            .filter(|symbol| wants_lens(symbol))
            .map(|symbol| unresolved_lens(&uri, symbol))
            .collect();
        Ok((!lenses.is_empty()).then_some(lenses))
    }

    pub(super) async fn code_lens_resolve_impl(&self, lens: CodeLens) -> Result<CodeLens> {
        let Some(data) = lens.data.clone() else {
            return Ok(lens);
        };
        let Some(target) = LensTarget::from_data(&data) else {
            return Ok(lens);
        };
        let references = crate::features::references::find_references_with_qualifier(
            &target.name,
            None,
            &target.uri,
            target.position,
            false,
            &self.indexer,
        )
        .await;
        Ok(CodeLens {
            range: lens.range,
            command: Some(Command {
                title: references_title(references.len()),
                command: SHOW_REFERENCES.to_string(),
                arguments: Some(vec![
                    json!(target.uri),
                    json!(target.position),
                    serde_json::to_value(&references).unwrap_or_default(),
                ]),
            }),
            data: None,
        })
    }
}

/// Declarations that get a lens: types, functions and properties that are not local.
fn wants_lens(symbol: &SymbolEntry) -> bool {
    let is_declaration = matches!(
        symbol.kind,
        SymbolKind::CLASS
            | SymbolKind::INTERFACE
            | SymbolKind::OBJECT
            | SymbolKind::ENUM
            | SymbolKind::FUNCTION
            | SymbolKind::METHOD
            | SymbolKind::PROPERTY
            | SymbolKind::CONSTANT
    );
    is_declaration && !symbol.name.is_empty()
}

fn unresolved_lens(uri: &Url, symbol: &SymbolEntry) -> CodeLens {
    let target = LensTarget {
        uri: uri.clone(),
        position: symbol.selection_range.start,
        name: symbol.name.clone(),
    };
    CodeLens {
        range: symbol.selection_range,
        command: None,
        data: Some(target.to_data()),
    }
}

pub(crate) fn references_title(count: usize) -> String {
    match count {
        1 => "1 reference".to_string(),
        other => format!("{other} references"),
    }
}

/// What a lens counts the references of; travels in `CodeLens.data`.
struct LensTarget {
    uri: Url,
    position: Position,
    name: String,
}

impl LensTarget {
    fn to_data(&self) -> serde_json::Value {
        json!({ "uri": self.uri, "position": self.position, "name": self.name })
    }

    fn from_data(data: &serde_json::Value) -> Option<Self> {
        Some(Self {
            uri: serde_json::from_value(data.get("uri")?.clone()).ok()?,
            position: serde_json::from_value(data.get("position")?.clone()).ok()?,
            name: data.get("name")?.as_str()?.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(references_title(0), "0 references");
        assert_eq!(references_title(1), "1 reference");
        assert_eq!(references_title(5), "5 references");
    }

    #[test]
    fn lens_data_round_trip() {
        let target = LensTarget {
            uri: Url::parse("file:///test/a.kt").unwrap(),
            position: Position::new(3, 4),
            name: "load".into(),
        };
        let back = LensTarget::from_data(&target.to_data()).unwrap();
        assert_eq!(
            (back.uri, back.position, back.name),
            (target.uri, target.position, target.name)
        );
    }
}
