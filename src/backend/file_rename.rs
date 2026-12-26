//! `workspace/willRenameFiles`: moving a Kotlin/Java file to another source directory
//! updates its `package` line — but only when the old line matched the old directory,
//! so hand-picked packages (not following the folder layout) are left alone.

use std::collections::HashMap;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;
use crate::features::code_actions::resolve_package_from_path;

impl Backend {
    pub(super) async fn will_rename_files_impl(
        &self,
        params: RenameFilesParams,
    ) -> Result<Option<WorkspaceEdit>> {
        let mut changes: HashMap<Url, Vec<TextEdit>> = HashMap::new();
        for rename in params.files {
            let (Ok(old_uri), Ok(new_uri)) =
                (Url::parse(&rename.old_uri), Url::parse(&rename.new_uri))
            else {
                continue;
            };
            let Some(lines) = self.indexer.lines_for(&old_uri) else {
                continue;
            };
            if let Some(edit) = package_edit(&lines, old_uri.path(), new_uri.path()) {
                changes.entry(old_uri).or_default().push(edit);
            }
        }
        Ok((!changes.is_empty()).then(|| WorkspaceEdit {
            changes: Some(changes),
            ..Default::default()
        }))
    }
}

/// The edit replacing the package name in the `package` line, when the file follows the
/// folder layout before the move and the package changes with it.
pub(crate) fn package_edit(lines: &[String], old_path: &str, new_path: &str) -> Option<TextEdit> {
    let old_package = resolve_package_from_path(old_path)?;
    let new_package = resolve_package_from_path(new_path)?;
    if old_package == new_package {
        return None;
    }
    let (line_number, line) = lines
        .iter()
        .enumerate()
        .find(|(_, line)| line.trim_start().starts_with("package "))?;
    let declared = line.trim_start()["package ".len()..]
        .trim()
        .trim_end_matches(';')
        .trim();
    let follows_layout = declared == old_package;
    if !follows_layout {
        return None;
    }
    let start = line.find(declared)?;
    let start_column = line[..start].encode_utf16().count() as u32;
    let end_column = start_column + declared.encode_utf16().count() as u32;
    Some(TextEdit {
        range: Range::new(
            Position::new(line_number as u32, start_column),
            Position::new(line_number as u32, end_column),
        ),
        new_text: new_package,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn moving_updates_matching_package() {
        let source = lines("package com.example.ui\n\nclass Screen");
        let edit = package_edit(
            &source,
            "/p/app/src/main/kotlin/com/example/ui/Screen.kt",
            "/p/app/src/main/kotlin/com/example/feature/home/Screen.kt",
        )
        .expect("package follows the folders");
        assert_eq!(edit.new_text, "com.example.feature.home");
        assert_eq!(
            edit.range,
            Range::new(Position::new(0, 8), Position::new(0, 22))
        );
    }

    #[test]
    fn hand_picked_package_stays() {
        let source = lines("package custom.name\nclass Screen");
        assert!(package_edit(
            &source,
            "/p/app/src/main/kotlin/com/example/ui/Screen.kt",
            "/p/app/src/main/kotlin/com/example/home/Screen.kt",
        )
        .is_none());
    }

    #[test]
    fn java_semicolon_kept() {
        let source = lines("package com.example.ui;\nclass Screen {}");
        let edit = package_edit(
            &source,
            "/p/src/main/java/com/example/ui/Screen.java",
            "/p/src/main/java/com/example/data/Screen.java",
        )
        .unwrap();
        assert_eq!(edit.new_text, "com.example.data");
        assert_eq!(edit.range.end, Position::new(0, 22));
    }
}
