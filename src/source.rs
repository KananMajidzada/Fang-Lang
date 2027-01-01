use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::diagnostic::{Diagnostic, Span};
use crate::ir::ModuleId;
use crate::lexer::{self, Kind};
use crate::parser::{self, Module};

pub struct Sources {
    bytes: Vec<u8>,
    files: Vec<File>,
}

struct File {
    path: PathBuf,
    range: Span,
}

#[derive(PartialEq, Eq, Hash)]
enum FileKey {
    Project(PathBuf),
    Library(&'static str),
}

struct Import {
    components: Vec<String>,
    span: Span,
}

struct Pending {
    id: ModuleId,
    imports: std::vec::IntoIter<Import>,
    incoming: Option<Span>,
}

impl Sources {
    pub fn new(path: &Path, bytes: Vec<u8>) -> Self {
        let range = Span {
            start: 0,
            end: bytes.len(),
        };
        Self {
            bytes,
            files: vec![File {
                path: path.to_owned(),
                range,
            }],
        }
    }

    fn add(&mut self, path: PathBuf, bytes: &[u8]) -> ModuleId {
        self.bytes.push(b'\n');
        let start = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        let id = self.files.len();
        self.files.push(File {
            path,
            range: Span {
                start,
                end: self.bytes.len(),
            },
        });
        id
    }

    pub fn location(&self, span: Span) -> Option<(&Path, &[u8], Span)> {
        let file = self
            .files
            .iter()
            .find(|file| file.range.start <= span.start && span.end <= file.range.end)?;
        let start = file.range.start;
        Some((
            &file.path,
            &self.bytes[start..file.range.end],
            Span {
                start: span.start - start,
                end: span.end - start,
            },
        ))
    }

    pub fn contains_file(&self, path: &Path) -> bool {
        self.files
            .iter()
            .any(|file| file.path.canonicalize().is_ok_and(|source| source == path))
    }

    pub fn root_end(&self) -> usize {
        self.files[0].range.end
    }

    pub fn text(&self, id: ModuleId) -> Result<&str, Diagnostic> {
        let span = self.files[id].range;
        std::str::from_utf8(&self.bytes[span.start..span.end]).map_err(|error| {
            let start = span.start + error.valid_up_to();
            let end = error.error_len().map_or(span.end, |length| start + length);
            Diagnostic::source(
                "FNG0001",
                "source file is not valid UTF-8",
                Span { start, end },
            )
        })
    }

    pub fn joined_text(&self) -> &str {
        std::str::from_utf8(&self.bytes).expect("all loaded source files have been validated")
    }

    pub fn load(&mut self, allow_hosted: bool) -> Result<Vec<Module>, Diagnostic> {
        let root = &self.files[0].path;
        let parent = root
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new(""))
            .to_owned();
        let root_key = FileKey::Project(
            root.canonicalize()
                .map_err(|error| super::io_error("resolve", root, error))?,
        );
        let (module, imports) = self.module(0, false)?;
        let mut modules = vec![module];
        let mut ids = HashMap::from([(root_key, 0)]);
        let mut stack = vec![Pending {
            id: 0,
            imports: imports.into_iter(),
            incoming: None,
        }];
        while let Some(active) = stack.last_mut() {
            let Some(import) = active.imports.next() else {
                stack.pop();
                continue;
            };
            let current = active.id;
            let alias = import.components.last().expect("import has a component");
            let (key, path, embedded) = self.resolve(&parent, &stack, &import, allow_hosted)?;
            let id = if let Some(&id) = ids.get(&key) {
                if let Some(cycle) = stack.iter().position(|pending| pending.id == id) {
                    let mut error = self.import_error(
                        &stack[cycle..],
                        import.span,
                        format!("module import cycle reaching {}", path.display()),
                    );
                    error.related = stack
                        .get(cycle + 1)
                        .and_then(|module| module.incoming)
                        .map(|span| (span, "earlier import in this cycle"));
                    return Err(error);
                }
                id
            } else {
                let library = embedded.is_some();
                let bytes = match embedded {
                    Some(source) => source.as_bytes().to_vec(),
                    None => fs::read(&path).map_err(|error| {
                        self.import_error(
                            &stack,
                            import.span,
                            format!("could not read imported module {}: {error}", path.display()),
                        )
                    })?,
                };
                let id = self.add(path, &bytes);
                let (module, imports) = self.module(id, library).map_err(|mut error| {
                    error
                        .related
                        .get_or_insert((import.span, "module imported here"));
                    error
                })?;
                modules.push(module);
                ids.insert(key, id);
                stack.push(Pending {
                    id,
                    imports: imports.into_iter(),
                    incoming: Some(import.span),
                });
                id
            };
            modules[current].aliases.insert(alias.clone(), id);
        }
        Ok(modules)
    }

    fn resolve(
        &self,
        parent: &Path,
        stack: &[Pending],
        import: &Import,
        allow_hosted: bool,
    ) -> Result<(FileKey, PathBuf, Option<&'static str>), Diagnostic> {
        let name = import.components.join(".");
        let root = &import.components[0];
        if root == "std" && !allow_hosted {
            return Err(self.import_error(
                stack,
                import.span,
                "a freestanding build cannot import `std`".into(),
            ));
        }
        if matches!(root.as_str(), "std" | "core") {
            let (file, source) = match name.as_str() {
                "core.bytes" => (
                    "core/bytes.fang",
                    include_str!("../library/core/bytes.fang"),
                ),
                "core.math" => ("core/math.fang", include_str!("../library/core/math.fang")),
                "core.mem" => ("core/mem.fang", include_str!("../library/core/mem.fang")),
                "core.utf8" => ("core/utf8.fang", include_str!("../library/core/utf8.fang")),
                "std.alloc" => ("std/alloc.fang", include_str!("../library/std/alloc.fang")),
                "std.time" => ("std/time.fang", include_str!("../library/std/time.fang")),
                "std.io" => ("std/io.fang", include_str!("../library/std/io.fang")),
                "std.fs" => ("std/fs.fang", include_str!("../library/std/fs.fang")),
                _ => {
                    return Err(self.import_error(
                        stack,
                        import.span,
                        format!("no pinned library module `{name}`"),
                    ));
                }
            };
            return Ok((
                FileKey::Library(file),
                Path::new("library").join(file),
                Some(source),
            ));
        }
        let mut path = parent.to_owned();
        path.extend(&import.components);
        path.set_extension("fang");
        let canonical = path.canonicalize().map_err(|error| {
            self.import_error(
                stack,
                import.span,
                format!(
                    "could not resolve imported module {}: {error}",
                    path.display()
                ),
            )
        })?;
        Ok((FileKey::Project(canonical), path, None))
    }

    fn module(&self, id: ModuleId, library: bool) -> Result<(Module, Vec<Import>), Diagnostic> {
        let source = self.text(id)?;
        let offset = self.files[id].range.start;
        let mut tokens = lexer::lex(source).map_err(|mut error| {
            error.primary = error.primary.map(|span| shift(span, offset));
            error
        })?;
        let mut depth = 0usize;
        let mut imports = Vec::new();
        let mut aliases = HashMap::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.kind {
                Kind::OpenParen | Kind::OpenBrace | Kind::OpenBracket => depth += 1,
                Kind::CloseParen | Kind::CloseBrace | Kind::CloseBracket => {
                    depth = depth.saturating_sub(1)
                }
                Kind::Use
                    if depth == 0 && (index == 0 || tokens[index - 1].kind == Kind::Newline) =>
                {
                    let (path, _) =
                        parser::import_path(&tokens[index + 1..]).map_err(|mut error| {
                            error.primary = error.primary.map(|span| shift(span, offset));
                            error
                        })?;
                    let alias = *path.last().expect("import has a component");
                    let spelling = &source[alias.start..alias.end];
                    if let Some(earlier) = aliases.insert(spelling, alias) {
                        let mut error = Diagnostic::source(
                            "FNG0035",
                            format!("duplicate module alias `{spelling}`"),
                            shift(alias, offset),
                        );
                        error.related = Some((shift(earlier, offset), "first imported here"));
                        return Err(error);
                    }
                    imports.push(Import {
                        components: path
                            .iter()
                            .map(|name| source[name.start..name.end].to_owned())
                            .collect(),
                        span: shift(token.span.through(alias), offset),
                    });
                }
                _ => {}
            }
        }
        for token in &mut tokens {
            token.span = shift(token.span, offset);
        }
        Ok((
            Module {
                tokens,
                aliases: HashMap::new(),
                library,
            },
            imports,
        ))
    }

    fn import_error(&self, stack: &[Pending], span: Span, mut message: String) -> Diagnostic {
        if stack.len() > 1 {
            use std::fmt::Write as _;
            message.push_str(" (import chain ");
            for (index, module) in stack.iter().enumerate() {
                if index != 0 {
                    message.push_str(" -> ");
                }
                let _ = write!(message, "{}", self.files[module.id].path.display());
            }
            message.push(')');
        }
        let mut diagnostic = Diagnostic::source("FNG0035", message, span);
        diagnostic.related = stack
            .last()
            .and_then(|module| module.incoming)
            .map(|span| (span, "importing module reached here"));
        diagnostic
    }
}

fn shift(span: Span, offset: usize) -> Span {
    Span {
        start: span.start + offset,
        end: span.end + offset,
    }
}
