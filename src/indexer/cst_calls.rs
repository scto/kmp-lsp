//! Call sites inside a range of the live tree — the callee names of every
//! `call_expression`, for outgoing calls of the call hierarchy.

use tower_lsp::lsp_types::{Position, Range};

use crate::queries::{KIND_CALL_EXPR, KIND_NAV_EXPR, KIND_NAV_SUFFIX, KIND_SIMPLE_IDENT};
use crate::text_utils::ts_byte_col_to_utf16;

/// Ranges (UTF-16) of the callee identifiers of all calls whose callee lies in `range`.
pub(crate) fn call_sites_in(tree: &tree_sitter::Tree, bytes: &[u8], range: Range) -> Vec<Range> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(
            bytes
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(index, _)| index + 1),
        )
        .collect();
    let mut sites = Vec::new();
    let mut cursor = tree.walk();
    'walk: loop {
        let node = cursor.node();
        if node.kind() == KIND_CALL_EXPR {
            if let Some(callee) = callee_identifier(node) {
                let site = lsp_range(callee, bytes, &starts);
                let inside = range.start <= site.start && site.end <= range.end;
                if inside {
                    sites.push(site);
                }
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    sites
}

/// `foo(…)` → `foo`; `a.b.foo(…)` → `foo`.
fn callee_identifier(call: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    let callee = call.child(0)?;
    match callee.kind() {
        KIND_SIMPLE_IDENT => Some(callee),
        KIND_NAV_EXPR => {
            let mut walker = callee.walk();
            let suffix = callee.children(&mut walker).last()?;
            if suffix.kind() != KIND_NAV_SUFFIX {
                return None;
            }
            let mut suffix_walker = suffix.walk();
            let identifier = suffix
                .children(&mut suffix_walker)
                .find(|child| child.kind() == KIND_SIMPLE_IDENT);
            identifier
        }
        _ => None,
    }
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
#[path = "cst_calls_tests.rs"]
mod tests;
