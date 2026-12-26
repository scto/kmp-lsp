//! `textDocument/formatting` for Kotlin through ktfmt, when it is available:
//! `KMP_LSP_KTFMT_JAR` (run with `java -jar`) or a `ktfmt` executable on `PATH`.
//! Without ktfmt the capability is not advertised, so editors keep their own formatter.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use super::Backend;

/// How ktfmt is started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ktfmt {
    Jar(PathBuf),
    Executable(PathBuf),
}

impl Ktfmt {
    /// ktfmt from `KMP_LSP_KTFMT_JAR` or `PATH`; `None` when neither exists.
    pub(crate) fn discover() -> Option<Self> {
        if let Some(jar) = std::env::var_os("KMP_LSP_KTFMT_JAR").map(PathBuf::from) {
            if jar.is_file() {
                return Some(Ktfmt::Jar(jar));
            }
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|directory| directory.join("ktfmt"))
            .find(|candidate| candidate.is_file())
            .map(Ktfmt::Executable)
    }

    fn command(&self) -> Command {
        let mut command = match self {
            Ktfmt::Jar(jar) => {
                let mut java = Command::new("java");
                java.arg("-jar").arg(jar);
                java
            }
            Ktfmt::Executable(executable) => Command::new(executable),
        };
        command.args(["--kotlinlang-style", "--quiet", "-"]);
        command
    }

    /// Formatted source, or `None` when ktfmt fails (e.g. a syntax error).
    pub(crate) fn format(&self, source: &str) -> Option<String> {
        let mut child = self
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        child.stdin.take()?.write_all(source.as_bytes()).ok()?;
        let output = child.wait_with_output().ok()?;
        let succeeded = output.status.success();
        if !succeeded {
            return None;
        }
        String::from_utf8(output.stdout).ok()
    }
}

/// One edit replacing all of `original` with `formatted`; none when nothing changes.
pub(crate) fn whole_document_edit(original: &str, formatted: &str) -> Vec<TextEdit> {
    if original == formatted {
        return Vec::new();
    }
    let last_line = original.lines().count().max(1) as u32;
    vec![TextEdit {
        range: Range::new(Position::new(0, 0), Position::new(last_line, 0)),
        new_text: formatted.to_string(),
    }]
}

impl Backend {
    pub(super) async fn formatting_impl(
        &self,
        params: DocumentFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        let uri = &params.text_document.uri;
        let is_kotlin = uri.path().ends_with(".kt") || uri.path().ends_with(".kts");
        let Some(ktfmt) = Ktfmt::discover().filter(|_| is_kotlin) else {
            return Ok(None);
        };
        let Some(lines) = self.indexer.lines_for(uri) else {
            return Ok(None);
        };
        let source = lines.join("\n");
        let formatted =
            tokio::task::spawn_blocking(move || ktfmt.format(&source).map(|text| (source, text)))
                .await
                .ok()
                .flatten();
        Ok(formatted.map(|(original, text)| whole_document_edit(&original, &text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_source_needs_no_edit() {
        assert!(whole_document_edit("val a = 1\n", "val a = 1\n").is_empty());
    }

    #[test]
    fn changed_source_replaces_every_line() {
        let edits = whole_document_edit("val a=1\nval b=2", "val a = 1\nval b = 2\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.end, Position::new(2, 0));
        assert_eq!(edits[0].new_text, "val a = 1\nval b = 2\n");
    }
}
