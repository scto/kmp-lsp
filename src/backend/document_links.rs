//! Document links: `http(s)://` addresses in the text (comments, strings, KDoc).

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;

impl Backend {
    pub(super) async fn document_link_impl(
        &self,
        params: DocumentLinkParams,
    ) -> Result<Option<Vec<DocumentLink>>> {
        let Some(lines) = self.indexer.lines_for(&params.text_document.uri) else {
            return Ok(None);
        };
        let links: Vec<DocumentLink> = lines
            .iter()
            .enumerate()
            .flat_map(|(line, text)| links_in_line(line as u32, text))
            .collect();
        Ok((!links.is_empty()).then_some(links))
    }
}

/// Characters that end an address (besides whitespace).
fn ends_address(character: char) -> bool {
    character.is_whitespace() || matches!(character, '"' | '\'' | '<' | '>' | '`' | ')' | ']' | '}')
}

/// Links in one line; columns in UTF-16 code units.
pub(crate) fn links_in_line(line: u32, text: &str) -> Vec<DocumentLink> {
    let mut links = Vec::new();
    let mut search_from = 0;
    while let Some(found) = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| {
            text[search_from..]
                .find(scheme)
                .map(|offset| search_from + offset)
        })
        .min()
    {
        let rest = &text[found..];
        let length = rest.find(ends_address).unwrap_or(rest.len());
        let address = rest[..length].trim_end_matches(['.', ',', ';', ':']);
        search_from = found + length.max(1);
        let Ok(target) = Url::parse(address) else {
            continue;
        };
        let start = text[..found].encode_utf16().count() as u32;
        let end = start + address.encode_utf16().count() as u32;
        links.push(DocumentLink {
            range: Range::new(Position::new(line, start), Position::new(line, end)),
            target: Some(target),
            tooltip: None,
            data: None,
        });
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_addresses_and_trims_punctuation() {
        let links = links_in_line(4, "// See https://kotlinlang.org/docs. Also (http://a.b/c)");
        let targets: Vec<String> = links
            .iter()
            .map(|link| link.target.as_ref().unwrap().to_string())
            .collect();
        assert_eq!(targets, vec!["https://kotlinlang.org/docs", "http://a.b/c"]);
        assert_eq!(
            links[0].range,
            Range::new(Position::new(4, 7), Position::new(4, 34))
        );
    }

    #[test]
    fn no_links_without_scheme() {
        assert!(links_in_line(0, "val host = \"example.com\"").is_empty());
    }
}
