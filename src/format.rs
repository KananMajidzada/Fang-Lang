use crate::diagnostic::Diagnostic;
use crate::lexer::{self, Kind, Token};

pub fn source(text: &str) -> Result<String, Diagnostic> {
    let tokens = lexer::lex(text)?;
    let mut content = tokens
        .iter()
        .filter(|token| !matches!(token.kind, Kind::Newline | Kind::Eof))
        .peekable();
    let mut output = String::with_capacity(text.len());
    let mut offset = 0;
    let mut depth = 0usize;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let end = offset + line.len();
        let mut line_tokens = Vec::new();
        while content.peek().is_some_and(|token| token.span.start < end) {
            line_tokens.push(*content.next().expect("there is a token on this line"));
        }
        let leading_closes = line_tokens
            .iter()
            .take_while(|token| closes(token.kind))
            .count();
        let tail = line_tokens.last().map_or(offset, |token| token.span.end);
        let comment = text[tail..end].trim_ascii();
        if !line_tokens.is_empty() || !comment.is_empty() {
            for _ in 0..depth.saturating_sub(leading_closes) {
                output.push_str("    ");
            }
            for (index, token) in line_tokens.iter().enumerate() {
                if index > 0 && separated(&line_tokens, index) {
                    output.push(' ');
                }
                output.push_str(&text[token.span.start..token.span.end]);
                if opens(token.kind) {
                    depth += 1;
                } else if closes(token.kind) {
                    depth = depth.saturating_sub(1);
                }
            }
            if !comment.is_empty() {
                if !line_tokens.is_empty() {
                    output.push(' ');
                }
                output.push_str(comment);
            }
        }
        output.push('\n');
        offset += raw.len();
    }
    let formatted = lexer::lex(&output).map_err(|_| invalid_format())?;
    let same = unchanged_tokens(text, &tokens, &output, &formatted);
    if !same {
        return Err(invalid_format());
    }
    Ok(output)
}

fn opens(kind: Kind) -> bool {
    matches!(kind, Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket)
}

fn closes(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket
    )
}

fn separated(tokens: &[Token], index: usize) -> bool {
    let previous = tokens[index - 1];
    let next = tokens[index];
    if matches!(
        next.kind,
        Kind::Comma
            | Kind::Colon
            | Kind::Dot
            | Kind::Question
            | Kind::CloseParen
            | Kind::CloseBracket
    ) || matches!(
        previous.kind,
        Kind::OpenParen | Kind::OpenBracket | Kind::Dot
    ) || (previous.kind == Kind::OpenBrace && next.kind == Kind::CloseBrace)
    {
        return false;
    }
    if next.kind == Kind::OpenParen
        && matches!(
            previous.kind,
            Kind::Fn | Kind::Ident | Kind::Ok | Kind::Err | Kind::CloseParen | Kind::CloseBracket
        )
    {
        return false;
    }
    if next.kind == Kind::OpenBracket
        && matches!(
            previous.kind,
            Kind::Ident | Kind::CloseBracket | Kind::CloseParen
        )
    {
        return false;
    }
    if matches!(previous.kind, Kind::Minus | Kind::Not) && previous.span.end == next.span.start {
        return false;
    }
    if previous.kind == Kind::Reserved || next.kind == Kind::Reserved {
        // Preserve adjacency around reserved punctuation such as `??`.
        return previous.span.end != next.span.start;
    }
    true
}

fn unchanged_tokens(before: &str, original: &[Token], after: &str, formatted: &[Token]) -> bool {
    fn significant(tokens: &[Token]) -> &[Token] {
        let end = tokens
            .iter()
            .rposition(|token| !matches!(token.kind, Kind::Newline | Kind::Eof));
        end.map_or(&[], |end| &tokens[..=end])
    }
    let original = significant(original);
    let formatted = significant(formatted);
    original.len() == formatted.len()
        && original.iter().zip(formatted).all(|(left, right)| {
            left.kind == right.kind
                && (left.kind == Kind::Newline
                    || before[left.span.start..left.span.end]
                        == after[right.span.start..right.span.end])
        })
}

fn invalid_format() -> Diagnostic {
    Diagnostic::driver(
        "FNG0107",
        "formatting would change the source token stream",
        3,
    )
}
