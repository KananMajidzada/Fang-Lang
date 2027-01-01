use crate::diagnostic::{Diagnostic, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fn,
    Return,
    Let,
    Var,
    Mut,
    Move,
    Defer,
    ErrDefer,
    Test,
    Assert,
    Use,
    Pub,
    From,
    Drop,
    Unsafe,
    Null,
    Const,
    Extern,
    Enum,
    Match,
    Ok,
    Err,
    Wildcard,
    ArmArrow,
    Question,
    Struct,
    Copy,
    Dot,
    Ellipsis,
    As,
    If,
    Else,
    While,
    Break,
    Continue,
    True,
    False,
    Ident,
    Reserved,
    Integer,
    Float,
    Character(char),
    String,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Assign,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Not,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    ShiftLeft,
    ShiftRight,
    Colon,
    Comma,
    Arrow,
    OpenParen,
    CloseParen,
    OpenBracket,
    CloseBracket,
    OpenBrace,
    CloseBrace,
    Newline,
    Eof,
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub kind: Kind,
    pub span: Span,
}

pub fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut end = 0;
    let mut delimiters = Vec::new();
    while let Some(&byte) = bytes.get(end) {
        let start = end;
        end += 1;
        let kind = match byte {
            b' ' | b'\t' => continue,
            b'/' if bytes.get(end) == Some(&b'/') => {
                while bytes
                    .get(end)
                    .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
                {
                    end += 1;
                }
                continue;
            }
            b'\n' => {
                if matches!(delimiters.last(), Some(Kind::OpenParen | Kind::OpenBracket)) {
                    continue;
                }
                Kind::Newline
            }
            b'\r' if bytes.get(end) == Some(&b'\n') => {
                end += 1;
                if matches!(delimiters.last(), Some(Kind::OpenParen | Kind::OpenBracket)) {
                    continue;
                }
                Kind::Newline
            }
            b'-' if bytes.get(end) == Some(&b'>') => {
                end += 1;
                Kind::Arrow
            }
            b'+' => operator(bytes, &mut end, Kind::Plus, Kind::PlusAssign),
            b'-' => operator(bytes, &mut end, Kind::Minus, Kind::MinusAssign),
            b'*' => operator(bytes, &mut end, Kind::Star, Kind::StarAssign),
            b'/' => operator(bytes, &mut end, Kind::Slash, Kind::SlashAssign),
            b'%' => operator(bytes, &mut end, Kind::Percent, Kind::PercentAssign),
            b'=' if bytes.get(end) == Some(&b'>') => {
                end += 1;
                Kind::ArmArrow
            }
            b'?' => operator(bytes, &mut end, Kind::Question, Kind::Reserved),
            b'=' => operator(bytes, &mut end, Kind::Assign, Kind::Equal),
            b'!' => operator(bytes, &mut end, Kind::Not, Kind::NotEqual),
            b'<' if bytes.get(end) == Some(&b'<') => {
                end += 1;
                Kind::ShiftLeft
            }
            b'>' if bytes.get(end) == Some(&b'>') => {
                end += 1;
                Kind::ShiftRight
            }
            b'<' => operator(bytes, &mut end, Kind::Less, Kind::LessEqual),
            b'>' => operator(bytes, &mut end, Kind::Greater, Kind::GreaterEqual),
            b'&' if bytes.get(end) == Some(&b'&') => {
                end += 1;
                Kind::And
            }
            b'|' if bytes.get(end) == Some(&b'|') => {
                end += 1;
                Kind::Or
            }
            b'&' => Kind::BitAnd,
            b'|' => Kind::BitOr,
            b'^' => Kind::BitXor,
            b'~' => Kind::BitNot,
            b':' => Kind::Colon,
            b',' => Kind::Comma,
            b'(' => {
                delimiters.push(Kind::OpenParen);
                Kind::OpenParen
            }
            b')' => {
                if delimiters.last() == Some(&Kind::OpenParen) {
                    delimiters.pop();
                }
                Kind::CloseParen
            }
            b'{' => {
                delimiters.push(Kind::OpenBrace);
                Kind::OpenBrace
            }
            b'}' => {
                if delimiters.last() == Some(&Kind::OpenBrace) {
                    delimiters.pop();
                }
                Kind::CloseBrace
            }
            b'.' if bytes.get(end..end + 2) == Some(b"..") => {
                end += 2;
                Kind::Ellipsis
            }
            b'.' => Kind::Dot,
            b'0'..=b'9' => {
                let mut kind = Kind::Integer;
                while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                    end += 1;
                }
                if bytes.get(end) == Some(&b'.')
                    && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
                {
                    kind = Kind::Float;
                    end += 1;
                    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                        end += 1;
                    }
                }
                if matches!(bytes.get(end), Some(b'e' | b'E')) {
                    kind = Kind::Float;
                    end += 1;
                    if matches!(bytes.get(end), Some(b'+' | b'-')) {
                        end += 1;
                    }
                    let digits_start = end;
                    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                        end += 1;
                    }
                    if end == digits_start {
                        return Err(Diagnostic::source(
                            "FNG0002",
                            "expected exponent digits",
                            Span { start, end },
                        ));
                    }
                }
                if bytes
                    .get(end)
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
                {
                    while bytes.get(end).is_some_and(is_ident_byte) {
                        end += 1;
                    }
                    return Err(Diagnostic::source(
                        "FNG0002",
                        "invalid decimal numeric literal",
                        Span { start, end },
                    ));
                }
                kind
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while bytes.get(end).is_some_and(is_ident_byte) {
                    end += 1;
                }
                match &source[start..end] {
                    "fn" => Kind::Fn,
                    "return" => Kind::Return,
                    "let" => Kind::Let,
                    "var" => Kind::Var,
                    "mut" => Kind::Mut,
                    "move" => Kind::Move,
                    "defer" => Kind::Defer,
                    "errdefer" => Kind::ErrDefer,
                    "test" => Kind::Test,
                    "assert" => Kind::Assert,
                    "use" => Kind::Use,
                    "pub" => Kind::Pub,
                    "from" => Kind::From,
                    "unsafe" => Kind::Unsafe,
                    "null" => Kind::Null,
                    "const" => Kind::Const,
                    "extern" => Kind::Extern,
                    "struct" => Kind::Struct,
                    "enum" => Kind::Enum,
                    "match" => Kind::Match,
                    "ok" => Kind::Ok,
                    "err" => Kind::Err,
                    "_" => Kind::Wildcard,
                    "copy" => Kind::Copy,
                    "as" => Kind::As,
                    "if" => Kind::If,
                    "else" => Kind::Else,
                    "while" => Kind::While,
                    "break" => Kind::Break,
                    "continue" => Kind::Continue,
                    "true" => Kind::True,
                    "false" => Kind::False,
                    "drop" => Kind::Drop,
                    "export" => Kind::Reserved,
                    _ => Kind::Ident,
                }
            }
            b'\'' | b'"' => {
                let (literal_end, decoded) = quoted(source, start)?;
                end = literal_end;
                if byte == b'\'' {
                    let mut chars = decoded.chars();
                    let Some(ch) = chars.next().filter(|_| chars.next().is_none()) else {
                        return Err(Diagnostic::source(
                            "FNG0002",
                            "character literal must contain one Unicode scalar",
                            Span { start, end },
                        ));
                    };
                    Kind::Character(ch)
                } else {
                    Kind::String
                }
            }
            b'[' => {
                delimiters.push(Kind::OpenBracket);
                Kind::OpenBracket
            }
            b']' => {
                if delimiters.last() == Some(&Kind::OpenBracket) {
                    delimiters.pop();
                }
                Kind::CloseBracket
            }
            _ => {
                let character = source[start..].chars().next().unwrap();
                end = start + character.len_utf8();
                return Err(Diagnostic::source(
                    "FNG0002",
                    format!("unexpected character {character:?}"),
                    Span { start, end },
                ));
            }
        };
        tokens.push(Token {
            kind,
            span: Span { start, end },
        });
    }
    tokens.push(Token {
        kind: Kind::Eof,
        span: Span { start: end, end },
    });
    Ok(tokens)
}

pub fn quoted(source: &str, start: usize) -> Result<(usize, String), Diagnostic> {
    let quote = source.as_bytes()[start] as char;
    let mut end = start + 1;
    let mut decoded = String::new();
    while let Some(ch) = source.get(end..).and_then(|tail| tail.chars().next()) {
        let offset = end;
        end += ch.len_utf8();
        match ch {
            ch if ch == quote => return Ok((end, decoded)),
            '\\' => {
                let (next, value) = escape(source, offset)?;
                end = next;
                decoded.push(value);
            }
            ch if ch.is_ascii_control() => {
                return Err(Diagnostic::source(
                    "FNG0002",
                    "unescaped control character in literal",
                    Span { start: offset, end },
                ));
            }
            ch => decoded.push(ch),
        }
    }
    Err(Diagnostic::source(
        "FNG0002",
        "unterminated quoted literal",
        Span { start, end },
    ))
}

fn escape(source: &str, start: usize) -> Result<(usize, char), Diagnostic> {
    let escape = source[start + 1..].chars().next();
    let end = start + 1 + escape.map_or(0, char::len_utf8);
    let simple = match escape {
        Some('n') => Some('\n'),
        Some('r') => Some('\r'),
        Some('t') => Some('\t'),
        Some('0') => Some('\0'),
        Some(ch @ ('\\' | '\'' | '"')) => Some(ch),
        _ => None,
    };
    if let Some(value) = simple {
        return Ok((end, value));
    }
    if escape == Some('u') && source.as_bytes().get(end) == Some(&b'{') {
        let digits_start = end + 1;
        let digits_end = digits_start
            + source.as_bytes()[digits_start..]
                .iter()
                .take_while(|byte| byte.is_ascii_hexdigit())
                .count();
        if (1..=6).contains(&(digits_end - digits_start))
            && source.as_bytes().get(digits_end) == Some(&b'}')
            && let Ok(value) = u32::from_str_radix(&source[digits_start..digits_end], 16)
            && let Some(value) = char::from_u32(value)
        {
            return Ok((digits_end + 1, value));
        }
        return Err(Diagnostic::source(
            "FNG0002",
            "invalid Unicode scalar escape",
            Span {
                start,
                end: digits_end,
            },
        ));
    }
    Err(Diagnostic::source(
        "FNG0002",
        "unknown escape sequence",
        Span { start, end },
    ))
}

fn operator(bytes: &[u8], end: &mut usize, plain: Kind, compound: Kind) -> Kind {
    if bytes.get(*end) == Some(&b'=') {
        *end += 1;
        compound
    } else {
        plain
    }
}

fn is_ident_byte(byte: &u8) -> bool {
    byte.is_ascii_alphanumeric() || *byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_and_spans_survive_comments_and_crlf() {
        let source = "// ä\r\nfn f(\r\n) { return -7 }\r\n";
        let tokens = lex(source).unwrap();
        assert_eq!(
            tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
            [
                Kind::Newline,
                Kind::Fn,
                Kind::Ident,
                Kind::OpenParen,
                Kind::CloseParen,
                Kind::OpenBrace,
                Kind::Return,
                Kind::Minus,
                Kind::Integer,
                Kind::CloseBrace,
                Kind::Newline,
                Kind::Eof
            ],
        );
        assert_eq!(tokens[0].span, Span { start: 5, end: 7 });
        assert_eq!(&source[tokens[8].span.start..tokens[8].span.end], "7");
        assert_eq!(tokens.last().unwrap().span.start, source.len());
    }

    #[test]
    fn rejects_malformed_source_with_byte_ranges() {
        for (source, range) in [
            ("// café\r", Span { start: 8, end: 9 }),
            ("1bad", Span { start: 0, end: 4 }),
            ("é", Span { start: 0, end: 2 }),
            (";", Span { start: 0, end: 1 }),
        ] {
            let diagnostic = lex(source).unwrap_err();
            assert_eq!(diagnostic.id, "FNG0002");
            assert_eq!(diagnostic.primary, Some(range));
        }
    }

    #[test]
    fn recognizes_assignment_operators_before_their_prefixes() {
        let source = "let var : = += -= *= /= %= + - * / % -> // trailing comment\n";
        let tokens = lex(source).unwrap();
        assert_eq!(
            tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
            [
                Kind::Let,
                Kind::Var,
                Kind::Colon,
                Kind::Assign,
                Kind::PlusAssign,
                Kind::MinusAssign,
                Kind::StarAssign,
                Kind::SlashAssign,
                Kind::PercentAssign,
                Kind::Plus,
                Kind::Minus,
                Kind::Star,
                Kind::Slash,
                Kind::Percent,
                Kind::Arrow,
                Kind::Newline,
                Kind::Eof
            ],
        );
        let span = tokens[7].span;
        assert_eq!(&source[span.start..span.end], "/=");
    }

    #[test]
    fn recognizes_boolean_and_comparison_tokens_by_longest_match() {
        let source = "if !true && false || a != b == c <= d >= e < f > g {} else {}";
        let tokens = lex(source).unwrap();
        let operators: Vec<_> = tokens
            .into_iter()
            .filter(|token| token.kind != Kind::Ident)
            .map(|token| token.kind)
            .collect();
        assert_eq!(
            operators,
            [
                Kind::If,
                Kind::Not,
                Kind::True,
                Kind::And,
                Kind::False,
                Kind::Or,
                Kind::NotEqual,
                Kind::Equal,
                Kind::LessEqual,
                Kind::GreaterEqual,
                Kind::Less,
                Kind::Greater,
                Kind::OpenBrace,
                Kind::CloseBrace,
                Kind::Else,
                Kind::OpenBrace,
                Kind::CloseBrace,
                Kind::Eof,
            ]
        );
    }

    #[test]
    fn recognizes_loop_keywords_without_splitting_identifiers() {
        let tokens = lex("while break continue while_count breakpoint continued").unwrap();
        assert_eq!(
            tokens.iter().map(|token| token.kind).collect::<Vec<_>>(),
            [
                Kind::While,
                Kind::Break,
                Kind::Continue,
                Kind::Ident,
                Kind::Ident,
                Kind::Ident,
                Kind::Eof
            ],
        );
    }
}
