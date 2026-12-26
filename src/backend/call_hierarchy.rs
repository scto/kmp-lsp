//! Call hierarchy (`textDocument/prepareCallHierarchy`, `callHierarchy/incomingCalls`,
//! `callHierarchy/outgoingCalls`), built on the existing navigation primitives:
//!
//! - prepare: go-to-definition at the cursor, then the callable declared there;
//! - incoming: find-references of that callable, grouped by the callable enclosing
//!   each reference;
//! - outgoing: the call expressions inside the callable's body, each resolved with
//!   go-to-definition and grouped by target.

use std::collections::HashMap;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;
use crate::features::cursor::CursorContext;
use crate::indexer::Indexer;
use crate::types::SymbolEntry;

/// Upper bound on call expressions resolved for one outgoing-calls request.
const MAX_OUTGOING_CALLS: usize = 200;

impl Backend {
    pub(super) async fn prepare_call_hierarchy_impl(
        &self,
        params: CallHierarchyPrepareParams,
    ) -> Result<Option<Vec<CallHierarchyItem>>> {
        let position_params = params.text_document_position_params;
        let uri = position_params.text_document.uri;
        let Some(location) =
            definition_location(&self.indexer, &uri, position_params.position).await
        else {
            return Ok(None);
        };
        let item = callable_at(&self.indexer, &location.uri, location.range.start)
            .map(|symbol| hierarchy_item(&location.uri, &symbol));
        Ok(item.map(|item| vec![item]))
    }

    pub(super) async fn incoming_calls_impl(
        &self,
        params: CallHierarchyIncomingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyIncomingCall>>> {
        let item = params.item;
        let references = crate::features::references::find_references_with_qualifier(
            &item.name,
            None,
            &item.uri,
            item.selection_range.start,
            false,
            &self.indexer,
        )
        .await;
        let mut callers: HashMap<SymbolKey, CallHierarchyIncomingCall> = HashMap::new();
        for reference in references {
            let Some(caller) = callable_at(&self.indexer, &reference.uri, reference.range.start)
            else {
                continue;
            };
            let key = symbol_key(&reference.uri, caller.selection_range);
            callers
                .entry(key)
                .or_insert_with(|| CallHierarchyIncomingCall {
                    from: hierarchy_item(&reference.uri, &caller),
                    from_ranges: Vec::new(),
                })
                .from_ranges
                .push(reference.range);
        }
        Ok(non_empty(callers.into_values().collect()))
    }

    pub(super) async fn outgoing_calls_impl(
        &self,
        params: CallHierarchyOutgoingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyOutgoingCall>>> {
        let item = params.item;
        let call_sites = callee_positions(&self.indexer, &item.uri, item.range);
        let mut targets: HashMap<SymbolKey, CallHierarchyOutgoingCall> = HashMap::new();
        for call_site in call_sites.into_iter().take(MAX_OUTGOING_CALLS) {
            let Some(location) =
                definition_location(&self.indexer, &item.uri, call_site.start).await
            else {
                continue;
            };
            let Some(target) = callable_at(&self.indexer, &location.uri, location.range.start)
            else {
                continue;
            };
            let key = symbol_key(&location.uri, target.selection_range);
            targets
                .entry(key)
                .or_insert_with(|| CallHierarchyOutgoingCall {
                    to: hierarchy_item(&location.uri, &target),
                    from_ranges: Vec::new(),
                })
                .from_ranges
                .push(call_site);
        }
        Ok(non_empty(targets.into_values().collect()))
    }
}

/// Where go-to-definition at `position` leads (first location).
async fn definition_location(indexer: &Indexer, uri: &Url, position: Position) -> Option<Location> {
    let context = CursorContext::build(indexer, uri, position)?;
    let response =
        crate::features::definition::find_definition(&context, indexer, uri, position).await?;
    match response {
        GotoDefinitionResponse::Scalar(location) => Some(location),
        GotoDefinitionResponse::Array(locations) => locations.into_iter().next(),
        GotoDefinitionResponse::Link(links) => links.into_iter().next().map(|link| Location {
            uri: link.target_uri,
            range: link.target_selection_range,
        }),
    }
}

/// The innermost function, method or constructor of `uri` whose declaration contains `position`.
fn callable_at(indexer: &Indexer, uri: &Url, position: Position) -> Option<SymbolEntry> {
    indexer
        .file_symbols(uri)
        .into_iter()
        .filter(|symbol| is_callable(symbol.kind) && contains(symbol.range, position))
        .min_by_key(|symbol| span_lines(symbol.range))
}

fn is_callable(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::FUNCTION | SymbolKind::METHOD | SymbolKind::CONSTRUCTOR
    )
}

fn contains(range: Range, position: Position) -> bool {
    let after_start =
        (range.start.line, range.start.character) <= (position.line, position.character);
    let before_end = (position.line, position.character) <= (range.end.line, range.end.character);
    after_start && before_end
}

fn span_lines(range: Range) -> (u32, u32) {
    (
        range.end.line - range.start.line,
        range.end.character.saturating_sub(range.start.character),
    )
}

fn hierarchy_item(uri: &Url, symbol: &SymbolEntry) -> CallHierarchyItem {
    CallHierarchyItem {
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

/// Ranges of the callee names of all call expressions inside `range` of `uri`.
fn callee_positions(indexer: &Indexer, uri: &Url, range: Range) -> Vec<Range> {
    let Some(document) = indexer.live_doc_or_parse(uri) else {
        return Vec::new();
    };
    crate::indexer::call_sites_in(&document.tree, &document.bytes, range)
}

/// Identity of a declaration: its file and the position of its name.
type SymbolKey = (String, u32, u32);

fn symbol_key(uri: &Url, selection_range: Range) -> SymbolKey {
    (
        uri.to_string(),
        selection_range.start.line,
        selection_range.start.character,
    )
}

fn non_empty<T>(items: Vec<T>) -> Option<Vec<T>> {
    (!items.is_empty()).then_some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callable_at_picks_innermost_function() {
        let uri = Url::parse("file:///test/c.kt").unwrap();
        let indexer = Indexer::new();
        indexer.index_content(
            &uri,
            "class Repo {\n    fun load() {\n        save()\n    }\n    fun save() {}\n}\nval top = 1",
        );
        let caller = callable_at(&indexer, &uri, Position::new(2, 9)).expect("inside load()");
        assert_eq!(caller.name, "load");
        assert!(
            callable_at(&indexer, &uri, Position::new(6, 4)).is_none(),
            "property is not callable"
        );
    }
}
