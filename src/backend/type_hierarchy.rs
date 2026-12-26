//! Type hierarchy (`textDocument/prepareTypeHierarchy`, `typeHierarchy/supertypes`,
//! `typeHierarchy/subtypes`) on the existing navigation primitives:
//!
//! - prepare: go-to-definition at the cursor, then the type declared there;
//! - supertypes: the class's declared supertypes, each resolved by name;
//! - subtypes: go-to-implementation (transitive implementors).

use std::collections::HashSet;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;
use crate::features::cursor::CursorContext;
use crate::indexer::Indexer;
use crate::types::SymbolEntry;
use crate::StrExt;

impl Backend {
    pub(super) async fn prepare_type_hierarchy_impl(
        &self,
        params: TypeHierarchyPrepareParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        let position_params = params.text_document_position_params;
        let uri = position_params.text_document.uri;
        let position = position_params.position;
        let target = match definition_location(&self.indexer, &uri, position).await {
            Some(location) => location,
            None => Location::new(uri, Range::new(position, position)),
        };
        let item = type_at(&self.indexer, &target.uri, target.range.start)
            .map(|symbol| hierarchy_item(&target.uri, &symbol));
        Ok(item.map(|item| vec![item]))
    }

    pub(super) async fn supertypes_impl(
        &self,
        params: TypeHierarchySupertypesParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        let item = params.item;
        let super_names = crate::features::definition::super_names_at(
            self.indexer.as_ref(),
            &item.uri,
            item.range.start.line,
        );
        let mut seen = HashSet::new();
        let mut supertypes = Vec::new();
        for super_name in super_names {
            let Some(name) = super_name.bare_type_name() else {
                continue;
            };
            let name = name.last_segment().to_string();
            for location in self.indexer.resolve_symbol(&name, None, &item.uri) {
                let Some(symbol) = type_at(&self.indexer, &location.uri, location.range.start)
                else {
                    continue;
                };
                if seen.insert((location.uri.to_string(), symbol.selection_range.start.line)) {
                    supertypes.push(hierarchy_item(&location.uri, &symbol));
                }
            }
        }
        Ok((!supertypes.is_empty()).then_some(supertypes))
    }

    pub(super) async fn subtypes_impl(
        &self,
        params: TypeHierarchySubtypesParams,
    ) -> Result<Option<Vec<TypeHierarchyItem>>> {
        let item = params.item;
        let response = crate::features::implementation::find_implementation_at(
            &self.indexer,
            &item.uri,
            item.selection_range.start,
        )
        .await;
        let subtypes: Vec<TypeHierarchyItem> = locations_of(response)
            .into_iter()
            .filter_map(|location| {
                type_at(&self.indexer, &location.uri, location.range.start)
                    .map(|symbol| hierarchy_item(&location.uri, &symbol))
            })
            .collect();
        Ok((!subtypes.is_empty()).then_some(subtypes))
    }
}

async fn definition_location(indexer: &Indexer, uri: &Url, position: Position) -> Option<Location> {
    let context = CursorContext::build(indexer, uri, position)?;
    let response =
        crate::features::definition::find_definition(&context, indexer, uri, position).await;
    locations_of(response).into_iter().next()
}

fn locations_of(response: Option<GotoDefinitionResponse>) -> Vec<Location> {
    match response {
        Some(GotoDefinitionResponse::Scalar(location)) => vec![location],
        Some(GotoDefinitionResponse::Array(locations)) => locations,
        Some(GotoDefinitionResponse::Link(links)) => links
            .into_iter()
            .map(|link| Location::new(link.target_uri, link.target_selection_range))
            .collect(),
        None => Vec::new(),
    }
}

/// The innermost class, interface, object, enum or struct of `uri` whose declaration contains `position`.
fn type_at(indexer: &Indexer, uri: &Url, position: Position) -> Option<SymbolEntry> {
    indexer
        .file_symbols(uri)
        .into_iter()
        .filter(|symbol| is_type(symbol.kind) && contains(symbol.range, position))
        .min_by_key(|symbol| {
            (
                symbol.range.end.line - symbol.range.start.line,
                symbol.range.start.character,
            )
        })
}

fn is_type(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::CLASS
            | SymbolKind::INTERFACE
            | SymbolKind::OBJECT
            | SymbolKind::ENUM
            | SymbolKind::STRUCT
    )
}

fn contains(range: Range, position: Position) -> bool {
    let after_start =
        (range.start.line, range.start.character) <= (position.line, position.character);
    let before_end = (position.line, position.character) <= (range.end.line, range.end.character);
    after_start && before_end
}

fn hierarchy_item(uri: &Url, symbol: &SymbolEntry) -> TypeHierarchyItem {
    TypeHierarchyItem {
        name: symbol.name.clone(),
        kind: symbol.kind,
        tags: None,
        detail: (!symbol.detail.is_empty()).then(|| symbol.detail.clone()),
        uri: uri.clone(),
        range: symbol.range,
        selection_range: symbol.selection_range,
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_at_picks_innermost_type() {
        let uri = Url::parse("file:///test/h.kt").unwrap();
        let indexer = Indexer::new();
        indexer.index_content(
            &uri,
            "interface Shape\nclass Outer : Shape {\n    class Inner {\n        fun area() = 1\n    }\n}",
        );
        assert_eq!(
            type_at(&indexer, &uri, Position::new(3, 10)).unwrap().name,
            "Inner"
        );
        assert_eq!(
            type_at(&indexer, &uri, Position::new(1, 8)).unwrap().name,
            "Outer"
        );
    }
}
