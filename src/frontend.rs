mod array;
mod borrow_return;
mod callable;
mod destruction;
mod pointer;
mod stored_borrow;
mod sum;
mod types;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{
    AggregateId, BasicBlock, BinaryOp, BlockId, BorrowResult, BorrowReturn, Callee, Comparison,
    FloatType, Foreign, FunctionId, FunctionIr, FunctionType, Instruction, IntegerType, ModuleId,
    Operation, ParameterType, Place, ProgramIr, Slot, Terminator, Type, Value,
};
use crate::lexer;
use crate::parser::{
    self, Argument, BorrowMode, ExprKind, ExprNode, Expression, FieldInitializer, Function, Logic,
    MatchArm, MatchBody, Module, Parameter, Pattern, Statement,
};
use crate::target::Architecture;

use destruction::OwnedTemporary;
use stored_borrow::StoredField;
use types::{Shape, Types};

pub fn compile<'source>(
    source: &'source str,
    modules: &[Module],
    include_tests: bool,
    architecture: Architecture,
    debug_lines: bool,
) -> Result<ProgramIr<'source>, Diagnostic> {
    let program = parser::parse(source, modules)?;
    let mut types = Types::resolve(source, &program, architecture)?;

    // Collect declarations before checking bodies so forward and recursive calls resolve alike.
    let mut signatures = HashMap::new();
    let mut test_names = HashMap::new();
    let mut selected = Vec::new();
    let mut hooks = vec![None; types.items.len()];
    for function in &program.functions {
        let stored_return = stored_borrow::resolve_return(source, function, &types)?;
        if stored_return.is_none() {
            types.require_no_holder(function.return_type, function.name_span)?;
        }
        for parameter in &function.parameters {
            types.validate_holder_parameter(
                parameter.ty,
                parameter.mode,
                function.foreign.is_some(),
                parameter.name,
            )?;
        }
        if let Some(target) = function.drop_target {
            let id = destruction::hook_target(&types, function.module, target, function.name_span)?;
            if let Some(earlier) = hooks[id].replace(selected.len()) {
                let first: &Function<'_> = selected[earlier];
                let mut error = Diagnostic::source(
                    "FNG0039",
                    "this type already has a destruction hook",
                    function.name_span,
                );
                error.related = Some((first.name_span, "first hook declared here"));
                return Err(error);
            }
            selected.push(function);
            continue;
        }
        if let Some(name) = &function.test_name {
            if let Some(earlier) =
                test_names.insert((function.module, name.as_str()), function.name_span)
            {
                let mut diagnostic = Diagnostic::source(
                    "FNG0034",
                    format!("duplicate test {name:?}"),
                    function.name_span,
                );
                diagnostic.related = Some((earlier, "first declared here"));
                return Err(diagnostic);
            }
            if include_tests {
                selected.push(function);
            }
            continue;
        }
        if intrinsic_name(function.name) {
            return Err(Diagnostic::source(
                "FNG0006",
                "intrinsic names are reserved",
                function.name_span,
            ));
        }
        let key = (function.module, function.name);
        if let Some(&id) = types.names.get(&key) {
            let mut error = Diagnostic::source(
                "FNG0006",
                "top-level name is already used by a type",
                function.name_span,
            );
            error.related = Some((types.items[id].name, "type declared here"));
            return Err(error);
        }
        if modules[function.module].aliases.contains_key(function.name) {
            return Err(Diagnostic::source(
                "FNG0035",
                "function name conflicts with an import alias",
                function.name_span,
            ));
        }
        if function.public {
            types.require_public(function.return_type, function.name_span)?;
            for parameter in &function.parameters {
                types.require_public(parameter.ty, parameter.name)?;
            }
        }
        let id = selected.len();
        selected.push(function);
        let signature = Signature {
            id,
            public: function.public,
            foreign: function.foreign,
            variadic: function.variadic,
            declaration: function.name_span,
            parameters: &function.parameters,
            return_type: function.return_type,
            borrowed_return: borrow_return::resolve(source, function)?,
            stored_return,
            unsafe_to_call: function.unsafe_to_call,
        };
        if let Some(earlier) = signatures.insert(key, signature) {
            let mut diagnostic = Diagnostic::source(
                "FNG0006",
                format!("duplicate function `{}`", function.name),
                function.name_span,
            );
            diagnostic.related = Some((earlier.declaration, "first declared here"));
            return Err(diagnostic);
        }
    }

    for item in &program.aggregates {
        let name = &source[item.name.start..item.name.end];
        if modules[item.module].aliases.contains_key(name) {
            return Err(Diagnostic::source(
                "FNG0035",
                "type name conflicts with an import alias",
                item.name,
            ));
        }
    }
    types.resolve_destruction(hooks);
    let functions = selected
        .into_iter()
        .enumerate()
        .map(|(id, function)| {
            Lowerer::new(source, &signatures, &types, modules, debug_lines).function(id, function)
        })
        .collect::<Result<Vec<_>, _>>()?;
    validate_symbols(&functions)?;
    let aggregates = types.items.into_iter().map(|item| item.ir).collect();
    let program = ProgramIr {
        architecture,
        functions,
        aggregates,
        aggregate_drops: types.aggregate_drops,
        aggregate_layouts: types.layouts,
        arrays: types.arrays.into_inner().types,
        pointers: types.pointers.into_inner().types,
        function_types: types.function_types.into_inner().types,
    };
    crate::ir::verify(&program).map_err(|message| Diagnostic::driver("FNG0108", message, 3))?;
    Ok(program)
}

fn validate_symbols(functions: &[FunctionIr<'_>]) -> Result<(), Diagnostic> {
    let mut symbols: HashMap<&str, &FunctionIr<'_>> = HashMap::new();
    for function in functions {
        if let Some(old) = symbols.get(function.symbol.as_str()) {
            let compatible = old.foreign.is_some()
                && function.foreign.is_some()
                && (old.foreign == Some(Foreign::Import)
                    || function.foreign == Some(Foreign::Import))
                && old.variadic == function.variadic
                && old.return_type == function.return_type
                && old.parameter_types == function.parameter_types;
            if !compatible {
                let mut error = Diagnostic::source(
                    "FNG0037",
                    format!(
                        "conflicting declarations of native symbol `{}`",
                        function.symbol
                    ),
                    function.name_span,
                );
                error.related = Some((old.name_span, "earlier symbol declared here"));
                return Err(error);
            }
            if old.foreign == Some(Foreign::Definition) {
                continue;
            }
        }
        symbols.insert(&function.symbol, function);
    }
    Ok(())
}

struct TemporaryPlace {
    ty: Type,
    place: Option<Place>,
    value: Option<Value>,
}

#[derive(Clone, Copy)]
struct Signature<'ast> {
    id: FunctionId,
    public: bool,
    foreign: Option<Foreign>,
    variadic: bool,
    declaration: Span,
    parameters: &'ast [Parameter],
    return_type: Type,
    borrowed_return: Option<BorrowReturn>,
    stored_return: Option<usize>,
    unsafe_to_call: bool,
}

#[derive(Clone, Copy)]
struct Local {
    root: usize,
    // A lexical access path can use the parent loans through this stack position.
    authority: Option<usize>,
    declaration: Span,
    kind: BindingKind,
    ty: Type,
    place: Option<Place>,
}

#[derive(Clone, Copy)]
enum BindingKind {
    Let,
    Var,
    SharedParameter,
    MutParameter,
    MoveParameter,
    ReturnedBorrow { mutable: bool },
    StoredBorrow,
    Raw { mutable: bool, copy: bool },
}

impl BindingKind {
    fn is_mutable(self) -> bool {
        matches!(
            self,
            Self::Var
                | Self::MutParameter
                | Self::Raw { mutable: true, .. }
                | Self::ReturnedBorrow { mutable: true }
        )
    }

    fn immutable_description(self) -> (&'static str, &'static str) {
        match self {
            Self::SharedParameter => ("read-only parameter", "parameter declared here"),
            Self::MoveParameter => ("immutable move parameter", "parameter declared here"),
            Self::Let => ("immutable binding", "declared with let"),
            Self::ReturnedBorrow { mutable: false } => {
                ("shared returned borrow", "borrow bound here")
            }
            Self::StoredBorrow => ("shared stored borrow", "borrow initialized here"),
            Self::Raw { .. } => ("place through a const pointer", "dereferenced here"),
            _ => unreachable!("expected an immutable binding"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoanKind {
    Shared,
    Exclusive,
    Assignment,
}

#[derive(Clone, Copy)]
struct Loan {
    kind: LoanKind,
    span: Span,
    lifetime: LoanLifetime,
    from_cleanup: bool,
}

#[derive(Clone, Copy)]
enum LoanLifetime {
    Expression(usize),
    Lexical(usize),
    Stored(usize),
    Returned,
}

#[derive(Clone, Copy)]
struct LoanFilter {
    expressions_before: usize,
    scopes_through: usize,
}

impl LoanFilter {
    fn allows(self, loan: &Loan) -> bool {
        loan.from_cleanup
            || match loan.lifetime {
                LoanLifetime::Expression(depth) => depth < self.expressions_before,
                LoanLifetime::Lexical(depth) => depth <= self.scopes_through,
                LoanLifetime::Returned | LoanLifetime::Stored(_) => true,
            }
    }
}

#[derive(Default)]
struct PendingBlock {
    instructions: Vec<Instruction>,
    terminator: Option<Terminator>,
    instruction_spans: Vec<Option<Span>>,
    terminator_span: Option<Span>,
}

struct LogicalBranch {
    skipped: Option<BlockId>,
    skipped_value: bool,
    result_slot: Option<Slot>,
    skipped_moves: Option<Moves>,
}

type Moves = BTreeMap<usize, Span>;

struct LoopTargets {
    header: Option<BlockId>,
    exit: Option<BlockId>,
    outer_roots: usize,
    entry_moves: Moves,
    exit_moves: Option<Moves>,
    scope_start: usize,
}

#[derive(Default)]
struct Scope<'source, 'ast> {
    locals: HashMap<&'source str, Local>,
    actions: Vec<ScopeAction<'source, 'ast>>,
}

fn intrinsic_name(name: &str) -> bool {
    matches!(
        name,
        "len"
            | "slice"
            | "addr"
            | "addr_mut"
            | "offset_ptr"
            | "__fang_stdout"
            | "__fang_map"
            | "__fang_unmap"
            | "__fang_monotonic"
    )
}

fn is_projection(node: &ExprNode) -> bool {
    matches!(node.kind, ExprKind::Field(_) | ExprKind::Index(_))
}

#[derive(Clone)]
struct Cleanup<'source, 'ast> {
    body: &'ast [Statement],
    on_error: bool,
    span: Span,
    captures: HashMap<&'source str, Local>,
    in_unsafe: bool,
}

enum ScopeAction<'source, 'ast> {
    Cleanup(Cleanup<'source, 'ast>),
    ReleaseStored(usize),
    Destroy {
        place: Place,
        ty: Type,
        binding: Option<usize>,
    },
}

struct CleanupContext<'source> {
    outer_roots: usize,
    check_capture_liveness: bool,
    captures: HashMap<&'source str, Local>,
}

struct Lowerer<'source, 'signatures> {
    source: &'source str,
    signatures: &'signatures HashMap<(ModuleId, &'source str), Signature<'signatures>>,
    types: &'signatures Types<'source>,
    programs: &'signatures [Module],
    module: ModuleId,
    debug_lines: bool,
    statement_span: Option<Span>,
    scopes: Vec<Scope<'source, 'signatures>>,
    in_cleanup: Option<CleanupContext<'source>>,
    // A root can have an active loan even when its type is unit and has no storage.
    loans: Vec<Vec<Loan>>,
    loan_filter: Option<LoanFilter>,
    loan_roots: Vec<usize>,
    stored_fields: HashMap<usize, Vec<(usize, StoredField)>>,
    released_holders: Vec<usize>,
    moves: Moves,
    slots: Vec<Type>,
    owned_temporaries: Vec<OwnedTemporary>,
    temporary_flags: Vec<Slot>,
    blocks: Vec<PendingBlock>,
    // None means there is no reachable continuation. Its source is still checked.
    current: Option<BlockId>,
    loops: Vec<LoopTargets>,
    next_temporary: usize,
    return_type: Type,
    borrowed_return: Option<BorrowReturn>,
    stored_return: Option<usize>,
    in_test: bool,
    in_unsafe: bool,
}

impl<'source, 'signatures> Lowerer<'source, 'signatures> {
    fn new(
        source: &'source str,
        signatures: &'signatures HashMap<(ModuleId, &'source str), Signature<'signatures>>,
        types: &'signatures Types<'source>,
        programs: &'signatures [Module],
        debug_lines: bool,
    ) -> Self {
        Self {
            source,
            signatures,
            types,
            programs,
            module: 0,
            debug_lines,
            statement_span: None,
            scopes: vec![Scope::default()],
            in_cleanup: None,
            loans: Vec::new(),
            loan_filter: None,
            loan_roots: Vec::new(),
            stored_fields: HashMap::new(),
            released_holders: Vec::new(),
            moves: Moves::new(),
            slots: Vec::new(),
            owned_temporaries: Vec::new(),
            temporary_flags: Vec::new(),
            blocks: vec![PendingBlock::default()],
            current: Some(0),
            loops: Vec::new(),
            next_temporary: 0,
            return_type: Type::Unit,
            borrowed_return: None,
            stored_return: None,
            in_test: false,
            in_unsafe: false,
        }
    }

    fn function(
        mut self,
        id: FunctionId,
        function: &'signatures Function<'source>,
    ) -> Result<FunctionIr<'source>, Diagnostic> {
        self.return_type = function.return_type;
        if let Some(signature) = self.signatures.get(&(function.module, function.name)) {
            self.borrowed_return = signature.borrowed_return;
            self.stored_return = signature.stored_return;
        }
        self.module = function.module;
        self.in_test = function.test_name.is_some();
        if function.foreign.is_some() {
            self.validate_c_signature(function)?;
        }
        for (index, parameter) in function.parameters.iter().enumerate() {
            let spelling = self.fresh_name(parameter.name)?;
            let kind = match parameter.mode {
                BorrowMode::Shared => BindingKind::SharedParameter,
                BorrowMode::Exclusive => BindingKind::MutParameter,
                BorrowMode::Move => {
                    if self.is_copy(parameter.ty) {
                        return Err(Diagnostic::source(
                            "FNG0026",
                            "a `move` parameter requires a move-only type",
                            parameter.name,
                        ));
                    }
                    BindingKind::MoveParameter
                }
            };
            let (kind, place) = if function.foreign == Some(Foreign::Definition) {
                (
                    BindingKind::Let,
                    self.materialize(Value::Incoming {
                        index,
                        ty: parameter.ty,
                    }),
                )
            } else {
                (
                    kind,
                    (parameter.ty != Type::Unit).then_some(Place::Parameter(index)),
                )
            };
            self.declare(spelling, parameter.name, kind, parameter.ty, place);
            if self.types.stores_borrows(parameter.ty) {
                self.bind_holder_parameter(spelling);
            }
        }
        if function.foreign == Some(Foreign::Import) {
            self.blocks.clear();
        } else {
            self.statements(&function.body, function.return_type)?;
        }
        if function.foreign != Some(Foreign::Import) && self.current.is_some() {
            if function.return_type != Type::Unit || self.borrowed_return.is_some() {
                return Err(Diagnostic::source(
                    "FNG0005",
                    format!(
                        "`{}` function requires a return value on every reachable path",
                        self.type_name(function.return_type)
                    ),
                    function.end_span,
                ));
            }
            self.emit_exit(Value::Unit, false)?;
        }
        if let Some(entry) = self.blocks.first_mut() {
            if self.debug_lines {
                entry
                    .instruction_spans
                    .splice(0..0, std::iter::repeat_n(None, self.temporary_flags.len()));
            }
            entry.instructions.splice(
                0..0,
                self.temporary_flags
                    .into_iter()
                    .map(|slot| Instruction::Store {
                        place: Place::Slot(slot),
                        value: Value::Bool(false),
                    }),
            );
        }
        Ok(FunctionIr {
            name: function.name,
            name_span: function.name_span,
            symbol: if function.foreign.is_some() {
                function.name.to_owned()
            } else if function.drop_target.is_some() {
                format!("fang.drop.hook.{id}")
            } else if self.in_test {
                format!("fang.test.{id}")
            } else if function.module == 0 {
                format!("fang_{}", function.name)
            } else {
                format!("fang.m{}.{}", function.module, function.name)
            },
            module: function.module,
            test_name: function.test_name.clone(),
            foreign: function.foreign,
            variadic: function.variadic,
            parameter_types: function
                .parameters
                .iter()
                .map(|parameter| parameter.ty)
                .collect(),
            parameter_modes: function
                .parameters
                .iter()
                .map(|parameter| parameter.mode)
                .collect(),
            return_type: function.return_type,
            borrowed_return: self.borrowed_return,
            unsafe_to_call: function.unsafe_to_call,
            slots: self.slots,
            temporary_count: self.next_temporary,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    instructions: block.instructions,
                    terminator: block.terminator.expect("each emitted block is terminated"),
                    instruction_spans: block.instruction_spans,
                    terminator_span: block.terminator_span,
                })
                .collect(),
        })
    }

    fn scope(
        &mut self,
        statements: &'signatures [Statement],
        return_type: Type,
    ) -> Result<(), Diagnostic> {
        let outer_roots = self.loans.len();
        let loan_checkpoint = self.loan_roots.len();
        let level = self.scopes.len();
        self.scopes.push(Scope::default());
        self.statements(statements, return_type)?;
        self.cleanups_from(level, false, false)?;
        self.release_loans(loan_checkpoint);
        self.scopes.pop();
        self.moves.split_off(&outer_roots);
        Ok(())
    }

    fn statements(
        &mut self,
        statements: &'signatures [Statement],
        return_type: Type,
    ) -> Result<(), Diagnostic> {
        statements.iter().try_for_each(|statement| {
            let checkpoint = self.owned_temporaries.len();
            let previous = self.statement_span;
            if self.debug_lines {
                self.statement_span = match statement {
                    Statement::Bind { name, .. }
                    | Statement::BindFrom { name, .. }
                    | Statement::Break(name)
                    | Statement::Continue(name)
                    | Statement::Cleanup { span: name, .. } => Some(*name),
                    Statement::Assign { destination, .. } => Some(destination.span()),
                    Statement::If { condition, .. }
                    | Statement::While { condition, .. }
                    | Statement::Return {
                        value: condition, ..
                    }
                    | Statement::Assert(condition)
                    | Statement::Expression(condition) => Some(condition.span()),
                    Statement::Unsafe(_) => previous,
                };
            }
            self.statement(statement, return_type)?;
            self.finish_temporaries(checkpoint);
            self.statement_span = previous;
            Ok(())
        })
    }

    fn statement(
        &mut self,
        statement: &'signatures Statement,
        return_type: Type,
    ) -> Result<(), Diagnostic> {
        match statement {
            Statement::Bind {
                name,
                mutable,
                annotation,
                initializer,
            } => self.bind(*name, *mutable, *annotation, initializer),
            Statement::BindFrom { name, initializer } => self.bind_from(*name, initializer),
            Statement::Assign {
                destination,
                compound,
                value,
            } => self.assign(destination, *compound, value),
            Statement::If {
                condition,
                on_true,
                on_false,
            } => self.conditional(condition, on_true, on_false, return_type),
            Statement::While { condition, body } => self.while_loop(condition, body, return_type),
            Statement::Break(span) | Statement::Continue(span) => {
                self.reject_in_cleanup(*span, "loop transfer")?;
                self.loop_jump(*span, matches!(statement, Statement::Break(_)))
            }
            Statement::Cleanup {
                span,
                on_error,
                body,
            } => self.register_cleanup(*span, *on_error, body),
            Statement::Assert(expression) => self.assertion(expression),
            Statement::Unsafe(body) => {
                let previous = std::mem::replace(&mut self.in_unsafe, true);
                let checked = self.scope(body, return_type);
                self.in_unsafe = previous;
                checked
            }
            Statement::Return {
                value: expression,
                mutable,
            } => {
                self.reject_in_cleanup(expression.span(), "return")?;
                if let Some(borrow) = self.borrowed_return {
                    return self.return_borrow(expression, *mutable, borrow);
                }
                if *mutable {
                    return Err(Diagnostic::source(
                        "FNG0038",
                        "`return mut` requires a mutable borrowed return type",
                        expression.span(),
                    ));
                }
                if let Some(origin) = self.stored_return {
                    return self.return_holder(expression, origin);
                }
                let value = self.expression(expression, Some(return_type))?;
                if value.ty() != return_type {
                    let message = match (return_type, value.ty()) {
                        (Type::Unit, Type::I32) => "unit function cannot return an integer".into(),
                        (Type::I32, Type::Unit) => {
                            "expected an i32 return value, found unit".into()
                        }
                        (expected, actual) => format!(
                            "expected a return value of type `{}`, found `{}`",
                            self.type_name(expected),
                            self.type_name(actual),
                        ),
                    };
                    return Err(Diagnostic::source("FNG0005", message, expression.span()));
                }
                self.finish_return(value)
            }
            Statement::Expression(expression) => {
                if self.expression(expression, None)?.ty() != Type::Unit {
                    return Err(Diagnostic::source(
                        "FNG0013",
                        "an expression statement must have unit type",
                        expression.span(),
                    ));
                }
                Ok(())
            }
        }
    }

    fn assertion(&mut self, expression: &'signatures Expression) -> Result<(), Diagnostic> {
        if !self.in_test {
            return Err(Diagnostic::source(
                "FNG0034",
                "`assert` is only allowed in a test",
                expression.span(),
            ));
        }
        let condition = self.expression(expression, Some(Type::Bool))?;
        self.require_type(condition, Type::Bool, expression.span())?;
        let success = self.temporary();
        self.emit(Instruction::Assert { condition, success });
        Ok(())
    }

    fn conditional(
        &mut self,
        condition: &'signatures Expression,
        on_true: &'signatures [Statement],
        on_false: &'signatures [Statement],
        return_type: Type,
    ) -> Result<(), Diagnostic> {
        let test = self.condition(condition)?;
        let (true_block, false_block) = self.split(test);
        let before = self.moves.clone();
        self.current = true_block;
        self.scope(on_true, return_type)?;
        let true_end = self.current;
        let true_moves = std::mem::replace(&mut self.moves, before);
        self.current = false_block;
        self.scope(on_false, return_type)?;
        self.join_moves(true_end, true_moves, condition.span())?;
        self.current = self.join(true_end, self.current);
        Ok(())
    }

    fn condition(&mut self, condition: &'signatures Expression) -> Result<Value, Diagnostic> {
        let checkpoint = self.owned_temporaries.len();
        let value = self.expression(condition, Some(Type::Bool))?;
        self.require_type(value, Type::Bool, condition.span())?;
        self.finish_temporaries(checkpoint);
        Ok(value)
    }

    fn reject_in_cleanup(&self, span: Span, action: &str) -> Result<(), Diagnostic> {
        if self.in_cleanup.is_some() {
            return Err(Diagnostic::source(
                "FNG0029",
                format!("cleanup cannot perform {action}"),
                span,
            ));
        }
        Ok(())
    }

    fn register_cleanup(
        &mut self,
        span: Span,
        on_error: bool,
        body: &'signatures [Statement],
    ) -> Result<(), Diagnostic> {
        self.reject_in_cleanup(span, "another cleanup registration")?;
        let registration = self.current.take();
        self.in_cleanup = Some(CleanupContext {
            outer_roots: self.loans.len(),
            check_capture_liveness: registration.is_some(),
            captures: HashMap::new(),
        });
        let checked = self.scope(body, Type::Unit);
        let context = self.in_cleanup.take().expect("checking a cleanup");
        self.current = registration;
        checked?;
        if self.current.is_some() {
            self.scopes
                .last_mut()
                .expect("cleanup is inside a scope")
                .actions
                .push(ScopeAction::Cleanup(Cleanup {
                    body,
                    on_error,
                    span,
                    captures: context.captures,
                    in_unsafe: self.in_unsafe,
                }));
        }
        Ok(())
    }

    fn cleanups_from(
        &mut self,
        depth: usize,
        on_error: bool,
        early_exit: bool,
    ) -> Result<(), Diagnostic> {
        let checkpoint = self.released_holders.len();
        let result = self.lower_cleanups(depth, on_error, early_exit);
        self.released_holders.truncate(checkpoint);
        result
    }

    fn lower_cleanups(
        &mut self,
        depth: usize,
        on_error: bool,
        early_exit: bool,
    ) -> Result<(), Diagnostic> {
        for level in (depth..self.scopes.len()).rev() {
            if early_exit {
                self.destroy_temporaries_in(level);
            }
            for index in (0..self.scopes[level].actions.len()).rev() {
                if self.current.is_none() {
                    return Ok(());
                }
                let cleanup = match &self.scopes[level].actions[index] {
                    ScopeAction::Cleanup(cleanup) => cleanup,
                    ScopeAction::ReleaseStored(holder) => {
                        self.released_holders.push(*holder);
                        continue;
                    }
                    ScopeAction::Destroy { place, ty, binding } => {
                        if binding.is_none_or(|root| !self.moves.contains_key(&root)) {
                            self.emit(Instruction::Destroy {
                                place: *place,
                                ty: *ty,
                            });
                        }
                        continue;
                    }
                };
                if on_error || !cleanup.on_error {
                    let before = self.loan_filter;
                    if early_exit {
                        self.loan_filter = Some(LoanFilter {
                            expressions_before: depth,
                            scopes_through: level,
                        });
                    }
                    let result = self.run_cleanup(cleanup.clone());
                    self.loan_filter = before;
                    result?;
                }
            }
        }
        Ok(())
    }

    fn run_cleanup(&mut self, cleanup: Cleanup<'source, 'signatures>) -> Result<(), Diagnostic> {
        let scopes = std::mem::replace(
            &mut self.scopes,
            vec![Scope {
                locals: cleanup.captures,
                actions: Vec::new(),
            }],
        );
        self.in_cleanup = Some(CleanupContext {
            outer_roots: self.loans.len(),
            check_capture_liveness: false,
            captures: HashMap::new(),
        });
        let previous = std::mem::replace(&mut self.in_unsafe, cleanup.in_unsafe);
        let result = self.scope(cleanup.body, Type::Unit);
        self.in_unsafe = previous;
        self.in_cleanup = None;
        self.scopes = scopes;
        result
    }

    fn emit_exit(&mut self, value: Value, on_error: bool) -> Result<(), Diagnostic> {
        self.transfer_temporary(value);
        self.emit_exit_with(Terminator::Return(value), on_error)
    }

    fn emit_exit_with(&mut self, terminator: Terminator, on_error: bool) -> Result<(), Diagnostic> {
        if self.current.is_some() {
            self.cleanups_from(0, on_error, true)?;
            if let Some(block) = self.current.take() {
                self.terminate(block, terminator);
            }
        }
        Ok(())
    }

    fn while_loop(
        &mut self,
        condition: &'signatures Expression,
        body: &'signatures [Statement],
        return_type: Type,
    ) -> Result<(), Diagnostic> {
        let header = self.current.map(|entry| {
            // Keep the condition distinct from any code preceding the loop.
            let header = self.new_block();
            self.terminate(entry, Terminator::Jump(header));
            header
        });
        self.current = header;
        let entry_moves = self.moves.clone();
        let test = self.condition(condition)?;
        require_same_moves(
            &entry_moves,
            &self.moves,
            self.loans.len(),
            condition.span(),
            "a loop condition must preserve ownership of outer bindings",
        )?;
        let (body_entry, exit) = self.split(test);

        self.loops.push(LoopTargets {
            header,
            exit,
            outer_roots: self.loans.len(),
            entry_moves,
            exit_moves: exit.map(|_| self.moves.clone()),
            scope_start: self.scopes.len(),
        });
        self.current = body_entry;
        let result = self.scope(body, return_type);
        let targets = self.loops.pop().expect("loop targets were pushed");
        result?;

        if let Some(body_end) = self.current {
            require_same_moves(
                &targets.entry_moves,
                &self.moves,
                targets.outer_roots,
                condition.span(),
                "a loop back edge must preserve ownership of outer bindings",
            )?;
            let header = header.expect("reachable loop body has a header");
            self.terminate(body_end, Terminator::Jump(header));
        }
        self.current = targets.exit;
        self.moves = targets.exit_moves.unwrap_or(targets.entry_moves);
        Ok(())
    }

    fn loop_jump(&mut self, span: Span, is_break: bool) -> Result<(), Diagnostic> {
        let scope_start = self
            .loops
            .last()
            .map(|targets| targets.scope_start)
            .ok_or_else(|| {
                let keyword = if is_break { "break" } else { "continue" };
                Diagnostic::source(
                    "FNG0016",
                    format!("`{keyword}` requires an enclosing loop"),
                    span,
                )
            })?;
        self.cleanups_from(scope_start, false, true)?;
        let targets = self.loops.last_mut().expect("loop is active");
        if let Some(block) = self.current.take() {
            let target = if is_break {
                if let Some(exit) = targets.exit {
                    require_same_moves(
                        targets
                            .exit_moves
                            .as_ref()
                            .expect("exit has ownership state"),
                        &self.moves,
                        targets.outer_roots,
                        span,
                        "loop exits must agree on ownership of outer bindings",
                    )?;
                    exit
                } else {
                    // A constant-true loop gets an exit only when a break can reach it.
                    targets.exit_moves = Some(
                        self.moves
                            .range(..targets.outer_roots)
                            .map(|(&root, &span)| (root, span))
                            .collect(),
                    );
                    let exit = self.new_block();
                    self.loops.last_mut().expect("inside a loop").exit = Some(exit);
                    exit
                }
            } else {
                require_same_moves(
                    &targets.entry_moves,
                    &self.moves,
                    targets.outer_roots,
                    span,
                    "`continue` must preserve ownership of outer bindings",
                )?;
                targets
                    .header
                    .expect("reachable continue has a loop header")
            };
            self.terminate(block, Terminator::Jump(target));
        }
        Ok(())
    }

    fn bind(
        &mut self,
        name: Span,
        mutable: bool,
        annotation: Option<Type>,
        initializer: &'signatures Expression,
    ) -> Result<(), Diagnostic> {
        let spelling = self.fresh_name(name)?;
        if let Some(binding) = self.stored_binding(spelling, name, mutable, annotation, initializer)
        {
            return binding;
        }
        let value = self.expression(initializer, annotation)?;
        let ty = value.ty();
        if let Some(expected) = annotation {
            self.require_type(value, expected, initializer.span())?;
        }
        self.transfer_temporary(value);
        let place = self.materialize(value);
        let kind = if mutable {
            BindingKind::Var
        } else {
            BindingKind::Let
        };
        self.declare(spelling, name, kind, ty, place);
        Ok(())
    }

    fn assign(
        &mut self,
        destination: &'signatures Expression,
        compound: Option<BinaryOp>,
        expression: &'signatures Expression,
    ) -> Result<(), Diagnostic> {
        let Some((name, local)) = self.named_place(&destination.nodes)? else {
            return Err(Diagnostic::source(
                "FNG0012",
                "assignment requires a place as its destination",
                destination.span(),
            ));
        };
        self.require_raw_access(local, destination.span())?;
        let whole = matches!(
            destination.nodes.as_slice(),
            [ExprNode {
                kind: ExprKind::Name(_),
                ..
            }]
        );
        if !whole || compound.is_some() {
            self.check_live(local, destination.span())?;
        }
        if !local.kind.is_mutable() {
            let (description, label) = local.kind.immutable_description();
            let spelling = self.text(name);
            let mut error = Diagnostic::source(
                "FNG0011",
                format!("cannot assign to {description} `{spelling}`"),
                destination.span(),
            );
            error.related = Some((local.declaration, label));
            return Err(error);
        }
        let checkpoint = self.loan_roots.len();
        self.borrow(local, LoanKind::Assignment, destination.span())?;
        let result = (|| {
            if let Some(op) = compound {
                let left = self.read(local);
                self.require_numeric(left, destination.span())?;
                let right = self.expression(expression, Some(left.ty()))?;
                self.require_type(right, left.ty(), expression.span())?;
                self.arithmetic(op, left, right, expression.span())
            } else {
                let value = self.expression(expression, Some(local.ty))?;
                self.require_type(value, local.ty, expression.span())?;
                Ok(value)
            }
        })();
        self.release_loans(checkpoint);
        let value = result?;
        self.transfer_temporary(value);
        if local.ty != Type::Unit
            && let Some(place) = local.place
        {
            if !self.moves.contains_key(&local.root) && self.types.requires_drop(local.ty) {
                self.emit(Instruction::Destroy {
                    place,
                    ty: local.ty,
                });
            }
            self.emit(Instruction::Store { place, value });
        }
        if whole && self.current.is_some() {
            self.moves.remove(&local.root);
        }
        Ok(())
    }

    fn expression(
        &mut self,
        expression: &'signatures Expression,
        expected: Option<Type>,
    ) -> Result<Value, Diagnostic> {
        self.expression_nodes(&expression.nodes, expected)
    }

    fn expression_nodes(
        &mut self,
        expression: &'signatures [ExprNode],
        expected: Option<Type>,
    ) -> Result<Value, Diagnostic> {
        let hints = self.type_hints(expression, expected);
        let mut stack: Vec<(Value, Span)> = Vec::new();
        let mut logical = Vec::new();
        let mut nodes = expression.iter().enumerate().peekable();
        while let Some((index, node)) = nodes.next() {
            match node.kind {
                ExprKind::Call {
                    ref qualifier,
                    name,
                    ref arguments,
                } => {
                    let value = if qualifier.is_empty() {
                        self.call(self.module, name, arguments, node.span)?
                    } else {
                        self.qualified_call(qualifier, name, arguments, node.span)?
                    };
                    stack.push((value, node.span));
                }
                ExprKind::IndirectCall { ref arguments } => {
                    let (callee, _) = stack.pop().expect("the call has a callee");
                    stack.push((self.indirect_call(callee, arguments, node.span)?, node.span));
                }
                ExprKind::Array(ref elements) => {
                    stack.push((
                        self.array_value(elements, hints[index].ty, node.span)?,
                        node.span,
                    ));
                }
                ExprKind::Record { id, ref fields } => {
                    stack.push((self.record_value(id, fields, node.span, None)?, node.span));
                }
                ExprKind::Move(ref operand) => {
                    stack.push((
                        self.move_value(operand, hints[index].ty, node.span)?,
                        node.span,
                    ));
                }
                ExprKind::Dereference(ref operand) => {
                    let local = self.raw_place(operand, node.span)?;
                    let mut span = node.span;
                    let value = self.read_place_projection(local, &mut span, &mut nodes)?;
                    stack.push((value, span));
                }
                ExprKind::ConstructResult { ok, ref value } => {
                    stack.push((
                        self.construct_result(ok, value, hints[index].ty, node.span)?,
                        node.span,
                    ));
                }
                ExprKind::Match {
                    ref scrutinee,
                    ref arms,
                } => {
                    stack.push((
                        self.match_value(scrutinee, arms, hints[index].ty, node.span)?,
                        node.span,
                    ));
                }
                _ => self.expression_step(
                    node,
                    hints[index].ty,
                    &mut nodes,
                    &mut stack,
                    &mut logical,
                )?,
            }
        }
        debug_assert_eq!(stack.len(), 1);
        debug_assert!(logical.is_empty());
        Ok(stack.pop().expect("expression has a value").0)
    }

    // Keep ordinary operand checking off the stack when lowering nested calls.
    fn expression_step(
        &mut self,
        node: &'signatures ExprNode,
        hint: Option<Type>,
        nodes: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'signatures ExprNode)>>,
        stack: &mut Vec<(Value, Span)>,
        logical: &mut Vec<LogicalBranch>,
    ) -> Result<(), Diagnostic> {
        let mut span = node.span;
        let value = match node.kind {
            ExprKind::Null => self.null(hint, span)?,
            ExprKind::Unit => Value::Unit,
            ExprKind::Bool(value) => Value::Bool(value),
            ExprKind::Char(value) => Value::Char(value),
            ExprKind::Name(name) => self.read_projection(name, &mut span, nodes)?,
            ExprKind::Propagate => {
                let (value, _) = stack.pop().expect("propagation has an operand");
                self.propagate(value, node.span)?
            }
            ExprKind::Field(_) | ExprKind::Index(_) => {
                let (base, _) = stack.pop().expect("projection has a base");
                self.extract_projection(base, node, &mut span, nodes)?
            }
            ExprKind::String(_) => {
                return Err(Diagnostic::source(
                    "FNG0033",
                    "use a string literal directly with a `str` parameter or `len`",
                    span,
                ));
            }
            ExprKind::Record { .. }
            | ExprKind::Array(_)
            | ExprKind::Dereference(_)
            | ExprKind::Move(_)
            | ExprKind::Call { .. }
            | ExprKind::IndirectCall { .. }
            | ExprKind::ConstructResult { .. }
            | ExprKind::Match { .. } => {
                unreachable!("handled by the expression loop")
            }
            ExprKind::Integer {
                magnitude,
                negative,
            } => self.integer_literal(magnitude, negative, hint, node.span)?,
            ExprKind::Float(literal) => self.float_literal(literal, hint)?,
            ExprKind::Negate => {
                let (value, span) = stack.pop().expect("negation has an operand");
                self.negate(value, span)?
            }
            ExprKind::Cast(target) => {
                let (value, span) = stack.pop().expect("cast has an operand");
                self.cast(value, target, span, node.span)?
            }
            ExprKind::Not => self.logical_not(stack.pop().expect("not has an operand"))?,
            ExprKind::Binary(op) => {
                let right = stack.pop().expect("binary operator has a right operand");
                let left = stack.pop().expect("binary operator has a left operand");
                self.binary(op, left, right, span)?
            }
            ExprKind::Bitwise(op) => {
                let (right, right_span) = stack.pop().expect("bit operation has a right operand");
                let (left, left_span) = stack.pop().expect("bit operation has a left operand");
                let ty = self.bit_operand(left, left_span)?;
                self.require_type(right, ty, right_span)?;
                self.compute(ty, Operation::Bitwise { op, left, right })
            }
            ExprKind::BitNot => {
                let (value, span) = stack.pop().expect("bit complement has an operand");
                let ty = self.bit_operand(value, span)?;
                self.compute(ty, Operation::BitNot(value))
            }
            ExprKind::Compare(op) => {
                let right = stack.pop().expect("comparison has a right operand");
                let left = stack.pop().expect("comparison has a left operand");
                self.compare(op, left, right)?
            }
            ExprKind::BeginLogic(logic) => {
                let (left, span) = stack.pop().expect("logical operator has a left operand");
                self.require_type(left, Type::Bool, span)?;
                logical.push(self.begin_logic(logic, left));
                return Ok(());
            }
            ExprKind::EndLogic => {
                let (right, span) = stack.pop().expect("logical operator has a right operand");
                self.require_type(right, Type::Bool, span)?;
                self.end_logic(
                    logical.pop().expect("logical operator has opened"),
                    right,
                    node.span,
                )?
            }
        };
        stack.push((value, span));
        Ok(())
    }

    fn bit_operand(&self, value: Value, span: Span) -> Result<Type, Diagnostic> {
        let ty = value.ty();
        if !matches!(ty, Type::Integer(_)) {
            return Err(Diagnostic::source(
                "FNG0013",
                "bit operations require an integer operand",
                span,
            ));
        }
        Ok(ty)
    }

    fn logical_not(&mut self, (value, span): (Value, Span)) -> Result<Value, Diagnostic> {
        self.require_type(value, Type::Bool, span)?;
        Ok(match value {
            Value::Bool(constant) => Value::Bool(!constant),
            _ => self.compute(Type::Bool, Operation::Not(value)),
        })
    }

    fn binary(
        &mut self,
        op: BinaryOp,
        (left, left_span): (Value, Span),
        (right, right_span): (Value, Span),
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_numeric(left, left_span)?;
        self.require_type(right, left.ty(), right_span)?;
        self.arithmetic(op, left, right, span)
    }

    fn read_projection(
        &mut self,
        name: Span,
        span: &mut Span,
        nodes: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'signatures ExprNode)>>,
    ) -> Result<Value, Diagnostic> {
        if self.namespace(name)
            && matches!(
                nodes.peek(),
                Some((
                    _,
                    ExprNode {
                        kind: ExprKind::Field(_),
                        ..
                    }
                ))
            )
        {
            let (_, node) = nodes.next().expect("namespace is qualified");
            let ExprKind::Field(member) = node.kind else {
                unreachable!()
            };
            *span = node.span;
            let (id, variant) = if let Some(module) = self.module_alias(name) {
                if self.signature(module, member).is_some() {
                    return self.function_value(module, member);
                }
                let id = self.enum_in(module, member)?;
                let Some((
                    _,
                    ExprNode {
                        kind: ExprKind::Field(variant),
                        span: selection,
                    },
                )) = nodes.next()
                else {
                    return Err(Diagnostic::source(
                        "FNG0030",
                        "a qualified enum value requires a variant",
                        *span,
                    ));
                };
                *span = *selection;
                (id, *variant)
            } else {
                (self.enum_name(name).expect("known enum"), member)
            };
            return self.enum_construct(id, variant, None, *span);
        }
        if self.find_local(self.text(name)).is_none() && self.signature(self.module, name).is_some()
        {
            return self.function_value(self.module, name);
        }
        let local = self.local(name)?;
        self.read_place_projection(local, span, nodes)
    }

    fn read_place_projection(
        &mut self,
        mut local: Local,
        span: &mut Span,
        nodes: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'signatures ExprNode)>>,
    ) -> Result<Value, Diagnostic> {
        while let Some((_, field)) = nodes.peek().filter(|(_, node)| is_projection(node)) {
            local = self.project(local, field)?;
            *span = field.span;
            nodes.next();
        }
        self.check_access(local, false, *span)?;
        self.check_live(local, *span)?;
        self.require_raw_access(local, *span)?;
        self.require_copy(local.ty, *span)?;
        Ok(self.read(local))
    }

    fn extract_projection(
        &mut self,
        base: Value,
        node: &'signatures ExprNode,
        span: &mut Span,
        nodes: &mut std::iter::Peekable<impl Iterator<Item = (usize, &'signatures ExprNode)>>,
    ) -> Result<Value, Diagnostic> {
        let place = self.temporary_storage(base);
        let (mut ty, mut place) = self.project_storage(base.ty(), place, node)?;
        while let Some((_, field)) = nodes.peek().filter(|(_, node)| is_projection(node)) {
            (ty, place) = self.project_storage(ty, place, field)?;
            *span = field.span;
            nodes.next();
        }
        self.require_copy(ty, *span)?;
        Ok(place.map_or(Value::Unit, |place| {
            self.compute(ty, Operation::Load(place))
        }))
    }

    fn named_place(
        &mut self,
        nodes: &'signatures [ExprNode],
    ) -> Result<Option<(Span, Local)>, Diagnostic> {
        let [anchor, fields @ ..] = nodes else {
            return Ok(None);
        };
        if fields.iter().any(|node| !is_projection(node)) {
            return Ok(None);
        }
        let (name, mut local) = match anchor.kind {
            ExprKind::Name(name)
                if (fields.is_empty() || !self.namespace(name))
                    && (self.find_local(self.text(name)).is_some()
                        || self.signature(self.module, name).is_none()) =>
            {
                (name, self.local(name)?)
            }
            ExprKind::Dereference(ref operand) => {
                (anchor.span, self.raw_place(operand, anchor.span)?)
            }
            _ => return Ok(None),
        };
        for field in fields {
            local = self.project(local, field)?;
        }
        Ok(Some((name, local)))
    }

    fn field(
        &self,
        ty: Type,
        name: Span,
    ) -> Result<(AggregateId, types::Member, Type), Diagnostic> {
        let Type::Aggregate(id) = ty else {
            return Err(Diagnostic::source(
                "FNG0024",
                "field selection requires a struct",
                name,
            ));
        };
        let record = &self.types.items[id];
        let fields = record.fields().ok_or_else(|| {
            Diagnostic::source("FNG0024", "field selection requires a struct", name)
        })?;
        let member = record.members.get(self.text(name)).ok_or_else(|| {
            let mut diagnostic = Diagnostic::source(
                "FNG0024",
                format!(
                    "struct `{}` has no field `{}`",
                    self.text(record.name),
                    self.text(name),
                ),
                name,
            );
            diagnostic.related = Some((record.name, "struct declared here"));
            diagnostic
        })?;
        if member.private && record.module != self.module {
            let mut error = Diagnostic::source(
                "FNG0035",
                format!("field `{}` is private", self.text(name)),
                name,
            );
            error.related = Some((member.span, "private field declared here"));
            return Err(error);
        }
        Ok((id, *member, fields[member.index]))
    }

    fn project(&mut self, local: Local, node: &'signatures ExprNode) -> Result<Local, Diagnostic> {
        let ExprKind::Index(ref index) = node.kind else {
            let ExprKind::Field(name) = node.kind else {
                unreachable!("expected a field or index")
            };
            return self.project_local_field(local, name, node.span);
        };
        self.check_access(local, false, node.span)?;
        self.check_live(local, node.span)?;
        let (ty, place) = self.index_place(local.ty, local.place, index, node.span)?;
        Ok(Local { place, ty, ..local })
    }

    fn project_local_field(
        &mut self,
        local: Local,
        name: Span,
        span: Span,
    ) -> Result<Local, Diagnostic> {
        self.check_access(local, false, span)?;
        self.check_live(local, span)?;
        let (record, member, ty) = self.field(local.ty, name)?;
        let place = self.project_field_storage(local.place, record, member.index, ty);
        if let Some(referent) = member.referent {
            return self.stored_projection(local, member.index, place, ty, referent, name);
        }
        Ok(Local { place, ty, ..local })
    }

    fn project_storage(
        &mut self,
        base_ty: Type,
        base: Option<Place>,
        node: &'signatures ExprNode,
    ) -> Result<(Type, Option<Place>), Diagnostic> {
        let name = match node.kind {
            ExprKind::Field(name) => name,
            ExprKind::Index(ref index) => return self.index_place(base_ty, base, index, node.span),
            _ => unreachable!("projection contains a field or index"),
        };
        self.project_field(base_ty, base, name)
    }

    fn project_field(
        &mut self,
        base_ty: Type,
        base: Option<Place>,
        name: Span,
    ) -> Result<(Type, Option<Place>), Diagnostic> {
        let (record, member, ty) = self.field(base_ty, name)?;
        if member.referent.is_some() {
            return Err(Diagnostic::source(
                "FNG0040",
                "a borrowed field must be selected through its local holder",
                name,
            ));
        }
        Ok((
            ty,
            self.project_field_storage(base, record, member.index, ty),
        ))
    }

    fn project_field_storage(
        &mut self,
        base: Option<Place>,
        record: AggregateId,
        field: usize,
        ty: Type,
    ) -> Option<Place> {
        if ty == Type::Unit {
            None
        } else {
            let index = self.temporary();
            let base = base.expect("struct places have storage");
            self.emit(Instruction::Project {
                result: index,
                base,
                record,
                field,
            });
            Some(Place::Projection { index, ty })
        }
    }

    fn require_copy(&self, ty: Type, span: Span) -> Result<(), Diagnostic> {
        if matches!(ty, Type::Str | Type::Slice(_)) {
            return Err(Diagnostic::source(
                "FNG0033",
                "borrowed views cannot be used as owned values",
                span,
            ));
        }
        if !self.is_copy(ty) {
            return Err(Diagnostic::source(
                "FNG0026",
                "a move-only place cannot be read as a value",
                span,
            ));
        }
        Ok(())
    }

    fn is_copy(&self, ty: Type) -> bool {
        self.types.is_copy(ty)
    }

    fn move_value(
        &mut self,
        operand: &'signatures Expression,
        expected: Option<Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let Some((_, local)) = self.named_place(&operand.nodes)? {
            if operand.nodes.len() != 1 || matches!(local.kind, BindingKind::Raw { .. }) {
                return Err(Diagnostic::source(
                    "FNG0027",
                    "only a whole binding can be moved",
                    span,
                ));
            }
            if self.types.stores_borrows(local.ty) {
                return Err(Diagnostic::source(
                    "FNG0040",
                    "move a struct with borrowed fields directly into a new `let` binding",
                    span,
                ));
            }
            return self.move_local(local, span);
        }
        let value = self.expression(operand, expected)?;
        self.require_move_type(value.ty(), span)?;
        Ok(value)
    }

    fn move_local(&mut self, local: Local, span: Span) -> Result<Value, Diagnostic> {
        if matches!(
            local.kind,
            BindingKind::SharedParameter
                | BindingKind::MutParameter
                | BindingKind::ReturnedBorrow { .. }
                | BindingKind::StoredBorrow
        ) {
            let (message, note) = if matches!(local.kind, BindingKind::ReturnedBorrow { .. }) {
                ("cannot move out of a returned borrow", "borrow bound here")
            } else {
                (
                    "cannot move a borrowed parameter",
                    "borrowed parameter declared here",
                )
            };
            let mut diagnostic = Diagnostic::source("FNG0027", message, span);
            diagnostic.related = Some((local.declaration, note));
            return Err(diagnostic);
        }
        self.require_move_type(local.ty, span)?;
        self.check_live(local, span)?;
        self.check_move_capture(local, span)?;
        self.check_access(local, true, span)?;
        if self.current.is_some() {
            self.moves.insert(local.root, span);
        }
        let value = self.read(local);
        Ok(self.own_temporary(value))
    }

    fn check_move_capture(&self, local: Local, span: Span) -> Result<(), Diagnostic> {
        if self
            .in_cleanup
            .as_ref()
            .is_some_and(|context| local.root < context.outer_roots)
        {
            return Err(Diagnostic::source(
                "FNG0029",
                "cleanup cannot move a captured binding",
                span,
            ));
        }
        if self.current.is_some()
            && let Some(cleanup) = self
                .scopes
                .iter()
                .flat_map(|scope| &scope.actions)
                .filter_map(|action| match action {
                    ScopeAction::Cleanup(cleanup) => Some(cleanup),
                    ScopeAction::Destroy { .. } | ScopeAction::ReleaseStored(_) => None,
                })
                .find(|cleanup| {
                    cleanup
                        .captures
                        .values()
                        .any(|binding| binding.root == local.root)
                })
        {
            let mut diagnostic = Diagnostic::source(
                "FNG0029",
                "cannot move a binding captured by pending cleanup",
                span,
            );
            diagnostic.related = Some((cleanup.span, "cleanup registered here"));
            return Err(diagnostic);
        }
        Ok(())
    }

    fn require_move_type(&self, ty: Type, span: Span) -> Result<(), Diagnostic> {
        if self.is_copy(ty) {
            return Err(Diagnostic::source(
                "FNG0026",
                "`move` requires a move-only value",
                span,
            ));
        }
        Ok(())
    }

    fn check_live(&self, local: Local, span: Span) -> Result<(), Diagnostic> {
        if self.current.is_none() {
            return Ok(());
        }
        self.require_live(local, span)
    }

    fn require_live(&self, local: Local, span: Span) -> Result<(), Diagnostic> {
        if let Some(&moved) = self.moves.get(&local.root) {
            let mut diagnostic = Diagnostic::source(
                "FNG0027",
                format!(
                    "cannot use `{}` after it was moved",
                    self.text(local.declaration),
                ),
                span,
            );
            diagnostic.related = Some((moved, "value moved here"));
            return Err(diagnostic);
        }
        Ok(())
    }

    fn join_moves(
        &mut self,
        other_edge: Option<BlockId>,
        other_moves: Moves,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if other_edge.is_some() {
            if self.current.is_some() {
                require_same_moves(
                    &other_moves,
                    &self.moves,
                    self.loans.len(),
                    span,
                    "reaching branches must agree on ownership of outer bindings",
                )?;
            } else {
                self.moves = other_moves;
            }
        }
        Ok(())
    }

    fn record_value(
        &mut self,
        id: AggregateId,
        fields: &'signatures [FieldInitializer],
        span: Span,
        mut stored: Option<&mut Vec<(usize, StoredField)>>,
    ) -> Result<Value, Diagnostic> {
        let record = &self.types.items[id];
        let ty = Type::Aggregate(id);
        if record.stores_borrows && stored.is_none() {
            return Err(Diagnostic::source(
                "FNG0040",
                "initialize a struct with borrowed fields directly in a `let` binding",
                span,
            ));
        }
        let count = record
            .fields()
            .ok_or_else(|| {
                Diagnostic::source(
                    "FNG0024",
                    "a named field initializer requires a struct type",
                    span,
                )
            })?
            .len();
        if record.module != self.module && record.members.values().any(|member| member.private) {
            let mut error = Diagnostic::source(
                "FNG0035",
                "a struct with private fields must be initialized in its defining module",
                span,
            );
            error.related = Some((record.name, "struct declared here"));
            return Err(error);
        }
        let mut initialized = vec![None; count];
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            let (_, member, field_ty) = self.field(ty, field.name)?;
            let index = member.index;
            if let Some(earlier) = initialized[index].replace(field.name) {
                let mut diagnostic = Diagnostic::source(
                    "FNG0024",
                    "field is initialized more than once",
                    field.name,
                );
                diagnostic.related = Some((earlier, "first initialized here"));
                return Err(diagnostic);
            }
            let value = match (member.referent, field.borrowed) {
                (Some(referent), true) => {
                    let (address, origin) =
                        self.initialize_stored_field(&field.value, referent, field_ty)?;
                    stored
                        .as_deref_mut()
                        .expect("stored field has a local holder")
                        .push((index, origin));
                    address
                }
                (None, false) => {
                    let value = self.expression(&field.value, Some(field_ty))?;
                    self.require_type(value, field_ty, field.value.span())?;
                    value
                }
                (referent, _) => {
                    let mut error = Diagnostic::source(
                        "FNG0040",
                        if referent.is_some() {
                            "initialize a borrowed field with `from place`"
                        } else {
                            "initialize an ordinary field with `:`"
                        },
                        field.name,
                    );
                    error.related = Some((member.span, "field declared here"));
                    return Err(error);
                }
            };
            values.push((index, value));
        }
        if let Some(index) = initialized.iter().position(Option::is_none) {
            let name = record.member(index);
            let mut diagnostic = Diagnostic::source(
                "FNG0024",
                format!("missing initializer for field `{}`", self.text(name),),
                span,
            );
            diagnostic.related = Some((name, "field declared here"));
            return Err(diagnostic);
        }
        for &(_, value) in &values {
            self.transfer_temporary(value);
        }
        let value = self.compute(ty, Operation::Record { id, fields: values });
        Ok(self.own_temporary(value))
    }

    fn integer_literal(
        &self,
        magnitude: Span,
        negative: bool,
        expected: Option<Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let ty = match expected {
            Some(Type::Integer(ty)) => ty,
            _ => IntegerType::I32,
        };
        self.text(magnitude)
            .parse::<i128>()
            .ok()
            .map(|value| if negative { -value } else { value })
            .filter(|&value| {
                (!negative || ty.signed()) && (ty.minimum()..=ty.maximum()).contains(&value)
            })
            .map(|value| Value::Integer { value, ty })
            .ok_or_else(|| {
                Diagnostic::source(
                    "FNG0007",
                    format!("integer literal is out of range for {}", ty.name()),
                    span,
                )
            })
    }

    fn float_literal(&self, literal: Span, expected: Option<Type>) -> Result<Value, Diagnostic> {
        let text = self.text(literal);
        let ty = match expected {
            Some(Type::Float(ty)) => ty,
            _ => FloatType::F64,
        };
        let bits = match ty {
            FloatType::F32 => text
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite())
                .map(|n| u64::from(n.to_bits())),
            FloatType::F64 => text
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(f64::to_bits),
        }
        .ok_or_else(|| {
            Diagnostic::source(
                "FNG0007",
                format!("floating-point literal is out of range for {}", ty.name()),
                literal,
            )
        })?;
        Ok(Value::Float { bits, ty })
    }

    fn negate(&mut self, value: Value, span: Span) -> Result<Value, Diagnostic> {
        let ty = value.ty();
        let operation = match ty {
            Type::Integer(ty) if ty.signed() => Operation::CheckedArithmetic {
                op: BinaryOp::Subtract,
                left: Value::Integer { value: 0, ty },
                right: value,
            },
            Type::Float(_) => Operation::FloatNegate(value),
            _ => {
                return Err(Diagnostic::source(
                    "FNG0013",
                    "unary minus requires a signed integer or float",
                    span,
                ));
            }
        };
        Ok(self.compute(ty, operation))
    }

    fn cast(
        &mut self,
        value: Value,
        target: Type,
        argument: Span,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if matches!(
            (value.ty(), target),
            (Type::Char, Type::Integer(IntegerType::U32))
                | (Type::Integer(IntegerType::U32), Type::Char)
        ) {
            return Ok(self.compute(target, Operation::CharCast { value, to: target }));
        }
        self.require_numeric(value, argument)?;
        if !target.is_numeric() {
            return Err(Diagnostic::source(
                "FNG0013",
                "numeric conversion requires an integer or float target",
                span,
            ));
        }
        let operation = match (value.ty(), target) {
            (source, target) if source == target => return Ok(value),
            (Type::Integer(from), Type::Integer(to)) => Operation::IntegerCast { value, from, to },
            _ => Operation::FloatCast { value, to: target },
        };
        Ok(self.compute(target, operation))
    }

    fn type_hints(&self, expression: &[ExprNode], expected: Option<Type>) -> Vec<TypeHint> {
        let mut hints = Vec::<TypeHint>::with_capacity(expression.len());
        let mut roots = Vec::new();
        // First learn types from declarations and concrete operands without
        // evaluating any subexpression. Then propagate those types to literals.
        for (index, node) in expression.iter().enumerate() {
            let mut inputs = [None, None];
            let ty = match node.kind {
                ExprKind::Unit => Some(Type::Unit),
                ExprKind::Bool(_) => Some(Type::Bool),
                ExprKind::Char(_) => Some(Type::Char),
                ExprKind::Integer { .. } | ExprKind::Float(_) => None,
                ExprKind::Name(name) => self
                    .find_local(self.text(name))
                    .map(|local| local.ty)
                    .or_else(|| self.function_value_type(self.module, name)),
                ExprKind::Null => None,
                ExprKind::Array(ref elements) => {
                    self.array_element_hint(elements).and_then(|element| {
                        self.types
                            .array_type(element, elements.len() as u64, node.span)
                            .ok()
                    })
                }
                ExprKind::String(_) => Some(Type::Str),
                ExprKind::Dereference(ref pointer) => self
                    .type_hints(&pointer.nodes, None)
                    .last()
                    .and_then(|hint| hint.ty)
                    .and_then(|ty| self.types.pointer(ty))
                    .map(|pointer| pointer.pointee),
                ExprKind::Index(_) => {
                    let base: usize = roots.pop().expect("index has a base");
                    inputs[0] = Some(base);
                    hints[base]
                        .ty
                        .and_then(|ty| self.types.array(ty))
                        .map(|array| array.element)
                }
                ExprKind::Record { id, .. } => Some(Type::Aggregate(id)),
                ExprKind::Move(ref operand) => self
                    .type_hints(&operand.nodes, None)
                    .last()
                    .and_then(|hint| hint.ty),
                ExprKind::Field(name) => {
                    let base: usize = roots.pop().expect("field selection has a base");
                    if let ExprKind::Name(root) = expression[base].kind
                        && let Some(id) = self.enum_name(root)
                    {
                        Some(Type::Aggregate(id))
                    } else {
                        hints[base].ty.and_then(|ty| {
                            self.field(ty, name)
                                .ok()
                                .map(|(_, member, ty)| member.referent.unwrap_or(ty))
                        })
                    }
                }
                ExprKind::IndirectCall { .. } => {
                    let callee: usize = roots.pop().expect("the call has a callee");
                    hints[callee].ty.and_then(|ty| self.function_result(ty))
                }
                ExprKind::Call {
                    ref qualifier,
                    name,
                    ref arguments,
                } => match qualifier.as_slice() {
                    [] if matches!(self.text(name), "addr" | "addr_mut") => arguments
                        .first()
                        .and_then(|argument| {
                            self.type_hints(&argument.value.nodes, None)
                                .last()
                                .and_then(|hint| hint.ty)
                        })
                        .map(|ty| {
                            self.types
                                .pointer_type(ty, self.text(name) == "addr_mut", name)
                        }),
                    [] if self.text(name) == "offset_ptr" => {
                        arguments.first().and_then(|argument| {
                            self.type_hints(&argument.value.nodes, None)
                                .last()
                                .and_then(|hint| hint.ty)
                        })
                    }
                    [] if self.text(name) == "len" => Some(Type::USIZE),
                    [] => match self.find_local(self.text(name)) {
                        Some(local) => self.function_result(local.ty),
                        None => self
                            .signature(self.module, name)
                            .map(|signature| signature.return_type),
                    },
                    [base] => {
                        if let Some(module) = self.module_alias(*base) {
                            self.signature(module, name)
                                .map(|signature| signature.return_type)
                        } else {
                            self.enum_name(*base).map(Type::Aggregate)
                        }
                    }
                    [alias, ty] => self
                        .module_alias(*alias)
                        .and_then(|module| self.enum_in(module, *ty).ok())
                        .map(Type::Aggregate),
                    _ => None,
                },
                ExprKind::ConstructResult { .. } | ExprKind::Match { .. } => None,
                ExprKind::Propagate => {
                    let base: usize = roots.pop().expect("propagation has an operand");
                    hints[base]
                        .ty
                        .and_then(|ty| self.result_types(ty).map(|(ok, _)| ok))
                }
                ExprKind::Cast(ty) => {
                    roots.pop();
                    Some(ty)
                }
                ExprKind::Negate | ExprKind::BitNot => {
                    let operand: usize = roots.pop().expect("unary operand");
                    inputs[0] = Some(operand);
                    hints[operand].ty
                }
                ExprKind::Binary(_) | ExprKind::Bitwise(_) | ExprKind::Compare(_) => {
                    let right: usize = roots.pop().expect("right operand");
                    let left: usize = roots.pop().expect("left operand");
                    inputs = [Some(left), Some(right)];
                    if matches!(node.kind, ExprKind::Compare(_)) {
                        Some(Type::Bool)
                    } else {
                        hints[left].ty.or(hints[right].ty)
                    }
                }
                ExprKind::BeginLogic(_) => {
                    roots.pop();
                    hints.push(TypeHint { ty: None, inputs });
                    continue;
                }
                ExprKind::Not | ExprKind::EndLogic => {
                    roots.pop();
                    Some(Type::Bool)
                }
            };
            hints.push(TypeHint { ty, inputs });
            roots.push(index);
        }
        if let Some(&root) = roots.last() {
            hints[root].ty = hints[root].ty.or(expected);
        }
        for (index, node) in expression.iter().enumerate().rev() {
            let inputs = hints[index].inputs;
            let ty = if matches!(node.kind, ExprKind::Compare(_)) {
                inputs
                    .into_iter()
                    .flatten()
                    .find_map(|operand| hints[operand].ty)
            } else {
                hints[index].ty
            };
            if matches!(node.kind, ExprKind::Index(_))
                && let (Some(base), Some(element)) = (inputs[0], hints[index].ty)
                && hints[base].ty.is_none()
                && let ExprKind::Array(ref elements) = expression[base].kind
            {
                hints[base].ty = self
                    .types
                    .array_type(element, elements.len() as u64, expression[base].span)
                    .ok();
            }
            if ty.is_some_and(|ty| ty.is_numeric() || matches!(ty, Type::Pointer(_))) {
                for operand in inputs.into_iter().flatten() {
                    hints[operand].ty = hints[operand].ty.or(ty);
                }
            }
        }
        hints
    }

    fn compare(
        &mut self,
        op: Comparison,
        (left, left_span): (Value, Span),
        (right, right_span): (Value, Span),
    ) -> Result<Value, Diagnostic> {
        let equality = matches!(op, Comparison::Equal | Comparison::NotEqual);
        if matches!(left.ty(), Type::Pointer(_)) {
            self.require_unsafe(left_span, "raw pointer comparison")?;
            if !equality {
                return Err(Diagnostic::source(
                    "FNG0036",
                    "raw pointers support only equality comparisons",
                    left_span,
                ));
            }
        } else if !(equality && left.ty() == Type::Bool) && left.ty() != Type::Char {
            self.require_numeric(left, left_span)?;
        }
        self.require_type(right, left.ty(), right_span)?;
        let ordering = match (left, right) {
            (Value::Integer { value: a, .. }, Value::Integer { value: b, .. }) => Some(a.cmp(&b)),
            (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(&b)),
            (Value::Char(a), Value::Char(b)) => Some(a.cmp(&b)),
            (
                Value::Float {
                    bits: a,
                    ty: FloatType::F32,
                },
                Value::Float { bits: b, .. },
            ) => f32::from_bits(a as u32).partial_cmp(&f32::from_bits(b as u32)),
            (
                Value::Float {
                    bits: a,
                    ty: FloatType::F64,
                },
                Value::Float { bits: b, .. },
            ) => f64::from_bits(a).partial_cmp(&f64::from_bits(b)),
            _ => None,
        };
        let Some(ordering) = ordering else {
            return Ok(self.compute(Type::Bool, Operation::Compare { op, left, right }));
        };
        Ok(Value::Bool(match op {
            Comparison::Equal => ordering.is_eq(),
            Comparison::NotEqual => ordering.is_ne(),
            Comparison::Less => ordering.is_lt(),
            Comparison::LessEqual => ordering.is_le(),
            Comparison::Greater => ordering.is_gt(),
            Comparison::GreaterEqual => ordering.is_ge(),
        }))
    }

    fn begin_logic(&mut self, logic: Logic, left: Value) -> LogicalBranch {
        let (on_true, on_false) = self.split(left);
        let (evaluate, skipped, skipped_value) = match logic {
            Logic::And => (on_true, on_false, false),
            Logic::Or => (on_false, on_true, true),
        };
        let result_slot = if evaluate.is_some() && skipped.is_some() {
            let slot = self.slot(Type::Bool);
            self.current = skipped;
            self.emit(Instruction::Store {
                place: Place::Slot(slot),
                value: Value::Bool(skipped_value),
            });
            Some(slot)
        } else {
            None
        };
        self.current = evaluate;
        LogicalBranch {
            skipped,
            skipped_value,
            result_slot,
            skipped_moves: skipped.map(|_| self.moves.clone()),
        }
    }

    fn end_logic(
        &mut self,
        branch: LogicalBranch,
        right: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let Some(skipped_moves) = branch.skipped_moves {
            self.join_moves(branch.skipped, skipped_moves, span)?;
        }
        if let Some(slot) = branch.result_slot {
            self.emit(Instruction::Store {
                place: Place::Slot(slot),
                value: right,
            });
        }
        self.current = self.join(self.current, branch.skipped);
        Ok(match branch.result_slot {
            Some(slot) => self.compute(Type::Bool, Operation::Load(Place::Slot(slot))),
            None if branch.skipped.is_some() => Value::Bool(branch.skipped_value),
            None => right,
        })
    }

    fn read(&mut self, local: Local) -> Value {
        match (local.ty, local.place) {
            (Type::Unit, _) | (_, None) => Value::Unit,
            (ty, Some(place)) => self.compute(ty, Operation::Load(place)),
        }
    }

    fn call(
        &mut self,
        module: ModuleId,
        name_span: Span,
        arguments: &'signatures [Argument],
        call_span: Span,
    ) -> Result<Value, Diagnostic> {
        let name = self.text(name_span);
        if module == self.module {
            match name {
                "len" => return self.length(arguments, call_span),
                "addr" | "addr_mut" => {
                    return self.address(arguments, name == "addr_mut", call_span);
                }
                "offset_ptr" => return self.offset_pointer(arguments, call_span),
                "__fang_map" | "__fang_unmap" if self.programs[self.module].library => {
                    return self.mapping(name, arguments, call_span);
                }
                "__fang_monotonic" if self.programs[self.module].library => {
                    return self.monotonic_clock(arguments, call_span);
                }
                "__fang_text_write" if self.programs[self.module].library => {
                    return self.write_text(arguments, call_span);
                }
                "__fang_str_byte" if self.programs[self.module].library => {
                    return self.string_byte(arguments, call_span);
                }
                "__fang_file_open" | "__fang_file_close" | "__fang_file_read"
                | "__fang_file_write"
                    if self.programs[self.module].library =>
                {
                    return self.file_syscall(name, arguments, call_span);
                }
                "slice" => {
                    return Err(Diagnostic::source(
                        "FNG0033",
                        "`slice` must be passed directly to a slice parameter",
                        call_span,
                    ));
                }
                _ => {}
            }
            if let Some(local) = self.find_local(name) {
                if !matches!(local.ty, Type::Function(_)) {
                    let mut error = Diagnostic::source(
                        "FNG0018",
                        format!("local binding `{name}` is not callable"),
                        name_span,
                    );
                    error.related = Some((local.declaration, "local binding declared here"));
                    return Err(error);
                }
                let local = self.local(name_span)?;
                self.check_access(local, false, name_span)?;
                self.check_live(local, name_span)?;
                let callee = self.read(local);
                return self.indirect_call(callee, arguments, call_span);
            }
        }
        let signature = self.signature(module, name_span).ok_or_else(|| {
            Diagnostic::source("FNG0017", format!("unknown function `{name}`"), name_span)
        })?;
        if module != self.module && !signature.public {
            let mut error = Diagnostic::source(
                "FNG0035",
                format!("function `{name}` is private in the imported module"),
                name_span,
            );
            error.related = Some((signature.declaration, "private function declared here"));
            return Err(error);
        }
        if signature.unsafe_to_call {
            self.require_unsafe(call_span, "a call to an unsafe function")?;
        }
        if signature.borrowed_return.is_some() {
            let mut error = Diagnostic::source(
                "FNG0038",
                "bind a borrowed result with `let name from call(…)`",
                call_span,
            );
            error.related = Some((signature.declaration, "the function returns a borrow"));
            return Err(error);
        }
        if signature.stored_return.is_some() {
            return Err(Diagnostic::source(
                "FNG0040",
                "use the owning holder result directly in a `let` binding or `return`",
                call_span,
            ));
        }
        self.require_call_arity(name_span, *signature, arguments.len(), call_span)?;
        let (callee, ty, parameters) = (signature.id, signature.return_type, signature.parameters);
        if signature.foreign.is_some() {
            return self.call_foreign(
                Callee::Direct(callee),
                ty,
                parameters.iter().copied(),
                arguments,
                call_span,
            );
        }
        let places = self.prepare_call(arguments, parameters.iter().copied())?;
        Ok(self.call_native(callee, ty, places))
    }

    fn require_call_arity(
        &self,
        name: Span,
        signature: Signature<'_>,
        actual: usize,
        call_span: Span,
    ) -> Result<(), Diagnostic> {
        let name = self.text(name);
        let parameters = signature.parameters;
        if actual < parameters.len() || (!signature.variadic && parameters.len() != actual) {
            let mut diagnostic = Diagnostic::source(
                "FNG0019",
                format!(
                    "call to `{name}` has the wrong number of arguments (expected {}, found {})",
                    parameters.len(),
                    actual
                ),
                call_span,
            );
            diagnostic.related = Some((signature.declaration, "function declared here"));
            return Err(diagnostic);
        }
        Ok(())
    }

    fn call_native(&mut self, callee: FunctionId, ty: Type, places: Vec<Place>) -> Value {
        let result = (ty != Type::Unit).then(|| self.temporary());
        self.emit(Instruction::Call {
            callee,
            arguments: places,
            result,
        });
        let value = result.map_or(Value::Unit, |index| Value::Temporary { index, ty });
        self.own_temporary(value)
    }

    fn prepare_call(
        &mut self,
        arguments: &'signatures [Argument],
        parameters: impl Iterator<Item = Parameter>,
    ) -> Result<Vec<Place>, Diagnostic> {
        let checkpoint = self.loan_roots.len();
        let mut places = Vec::new();
        let mut transfers = Vec::new();
        for (argument, parameter) in arguments.iter().zip(parameters) {
            match self.argument(argument, parameter) {
                Ok(place) => {
                    if parameter.mode == BorrowMode::Move && self.types.requires_drop(parameter.ty)
                    {
                        transfers.extend(place);
                    }
                    places.extend(place);
                }
                Err(error) => {
                    self.release_loans(checkpoint);
                    return Err(error);
                }
            }
        }
        self.release_loans(checkpoint);
        for place in transfers {
            self.transfer_temporary_place(place);
        }
        Ok(places)
    }

    fn argument(
        &mut self,
        argument: &'signatures Argument,
        parameter: Parameter,
    ) -> Result<Option<Place>, Diagnostic> {
        self.require_argument_mode(argument, parameter)?;
        if argument.mode == BorrowMode::Move {
            let value = self.expression(&argument.value, Some(parameter.ty))?;
            self.require_argument_type(value.ty(), parameter, argument.value.span())?;
            return Ok(self.temporary_storage(value));
        }
        if parameter.ty == Type::Str
            && let [
                ExprNode {
                    kind: ExprKind::String(span),
                    ..
                },
            ] = argument.value.nodes.as_slice()
        {
            let (_, bytes) = lexer::quoted(self.source, span.start)?;
            let value = self.compute(Type::Str, Operation::String(bytes));
            return Ok(self.materialize(value));
        }
        if matches!(parameter.ty, Type::Slice(_))
            && let [
                ExprNode {
                    kind:
                        ExprKind::Call {
                            qualifier,
                            name,
                            arguments,
                        },
                    ..
                },
            ] = argument.value.nodes.as_slice()
            && qualifier.is_empty()
            && self.text(*name) == "slice"
        {
            return Ok(self.slice_argument(argument, arguments, parameter)?.place);
        }
        let exclusive = argument.mode == BorrowMode::Exclusive;
        if let Some((name, local)) = self.named_place(&argument.value.nodes)? {
            self.prepare_loan_argument(name, local, argument, parameter)?;
            return Ok(if local.ty == Type::Unit {
                None
            } else {
                local.place
            });
        }
        if exclusive {
            return Err(Diagnostic::source(
                "FNG0021",
                "a `mut` argument requires a mutable place",
                argument.span,
            ));
        }
        self.shared_temporary(argument, parameter)
    }

    fn require_argument_mode(
        &self,
        argument: &Argument,
        parameter: Parameter,
    ) -> Result<(), Diagnostic> {
        if argument.mode != parameter.mode {
            let message = match parameter.mode {
                BorrowMode::Shared if argument.mode == BorrowMode::Move => {
                    "a shared parameter takes an argument without `move`"
                }
                BorrowMode::Shared => "a shared parameter takes an argument without `mut`",
                BorrowMode::Exclusive => "a `mut` parameter requires `mut` on its argument",
                BorrowMode::Move => "a `move` parameter requires `move` on its argument",
            };
            let mut diagnostic = Diagnostic::source("FNG0020", message, argument.span);
            diagnostic.related = Some((parameter.name, "parameter declared here"));
            return Err(diagnostic);
        }
        Ok(())
    }

    fn prepare_loan_argument(
        &mut self,
        name: Span,
        local: Local,
        argument: &Argument,
        parameter: Parameter,
    ) -> Result<(), Diagnostic> {
        let exclusive = parameter.mode == BorrowMode::Exclusive;
        self.require_raw_access(local, argument.span)?;
        self.check_live(local, argument.span)?;
        if exclusive && !local.kind.is_mutable() {
            let (description, label) = local.kind.immutable_description();
            let spelling = self.text(name);
            let mut diagnostic = Diagnostic::source(
                "FNG0021",
                format!("cannot borrow {description} `{spelling}` as `mut`"),
                argument.span,
            );
            diagnostic.related = Some((local.declaration, label));
            return Err(diagnostic);
        }
        self.require_argument_type(local.ty, parameter, argument.value.span())?;
        let kind = if exclusive {
            LoanKind::Exclusive
        } else {
            LoanKind::Shared
        };
        self.borrow(local, kind, argument.span)?;
        Ok(())
    }

    fn shared_temporary(
        &mut self,
        argument: &'signatures Argument,
        parameter: Parameter,
    ) -> Result<Option<Place>, Diagnostic> {
        let temporary = self.temporary_place(&argument.value, Some(parameter.ty))?;
        self.require_argument_type(temporary.ty, parameter, argument.value.span())?;
        Ok(temporary.place)
    }

    fn temporary_place(
        &mut self,
        expression: &'signatures Expression,
        expected: Option<Type>,
    ) -> Result<TemporaryPlace, Diagnostic> {
        let nodes = &expression.nodes;
        let base_end = nodes
            .iter()
            .rposition(|node| !is_projection(node))
            .expect("expression has a base")
            + 1;
        let qualified = matches!(&nodes[..base_end], [ExprNode { kind: ExprKind::Name(name), .. }] if self.namespace(*name));
        if base_end < nodes.len() && !qualified {
            let value = self.expression_nodes(&nodes[..base_end], None)?;
            let (mut ty, mut place) = (value.ty(), self.temporary_storage(value));
            for node in &nodes[base_end..] {
                (ty, place) = self.project_storage(ty, place, node)?;
            }
            return Ok(TemporaryPlace {
                ty,
                place,
                value: None,
            });
        }
        let value = self.expression(expression, expected)?;
        Ok(TemporaryPlace {
            ty: value.ty(),
            place: self.temporary_storage(value),
            value: Some(value),
        })
    }

    fn check_access(&self, local: Local, writes: bool, span: Span) -> Result<(), Diagnostic> {
        if self.current.is_none() {
            return Ok(());
        }
        let first = local.authority.map_or(0, |index| index + 1);
        let Some(loan) = self.loans[local.root][first..].iter().find(|loan| {
            (writes || loan.kind == LoanKind::Exclusive)
                && self.loan_filter.is_none_or(|filter| filter.allows(loan))
                && self.stored_loan_is_active(loan.lifetime)
        }) else {
            return Ok(());
        };
        let (reason, label) = match loan.kind {
            LoanKind::Shared => ("a shared loan is active", "shared loan starts here"),
            LoanKind::Exclusive => ("an exclusive loan is active", "exclusive loan starts here"),
            LoanKind::Assignment => (
                "it is the destination of this assignment",
                "assignment destination selected here",
            ),
        };
        let action = if writes { "mutably access" } else { "access" };
        let name = self.text(local.declaration);
        let mut diagnostic = Diagnostic::source(
            "FNG0022",
            format!("cannot {action} `{name}` while {reason}"),
            span,
        );
        diagnostic.related = Some((loan.span, label));
        Err(diagnostic)
    }

    fn borrow(&mut self, local: Local, kind: LoanKind, span: Span) -> Result<(), Diagnostic> {
        self.begin_loan(
            local,
            kind,
            span,
            LoanLifetime::Expression(self.scopes.len() - 1),
        )
    }

    fn begin_loan(
        &mut self,
        local: Local,
        kind: LoanKind,
        span: Span,
        lifetime: LoanLifetime,
    ) -> Result<(), Diagnostic> {
        self.check_access(local, kind != LoanKind::Shared, span)?;
        if self.current.is_some() {
            self.loans[local.root].push(Loan {
                kind,
                span,
                lifetime,
                from_cleanup: self.in_cleanup.is_some(),
            });
            self.loan_roots.push(local.root);
        }
        Ok(())
    }

    fn release_loans(&mut self, checkpoint: usize) {
        for root in self.loan_roots.drain(checkpoint..).rev() {
            self.loans[root].pop().expect("loan has an active root");
        }
    }

    fn materialize(&mut self, value: Value) -> Option<Place> {
        let ty = value.ty();
        if ty == Type::Unit {
            return None;
        }
        let slot = self.slot(ty);
        self.emit(Instruction::Store {
            place: Place::Slot(slot),
            value,
        });
        Some(Place::Slot(slot))
    }

    fn arithmetic(
        &mut self,
        op: BinaryOp,
        left: Value,
        right: Value,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let ty = left.ty();
        let operation = if matches!(ty, Type::Float(_)) {
            if op == BinaryOp::Remainder {
                return Err(Diagnostic::source(
                    "FNG0013",
                    "remainder requires integer operands",
                    span,
                ));
            }
            Operation::FloatArithmetic { op, left, right }
        } else {
            Operation::CheckedArithmetic { op, left, right }
        };
        Ok(self.compute(ty, operation))
    }

    fn slot(&mut self, ty: Type) -> Slot {
        let index = self.slots.len();
        self.slots.push(ty);
        index
    }

    fn compute(&mut self, ty: Type, operation: Operation) -> Value {
        let index = self.temporary();
        self.emit(Instruction::Compute {
            result: index,
            ty,
            operation,
        });
        // On a dead path the temporary only carries a type for diagnostics.
        Value::Temporary { index, ty }
    }

    fn temporary(&mut self) -> usize {
        let index = self.next_temporary;
        self.next_temporary += 1;
        index
    }

    fn emit(&mut self, instruction: Instruction) {
        if let Some(block) = self.current {
            self.blocks[block].instructions.push(instruction);
            if self.debug_lines {
                self.blocks[block]
                    .instruction_spans
                    .push(self.statement_span);
            }
        }
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.blocks.len();
        self.blocks.push(PendingBlock::default());
        id
    }

    fn terminate(&mut self, block: BlockId, terminator: Terminator) {
        self.blocks[block].terminator_span = self.statement_span;
        let previous = self.blocks[block].terminator.replace(terminator);
        assert!(previous.is_none(), "IR block already terminated");
    }

    fn split(&mut self, condition: Value) -> (Option<BlockId>, Option<BlockId>) {
        let Some(current) = self.current.take() else {
            return (None, None);
        };
        match condition {
            Value::Bool(true) => (Some(current), None),
            Value::Bool(false) => (None, Some(current)),
            _ => {
                let on_true = self.new_block();
                let on_false = self.new_block();
                self.terminate(
                    current,
                    Terminator::Branch {
                        condition,
                        on_true,
                        on_false,
                    },
                );
                (Some(on_true), Some(on_false))
            }
        }
    }

    fn join(&mut self, left: Option<BlockId>, right: Option<BlockId>) -> Option<BlockId> {
        match (left, right) {
            (Some(left), Some(right)) => {
                let next = self.new_block();
                self.terminate(left, Terminator::Jump(next));
                self.terminate(right, Terminator::Jump(next));
                Some(next)
            }
            _ => left.or(right),
        }
    }

    fn local(&mut self, name: Span) -> Result<Local, Diagnostic> {
        let name_text = self.text(name);
        let local = self.find_local(name_text).ok_or_else(|| {
            Diagnostic::source(
                "FNG0009",
                format!("unknown local binding `{name_text}`"),
                name,
            )
        })?;
        if self.in_cleanup.as_ref().is_some_and(|context| {
            local.root < context.outer_roots && context.check_capture_liveness
        }) {
            self.require_live(local, name)?;
            self.in_cleanup
                .as_mut()
                .expect("checking a cleanup")
                .captures
                .insert(name_text, local);
        }
        Ok(local)
    }

    fn fresh_name(&self, name: Span) -> Result<&'source str, Diagnostic> {
        let spelling = self.text(name);
        if intrinsic_name(spelling) {
            return Err(Diagnostic::source(
                "FNG0010",
                "intrinsic names are reserved",
                name,
            ));
        }

        if let Some(previous) = self
            .scopes
            .last()
            .and_then(|scope| scope.locals.get(spelling))
        {
            let mut diagnostic = Diagnostic::source(
                "FNG0010",
                format!("duplicate local binding `{spelling}`"),
                name,
            );
            diagnostic.related = Some((previous.declaration, "first declared here"));
            return Err(diagnostic);
        }
        Ok(spelling)
    }

    fn declare(
        &mut self,
        spelling: &'source str,
        declaration: Span,
        kind: BindingKind,
        ty: Type,
        place: Option<Place>,
    ) {
        let root = self.loans.len();
        self.loans.push(Vec::new());
        let local = Local {
            root,
            authority: None,
            declaration,
            kind,
            ty,
            place,
        };
        self.bind_local(spelling, local);
        if matches!(
            kind,
            BindingKind::Let | BindingKind::Var | BindingKind::MoveParameter
        ) && self.current.is_some()
            && self.types.requires_drop(ty)
        {
            self.register_destruction(
                place.expect("a destructible binding has storage"),
                ty,
                Some(root),
            );
        }
    }

    fn bind_local(&mut self, spelling: &'source str, local: Local) {
        self.scopes
            .last_mut()
            .expect("binding is inside a scope")
            .locals
            .insert(spelling, local);
    }

    fn find_local(&self, name: &str) -> Option<Local> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.locals.get(name))
            .copied()
    }

    fn signature(&self, module: ModuleId, name: Span) -> Option<&Signature<'signatures>> {
        self.signatures.get(&(module, self.text(name)))
    }

    fn module_alias(&self, name: Span) -> Option<ModuleId> {
        let spelling = self.text(name);
        if self.find_local(spelling).is_some() {
            return None;
        }
        self.programs[self.module].aliases.get(spelling).copied()
    }

    fn namespace(&self, name: Span) -> bool {
        self.module_alias(name).is_some() || self.enum_name(name).is_some()
    }

    fn text(&self, span: Span) -> &'source str {
        &self.source[span.start..span.end]
    }

    fn type_name(&self, ty: Type) -> Cow<'source, str> {
        if let Some(array) = self.types.array(ty) {
            let element = self.type_name(array.element);
            return match array.length {
                Some(length) => format!("[{element}, {length}]").into(),
                None => format!("[{element}]").into(),
            };
        }
        if let Some(pointer) = self.types.pointer(ty) {
            let mode = if pointer.mutable { "mut" } else { "const" };
            return format!("*{mode} {}", self.type_name(pointer.pointee)).into();
        }
        if let Type::Function(id) = ty {
            let signatures = self.types.function_types.borrow();
            let signature = &signatures.types[id];
            let parameters = signature
                .parameters
                .iter()
                .map(|parameter| {
                    format!(
                        "{}{}",
                        parameter.mode.prefix(),
                        self.type_name(parameter.ty)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let parameters = if signature.variadic {
                format!("{parameters}, ...")
            } else {
                parameters
            };
            let result_ty = self.type_name(signature.return_type);
            let qualifier = if signature.c_abi {
                "extern \"C\" "
            } else if signature.unsafe_to_call {
                "unsafe "
            } else {
                ""
            };
            return match signature.borrowed_return {
                Some(borrow) => {
                    let mode = if borrow.mutable { "mut " } else { "" };
                    format!(
                        "{qualifier}fn({parameters}) -> {mode}{result_ty} from {}",
                        borrow.source
                    )
                    .into()
                }
                None => format!("{qualifier}fn({parameters}) -> {result_ty}").into(),
            };
        }
        match ty {
            Type::Aggregate(id) => self.text(self.types.items[id].name).into(),
            _ => ty.name().into(),
        }
    }

    fn require_numeric(&self, value: Value, span: Span) -> Result<(), Diagnostic> {
        if value.ty().is_numeric() {
            Ok(())
        } else {
            Err(Diagnostic::source(
                "FNG0013",
                format!(
                    "expected an integer or float, found `{}`",
                    self.type_name(value.ty())
                ),
                span,
            ))
        }
    }

    fn require_type(&self, value: Value, expected: Type, span: Span) -> Result<(), Diagnostic> {
        self.require_matching_type(value.ty(), expected, span)
    }

    fn require_argument_type(
        &self,
        actual: Type,
        parameter: Parameter,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.require_matching_type(actual, parameter.ty, span)
            .map_err(|mut diagnostic| {
                diagnostic.related = Some((parameter.name, "parameter declared here"));
                diagnostic
            })
    }

    fn require_matching_type(
        &self,
        actual: Type,
        expected: Type,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if actual == expected {
            Ok(())
        } else {
            Err(Diagnostic::source(
                "FNG0013",
                format!(
                    "expected a value of type `{}`, found `{}`",
                    self.type_name(expected),
                    self.type_name(actual)
                ),
                span,
            ))
        }
    }
}

struct TypeHint {
    ty: Option<Type>,
    inputs: [Option<usize>; 2],
}

fn require_same_moves(
    left: &Moves,
    right: &Moves,
    outer_roots: usize,
    span: Span,
    message: &str,
) -> Result<(), Diagnostic> {
    let differing_move = left
        .range(..outer_roots)
        .find(|(root, _)| !right.contains_key(root))
        .or_else(|| {
            right
                .range(..outer_roots)
                .find(|(root, _)| !left.contains_key(root))
        });
    if let Some((_, &moved)) = differing_move {
        let mut diagnostic = Diagnostic::source("FNG0028", message, span);
        diagnostic.related = Some((moved, "value is moved on only one reaching edge"));
        return Err(diagnostic);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str) -> Result<Vec<FunctionIr<'_>>, Diagnostic> {
        super::compile(
            source,
            &[Module {
                tokens: lexer::lex(source)?,
                ..Module::default()
            }],
            false,
            Architecture::X86_64,
            false,
        )
        .map(|program| program.functions)
    }

    #[test]
    fn lowers_unit_and_i32_boundaries_to_typed_returns() {
        let functions = compile("fn f() {}\nfn g() -> () { return (()) }\nfn min() -> i32 { return (-2147483648) }\nfn max() -> i32 { return 2147483647 }\n").unwrap();
        assert_eq!(
            functions
                .iter()
                .map(|function| match function.blocks[0].terminator {
                    Terminator::Return(value) => value,
                    ref other => panic!("expected a return, found {other:?}"),
                })
                .collect::<Vec<_>>(),
            [
                Value::Unit,
                Value::Unit,
                Value::Integer {
                    value: i32::MIN as i128,
                    ty: IntegerType::I32
                },
                Value::Integer {
                    value: i32::MAX as i128,
                    ty: IntegerType::I32
                }
            ],
        );
    }

    #[test]
    fn rejects_invalid_syntax_and_return_types() {
        for (source, id) in [
            ("fn f() {} fn g() {}", "FNG0003"),
            ("fn f() -> i32 { return (-1 }", "FNG0003"),
            ("fn f() -> i32 { return\n42 }", "FNG0005"),
            ("fn f() -> i32 { }", "FNG0005"),
            ("fn f() -> i32 { return () }", "FNG0005"),
            ("fn f() { return 42 }", "FNG0005"),
            ("fn f() -> i32 { return 2147483648 }", "FNG0007"),
            ("fn f() -> i32 { return -2147483649 }", "FNG0007"),
            ("fn f() -> i32 { return 99999999999999999999 }", "FNG0007"),
        ] {
            assert_eq!(compile(source).unwrap_err().id, id, "{source}");
        }
    }

    #[test]
    fn reports_both_duplicate_declarations() {
        let diagnostic = compile("fn f() {}\nfn f() {}").unwrap_err();
        assert_eq!(diagnostic.id, "FNG0006");
        assert_eq!(diagnostic.primary, Some(Span { start: 13, end: 14 }));
        assert_eq!(diagnostic.related.unwrap().0, Span { start: 3, end: 4 });
    }

    #[test]
    fn bindings_keep_their_copied_values_across_assignments() {
        use BinaryOp::{Add, Multiply, Subtract};
        let functions = compile(
            "fn main() -> i32 {\nvar x = 4\nlet before = x\n(x) += 2 * 3\nreturn x - before\n}",
        )
        .unwrap();
        let function = &functions[0];
        let arithmetic: Vec<_> = function.blocks[0]
            .instructions
            .iter()
            .filter_map(|instruction| match instruction {
                Instruction::Compute {
                    operation: Operation::CheckedArithmetic { op, left, right },
                    ..
                } => Some((*op, *left, *right)),
                _ => None,
            })
            .collect();
        let temporary = |index| Value::Temporary {
            index,
            ty: Type::I32,
        };
        assert_eq!(
            arithmetic,
            [
                (
                    Multiply,
                    Value::Integer {
                        value: 2,
                        ty: IntegerType::I32
                    },
                    Value::Integer {
                        value: 3,
                        ty: IntegerType::I32
                    }
                ),
                (Add, temporary(1), temporary(2)),
                (Subtract, temporary(4), temporary(5)),
            ]
        );
        assert_eq!(
            function.blocks[0].terminator,
            Terminator::Return(temporary(6))
        );
        assert_eq!(
            function.blocks[0].instructions[2],
            Instruction::Store {
                place: Place::Slot(1),
                value: temporary(0)
            }
        );
    }

    #[test]
    fn rejects_bad_initialization_assignment_and_arithmetic() {
        for (body, id) in [
            ("let x = x", "FNG0009"),
            ("let x = y\nlet y = 1", "FNG0009"),
            ("let y = 1\nvar y = 2", "FNG0010"),
            ("let y = 1\ny = 2", "FNG0011"),
            ("var y = 1\n(y + 1) = 2", "FNG0012"),
            ("let x: i32 = ()", "FNG0013"),
            ("var x = ()\nx = 1", "FNG0013"),
            ("var x = ()\nx += 1", "FNG0013"),
            ("let x = () * 2", "FNG0013"),
            ("let x = -()", "FNG0013"),
            ("1 + 2", "FNG0013"),
            ("let x", "FNG0003"),
            ("return\nlet x = 2147483648", "FNG0007"),
        ] {
            let source = format!("fn f() {{\n{body}\n}}");
            assert_eq!(compile(&source).unwrap_err().id, id, "{body}");
        }
        let source = "fn f() { let x = 1 }\nfn g() -> i32 { return x }";
        assert_eq!(compile(source).unwrap_err().id, "FNG0009");
    }

    #[test]
    fn flat_chains_compile_and_excessive_nesting_is_diagnosed() {
        let source = format!("fn f() -> i32 {{ return 0{} }}", " + 1".repeat(5000));
        assert_eq!(
            compile(&source).unwrap()[0].blocks[0].instructions.len(),
            5000
        );
        let source = format!(
            "fn f() -> i32 {{ return {}1{} }}",
            "(".repeat(512),
            ")".repeat(512)
        );
        assert_eq!(compile(&source).unwrap_err().id, "FNG0014");
        let source = format!(
            "fn f() {{\n{}{}\n}}",
            "if true {\n".repeat(256),
            "}\n".repeat(256)
        );
        assert_eq!(compile(&source).unwrap_err().id, "FNG0014");
    }

    #[test]
    fn flat_call_chains_report_invalid_callees_without_recursive_lowering() {
        let source = format!(
            "fn number() -> i32 {{ return 1 }}\nfn main() {{ number{} }}",
            "()".repeat(15_000),
        );
        assert_eq!(compile(&source).unwrap_err().id, "FNG0018");
    }

    #[test]
    fn rejects_invalid_conditions_comparisons_and_scope_uses() {
        for (body, id) in [
            ("if 1 {}", "FNG0013"),
            ("let x = 1 == true", "FNG0013"),
            ("let x = true < false", "FNG0013"),
            ("let x = !1", "FNG0013"),
            ("let x = false && 1", "FNG0013"),
            ("let x = true || missing", "FNG0009"),
            ("let x = 1 < 2 < 3", "FNG0003"),
            ("let x = true == false == false", "FNG0003"),
            ("if true { let branch = 1 }\nlet read = branch", "FNG0009"),
            ("if false { let branch = missing }", "FNG0009"),
            ("if true {}\nelse {}", "FNG0003"),
            ("if true {\nlet x = 1\nlet x = 2\n}", "FNG0010"),
        ] {
            let source = format!("fn f() {{\n{body}\n}}");
            assert_eq!(compile(&source).unwrap_err().id, id, "{body}");
        }
    }

    #[test]
    fn follows_return_paths_through_nested_conditions() {
        let source = "fn f() -> i32 {\nvar flag = false\nif flag { return 3 } else if !flag { return 4 } else { return 5 }\n}\nfn folded() -> bool { if 2 >= 1 { return true } }";
        let functions = compile(source).unwrap();
        assert!(matches!(
            functions[0].blocks[0].terminator,
            Terminator::Branch { .. }
        ));
        assert_eq!(functions[0].blocks.len(), 5);
        assert_eq!(
            functions[1].blocks[0].terminator,
            Terminator::Return(Value::Bool(true))
        );

        let source = "fn f() -> i32 {\nvar flag = true\nif flag { return 3 }\n}";
        assert_eq!(compile(source).unwrap_err().id, "FNG0005");
    }

    #[test]
    fn diagnoses_loop_control_and_scope_errors_even_in_skipped_code() {
        for (body, id) in [
            ("break", "FNG0016"),
            ("if false { continue }", "FNG0016"),
            ("while false {}\nbreak", "FNG0016"),
            ("while 1 {}", "FNG0013"),
            ("while false { let value = missing }", "FNG0009"),
            (
                "while false { let local = 1 }\nlet value = local",
                "FNG0009",
            ),
            ("while false { break 1 }", "FNG0003"),
        ] {
            let source = format!("fn f() {{\n{body}\n}}");
            assert_eq!(compile(&source).unwrap_err().id, id, "{body}");
        }
        let nested = format!(
            "fn f() {{\n{}{}}}",
            "while true {\n".repeat(256),
            "}\n".repeat(256)
        );
        assert_eq!(compile(&nested).unwrap_err().id, "FNG0014");
    }

    #[test]
    fn nested_call_arguments_obey_the_expression_depth_limit() {
        let program = |depth| {
            format!(
                "fn f() -> i32 {{ return {}1{} }}\nfn id(x: i32) -> i32 {{ return x }}",
                "id(".repeat(depth),
                ")".repeat(depth),
            )
        };
        let supported = program(127);
        assert!(compile(&supported).is_ok());
        assert_eq!(compile(&program(256)).unwrap_err().id, "FNG0014");
    }

    #[test]
    fn loop_fallthrough_depends_on_reachable_exits() {
        let source = "fn f() -> i32 {\nwhile true {\nif false { break }\ncontinue\n}\n}";
        let functions = compile(source).unwrap();
        let blocks = &functions[0].blocks;
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].terminator, Terminator::Jump(1));
        assert_eq!(blocks[1].terminator, Terminator::Jump(1));

        for body in [
            "while false { return 1 }",
            "while true { break }",
            "var running = true\nwhile running { return 1 }",
        ] {
            let source = format!("fn f() -> i32 {{\n{body}\n}}");
            assert_eq!(compile(&source).unwrap_err().id, "FNG0005", "{body}");
        }
        let source = "fn f() -> i32 {\nwhile true { return 42 }\n}";
        assert!(compile(source).is_ok());
    }

    #[test]
    fn resolves_forward_and_recursive_calls_to_declared_signatures() {
        let functions = compile(
            "fn first() -> i32 {\nunit()\nreturn (second)()\n}\nfn second() -> i32 { return first() }\nfn unit() {}\nfn recurse() -> bool { return recurse() }",
        ).unwrap();
        assert_eq!(
            functions[0].blocks[0].instructions,
            [
                Instruction::Call {
                    callee: 2,
                    arguments: vec![],
                    result: None
                },
                Instruction::Call {
                    callee: 1,
                    arguments: vec![],
                    result: Some(0)
                },
            ]
        );
        assert_eq!(
            functions[0].blocks[0].terminator,
            Terminator::Return(Value::Temporary {
                index: 0,
                ty: Type::I32
            })
        );
        assert_eq!(
            functions[1].blocks[0].instructions,
            [Instruction::Call {
                callee: 0,
                arguments: vec![],
                result: Some(0)
            }]
        );
        assert_eq!(
            functions[3].blocks[0].instructions,
            [Instruction::Call {
                callee: 3,
                arguments: vec![],
                result: Some(0)
            }]
        );
        assert_eq!(
            functions[3].blocks[0].terminator,
            Terminator::Return(Value::Temporary {
                index: 0,
                ty: Type::Bool
            })
        );
    }

    #[test]
    fn rejects_bad_call_targets_arity_and_result_types() {
        for (body, id) in [
            ("missing()", "FNG0017"),
            ("let skipped = false && missing()", "FNG0017"),
            ("let value = 1\nvalue()", "FNG0018"),
            ("(1 + 2)()", "FNG0018"),
            ("-1()", "FNG0018"),
            ("helper()()", "FNG0018"),
            ("helper(1, 2)", "FNG0019"),
            ("helper(", "FNG0003"),
            ("let ready: bool = helper()", "FNG0013"),
            ("helper()", "FNG0013"),
            ("return helper()", "FNG0005"),
        ] {
            let source = format!("fn f() {{\n{body}\n}}\nfn helper() -> i32 {{ return 1 }}");
            assert_eq!(compile(&source).unwrap_err().id, id, "{body}");
        }
    }

    #[test]
    fn call_resolution_obeys_local_shadowing_and_initializer_scope() {
        let source = "fn f() -> i32 {\nlet helper = helper()\nreturn helper\n}\nfn helper() -> i32 { return 42 }";
        assert!(compile(source).is_ok());

        let source =
            "fn f() -> i32 {\nlet helper = 1\nreturn helper()\n}\nfn helper() -> i32 { return 42 }";
        let diagnostic = compile(source).unwrap_err();
        assert_eq!(diagnostic.id, "FNG0018");
        let primary = diagnostic.primary.unwrap();
        let (related, label) = diagnostic.related.unwrap();
        assert_eq!(&source[primary.start..primary.end], "helper");
        assert_eq!(related.start, source.find("helper").unwrap());
        assert_eq!(label, "local binding declared here");
    }

    #[test]
    fn calls_borrow_original_places_and_initialize_only_temporary_arguments() {
        let functions = compile(
            r#"
fn caller(x: i32, flag: bool, unit: ()) -> i32 {
    let bound = 40
    return combine((bound), x + 1, flag, unit)
}
fn combine(left: i32, right: i32, flag: bool, unit: ()) -> i32 {
    if flag { return left + right }
    return 0
}
fn forward(x: i32) -> i32 { return identity(x) }
fn identity(x: i32) -> i32 { return x }
"#,
        )
        .unwrap();
        let caller = &functions[0];
        assert_eq!(caller.slots, [Type::I32, Type::I32]);
        assert_eq!(
            caller.blocks[0].instructions,
            [
                Instruction::Store {
                    place: Place::Slot(0),
                    value: Value::Integer {
                        value: 40,
                        ty: IntegerType::I32
                    }
                },
                Instruction::Compute {
                    result: 0,
                    ty: Type::I32,
                    operation: Operation::Load(Place::Parameter(0))
                },
                Instruction::Compute {
                    result: 1,
                    ty: Type::I32,
                    operation: Operation::CheckedArithmetic {
                        op: BinaryOp::Add,
                        left: Value::Temporary {
                            index: 0,
                            ty: Type::I32
                        },
                        right: Value::Integer {
                            value: 1,
                            ty: IntegerType::I32
                        },
                    }
                },
                Instruction::Store {
                    place: Place::Slot(1),
                    value: Value::Temporary {
                        index: 1,
                        ty: Type::I32
                    }
                },
                Instruction::Call {
                    callee: 1,
                    arguments: vec![Place::Slot(0), Place::Slot(1), Place::Parameter(1)],
                    result: Some(2),
                },
            ]
        );
        assert_eq!(
            functions[2].blocks[0].instructions,
            [Instruction::Call {
                callee: 3,
                arguments: vec![Place::Parameter(0)],
                result: Some(0),
            }]
        );
        assert!(functions[2].slots.is_empty());
    }

    #[test]
    fn checks_parameter_bindings_arity_and_argument_modes() {
        for (source, id) in [
            ("fn f(x: i32, x: bool) {}", "FNG0010"),
            ("fn f(x: i32) { let x = 1 }", "FNG0010"),
            ("fn f(x: i32) { x += 1 }", "FNG0011"),
            ("fn f(x: ()) { x = () }", "FNG0011"),
            ("fn f(x: i32) { x() }", "FNG0018"),
            ("fn f(move x: i32) {}", "FNG0026"),
            ("fn f(x: i32) { f(mut x) }", "FNG0020"),
            ("fn f(x: i32) { f(move x) }", "FNG0020"),
            ("fn f(x: i32) { f(true) }", "FNG0013"),
            ("fn f(x: i32) { let v = true\nf(v) }", "FNG0013"),
            ("fn f(x: ()) { f() }", "FNG0019"),
            ("fn f(x: i32) { f(1, 2) }", "FNG0019"),
        ] {
            assert_eq!(compile(source).unwrap_err().id, id, "{source}");
        }
        let source = "fn f(x: i32) { f(true) }";
        let diagnostic = compile(source).unwrap_err();
        let (parameter, label) = diagnostic.related.unwrap();
        assert_eq!(&source[parameter.start..parameter.end], "x");
        assert_eq!(label, "parameter declared here");
    }

    #[test]
    fn checks_exclusive_loans_during_argument_evaluation() {
        let helpers = r#"
fn write(mut x: i32) -> i32 { x += 1
return x }
fn read(x: i32) -> i32 { return x }
fn exclusive_first(mut x: i32, y: i32) {}
fn shared_first(x: i32, mut y: i32) {}
fn both(mut x: i32, mut y: i32) {}
fn three(x: i32, y: i32, z: i32) {}
fn unit_pair(mut x: (), y: ()) {}
"#;
        for (body, id) in [
            ("var x = 0\nexclusive_first(mut x, x)", "FNG0022"),
            ("var x = 0\nshared_first(x, mut x)", "FNG0022"),
            ("var x = 0\nboth(mut x, mut (x))", "FNG0022"),
            ("var x = 0\nexclusive_first(mut x, x + 1)", "FNG0022"),
            ("var x = 0\nexclusive_first(mut x, read(x))", "FNG0022"),
            ("var x = 0\nthree(x, read(x), write(mut x))", "FNG0022"),
            ("var x = ()\nunit_pair(mut x, x)", "FNG0022"),
            ("var x = 0\nx = write(mut x)", "FNG0022"),
            ("var x = 0\nx += write(mut x)", "FNG0022"),
            ("let x = 0\nlet r = write(mut x)", "FNG0021"),
            ("let r = write(mut (1 + 2))", "FNG0021"),
            ("var x = 0\nlet r = write(x)", "FNG0020"),
        ] {
            let source = format!("fn f() {{\n{body}\n}}\n{helpers}");
            assert_eq!(compile(&source).unwrap_err().id, id, "{body}");
        }
        let source = format!("fn f(x: i32) {{ let r = write(mut x) }}\n{helpers}");
        assert_eq!(compile(&source).unwrap_err().id, "FNG0021");
        let source = format!("fn f() {{\nvar x = 0\nboth(mut x, mut x)\n}}\n{helpers}");
        let diagnostic = compile(&source).unwrap_err();
        assert_eq!(diagnostic.related.unwrap().1, "exclusive loan starts here");
    }

    #[test]
    fn released_or_statically_skipped_loans_do_not_conflict() {
        let source = r#"
fn main() -> i32 {
    var x = 20
    use_pair(snapshot(x), mut x)
    x = snapshot(x) + 1
    guard(mut x, false && x == 0)
    return x
}
fn snapshot(value: i32) -> i32 { return value }
fn use_pair(before: i32, mut x: i32) { x += before }
fn guard(mut x: i32, flag: bool) { if !flag { x += 1 } }
"#;
        assert!(compile(source).is_ok());
    }

    #[test]
    fn contextual_integer_types_follow_annotations_and_peers() {
        let source =
            "fn f(n: u64) -> u64 {\nlet a = 1 + 2 + n\nlet b: u8 = 255\nreturn a + b as u64\n}";
        let functions = compile(source).unwrap();
        assert_eq!(
            functions[0].slots,
            [
                Type::Integer(IntegerType::U64),
                Type::Integer(IntegerType::U8)
            ]
        );
        for (source, id) in [
            ("fn f() -> i8 { return -129 }", "FNG0007"),
            ("fn f() -> u8 { return 256 }", "FNG0007"),
            ("fn f() -> u64 { return 18446744073709551616 }", "FNG0007"),
            ("fn f() -> u8 { return -0 }", "FNG0007"),
            ("fn f(n: usize, m: u64) { let x = n + m }", "FNG0013"),
            ("fn f(n: u32) { let x = -n }", "FNG0013"),
        ] {
            assert_eq!(compile(source).unwrap_err().id, id, "{source}");
        }
    }
}
