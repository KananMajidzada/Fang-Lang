use std::collections::HashMap;

use crate::diagnostic::{Diagnostic, Span};
pub use crate::ir::PassMode as BorrowMode;
use crate::ir::{
    AggregateId, ArrayType, BinaryOp, BitwiseOp, BorrowReturn, Comparison, FloatType, Foreign,
    FunctionType, IntegerType, ModuleId, ParameterType, PointerType, Type, TypeTable,
};
use crate::lexer::{Kind, Token};

const MAX_EXPRESSION_DEPTH: usize = 128;
const MAX_BLOCK_DEPTH: usize = 128;

#[derive(Default)]
pub struct Module {
    pub tokens: Vec<Token>,
    pub aliases: HashMap<String, ModuleId>,
    pub library: bool,
}

pub struct TypeAccess {
    pub id: AggregateId,
    pub name: Span,
    pub from: ModuleId,
}

pub struct Program<'source> {
    pub functions: Vec<Function<'source>>,
    pub aggregates: Vec<AggregateDecl>,
    pub type_refs: Vec<TypeRef>,
    pub type_accesses: Vec<TypeAccess>,
    pub arrays: TypeTable<ArrayType>,
    pub pointers: TypeTable<PointerType>,
    pub function_types: TypeTable<FunctionType>,
}

pub struct AggregateDecl {
    pub id: AggregateId,
    pub name: Span,
    pub copy: bool,
    pub c_layout: bool,
    pub public: bool,
    pub module: ModuleId,
    pub kind: AggregateKind,
}

pub enum AggregateKind {
    Record(Vec<FieldDecl>),
    Enum(Vec<VariantDecl>),
}

pub struct VariantDecl {
    pub name: Span,
    pub payload: Vec<Type>,
}

#[derive(Clone, Copy)]
pub enum TypeRef {
    Named(Span),
    Result {
        ok: Type,
        error: AggregateId,
        error_span: Span,
        span: Span,
    },
}

pub struct FieldDecl {
    pub name: Span,
    pub ty: Type,
    pub private: bool,
    pub borrowed: bool,
}

pub struct FieldInitializer {
    pub name: Span,
    pub value: Expression,
    pub borrowed: bool,
}

#[derive(Clone, Copy)]
pub struct BorrowReturnDecl {
    pub origin: Span,
    pub mutable: bool,
    pub retained: bool,
}

pub struct Function<'source> {
    pub name: &'source str,
    pub name_span: Span,
    pub test_name: Option<String>,
    pub foreign: Option<Foreign>,
    pub variadic: bool,
    pub public: bool,
    pub module: ModuleId,
    pub parameters: Vec<Parameter>,
    pub return_type: Type,
    pub borrowed_return: Option<BorrowReturnDecl>,
    pub drop_target: Option<Type>,
    pub unsafe_to_call: bool,
    pub body: Vec<Statement>,
    pub end_span: Span,
}

#[derive(Clone, Copy)]
pub struct Parameter {
    pub name: Span,
    pub ty: Type,
    pub mode: BorrowMode,
}

pub struct Argument {
    pub mode: BorrowMode,
    pub value: Expression,
    pub span: Span,
}

pub enum Statement {
    Bind {
        name: Span,
        mutable: bool,
        annotation: Option<Type>,
        initializer: Expression,
    },
    BindFrom {
        name: Span,
        initializer: Expression,
    },
    Assign {
        destination: Expression,
        compound: Option<BinaryOp>,
        value: Expression,
    },
    If {
        condition: Expression,
        on_true: Vec<Statement>,
        on_false: Vec<Statement>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    Break(Span),
    Continue(Span),
    Cleanup {
        span: Span,
        on_error: bool,
        body: Vec<Statement>,
    },
    Return {
        value: Expression,
        mutable: bool,
    },
    Assert(Expression),
    Unsafe(Vec<Statement>),
    Expression(Expression),
}

pub struct Expression {
    // Postorder keeps long arithmetic chains flat and preserves operand order.
    pub nodes: Vec<ExprNode>,
}

impl Expression {
    pub fn span(&self) -> Span {
        self.nodes.last().expect("expression has a root").span
    }
}

pub struct ExprNode {
    pub kind: ExprKind,
    pub span: Span,
}

pub enum ExprKind {
    Unit,
    Integer {
        magnitude: Span,
        negative: bool,
    },
    Bool(bool),
    Char(char),
    Float(Span),
    Name(Span),
    Record {
        id: AggregateId,
        fields: Vec<FieldInitializer>,
    },
    Field(Span),
    Index(Expression),
    Array(Vec<Expression>),
    String(Span),
    Move(Expression),
    Dereference(Expression),
    Null,
    ConstructResult {
        ok: bool,
        value: Expression,
    },
    Propagate,
    Match {
        scrutinee: Expression,
        arms: Vec<MatchArm>,
    },
    IndirectCall {
        arguments: Vec<Argument>,
    },
    Call {
        qualifier: Vec<Span>,
        name: Span,
        arguments: Vec<Argument>,
    },
    Negate,
    Not,
    Cast(Type),
    Binary(BinaryOp),
    Bitwise(BitwiseOp),
    BitNot,
    Compare(Comparison),
    BeginLogic(Logic),
    EndLogic,
}

pub struct MatchArm {
    pub pattern: Pattern,
    pub span: Span,
    pub body: MatchBody,
}

pub enum Pattern {
    Wildcard,
    Bool(bool),
    Case {
        name: Span,
        qualifier: Vec<Span>,
        bindings: Vec<Option<Span>>,
        has_payload: bool,
    },
}

pub enum MatchBody {
    Expression(Expression),
    Block(Vec<Statement>),
}

#[derive(Clone, Copy)]
pub enum Logic {
    And,
    Or,
}

#[derive(Clone, Copy)]
enum Infix {
    Arithmetic(BinaryOp),
    Bitwise(BitwiseOp),
    Compare(Comparison),
    Logic(Logic),
}

pub fn parse<'source>(
    source: &'source str,
    modules: &[Module],
) -> Result<Program<'source>, Diagnostic> {
    Parser {
        source,
        modules,
        module: 0,
        tokens: &[],
        index: 0,
        named_ids: HashMap::new(),
        result_ids: HashMap::new(),
        type_refs: Vec::new(),
        type_accesses: Vec::new(),
        arrays: TypeTable::default(),
        pointers: TypeTable::default(),
        function_types: TypeTable::default(),
        match_depth: 0,
    }
    .files()
}

struct Parser<'source, 'tokens> {
    source: &'source str,
    modules: &'tokens [Module],
    module: ModuleId,
    tokens: &'tokens [Token],
    index: usize,
    named_ids: HashMap<(ModuleId, &'source str), AggregateId>,
    result_ids: HashMap<(Type, AggregateId), AggregateId>,
    type_refs: Vec<TypeRef>,
    type_accesses: Vec<TypeAccess>,
    arrays: TypeTable<ArrayType>,
    pointers: TypeTable<PointerType>,
    function_types: TypeTable<FunctionType>,
    match_depth: usize,
}

impl<'source> Parser<'source, '_> {
    fn files(mut self) -> Result<Program<'source>, Diagnostic> {
        let mut functions = Vec::new();
        let mut aggregates = Vec::new();
        for (id, module) in self.modules.iter().enumerate() {
            self.module = id;
            self.tokens = &module.tokens;
            self.index = 0;
            self.newlines();
            while self.current().kind != Kind::Eof {
                if self.take(Kind::Use).is_some() {
                    let (_, consumed) = import_path(&self.tokens[self.index..])?;
                    self.index += consumed;
                } else if self.current().kind == Kind::Test {
                    functions.push(self.test()?);
                } else {
                    let public = self.take(Kind::Pub).is_some();
                    match self.current().kind {
                        Kind::Copy | Kind::Struct | Kind::Enum => {
                            aggregates.push(self.aggregate(public, false)?)
                        }
                        Kind::Extern
                            if self
                                .tokens
                                .get(self.index + 2)
                                .is_some_and(|token| token.kind == Kind::Struct) =>
                        {
                            self.index += 1;
                            self.c_abi()?;
                            aggregates.push(self.aggregate(public, true)?);
                        }
                        Kind::Drop => functions.push(self.drop_hook(public)?),
                        _ => functions.push(self.function(public)?),
                    }
                }
                if self.current().kind != Kind::Eof {
                    self.expect(Kind::Newline, "a line break between declarations")?;
                    self.newlines();
                }
            }
        }
        Ok(Program {
            functions,
            aggregates,
            type_refs: self.type_refs,
            type_accesses: self.type_accesses,
            arrays: self.arrays,
            pointers: self.pointers,
            function_types: self.function_types,
        })
    }

    fn aggregate(&mut self, public: bool, c_layout: bool) -> Result<AggregateDecl, Diagnostic> {
        let copy = c_layout || self.take(Kind::Copy).is_some();
        let is_enum = self.take(Kind::Enum).is_some();
        if !is_enum {
            self.expect(Kind::Struct, "`struct` or `enum`")?;
        }
        let name = self.expect(Kind::Ident, "a type name")?.span;
        if primitive(&self.source[name.start..name.end]).is_some()
            || &self.source[name.start..name.end] == "str"
        {
            return Err(Diagnostic::source(
                "FNG0023",
                "primitive type names are reserved",
                name,
            ));
        }
        let id = self.named_id(self.module, name);
        let kind = if is_enum {
            let (variants, end) = self.brace_list(Self::variant)?;
            if variants.is_empty() {
                return Err(Diagnostic::source(
                    "FNG0030",
                    "an enum requires at least one variant",
                    end,
                ));
            }
            AggregateKind::Enum(variants)
        } else {
            let (fields, _) = self.brace_list(|parser| {
                let token = parser.current();
                let private = token.kind == Kind::Ident
                    && &parser.source[token.span.start..token.span.end] == "private"
                    && parser.tokens[parser.index + 1].kind == Kind::Ident;
                if private {
                    parser.index += 1;
                }
                let name = parser.expect(Kind::Ident, "a field name")?.span;
                parser.expect(Kind::Colon, "`:` after the field name")?;
                let token = parser.current();
                let borrowed = token.kind == Kind::Ident
                    && &parser.source[token.span.start..token.span.end] == "ref"
                    && matches!(
                        parser.tokens[parser.index + 1].kind,
                        Kind::Ident
                            | Kind::OpenParen
                            | Kind::OpenBracket
                            | Kind::Fn
                            | Kind::Unsafe
                            | Kind::Extern
                            | Kind::Star,
                    );
                if borrowed {
                    parser.index += 1;
                }
                Ok(FieldDecl {
                    name,
                    private,
                    borrowed,
                    ty: parser.ty()?,
                })
            })?;
            AggregateKind::Record(fields)
        };
        Ok(AggregateDecl {
            id,
            name,
            copy,
            c_layout,
            public,
            module: self.module,
            kind,
        })
    }

    fn variant(&mut self) -> Result<VariantDecl, Diagnostic> {
        let name = self.expect(Kind::Ident, "a variant name")?.span;
        let mut payload = Vec::new();
        if self.take(Kind::OpenParen).is_some() {
            loop {
                payload.push(self.ty()?);
                if self.take(Kind::Comma).is_none() || self.current().kind == Kind::CloseParen {
                    break;
                }
            }
            self.expect(Kind::CloseParen, "`)` to close the variant payload")?;
        }
        Ok(VariantDecl { name, payload })
    }

    fn named_id(&mut self, module: ModuleId, span: Span) -> AggregateId {
        let name = &self.source[span.start..span.end];
        *self.named_ids.entry((module, name)).or_insert_with(|| {
            let id = self.type_refs.len();
            self.type_refs.push(TypeRef::Named(span));
            id
        })
    }

    fn qualified_type(&mut self, path: &[Span]) -> Result<AggregateId, Diagnostic> {
        match *path {
            [name] => Ok(self.named_id(self.module, name)),
            [qualifier, name] => {
                let alias = &self.source[qualifier.start..qualifier.end];
                let &module = self.modules[self.module]
                    .aliases
                    .get(alias)
                    .ok_or_else(|| {
                        Diagnostic::source(
                            "FNG0035",
                            format!("unknown module qualifier `{alias}`"),
                            qualifier,
                        )
                    })?;
                let id = self.named_id(module, name);
                self.type_accesses.push(TypeAccess {
                    id,
                    name,
                    from: self.module,
                });
                Ok(id)
            }
            _ => Err(Diagnostic::source(
                "FNG0035",
                "a type path has at most one module qualifier",
                path[0],
            )),
        }
    }

    fn type_path(&mut self, start: Span) -> Result<Vec<Span>, Diagnostic> {
        let mut path = vec![start];
        while self.take(Kind::Dot).is_some() {
            path.push(self.expect(Kind::Ident, "a name after `.`")?.span);
        }
        Ok(path)
    }

    fn brace_list<T>(
        &mut self,
        mut element: impl FnMut(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<(Vec<T>, Span), Diagnostic> {
        self.expect(Kind::OpenBrace, "`{`")?;
        self.newlines();
        let mut elements = Vec::new();
        while !matches!(self.current().kind, Kind::CloseBrace | Kind::Eof) {
            elements.push(element(self)?);
            let separated = self.current().kind == Kind::Newline;
            self.newlines();
            if self.take(Kind::Comma).is_some() {
                self.newlines();
            } else if !separated && self.current().kind != Kind::CloseBrace {
                self.expect(Kind::Newline, "a comma or line break between entries")?;
            }
        }
        let end = self.expect(Kind::CloseBrace, "`}`")?.span;
        Ok((elements, end))
    }

    fn c_abi(&mut self) -> Result<(), Diagnostic> {
        let abi = self.expect(Kind::String, "a quoted ABI name")?.span;
        let (_, name) = crate::lexer::quoted(self.source, abi.start)?;
        if name != "C" {
            return Err(Diagnostic::source(
                "FNG0037",
                "only the C foreign ABI is supported",
                abi,
            ));
        }
        Ok(())
    }

    fn function(&mut self, public: bool) -> Result<Function<'source>, Diagnostic> {
        let unsafe_marker = self.take(Kind::Unsafe);
        let foreign = self.take(Kind::Extern).is_some();
        if foreign {
            if let Some(token) = unsafe_marker {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "foreign calls already require an unsafe block",
                    token.span,
                ));
            }
            self.c_abi()?;
        }
        if self.current().kind == Kind::Reserved {
            return Err(Diagnostic::source(
                "FNG0004",
                "declaration is outside the bootstrap subset",
                self.current().span,
            ));
        }
        self.expect(Kind::Fn, "`fn`")?;
        let name_span = self.expect(Kind::Ident, "a function name")?.span;
        let name = &self.source[name_span.start..name_span.end];
        self.expect(Kind::OpenParen, "`(`")?;
        let (parameters, variadic) = self.parameters(foreign)?;
        let (return_type, borrowed_return) = if self.take(Kind::Arrow).is_some() {
            let retained = self.take(Kind::Move).is_some();
            let mutable = if retained { None } else { self.take(Kind::Mut) };
            let start = self.current().span;
            let ty = self.type_at(0, !foreign && !retained)?;
            let borrow = if self.take(Kind::From).is_some() {
                let origin = self
                    .expect(Kind::Ident, "the borrowed parameter's name")?
                    .span;
                Some(BorrowReturnDecl {
                    origin,
                    mutable: mutable.is_some(),
                    retained,
                })
            } else {
                if retained {
                    return Err(Diagnostic::source(
                        "FNG0040",
                        "a `move` return requires a stored-borrow origin after `from`",
                        start,
                    ));
                }
                if let Some(token) = mutable {
                    return Err(Diagnostic::source(
                        "FNG0038",
                        "a `mut` return type requires a `from` parameter",
                        token.span,
                    ));
                }
                if ty.is_view() {
                    return Err(Diagnostic::source(
                        "FNG0033",
                        "a view return requires a `from` parameter",
                        start,
                    ));
                }
                None
            };
            (ty, borrow)
        } else {
            (Type::Unit, None)
        };
        let imported = foreign && self.current().kind != Kind::OpenBrace;
        if variadic && !imported {
            return Err(Diagnostic::source(
                "FNG0037",
                "variadic C functions can only be imported",
                name_span,
            ));
        }
        let (body, end_span) = if imported {
            (Vec::new(), self.tokens[self.index - 1].span)
        } else {
            self.block(0)?
        };
        Ok(Function {
            name,
            name_span,
            test_name: None,
            foreign: foreign.then_some(if imported {
                Foreign::Import
            } else {
                Foreign::Definition
            }),
            public,
            module: self.module,
            parameters,
            variadic,
            return_type,
            borrowed_return,
            drop_target: None,
            unsafe_to_call: unsafe_marker.is_some(),
            body,
            end_span,
        })
    }

    fn drop_hook(&mut self, public: bool) -> Result<Function<'source>, Diagnostic> {
        let keyword = self.expect(Kind::Drop, "`drop`")?;
        if public {
            return Err(Diagnostic::source(
                "FNG0039",
                "a destruction hook is invoked by its type",
                keyword.span,
            ));
        }
        let name = self
            .expect(Kind::Ident, "a name for the value being destroyed")?
            .span;
        self.expect(Kind::Colon, "`:` before the owning struct type")?;
        let type_start = self.current().span;
        let ty = self.ty()?;
        let name_span = type_start.through(self.tokens[self.index - 1].span);
        let (body, end_span) = self.block(0)?;
        Ok(Function {
            name: "",
            name_span,
            test_name: None,
            foreign: None,
            variadic: false,
            public: false,
            module: self.module,
            parameters: vec![Parameter {
                name,
                ty,
                mode: BorrowMode::Exclusive,
            }],
            return_type: Type::Unit,
            borrowed_return: None,
            drop_target: Some(ty),
            unsafe_to_call: false,
            body,
            end_span,
        })
    }

    fn test(&mut self) -> Result<Function<'source>, Diagnostic> {
        self.expect(Kind::Test, "`test`")?;
        let name_span = self.expect(Kind::String, "a quoted test name")?.span;
        let (_, name) = crate::lexer::quoted(self.source, name_span.start)?;
        let parameters = if self.take(Kind::OpenParen).is_some() {
            let (parameters, _) = self.parameters(false)?;
            if !matches!(
                parameters.as_slice(),
                [Parameter {
                    ty: Type::Integer(IntegerType::U64),
                    mode: BorrowMode::Shared,
                    ..
                }]
            ) {
                return Err(Diagnostic::source(
                    "FNG0034",
                    "a property test takes one read-only u64 input",
                    name_span,
                ));
            }
            parameters
        } else {
            Vec::new()
        };
        let (body, end_span) = self.block(0)?;
        Ok(Function {
            name: "",
            name_span,
            test_name: Some(name),
            foreign: None,
            variadic: false,
            public: false,
            module: self.module,
            parameters,
            return_type: Type::Unit,
            borrowed_return: None,
            drop_target: None,
            unsafe_to_call: false,
            body,
            end_span,
        })
    }

    fn parameters(&mut self, foreign: bool) -> Result<(Vec<Parameter>, bool), Diagnostic> {
        let mut parameters = Vec::new();
        let mut variadic = false;
        while self.current().kind != Kind::CloseParen {
            if let Some(token) = self.take(Kind::Ellipsis) {
                Self::validate_ellipsis(foreign, parameters.len(), token.span)?;
                variadic = true;
                break;
            }
            if foreign && matches!(self.current().kind, Kind::Mut | Kind::Move) {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "C ABI parameters are passed by value",
                    self.current().span,
                ));
            }
            let mode = self.parameter_mode();
            let name = self.expect(Kind::Ident, "a parameter name")?.span;
            self.expect(Kind::Colon, "`:` after the parameter name")?;
            parameters.push(Parameter {
                name,
                ty: if foreign {
                    self.ty()?
                } else {
                    self.parameter_type(mode, 0)?
                },
                mode,
            });
            if self.take(Kind::Comma).is_none() {
                break;
            }
        }
        self.expect(Kind::CloseParen, "`)` to close the parameter list")?;
        Ok((parameters, variadic))
    }

    fn validate_ellipsis(foreign: bool, parameters: usize, span: Span) -> Result<(), Diagnostic> {
        if !foreign || parameters == 0 {
            return Err(Diagnostic::source(
                "FNG0037",
                "variadic C signatures require a fixed parameter before `...`",
                span,
            ));
        }
        Ok(())
    }

    fn block(&mut self, depth: usize) -> Result<(Vec<Statement>, Span), Diagnostic> {
        if depth + self.match_depth >= MAX_BLOCK_DEPTH {
            return Err(Diagnostic::source(
                "FNG0014",
                "block exceeds the bootstrap nesting limit",
                self.current().span,
            ));
        }
        self.expect(Kind::OpenBrace, "`{`")?;
        self.newlines();
        let mut body = Vec::new();
        while !matches!(self.current().kind, Kind::CloseBrace | Kind::Eof) {
            body.push(self.statement(depth)?);
            if !matches!(self.current().kind, Kind::CloseBrace | Kind::Eof) {
                self.expect(Kind::Newline, "a line break between statements")?;
                self.newlines();
            }
        }
        let end_span = self.expect(Kind::CloseBrace, "`}`")?.span;
        Ok((body, end_span))
    }

    fn parameter_mode(&mut self) -> BorrowMode {
        if self.take(Kind::Mut).is_some() {
            BorrowMode::Exclusive
        } else if self.take(Kind::Move).is_some() {
            BorrowMode::Move
        } else {
            BorrowMode::Shared
        }
    }

    fn parameter_type(&mut self, mode: BorrowMode, depth: usize) -> Result<Type, Diagnostic> {
        let start = self.current().span;
        let ty = self.type_at(depth, true)?;
        if matches!(
            (ty, mode),
            (Type::Str, BorrowMode::Exclusive | BorrowMode::Move)
                | (Type::Slice(_), BorrowMode::Move)
        ) {
            return Err(Diagnostic::source(
                "FNG0033",
                "this view cannot use the specified parameter mode",
                start,
            ));
        }
        Ok(ty)
    }

    fn ty(&mut self) -> Result<Type, Diagnostic> {
        self.type_at(0, false)
    }

    fn type_at(&mut self, depth: usize, view: bool) -> Result<Type, Diagnostic> {
        let start = self.current().span;
        let ok = self.value_type_at(depth, view)?;
        if self.take(Kind::Not).is_none() {
            return Ok(ok);
        }
        if matches!(ok, Type::Str | Type::Slice(_)) {
            return Err(Diagnostic::source(
                "FNG0033",
                "a view cannot be stored in a result",
                start,
            ));
        }
        let first = self.expect(Kind::Ident, "a nominal error type")?.span;
        let path = self.type_path(first)?;
        let error_span = first.through(*path.last().expect("error type has a name"));
        let error = self.qualified_type(&path)?;
        let id = *self.result_ids.entry((ok, error)).or_insert_with(|| {
            let id = self.type_refs.len();
            self.type_refs.push(TypeRef::Result {
                ok,
                error,
                error_span,
                span: start.through(error_span),
            });
            id
        });
        Ok(Type::Aggregate(id))
    }

    fn value_type(&mut self) -> Result<Type, Diagnostic> {
        self.value_type_at(0, false)
    }

    fn value_type_at(&mut self, depth: usize, view: bool) -> Result<Type, Diagnostic> {
        if depth >= MAX_EXPRESSION_DEPTH {
            return Err(Diagnostic::source(
                "FNG0014",
                "type exceeds the bootstrap nesting limit",
                self.current().span,
            ));
        }
        if self.take(Kind::OpenParen).is_some() {
            self.expect(Kind::CloseParen, "`)` for the unit type")?;
            return Ok(Type::Unit);
        }
        if let Some(keyword) = self.take(Kind::Unsafe) {
            self.expect(Kind::Fn, "`fn` after `unsafe` in a function type")?;
            return self.function_type(keyword.span, depth + 1, true, false);
        }
        if let Some(keyword) = self.take(Kind::Fn) {
            return self.function_type(keyword.span, depth + 1, false, false);
        }
        if let Some(keyword) = self.take(Kind::Extern) {
            self.c_abi()?;
            self.expect(Kind::Fn, "`fn` after the ABI name")?;
            return self.function_type(keyword.span, depth + 1, false, true);
        }
        if let Some(star) = self.take(Kind::Star) {
            let mutable = self.take(Kind::Mut).is_some();
            if !mutable {
                self.expect(Kind::Const, "`const` or `mut` after `*` in a pointer type")?;
            }
            let pointee = self.value_type_at(depth + 1, false)?;
            let id = self
                .pointers
                .intern(PointerType { pointee, mutable }, star.span);
            return Ok(Type::Pointer(id));
        }
        if let Some(open) = self.take(Kind::OpenBracket) {
            let element = self.type_at(depth + 1, false)?;
            let length = if self.take(Kind::Comma).is_some() {
                let len = self.expect(Kind::Integer, "a decimal array length")?.span;
                Some(
                    self.source[len.start..len.end]
                        .parse::<u64>()
                        .map_err(|_| {
                            Diagnostic::source(
                                "FNG0007",
                                "array length is out of range for usize",
                                len,
                            )
                        })?,
                )
            } else if view {
                None
            } else {
                return Err(Diagnostic::source(
                    "FNG0033",
                    "slice types are only allowed as borrowed parameters",
                    open.span,
                ));
            };
            self.expect(Kind::CloseBracket, "`]` to close the array or slice type")?;
            let id = self.arrays.intern(ArrayType { element, length }, open.span);
            return Ok(if length.is_some() {
                Type::Array(id)
            } else {
                Type::Slice(id)
            });
        }
        let span = self.expect(Kind::Ident, "a type")?.span;
        let name = &self.source[span.start..span.end];
        if self.current().kind == Kind::Dot {
            let path = self.type_path(span)?;
            return Ok(Type::Aggregate(self.qualified_type(&path)?));
        }
        if name == "str" {
            if view {
                return Ok(Type::Str);
            }
            return Err(Diagnostic::source(
                "FNG0033",
                "`str` is only allowed as a shared parameter",
                span,
            ));
        }
        Ok(primitive(name).unwrap_or_else(|| Type::Aggregate(self.named_id(self.module, span))))
    }

    fn function_type(
        &mut self,
        span: Span,
        depth: usize,
        unsafe_to_call: bool,
        c_abi: bool,
    ) -> Result<Type, Diagnostic> {
        self.expect(Kind::OpenParen, "`(` after `fn`")?;
        let mut parameters = Vec::new();
        let mut variadic = false;
        while self.current().kind != Kind::CloseParen {
            if let Some(token) = self.take(Kind::Ellipsis) {
                Self::validate_ellipsis(c_abi, parameters.len(), token.span)?;
                variadic = true;
                break;
            }
            let mode = self.parameter_mode();
            if c_abi && mode != BorrowMode::Shared {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "C ABI parameters are passed by value",
                    span,
                ));
            }
            parameters.push(ParameterType {
                ty: if c_abi {
                    self.type_at(depth, false)?
                } else {
                    self.parameter_type(mode, depth)?
                },
                mode,
            });
            if self.take(Kind::Comma).is_none() {
                break;
            }
        }
        self.expect(
            Kind::CloseParen,
            "`)` to close the function type parameters",
        )?;
        let (return_type, borrowed_return) = if self.take(Kind::Arrow).is_some() {
            let mutable = self.take(Kind::Mut);
            let start = self.current().span;
            let ty = self.type_at(depth, !c_abi)?;
            let borrow = if self.current().kind == Kind::From
                && self.tokens[self.index + 1].kind == Kind::Integer
            {
                self.index += 1;
                let origin = self.current().span;
                self.index += 1;
                let source = self.source[origin.start..origin.end].parse().map_err(|_| {
                    Diagnostic::source("FNG0038", "origin parameter index is out of range", origin)
                })?;
                Some(BorrowReturn {
                    source,
                    mutable: mutable.is_some(),
                })
            } else {
                if let Some(token) = mutable {
                    return Err(Diagnostic::source(
                        "FNG0038",
                        "a `mut` function result requires a positional `from` parameter",
                        token.span,
                    ));
                }
                if ty.is_view() {
                    return Err(Diagnostic::source(
                        "FNG0033",
                        "a view return requires a positional `from` parameter",
                        start,
                    ));
                }
                None
            };
            (ty, borrow)
        } else {
            (Type::Unit, None)
        };
        let id = self.function_types.intern(
            FunctionType {
                c_abi,
                variadic,
                unsafe_to_call,
                parameters,
                return_type,
                borrowed_return,
            },
            span,
        );
        Ok(Type::Function(id))
    }

    fn statement(&mut self, depth: usize) -> Result<Statement, Diagnostic> {
        let token = self.current();
        match token.kind {
            Kind::Let | Kind::Var => {
                self.index += 1;
                let name = self.expect(Kind::Ident, "a binding name")?.span;
                if let Some(from) = self.take(Kind::From) {
                    if token.kind != Kind::Let {
                        return Err(Diagnostic::source(
                            "FNG0038",
                            "a returned borrow binding uses `let`",
                            from.span,
                        ));
                    }
                    return Ok(Statement::BindFrom {
                        name,
                        initializer: self.expression(0)?,
                    });
                }
                let annotation = if self.take(Kind::Colon).is_some() {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect(Kind::Assign, "`=` and a binding initializer")?;
                let initializer = self.expression(0)?;
                Ok(Statement::Bind {
                    name,
                    mutable: token.kind == Kind::Var,
                    annotation,
                    initializer,
                })
            }
            Kind::Unsafe => {
                self.index += 1;
                Ok(Statement::Unsafe(self.block(depth + 1)?.0))
            }
            Kind::Assert => {
                self.index += 1;
                Ok(Statement::Assert(self.expression(0)?))
            }
            Kind::Return => {
                self.index += 1;
                let mutable = self.take(Kind::Mut).is_some();
                let value = if matches!(
                    self.current().kind,
                    Kind::Newline | Kind::CloseBrace | Kind::Eof
                ) {
                    Expression {
                        nodes: vec![ExprNode {
                            kind: ExprKind::Unit,
                            span: token.span,
                        }],
                    }
                } else {
                    self.expression(0)?
                };
                Ok(Statement::Return { value, mutable })
            }
            Kind::If => self.conditional(depth + 1),
            Kind::While => {
                self.index += 1;
                let condition = self.expression(0)?;
                let (body, _) = self.block(depth + 1)?;
                Ok(Statement::While { condition, body })
            }
            Kind::Break => {
                self.index += 1;
                Ok(Statement::Break(token.span))
            }
            Kind::Continue => {
                self.index += 1;
                Ok(Statement::Continue(token.span))
            }
            Kind::Defer | Kind::ErrDefer => {
                self.index += 1;
                let (body, _) = self.block(depth + 1)?;
                Ok(Statement::Cleanup {
                    span: token.span,
                    on_error: token.kind == Kind::ErrDefer,
                    body,
                })
            }
            Kind::Else => Err(Diagnostic::source(
                "FNG0003",
                "`else` must follow the closing brace of an `if` on the same line",
                token.span,
            )),
            _ => {
                let destination = self.expression(0)?;
                let compound = match self.current().kind {
                    Kind::Assign => None,
                    Kind::PlusAssign => Some(BinaryOp::Add),
                    Kind::MinusAssign => Some(BinaryOp::Subtract),
                    Kind::StarAssign => Some(BinaryOp::Multiply),
                    Kind::SlashAssign => Some(BinaryOp::Divide),
                    Kind::PercentAssign => Some(BinaryOp::Remainder),
                    _ => return Ok(Statement::Expression(destination)),
                };
                self.index += 1;
                let value = self.expression(0)?;
                Ok(Statement::Assign {
                    destination,
                    compound,
                    value,
                })
            }
        }
    }

    fn conditional(&mut self, depth: usize) -> Result<Statement, Diagnostic> {
        self.expect(Kind::If, "`if`")?;
        let condition = self.expression(0)?;
        let (on_true, end) = self.block(depth)?;
        if self.current().kind == Kind::Newline
            && let Some(token) = self.tokens[self.index..]
                .iter()
                .find(|token| token.kind != Kind::Newline)
            && token.kind == Kind::Else
        {
            let mut error = Diagnostic::source(
                "FNG0003",
                "`else` must follow the closing brace of an `if` on the same line",
                token.span,
            );
            error.related = Some((end, "preceding if body closes here"));
            error.suggestion =
                Some("Place `else` after this brace on the same line, before any line comment.");
            return Err(error);
        }
        let on_false = if self.take(Kind::Else).is_some() {
            if self.current().kind == Kind::If {
                vec![self.conditional(depth + 1)?]
            } else {
                self.block(depth)?.0
            }
        } else {
            Vec::new()
        };
        Ok(Statement::If {
            condition,
            on_true,
            on_false,
        })
    }

    fn expression(&mut self, depth: usize) -> Result<Expression, Diagnostic> {
        let mut nodes = Vec::new();
        self.binary(&mut nodes, 0, depth)?;
        Ok(Expression { nodes })
    }

    fn binary(
        &mut self,
        nodes: &mut Vec<ExprNode>,
        min_precedence: u8,
        depth: usize,
    ) -> Result<Span, Diagnostic> {
        let mut left = self.cast(nodes, depth)?;
        let mut previous_precedence = None;
        loop {
            let (op, precedence) = match self.current().kind {
                Kind::Or => (Infix::Logic(Logic::Or), 1),
                Kind::And => (Infix::Logic(Logic::And), 2),
                Kind::Equal => (Infix::Compare(Comparison::Equal), 3),
                Kind::NotEqual => (Infix::Compare(Comparison::NotEqual), 3),
                Kind::Less => (Infix::Compare(Comparison::Less), 4),
                Kind::LessEqual => (Infix::Compare(Comparison::LessEqual), 4),
                Kind::Greater => (Infix::Compare(Comparison::Greater), 4),
                Kind::GreaterEqual => (Infix::Compare(Comparison::GreaterEqual), 4),
                Kind::BitOr => (Infix::Bitwise(BitwiseOp::Or), 5),
                Kind::BitXor => (Infix::Bitwise(BitwiseOp::Xor), 6),
                Kind::BitAnd => (Infix::Bitwise(BitwiseOp::And), 7),
                Kind::ShiftLeft => (Infix::Bitwise(BitwiseOp::ShiftLeft), 8),
                Kind::ShiftRight => (Infix::Bitwise(BitwiseOp::ShiftRight), 8),
                Kind::Plus => (Infix::Arithmetic(BinaryOp::Add), 9),
                Kind::Minus => (Infix::Arithmetic(BinaryOp::Subtract), 9),
                Kind::Star => (Infix::Arithmetic(BinaryOp::Multiply), 10),
                Kind::Slash => (Infix::Arithmetic(BinaryOp::Divide), 10),
                Kind::Percent => (Infix::Arithmetic(BinaryOp::Remainder), 10),
                _ => break,
            };
            if precedence < min_precedence {
                break;
            }
            if matches!(op, Infix::Compare(_)) && previous_precedence == Some(precedence) {
                return Err(Diagnostic::source(
                    "FNG0003",
                    "comparison operators of the same precedence require grouping",
                    self.current().span,
                ));
            }
            previous_precedence = Some(precedence);
            self.index += 1;
            if let Infix::Logic(logic) = op {
                nodes.push(ExprNode {
                    kind: ExprKind::BeginLogic(logic),
                    span: left,
                });
            }
            let right = self.binary(nodes, precedence + 1, depth + 1)?;
            left = left.through(right);
            nodes.push(ExprNode {
                kind: match op {
                    Infix::Arithmetic(op) => ExprKind::Binary(op),
                    Infix::Bitwise(op) => ExprKind::Bitwise(op),
                    Infix::Compare(op) => ExprKind::Compare(op),
                    Infix::Logic(_) => ExprKind::EndLogic,
                },
                span: left,
            });
        }
        Ok(left)
    }

    fn cast(&mut self, nodes: &mut Vec<ExprNode>, depth: usize) -> Result<Span, Diagnostic> {
        let mut span = self.prefix(nodes, depth)?;
        while self.take(Kind::As).is_some() {
            let ty = self.value_type()?;
            span = span.through(self.tokens[self.index - 1].span);
            nodes.push(ExprNode {
                kind: ExprKind::Cast(ty),
                span,
            });
        }
        Ok(span)
    }

    fn prefix(&mut self, nodes: &mut Vec<ExprNode>, depth: usize) -> Result<Span, Diagnostic> {
        let token = self.current();
        if depth + self.match_depth >= MAX_EXPRESSION_DEPTH {
            return Err(Diagnostic::source(
                "FNG0014",
                "expression exceeds the bootstrap nesting limit",
                token.span,
            ));
        }
        let kind = match token.kind {
            Kind::Minus => ExprKind::Negate,
            Kind::Not => ExprKind::Not,
            Kind::BitNot => ExprKind::BitNot,
            Kind::Move | Kind::Star => {
                self.index += 1;
                let mut operand = Vec::new();
                let span = token.span.through(self.prefix(&mut operand, depth + 1)?);
                nodes.push(ExprNode {
                    kind: if token.kind == Kind::Move {
                        ExprKind::Move(Expression { nodes: operand })
                    } else {
                        ExprKind::Dereference(Expression { nodes: operand })
                    },
                    span,
                });
                return Ok(span);
            }
            _ => return self.postfix(nodes, depth),
        };
        self.index += 1;
        if token.kind == Kind::Minus
            && self.current().kind == Kind::Integer
            && self.tokens[self.index + 1].kind != Kind::OpenParen
        {
            // Apply the sign before range checking a literal such as -2147483648.
            let integer = self.current();
            self.index += 1;
            let span = token.span.through(integer.span);
            nodes.push(ExprNode {
                kind: ExprKind::Integer {
                    magnitude: integer.span,
                    negative: true,
                },
                span,
            });
            return Ok(span);
        }
        let operand = self.prefix(nodes, depth + 1)?;
        let span = token.span.through(operand);
        nodes.push(ExprNode { kind, span });
        Ok(span)
    }

    fn postfix(&mut self, nodes: &mut Vec<ExprNode>, depth: usize) -> Result<Span, Diagnostic> {
        let first = nodes.len();
        let mut span = self.primary(nodes, depth)?;
        loop {
            if self.take(Kind::Dot).is_some() {
                if self.current().kind == Kind::OpenBrace {
                    span = self.record_initializer(nodes, first, span, depth)?;
                } else {
                    let name = self.expect(Kind::Ident, "a field name")?.span;
                    span = span.through(name);
                    nodes.push(ExprNode {
                        kind: ExprKind::Field(name),
                        span,
                    });
                }
                continue;
            }
            if self.take(Kind::OpenBracket).is_some() {
                let index = self.expression(depth + 1)?;
                let close = self.expect(Kind::CloseBracket, "`]` to close the index")?;
                span = span.through(close.span);
                nodes.push(ExprNode {
                    kind: ExprKind::Index(index),
                    span,
                });
                continue;
            }
            if let Some(question) = self.take(Kind::Question) {
                span = span.through(question.span);
                nodes.push(ExprNode {
                    kind: ExprKind::Propagate,
                    span,
                });
                continue;
            }
            if self.take(Kind::OpenParen).is_none() {
                break;
            }
            let (arguments, end) = self.arguments(depth)?;
            let path = expression_path(&nodes[first..]);
            span = span.through(end);
            let kind = if let Some(mut path) = path {
                let name = path.pop().expect("call has a name");
                nodes.truncate(first);
                ExprKind::Call {
                    qualifier: path,
                    name,
                    arguments,
                }
            } else {
                ExprKind::IndirectCall { arguments }
            };
            nodes.push(ExprNode { kind, span });
        }
        Ok(span)
    }

    fn arguments(&mut self, depth: usize) -> Result<(Vec<Argument>, Span), Diagnostic> {
        let mut arguments = Vec::new();
        while self.current().kind != Kind::CloseParen {
            let marker = self.take(Kind::Mut).map(|token| token.span);
            let value = self.expression(depth + 1)?;
            let mode = if marker.is_some() {
                BorrowMode::Exclusive
            } else if matches!(
                value.nodes.as_slice(),
                [ExprNode {
                    kind: ExprKind::Move(_),
                    ..
                }]
            ) {
                BorrowMode::Move
            } else {
                BorrowMode::Shared
            };
            let span = marker.map_or(value.span(), |mark| mark.through(value.span()));
            arguments.push(Argument { mode, value, span });
            if self.take(Kind::Comma).is_none() {
                break;
            }
        }
        let close = self.expect(Kind::CloseParen, "`)` to close the call")?;
        Ok((arguments, close.span))
    }

    fn record_initializer(
        &mut self,
        nodes: &mut Vec<ExprNode>,
        first: usize,
        span: Span,
        depth: usize,
    ) -> Result<Span, Diagnostic> {
        let path = expression_path(&nodes[first..]).ok_or_else(|| {
            Diagnostic::source("FNG0023", "a struct initializer requires a type name", span)
        })?;
        let id = self.qualified_type(&path)?;
        let (fields, end) = self.brace_list(|parser| {
            let name = parser.expect(Kind::Ident, "a field name")?.span;
            let borrowed = parser.take(Kind::From).is_some();
            if !borrowed {
                parser.expect(Kind::Colon, "`:` or `from` after the field name")?;
            }
            Ok(FieldInitializer {
                name,
                value: parser.expression(depth + 1)?,
                borrowed,
            })
        })?;
        let span = span.through(end);
        nodes.truncate(first);
        nodes.push(ExprNode {
            kind: ExprKind::Record { id, fields },
            span,
        });
        Ok(span)
    }
    fn match_value(&mut self, token: Token, depth: usize) -> Result<(ExprKind, Span), Diagnostic> {
        self.index += 1;
        let scrutinee = self.expression(depth + 1)?;
        self.match_depth += depth + 1;
        let (arms, end) = self.brace_list(Self::match_arm)?;
        self.match_depth -= depth + 1;
        if arms.is_empty() {
            return Err(Diagnostic::source(
                "FNG0031",
                "a match requires at least one arm",
                end,
            ));
        }
        Ok((ExprKind::Match { scrutinee, arms }, token.span.through(end)))
    }

    fn match_arm(&mut self) -> Result<MatchArm, Diagnostic> {
        let first = self.current();
        let pattern = match first.kind {
            Kind::Wildcard => {
                self.index += 1;
                Pattern::Wildcard
            }
            Kind::True | Kind::False => {
                self.index += 1;
                Pattern::Bool(first.kind == Kind::True)
            }
            Kind::Ident | Kind::Ok | Kind::Err => self.case_pattern(first)?,
            _ => {
                return Err(Diagnostic::source(
                    "FNG0031",
                    "expected a match pattern",
                    first.span,
                ));
            }
        };
        let span = first.span.through(self.tokens[self.index - 1].span);
        self.expect(Kind::ArmArrow, "`=>` after a match pattern")?;
        let body = if self.current().kind == Kind::OpenBrace {
            MatchBody::Block(self.block(0)?.0)
        } else {
            MatchBody::Expression(self.expression(0)?)
        };
        Ok(MatchArm {
            pattern,
            body,
            span,
        })
    }

    fn case_pattern(&mut self, first: Token) -> Result<Pattern, Diagnostic> {
        self.index += 1;
        let mut qualifier = if first.kind == Kind::Ident {
            self.type_path(first.span)?
        } else {
            vec![first.span]
        };
        let name = qualifier.pop().expect("pattern has a name");
        let has_payload = self.take(Kind::OpenParen).is_some();
        let mut bindings = Vec::new();
        if has_payload {
            while self.current().kind != Kind::CloseParen {
                bindings.push(if self.take(Kind::Wildcard).is_some() {
                    None
                } else {
                    Some(self.expect(Kind::Ident, "a payload binding or `_`")?.span)
                });
                if self.take(Kind::Comma).is_none() {
                    break;
                }
            }
            self.expect(Kind::CloseParen, "`)` to close the pattern")?;
        }
        Ok(Pattern::Case {
            name,
            qualifier,
            bindings,
            has_payload,
        })
    }

    fn result_constructor(
        &mut self,
        token: Token,
        depth: usize,
    ) -> Result<(ExprKind, Span), Diagnostic> {
        self.index += 1;
        self.expect(Kind::OpenParen, "`(` after a result constructor")?;
        let value = self.expression(depth + 1)?;
        self.take(Kind::Comma);
        let end = self
            .expect(Kind::CloseParen, "`)` to close the result constructor")?
            .span;
        Ok((
            ExprKind::ConstructResult {
                ok: token.kind == Kind::Ok,
                value,
            },
            token.span.through(end),
        ))
    }

    fn array_literal(
        &mut self,
        start: Token,
        depth: usize,
    ) -> Result<(ExprKind, Span), Diagnostic> {
        self.index += 1;
        let mut elements = Vec::new();
        while self.current().kind != Kind::CloseBracket {
            elements.push(self.expression(depth + 1)?);
            if self.take(Kind::Comma).is_none() {
                break;
            }
        }
        let end = self
            .expect(Kind::CloseBracket, "`]` to close the array literal")?
            .span;
        Ok((ExprKind::Array(elements), start.span.through(end)))
    }

    fn primary(&mut self, nodes: &mut Vec<ExprNode>, depth: usize) -> Result<Span, Diagnostic> {
        let token = self.current();
        let (kind, span) = match token.kind {
            Kind::Integer => {
                self.index += 1;
                (
                    ExprKind::Integer {
                        magnitude: token.span,
                        negative: false,
                    },
                    token.span,
                )
            }
            Kind::Float => {
                self.index += 1;
                (ExprKind::Float(token.span), token.span)
            }
            Kind::Character(ch) => {
                self.index += 1;
                (ExprKind::Char(ch), token.span)
            }
            Kind::String => {
                self.index += 1;
                (ExprKind::String(token.span), token.span)
            }
            Kind::OpenBracket => self.array_literal(token, depth)?,
            Kind::Null => {
                self.index += 1;
                (ExprKind::Null, token.span)
            }
            Kind::True | Kind::False => {
                self.index += 1;
                (ExprKind::Bool(token.kind == Kind::True), token.span)
            }
            Kind::Match => self.match_value(token, depth)?,
            Kind::Ok | Kind::Err => self.result_constructor(token, depth)?,
            Kind::Ident => {
                self.index += 1;
                (ExprKind::Name(token.span), token.span)
            }
            Kind::OpenParen => {
                self.index += 1;
                if let Some(close) = self.take(Kind::CloseParen) {
                    (ExprKind::Unit, token.span.through(close.span))
                } else {
                    self.binary(nodes, 0, depth + 1)?;
                    let close = self.expect(Kind::CloseParen, "`)`")?;
                    let span = token.span.through(close.span);
                    nodes.last_mut().expect("group has an expression").span = span;
                    return Ok(span);
                }
            }
            Kind::Reserved => {
                return Err(Diagnostic::source(
                    "FNG0004",
                    "construct is outside the bootstrap subset",
                    token.span,
                ));
            }
            _ => {
                return Err(Diagnostic::source(
                    "FNG0003",
                    "expected an expression",
                    token.span,
                ));
            }
        };
        nodes.push(ExprNode { kind, span });
        Ok(span)
    }

    fn current(&self) -> Token {
        self.tokens[self.index]
    }

    fn take(&mut self, kind: Kind) -> Option<Token> {
        let token = self.current();
        if token.kind == kind {
            self.index += 1;
            Some(token)
        } else {
            None
        }
    }

    fn expect(&mut self, kind: Kind, expected: &str) -> Result<Token, Diagnostic> {
        self.take(kind).ok_or_else(|| {
            Diagnostic::source(
                "FNG0003",
                format!("expected {expected}"),
                self.current().span,
            )
        })
    }

    fn newlines(&mut self) {
        while self.take(Kind::Newline).is_some() {}
    }
}

pub fn import_path(tokens: &[Token]) -> Result<(Vec<Span>, usize), Diagnostic> {
    let mut path = Vec::new();
    let mut index = 0;
    loop {
        let token = tokens[index];
        if token.kind != Kind::Ident {
            return Err(Diagnostic::source(
                "FNG0003",
                "expected a module path component",
                token.span,
            ));
        }
        path.push(token.span);
        index += 1;
        if tokens[index].kind != Kind::Dot {
            break;
        }
        index += 1;
    }
    if !matches!(tokens[index].kind, Kind::Newline | Kind::Eof) {
        return Err(Diagnostic::source(
            "FNG0003",
            "expected a line break after the import path",
            tokens[index].span,
        ));
    }
    Ok((path, index))
}

fn expression_path(nodes: &[ExprNode]) -> Option<Vec<Span>> {
    let [
        ExprNode {
            kind: ExprKind::Name(first),
            ..
        },
        fields @ ..,
    ] = nodes
    else {
        return None;
    };
    let mut path = vec![*first];
    for field in fields {
        let ExprKind::Field(name) = field.kind else {
            return None;
        };
        path.push(name);
    }
    Some(path)
}

fn primitive(name: &str) -> Option<Type> {
    match name {
        "bool" => Some(Type::Bool),
        "char" => Some(Type::Char),
        "f32" => Some(Type::Float(FloatType::F32)),
        "f64" => Some(Type::Float(FloatType::F64)),
        _ => IntegerType::ALL
            .into_iter()
            .find(|ty| ty.name() == name)
            .map(Type::Integer),
    }
}
