use std::sync::Arc;

use super::Backend;
use crate::features::cursor::CursorContext;
use crate::features::definition as def;
use crate::features::implementation as imp;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
impl Backend {
    pub(super) async fn goto_definition_impl(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let pp = params.text_document_position_params;
        let uri = &pp.text_document.uri;
        let position = pp.position;

        let Some(ctx) = CursorContext::build(&self.indexer, uri, position) else {
            return Ok(None);
        };

        let response = def::find_definition(&ctx, &self.indexer, uri, position).await;
        Ok(self.rewrite_jar_targets_off_thread(response).await)
    }

    pub(super) async fn goto_implementation_impl(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let pp = params.text_document_position_params;
        let uri = &pp.text_document.uri;
        let position = pp.position;

        let response = imp::find_implementation_at(&self.indexer, uri, position).await;
        Ok(self.rewrite_jar_targets_off_thread(response).await)
    }

    /// `textDocument/typeDefinition`: the declaration of the *type* of the symbol under
    /// the cursor — `val repo = Repo()` on `repo` jumps to `class Repo`. Uses the scoped
    /// (lambda/local) inference first, then the variable-type inference.
    pub(super) async fn goto_type_definition_impl(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let position_params = params.text_document_position_params;
        let uri = &position_params.text_document.uri;
        let position = position_params.position;
        let Some(context) = CursorContext::build(&self.indexer, uri, position) else {
            return Ok(None);
        };
        let Some(receiver_type) = symbol_type(&self.indexer, &context.word, uri, position) else {
            return Ok(None);
        };
        let locations = self.indexer.resolve_symbol(&receiver_type.outer, None, uri);
        let response = def::locs_to_opt_response(locations);
        Ok(self.rewrite_jar_targets_off_thread(response).await)
    }

    /// Rewrite `jar:…!/Foo.kt` definition targets into extracted `file://` ones the
    /// editor can actually open. The extraction does zip + disk I/O, so it runs on a
    /// blocking thread to avoid stalling the Tokio executor on the request path.
    async fn rewrite_jar_targets_off_thread(
        &self,
        response: Option<GotoDefinitionResponse>,
    ) -> Option<GotoDefinitionResponse> {
        let response = response?;
        let indexer = Arc::clone(&self.indexer);
        tokio::task::spawn_blocking(move || {
            crate::jar_extract::rewrite_jar_definitions(&indexer, response)
        })
        .await
        .ok()
    }
}

/// The inferred type of `name` at `position`: scoped binding first, then the variable lookup.
fn symbol_type(
    indexer: &crate::indexer::Indexer,
    name: &str,
    uri: &Url,
    position: Position,
) -> Option<crate::resolver::ReceiverType> {
    use crate::resolver::{infer_receiver_type, ReceiverKind};
    infer_receiver_type(indexer, ReceiverKind::Contextual { name, position }, uri)
        .or_else(|| infer_receiver_type(indexer, ReceiverKind::Variable(name), uri))
}

#[cfg(test)]
mod type_definition_tests {
    use super::*;

    #[test]
    fn symbol_type_of_initialized_and_annotated_values() {
        let uri = Url::parse("file:///test/t.kt").unwrap();
        let indexer = crate::indexer::Indexer::new();
        let source = "class Repo\nclass Cache\nval repo = Repo()\nval cache: Cache = make()\nfun make(): Cache = Cache()";
        indexer.index_content(&uri, source);
        let repo = symbol_type(&indexer, "repo", &uri, Position::new(2, 5)).expect("repo typed");
        assert_eq!(repo.outer, "Repo");
        let cache = symbol_type(&indexer, "cache", &uri, Position::new(3, 5)).expect("cache typed");
        assert_eq!(cache.outer, "Cache");
    }
}
