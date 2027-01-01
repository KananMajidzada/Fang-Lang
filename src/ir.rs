mod verify;

pub use verify::verify;

use std::collections::HashMap;
use std::hash::Hash;

use crate::diagnostic::Span;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Type {
    Unit,
    Integer(IntegerType),
    Float(FloatType),
    Bool,
    Char,
    Aggregate(AggregateId),
    Array(usize),
    Slice(usize),
    Str,
    Pointer(usize),
    Function(usize),
}

impl Type {
    pub const I32: Self = Self::Integer(IntegerType::I32);
    pub const USIZE: Self = Self::Integer(IntegerType::Usize);

    pub fn name(self) -> &'static str {
        match self {
            Self::Unit => "()",
            Self::Integer(ty) => ty.name(),
            Self::Float(ty) => ty.name(),
            Self::Bool => "bool",
            Self::Char => "char",
            Self::Aggregate(_) => "aggregate",
            Self::Array(_) => "array",
            Self::Slice(_) => "slice",
            Self::Str => "str",
            Self::Pointer(_) => "raw pointer",
            Self::Function(_) => "function",
        }
    }

    pub fn is_view(self) -> bool {
        matches!(self, Self::Slice(_) | Self::Str)
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, Self::Integer(_) | Self::Float(_))
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum FloatType {
    F32,
    F64,
}

impl FloatType {
    pub fn name(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum IntegerType {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
}

impl IntegerType {
    pub const ALL: [Self; 10] = [
        Self::I8,
        Self::I16,
        Self::I32,
        Self::I64,
        Self::Isize,
        Self::U8,
        Self::U16,
        Self::U32,
        Self::U64,
        Self::Usize,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::Isize => "isize",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::Usize => "usize",
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Self::I8 | Self::U8 => 8,
            Self::I16 | Self::U16 => 16,
            Self::I32 | Self::U32 => 32,
            Self::I64 | Self::U64 => 64,
            Self::Isize | Self::Usize => crate::target::POINTER_BYTES * 8,
        }
    }

    pub fn signed(self) -> bool {
        matches!(
            self,
            Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize
        )
    }

    pub fn minimum(self) -> i128 {
        if self.signed() {
            -(1_i128 << (self.bits() - 1))
        } else {
            0
        }
    }

    pub fn maximum(self) -> i128 {
        (1_i128 << (self.bits() - u32::from(self.signed()))) - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Unit,
    Integer { value: i128, ty: IntegerType },
    Float { bits: u64, ty: FloatType },
    Bool(bool),
    Char(char),
    Null(Type),
    Incoming { index: usize, ty: Type },
    Temporary { index: usize, ty: Type },
}

impl Value {
    pub fn ty(self) -> Type {
        match self {
            Self::Unit => Type::Unit,
            Self::Integer { ty, .. } => Type::Integer(ty),
            Self::Float { ty, .. } => Type::Float(ty),
            Self::Bool(_) => Type::Bool,
            Self::Char(_) => Type::Char,
            Self::Null(ty) | Self::Incoming { ty, .. } => ty,
            Self::Temporary { ty, .. } => ty,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitwiseOp {
    And,
    Or,
    Xor,
    ShiftLeft,
    ShiftRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

pub type BlockId = usize;
pub type Slot = usize;
pub type FunctionId = usize;
pub type ModuleId = usize;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreign {
    Import,
    Definition,
}

pub type AggregateId = usize;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct ArrayType {
    pub element: Type,
    pub length: Option<u64>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct PointerType {
    pub pointee: Type,
    pub mutable: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum PassMode {
    Shared,
    Exclusive,
    Move,
}

impl PassMode {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Shared => "",
            Self::Exclusive => "mut ",
            Self::Move => "move ",
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct ParameterType {
    pub ty: Type,
    pub mode: PassMode,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct FunctionType {
    pub c_abi: bool,
    pub variadic: bool,
    pub unsafe_to_call: bool,
    pub parameters: Vec<ParameterType>,
    pub return_type: Type,
    pub borrowed_return: Option<BorrowReturn>,
}

pub fn is_c_variadic_value(ty: Type, types: &[FunctionType]) -> bool {
    match ty {
        Type::Integer(integer) => integer.bits() >= 32,
        Type::Float(FloatType::F64) | Type::Pointer(_) => true,
        Type::Function(id) => types.get(id).is_some_and(|signature| signature.c_abi),
        _ => false,
    }
}

#[derive(Clone)]
pub struct TypeTable<T> {
    pub types: Vec<T>,
    pub origins: Vec<Span>,
    ids: HashMap<T, usize>,
}

impl<T> Default for TypeTable<T> {
    fn default() -> Self {
        Self {
            types: Vec::new(),
            origins: Vec::new(),
            ids: HashMap::new(),
        }
    }
}

impl<T: Clone + Eq + Hash> TypeTable<T> {
    pub fn intern(&mut self, ty: T, span: Span) -> usize {
        *self.ids.entry(ty.clone()).or_insert_with(|| {
            let id = self.types.len();
            self.types.push(ty);
            self.origins.push(span);
            id
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Slot(Slot),
    Parameter(usize),
    Projection { index: usize, ty: Type },
    Raw { pointer: Value, ty: Type },
    UnitAddress,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Operation {
    CheckedArithmetic {
        op: BinaryOp,
        left: Value,
        right: Value,
    },
    IntegerCast {
        value: Value,
        from: IntegerType,
        to: IntegerType,
    },
    FloatArithmetic {
        op: BinaryOp,
        left: Value,
        right: Value,
    },
    FloatNegate(Value),
    Bitwise {
        op: BitwiseOp,
        left: Value,
        right: Value,
    },
    BitNot(Value),
    FloatCast {
        value: Value,
        to: Type,
    },
    CharCast {
        value: Value,
        to: Type,
    },
    Compare {
        op: Comparison,
        left: Value,
        right: Value,
    },
    Not(Value),
    Address(Place),
    PointerOffset {
        pointer: Value,
        count: Value,
    },
    MapMemory(Value),
    FileSyscall {
        number: u8,
        arguments: [Value; 3],
    },
    MonotonicClock(Place),
    UnmapMemory {
        pointer: Value,
        size: Value,
    },
    FunctionAddress(FunctionId),
    Load(Place),
    Record {
        id: AggregateId,
        fields: Vec<(usize, Value)>,
    },
    Tag(Value),
    Tagged {
        ty: Type,
        tag: u32,
    },
    Array {
        ty: Type,
        elements: Vec<Value>,
    },
    Slice {
        base: Place,
        length: u64,
    },
    String(String),
    ViewLength(Place),
    WriteText {
        descriptor: Value,
        view: Place,
        offset: Value,
    },
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct BorrowReturn {
    pub source: usize,
    pub mutable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Direct(FunctionId),
    Indirect(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorrowResult {
    Place(usize),
    View { index: usize, slot: Slot },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Instruction {
    Assert {
        condition: Value,
        success: usize,
    },
    Compute {
        result: usize,
        ty: Type,
        operation: Operation,
    },
    Store {
        place: Place,
        value: Value,
    },
    Destroy {
        place: Place,
        ty: Type,
    },
    Project {
        result: usize,
        base: Place,
        record: AggregateId,
        field: usize,
    },
    PayloadProject {
        result: usize,
        base: Place,
        ty: Type,
        tag: u32,
        field: usize,
    },
    Index {
        result: usize,
        base: Place,
        length: Option<u64>,
        element: Type,
        index: Value,
    },
    IndirectCall {
        callee: Value,
        arguments: Vec<Place>,
        return_type: Type,
        result: Option<usize>,
    },
    BorrowCall {
        callee: Callee,
        ty: Type,
        arguments: Vec<Place>,
        result: BorrowResult,
    },
    ForeignCall {
        callee: Callee,
        return_type: Type,
        arguments: Vec<Value>,
        result: Option<usize>,
    },
    Call {
        callee: FunctionId,
        // Argument storage in parameter order. Unit carries no storage.
        arguments: Vec<Place>,
        result: Option<usize>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Terminator {
    Return(Value),
    ReturnPlace(Place),
    Jump(BlockId),
    Branch {
        condition: Value,
        on_true: BlockId,
        on_false: BlockId,
    },
}

#[derive(Debug)]
pub struct BasicBlock {
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
    pub instruction_spans: Vec<Option<Span>>,
    pub terminator_span: Option<Span>,
}

/// Block zero is the entry. Slots belong to the function, and temporaries
/// are written once. A failed checked operation traps before execution continues.
#[derive(Debug)]
pub struct FunctionIr<'source> {
    pub name: &'source str,
    pub name_span: Span,
    pub symbol: String,
    pub module: ModuleId,
    pub test_name: Option<String>,
    pub foreign: Option<Foreign>,
    pub variadic: bool,
    pub parameter_types: Vec<Type>,
    pub parameter_modes: Vec<PassMode>,
    pub return_type: Type,
    pub borrowed_return: Option<BorrowReturn>,
    pub unsafe_to_call: bool,
    pub slots: Vec<Type>,
    pub temporary_count: usize,
    pub blocks: Vec<BasicBlock>,
}

#[derive(Debug)]
pub enum AggregateIr {
    Record(Vec<Type>),
    Sum {
        variants: Vec<Vec<Type>>,
        payload_size: u64,
        payload_alignment: u64,
    },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AggregateDrop {
    pub hook: Option<FunctionId>,
    pub required: bool,
}

pub fn requires_drop(mut ty: Type, aggregates: &[AggregateDrop], arrays: &[ArrayType]) -> bool {
    while let Type::Array(id) = ty {
        let Some(array) = arrays.get(id) else {
            return false;
        };
        if array.length == Some(0) {
            return false;
        }
        ty = array.element;
    }
    matches!(ty, Type::Aggregate(id) if aggregates.get(id).is_some_and(|drop| drop.required))
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub size: u64,
    pub alignment: u64,
}

#[derive(Debug)]
pub struct ProgramIr<'source> {
    pub architecture: crate::target::Architecture,
    pub aggregates: Vec<AggregateIr>,
    pub aggregate_drops: Vec<AggregateDrop>,
    pub aggregate_layouts: Vec<Layout>,
    pub arrays: Vec<ArrayType>,
    pub pointers: Vec<PointerType>,
    pub function_types: Vec<FunctionType>,
    pub functions: Vec<FunctionIr<'source>>,
}
