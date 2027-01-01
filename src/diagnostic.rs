use std::fmt::Write as _;
use std::ops::{Deref, DerefMut};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn through(self, end: Self) -> Self {
        Self {
            start: self.start,
            end: end.end,
        }
    }
}

// Recursive parsing and checking carry errors through many frames. Keep the
// diagnostic payload off those stacks and allocate it only when reporting a failure.
#[derive(Debug)]
pub struct Diagnostic(Box<DiagnosticData>);

#[derive(Debug)]
pub struct DiagnosticData {
    pub id: &'static str,
    pub message: String,
    pub primary: Option<Span>,
    pub related: Option<(Span, &'static str)>,
    pub suggestion: Option<&'static str>,
    pub exit: u8,
}

impl Deref for Diagnostic {
    type Target = DiagnosticData;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Diagnostic {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Diagnostic {
    pub fn source(id: &'static str, message: impl Into<String>, span: Span) -> Self {
        let mut diagnostic = Self::driver(id, message, 1);
        diagnostic.primary = Some(span);
        diagnostic
    }

    pub fn driver(id: &'static str, message: impl Into<String>, exit: u8) -> Self {
        Self(Box::new(DiagnosticData {
            id,
            message: message.into(),
            primary: None,
            related: None,
            suggestion: None,
            exit,
        }))
    }

    pub fn render<'source>(
        &self,
        location: impl Fn(Span) -> Option<(&'source Path, &'source [u8], Span)>,
        json: bool,
    ) -> String {
        let location = &location;
        if json {
            let primary = self.primary.and_then(location).map_or_else(
                || "null".into(),
                |(file, bytes, span)| json_span(file, bytes, span),
            );
            let related = self.related.and_then(|(span, label)| {
                let (file, bytes, span) = location(span)?;
                Some(format!(
                    "{{\"label\":{},\"span\":{}}}",
                    json_string(label),
                    json_span(file, bytes, span)
                ))
            });
            let suggestion = self.suggestion.map_or_else(String::new, |message| {
                format!("{{\"message\":{}}}", json_string(message))
            });
            return format!(
                "{{\"schema_version\":1,\"id\":{},\"severity\":\"error\",\"message\":{},\"primary\":{},\"related\":[{}],\"suggestions\":[{}]}}",
                json_string(self.id),
                json_string(&self.message),
                primary,
                related.unwrap_or_default(),
                suggestion,
            );
        }
        let mut text = format!("error[{}]: {}", self.id, self.message);
        if let Some((file, bytes, span)) = self.primary.and_then(location) {
            human_span(&mut text, file, bytes, span, None);
        }
        if let Some((span, label)) = self.related
            && let Some((file, bytes, span)) = location(span)
        {
            human_span(&mut text, file, bytes, span, Some(label));
        }
        if let Some(suggestion) = self.suggestion {
            let _ = write!(text, "\n help: {suggestion}");
        }
        text
    }
}

fn position(bytes: &[u8], offset: usize) -> Option<(usize, usize)> {
    let prefix = bytes.get(..offset)?;
    let line = prefix.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let line_prefix = prefix.rsplit(|&byte| byte == b'\n').next()?;
    let column = std::str::from_utf8(line_prefix).ok()?.chars().count() + 1;
    Some((line, column))
}

fn human_span(output: &mut String, file: &Path, bytes: &[u8], span: Span, label: Option<&str>) {
    let file = file.display();
    let Some((line, column)) = position(bytes, span.start) else {
        let _ = write!(output, "\n --> {file} at byte {}", span.start);
        return;
    };
    let _ = write!(output, "\n --> {file}:{line}:{column}");
    let Some(line_bytes) = bytes.split(|&byte| byte == b'\n').nth(line - 1) else {
        return;
    };
    let Ok(source_line) = std::str::from_utf8(line_bytes) else {
        return;
    };
    let source_line = source_line.strip_suffix('\r').unwrap_or(source_line);
    let start = source_line
        .chars()
        .take(column - 1)
        .map(char::len_utf8)
        .sum::<usize>();
    let end = start
        .saturating_add(span.end - span.start)
        .min(source_line.len());
    let width = source_line.get(start..end).map_or(1, |part| {
        part.chars().map(display_width).sum::<usize>().max(1)
    });
    let indent: usize = source_line
        .chars()
        .take(column - 1)
        .map(display_width)
        .sum();
    let _ = write!(
        output,
        "\n{line:>4} | {}\n     | {}{}",
        source_line.replace('\t', "    "),
        " ".repeat(indent),
        "^".repeat(width)
    );
    if let Some(label) = label {
        let _ = write!(output, " {label}");
    }
}

fn display_width(character: char) -> usize {
    if character == '\t' { 4 } else { 1 }
}

fn json_span(file: &Path, bytes: &[u8], span: Span) -> String {
    let endpoint = |offset| {
        position(bytes, offset).map_or_else(
            || format!("{{\"byte\":{offset},\"line\":null,\"column\":null}}"),
            |(line, column)| format!("{{\"byte\":{offset},\"line\":{line},\"column\":{column}}}"),
        )
    };
    format!(
        "{{\"file\":{},\"start\":{},\"end\":{}}}",
        json_string(&file.to_string_lossy()),
        endpoint(span.start),
        endpoint(span.end)
    )
}

fn json_string(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0}'..='\u{1f}' => {
                let _ = write!(output, "\\u{:04x}", u32::from(character));
            }
            other => output.push(other),
        }
    }
    output.push('"');
    output
}
