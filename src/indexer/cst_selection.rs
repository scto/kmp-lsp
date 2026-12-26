//! CST-based selection ranges (`textDocument/selectionRange`) — smart expand-selection.
//!
//! For each requested position the innermost CST node under the cursor is the first
//! selection; every ancestor whose span is strictly larger becomes the next, outward
//! to the whole file. Ancestors spanning the same text as their child are skipped, so
//! each expand step grows the selection.

use tower_lsp::lsp_types::{Position, Range, SelectionRange, Url};

use crate::indexer::live_tree::utf16_col_to_byte;
use crate::indexer::Indexer;
use crate::text_utils::ts_byte_col_to_utf16;

/// Selection ranges for `positions` in `uri`; `None` when the file cannot be parsed.
pub(crate) fn cst_selection_ranges(
    indexer: &Indexer,
    uri: &Url,
    positions: &[Position],
) -> Option<Vec<SelectionRange>> {
    let document = indexer.live_doc_or_parse(uri)?;
    let bytes = &document.bytes;
    let text = std::str::from_utf8(bytes).ok()?;
    let starts = line_starts(bytes);
    let root = document.tree.root_node();
    let ranges = positions
        .iter()
        .map(|position| {
            let line_text = text.lines().nth(position.line as usize).unwrap_or_default();
            let point = tree_sitter::Point {
                row: position.line as usize,
                column: utf16_col_to_byte(line_text, position.character as usize),
            };
            let innermost = root
                .descendant_for_point_range(point, point)
                .unwrap_or(root);
            nested_ranges(innermost, bytes, &starts).unwrap_or(SelectionRange {
                range: Range::new(*position, *position),
                parent: None,
            })
        })
        .collect();
    Some(ranges)
}

/// The chain innermost → root as nested `SelectionRange`s (each parent strictly larger).
fn nested_ranges(
    innermost: tree_sitter::Node<'_>,
    bytes: &[u8],
    starts: &[usize],
) -> Option<SelectionRange> {
    let mut spans: Vec<Range> = Vec::new();
    let mut node = Some(innermost);
    while let Some(current) = node {
        let range = lsp_range(current, bytes, starts);
        let grows = spans.last().is_none_or(|previous| *previous != range);
        if grows {
            spans.push(range);
        }
        node = current.parent();
    }
    spans.into_iter().rev().fold(None, |parent, range| {
        Some(SelectionRange {
            range,
            parent: parent.map(Box::new),
        })
    })
}

fn line_starts(bytes: &[u8]) -> Vec<usize> {
    std::iter::once(0)
        .chain(
            bytes
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(index, _)| index + 1),
        )
        .collect()
}

fn lsp_range(node: tree_sitter::Node<'_>, bytes: &[u8], starts: &[usize]) -> Range {
    let to_position = |point: tree_sitter::Point| {
        Position::new(
            point.row as u32,
            ts_byte_col_to_utf16(bytes, starts, point.row, point.column) as u32,
        )
    };
    Range::new(
        to_position(node.start_position()),
        to_position(node.end_position()),
    )
}

#[cfg(test)]
#[path = "cst_selection_tests.rs"]
mod tests;
