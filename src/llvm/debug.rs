use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::diagnostic::Span;
use crate::ir::FunctionIr;
use crate::source::Sources;

pub(super) struct DebugInfo<'a> {
    sources: &'a Sources,
    directory: PathBuf,
    nodes: Vec<String>,
    files: HashMap<PathBuf, DebugFile>,
    locations: HashMap<(usize, usize, usize), usize>,
    unit: usize,
}

struct DebugFile {
    id: usize,
    lines: Vec<usize>,
}

impl<'a> DebugInfo<'a> {
    pub(super) fn new(sources: &'a Sources) -> Result<Self, String> {
        let directory = std::env::current_dir().map_err(|error| error.to_string())?;
        let (root, bytes, _) = sources
            .location(Span { start: 0, end: 0 })
            .expect("root source file");
        let mut info = Self {
            sources,
            directory,
            nodes: vec![
                "!{null}".into(),
                "!DISubroutineType(types: !0)".into(),
                "!{i32 2, !\"Debug Info Version\", i32 3}".into(),
                "!{i32 7, !\"Dwarf Version\", i32 4}".into(),
            ],
            files: HashMap::new(),
            locations: HashMap::new(),
            unit: 0,
        };
        let file = info.file(root, bytes).id;
        info.unit = info.add(format!("distinct !DICompileUnit(language: 32768, file: !{file}, producer: \"Fang\", isOptimized: true, runtimeVersion: 0, emissionKind: LineTablesOnly)"));
        Ok(info)
    }

    pub(super) fn function(&mut self, function: &FunctionIr<'_>) -> usize {
        let (file, line, _) = self
            .position(function.name_span)
            .expect("function source location");
        let name = quoted(function.name.as_bytes());
        let symbol = quoted(function.symbol.as_bytes());
        let unit = self.unit;
        self.add(format!("distinct !DISubprogram(name: {name}, linkageName: {symbol}, scope: !{file}, file: !{file}, line: {line}, type: !1, scopeLine: {line}, spFlags: DISPFlagDefinition | DISPFlagOptimized, unit: !{unit})"))
    }

    pub(super) fn annotate(&mut self, ir: &mut String, start: usize, scope: usize, span: Span) {
        let Some((_, line, column)) = self.position(span) else {
            return;
        };
        let key = (scope, line, column);
        let id = if let Some(&id) = self.locations.get(&key) {
            id
        } else {
            let id = self.add(format!(
                "!DILocation(line: {line}, column: {column}, scope: !{scope})"
            ));
            self.locations.insert(key, id);
            id
        };
        let instructions = ir.split_off(start);
        for line in instructions.lines() {
            ir.push_str(line);
            // Labels start at column zero. Only instructions get a !dbg attachment.
            if line.starts_with("  ") {
                let _ = write!(ir, ", !dbg !{id}");
            }
            ir.push('\n');
        }
    }

    pub(super) fn finish(self, ir: &mut String) {
        let _ = writeln!(
            ir,
            "!llvm.dbg.cu = !{{!{}}}\n!llvm.module.flags = !{{!2, !3}}",
            self.unit
        );
        for (index, node) in self.nodes.into_iter().enumerate() {
            let _ = writeln!(ir, "!{index} = {node}");
        }
    }

    fn file(&mut self, path: &Path, bytes: &[u8]) -> &DebugFile {
        if !self.files.contains_key(path) {
            let absolute = self.directory.join(path);
            let name = quoted(absolute.as_os_str().as_encoded_bytes());
            let id = self.add(format!("!DIFile(filename: {name}, directory: \"\")"));
            let lines = std::iter::once(0)
                .chain(
                    bytes
                        .iter()
                        .enumerate()
                        .filter_map(|(index, &byte)| (byte == b'\n').then_some(index + 1)),
                )
                .collect();
            self.files.insert(path.to_owned(), DebugFile { id, lines });
        }
        &self.files[path]
    }

    fn position(&mut self, span: Span) -> Option<(usize, usize, usize)> {
        let (path, bytes, local) = self.sources.location(span)?;
        let file = self.file(path, bytes);
        let line = file.lines.partition_point(|&start| start <= local.start);
        let column = (local.start - file.lines[line - 1] + 1).min(usize::from(u16::MAX));
        Some((file.id, line, column))
    }

    fn add(&mut self, node: String) -> usize {
        let id = self.nodes.len();
        self.nodes.push(node);
        id
    }
}

fn quoted(bytes: &[u8]) -> String {
    let mut value = String::from("\"");
    for &byte in bytes {
        if (32..=126).contains(&byte) && !matches!(byte, b'"' | b'\\') {
            value.push(char::from(byte));
        } else {
            let _ = write!(value, "\\{byte:02X}");
        }
    }
    value.push('"');
    value
}
