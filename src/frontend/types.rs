use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{
    AggregateDrop, AggregateId, AggregateIr, ArrayType, FloatType, FunctionType, Layout, ModuleId,
    PassMode, PointerType, Type, TypeTable,
};
use crate::parser::{AggregateDecl, AggregateKind, Program, TypeRef};
use crate::target::Architecture;

pub(super) struct Types<'source> {
    pub architecture: Architecture,
    pub items: Vec<Aggregate<'source>>,
    pub names: HashMap<(ModuleId, &'source str), AggregateId>,
    pub arrays: RefCell<TypeTable<ArrayType>>,
    pub pointers: RefCell<TypeTable<PointerType>>,
    pub function_types: RefCell<TypeTable<FunctionType>>,
    pub layouts: Vec<Layout>,
    layout_order: Vec<AggregateId>,
    pub aggregate_drops: Vec<AggregateDrop>,
}

pub(super) struct Aggregate<'source> {
    pub name: Span,
    pub copy: bool,
    pub c_layout: bool,
    pub stores_borrows: bool,
    pub public: bool,
    pub module: ModuleId,
    pub members: HashMap<&'source str, Member>,
    pub kind: Shape,
    pub ir: AggregateIr,
}

pub(super) enum Shape {
    Record,
    Enum,
    Result { ok: Type, error: Type },
}

#[derive(Clone, Copy)]
pub(super) struct Member {
    pub span: Span,
    pub index: usize,
    pub private: bool,
    pub referent: Option<Type>,
}

impl Aggregate<'_> {
    pub fn payloads(&self) -> Option<&[Vec<Type>]> {
        match &self.ir {
            AggregateIr::Sum { variants, .. } => Some(variants),
            AggregateIr::Record(_) => None,
        }
    }

    pub fn fields(&self) -> Option<&[Type]> {
        match &self.ir {
            AggregateIr::Record(fields) => Some(fields),
            AggregateIr::Sum { .. } => None,
        }
    }

    pub fn member(&self, index: usize) -> Span {
        self.members
            .values()
            .find(|member| member.index == index)
            .expect("member is declared")
            .span
    }
}

impl<'source> Types<'source> {
    pub(super) fn resolve(
        source: &'source str,
        program: &Program<'source>,
        architecture: Architecture,
    ) -> Result<Self, Diagnostic> {
        let text = |span: Span| &source[span.start..span.end];
        let mut declarations: Vec<Option<&AggregateDecl>> = vec![None; program.type_refs.len()];
        let mut names = HashMap::new();
        for declaration in &program.aggregates {
            let name = text(declaration.name);
            names.insert((declaration.module, name), declaration.id);
            if let Some(earlier) = declarations[declaration.id].replace(declaration) {
                let kind = match declaration.kind {
                    AggregateKind::Record(_) => "struct",
                    AggregateKind::Enum(_) => "enum",
                };
                let mut diagnostic = Diagnostic::source(
                    "FNG0023",
                    format!("duplicate {kind} `{name}`"),
                    declaration.name,
                );
                diagnostic.related = Some((earlier.name, "first declared here"));
                return Err(diagnostic);
            }
        }
        let mut items = Vec::new();
        let mut pointers = program.pointers.clone();
        for (&reference, declaration) in program.type_refs.iter().zip(&declarations) {
            let item = match reference {
                TypeRef::Named(span) => {
                    let declaration = declaration.ok_or_else(|| {
                        Diagnostic::source(
                            "FNG0023",
                            format!("unknown type `{}`", text(span)),
                            span,
                        )
                    })?;
                    Aggregate::declared(source, declaration, &mut pointers)?
                }
                TypeRef::Result {
                    ok,
                    error,
                    error_span,
                    span,
                } => {
                    if !declarations[error]
                        .is_some_and(|decl| matches!(decl.kind, AggregateKind::Enum(_)))
                    {
                        return Err(Diagnostic::source(
                            "FNG0032",
                            "a result error type must be a nominal enum",
                            error_span,
                        ));
                    }
                    let error = Type::Aggregate(error);
                    Aggregate {
                        name: span,
                        copy: false,
                        c_layout: false,
                        stores_borrows: false,
                        public: true,
                        module: 0,
                        members: HashMap::from([
                            (
                                "ok",
                                Member {
                                    span,
                                    index: 0,
                                    private: false,
                                    referent: None,
                                },
                            ),
                            (
                                "err",
                                Member {
                                    span,
                                    index: 1,
                                    private: false,
                                    referent: None,
                                },
                            ),
                        ]),
                        kind: Shape::Result { ok, error },
                        ir: sum(vec![vec![ok], vec![error]]),
                    }
                }
            };
            items.push(item);
        }
        let mut types = Self {
            architecture,
            items,
            names,
            arrays: RefCell::new(program.arrays.clone()),
            pointers: RefCell::new(pointers),
            function_types: RefCell::new(program.function_types.clone()),
            layouts: Vec::new(),
            layout_order: Vec::new(),
            aggregate_drops: Vec::new(),
        };
        for access in &program.type_accesses {
            let item = &types.items[access.id];
            if item.module != access.from && !item.public {
                let mut error = Diagnostic::source(
                    "FNG0035",
                    "type is private in the imported module",
                    access.name,
                );
                error.related = Some((item.name, "private type declared here"));
                return Err(error);
            }
        }
        // Stored borrows are a local-only type. Exclude indirect type occurrences
        // before layout and signature validation.
        for item in &types.items {
            for ty in item.field_types() {
                types.require_no_holder(ty, item.name)?;
            }
        }
        for (array, &span) in program.arrays.types.iter().zip(&program.arrays.origins) {
            types.require_no_holder(array.element, span)?;
        }
        for (pointer, &span) in program.pointers.types.iter().zip(&program.pointers.origins) {
            types.require_no_holder(pointer.pointee, span)?;
        }
        types.resolve_layouts()?;
        let signatures = types.function_types.borrow();
        for item in &types.items {
            if item.c_layout {
                let fields = item.fields().expect("a C layout declaration is a record");
                if fields.is_empty()
                    || fields
                        .iter()
                        .any(|&ty| !types.c_compatible(ty, &signatures))
                {
                    return Err(Diagnostic::source(
                        "FNG0037",
                        "a C-layout struct needs at least one interoperable field",
                        item.name,
                    ));
                }
            }
        }
        for (signature, &span) in signatures.types.iter().zip(&signatures.origins) {
            types.require_no_holder(signature.return_type, span)?;
            for parameter in &signature.parameters {
                types.validate_holder_parameter(
                    parameter.ty,
                    parameter.mode,
                    signature.c_abi,
                    span,
                )?;
            }
            if signature.c_abi
                && (signature.borrowed_return.is_some()
                    || (signature.variadic && architecture != Architecture::X86_64)
                    || !types.c_types(
                        signature.return_type,
                        signature.parameters.iter().map(|p| p.ty),
                        &signatures,
                    ))
            {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "C function type requires interoperable by-value types",
                    span,
                ));
            }
            if let Some(borrow) = signature.borrowed_return {
                let mode = signature
                    .parameters
                    .get(borrow.source)
                    .map(|parameter| parameter.mode);
                if !matches!(mode, Some(PassMode::Shared | PassMode::Exclusive))
                    || (borrow.mutable
                        && (mode != Some(PassMode::Exclusive)
                            || signature.return_type == Type::Str))
                {
                    return Err(Diagnostic::source(
                        "FNG0038",
                        "invalid origin for the borrowed function result",
                        span,
                    ));
                }
            }
            if signature
                .parameters
                .iter()
                .any(|parameter| parameter.mode == PassMode::Move && types.is_copy(parameter.ty))
            {
                return Err(Diagnostic::source(
                    "FNG0026",
                    "a `move` parameter requires a move-only type",
                    span,
                ));
            }
        }
        drop(signatures);
        for declaration in program
            .aggregates
            .iter()
            .filter(|declaration| declaration.public)
        {
            match &declaration.kind {
                AggregateKind::Record(fields) => {
                    for field in fields.iter().filter(|field| !field.private) {
                        types.require_public(field.ty, field.name)?;
                    }
                }
                AggregateKind::Enum(variants) => {
                    for variant in variants {
                        for &ty in &variant.payload {
                            types.require_public(ty, variant.name)?;
                        }
                    }
                }
            }
        }
        Ok(types)
    }

    fn resolve_layouts(&mut self) -> Result<(), Diagnostic> {
        let mut dependents = vec![Vec::new(); self.items.len()];
        let mut remaining = vec![0; self.items.len()];
        for (id, item) in self.items.iter().enumerate() {
            for ty in item.field_types() {
                if let Some(dependency) = self.by_value_nominal(ty) {
                    remaining[id] += 1;
                    dependents[dependency].push(id);
                }
            }
        }
        let mut known: VecDeque<_> = (0..remaining.len())
            .filter(|&id| remaining[id] == 0)
            .collect();
        let mut layouts = vec![Layout::EMPTY; self.items.len()];
        let arrays = self.arrays.borrow();
        while let Some(id) = known.pop_front() {
            self.layout_order.push(id);
            let item = &self.items[id];
            let all_copy = item.field_types().all(|ty| self.is_copy(ty));
            if item.copy && !all_copy {
                let description = if matches!(item.kind, Shape::Record) {
                    "fields"
                } else {
                    "variant payloads"
                };
                return Err(Diagnostic::source(
                    "FNG0026",
                    format!("a Copy type requires Copy {description}"),
                    item.name,
                ));
            }
            let item = &mut self.items[id];
            if matches!(item.kind, Shape::Result { .. }) {
                item.copy = all_copy;
            }
            layouts[id] = match &mut item.ir {
                AggregateIr::Record(fields) => {
                    Layout::structure(fields, &layouts, &arrays.types, item.name)?
                }
                AggregateIr::Sum {
                    variants,
                    payload_size,
                    payload_alignment,
                } => {
                    let mut payload = Layout::EMPTY;
                    for fields in variants {
                        let variant =
                            Layout::structure(fields, &layouts, &arrays.types, item.name)?;
                        payload.size = payload.size.max(variant.size);
                        payload.alignment = payload.alignment.max(variant.alignment);
                    }
                    *payload_size = payload.size.next_multiple_of(payload.alignment);
                    *payload_alignment = payload.alignment;
                    Layout::scalar(4)
                        .extend(payload, item.name)?
                        .finish(item.name)?
                }
            };
            for &dependent in &dependents[id] {
                remaining[dependent] -= 1;
                if remaining[dependent] == 0 {
                    known.push_back(dependent);
                }
            }
        }
        if let Some(id) = remaining.iter().position(|&count| count != 0) {
            return Err(Diagnostic::source(
                "FNG0025",
                "this type leads to a recursive by-value layout",
                self.items[id].name,
            ));
        }
        for (&array, &span) in arrays.types.iter().zip(&arrays.origins) {
            if let Some(length) = array.length {
                Layout::of(array.element, &layouts, &arrays.types, span)?.array(length, span)?;
            }
        }
        self.layouts = layouts;
        Ok(())
    }

    fn by_value_nominal(&self, mut ty: Type) -> Option<AggregateId> {
        while let Type::Array(id) = ty {
            ty = self.arrays.borrow().types[id].element;
        }
        if let Type::Aggregate(id) = ty {
            Some(id)
        } else {
            None
        }
    }

    pub fn c_types(
        &self,
        result: Type,
        parameters: impl Iterator<Item = Type>,
        signatures: &TypeTable<FunctionType>,
    ) -> bool {
        (result == Type::Unit || self.c_compatible(result, signatures))
            && parameters
                .into_iter()
                .all(|ty| self.c_compatible(ty, signatures))
    }

    fn c_compatible(&self, ty: Type, signatures: &TypeTable<FunctionType>) -> bool {
        if self.architecture != Architecture::X86_64 {
            return matches!(ty, Type::Pointer(_))
                || matches!(ty, Type::Integer(integer) if integer.bits() >= 32);
        }
        match ty {
            Type::Integer(_) | Type::Float(_) | Type::Pointer(_) | Type::Bool => true,
            Type::Aggregate(id) => self.items[id].c_layout,
            Type::Function(id) => signatures.types[id].c_abi,
            _ => false,
        }
    }

    pub fn require_public(&self, ty: Type, span: Span) -> Result<(), Diagnostic> {
        if let Some(array) = self.array(ty) {
            return self.require_public(array.element, span);
        }
        if let Some(pointer) = self.pointer(ty) {
            return self.require_public(pointer.pointee, span);
        }
        if let Type::Function(id) = ty {
            let functions = self.function_types.borrow();
            let signature = &functions.types[id];
            for parameter in &signature.parameters {
                self.require_public(parameter.ty, span)?;
            }
            return self.require_public(signature.return_type, span);
        }
        if let Type::Aggregate(id) = ty {
            let item = &self.items[id];
            if let Shape::Result { ok, error } = item.kind {
                self.require_public(ok, span)?;
                self.require_public(error, span)?;
            } else if !item.public {
                let mut error = Diagnostic::source(
                    "FNG0035",
                    "a public declaration exposes a private type",
                    span,
                );
                error.related = Some((item.name, "private type declared here"));
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn resolve_destruction(&mut self, hooks: Vec<Option<crate::ir::FunctionId>>) {
        self.aggregate_drops = hooks
            .into_iter()
            .map(|hook| AggregateDrop {
                hook,
                required: hook.is_some(),
            })
            .collect();
        let arrays = self.arrays.borrow();
        for &id in &self.layout_order {
            if self.items[id]
                .field_types()
                .any(|ty| crate::ir::requires_drop(ty, &self.aggregate_drops, &arrays.types))
            {
                self.aggregate_drops[id].required = true;
            }
        }
    }

    pub fn stores_borrows(&self, ty: Type) -> bool {
        matches!(ty, Type::Aggregate(id) if self.items[id].stores_borrows)
    }

    pub fn validate_holder_parameter(
        &self,
        ty: Type,
        mode: PassMode,
        foreign: bool,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if !foreign && mode == PassMode::Shared && self.stores_borrows(ty) {
            return Ok(());
        }
        self.require_no_holder(ty, span)
    }

    pub fn require_no_holder(&self, mut ty: Type, span: Span) -> Result<(), Diagnostic> {
        loop {
            if let Some(array) = self.array(ty) {
                ty = array.element;
            } else if let Some(pointer) = self.pointer(ty) {
                ty = pointer.pointee;
            } else {
                break;
            }
        }
        if self.stores_borrows(ty) {
            return Err(Diagnostic::source(
                "FNG0040",
                "this position cannot hold a struct with borrowed fields",
                span,
            ));
        }
        Ok(())
    }

    pub fn requires_drop(&self, ty: Type) -> bool {
        crate::ir::requires_drop(ty, &self.aggregate_drops, &self.arrays.borrow().types)
    }

    pub fn is_copy(&self, mut ty: Type) -> bool {
        while let Type::Array(id) = ty {
            ty = self.arrays.borrow().types[id].element;
        }
        !matches!(ty, Type::Aggregate(id) if !self.items[id].copy)
    }

    pub fn array_type(&self, element: Type, length: u64, span: Span) -> Result<Type, Diagnostic> {
        let mut arrays = self.arrays.borrow_mut();
        Layout::of(element, &self.layouts, &arrays.types, span)?.array(length, span)?;
        Ok(Type::Array(arrays.intern(
            ArrayType {
                element,
                length: Some(length),
            },
            span,
        )))
    }

    pub fn pointer_type(&self, pointee: Type, mutable: bool, span: Span) -> Type {
        Type::Pointer(
            self.pointers
                .borrow_mut()
                .intern(PointerType { pointee, mutable }, span),
        )
    }

    pub fn pointer(&self, ty: Type) -> Option<PointerType> {
        if let Type::Pointer(id) = ty {
            Some(self.pointers.borrow().types[id])
        } else {
            None
        }
    }

    pub fn array(&self, ty: Type) -> Option<ArrayType> {
        match ty {
            Type::Array(id) | Type::Slice(id) => Some(self.arrays.borrow().types[id]),
            _ => None,
        }
    }
}

impl<'source> Aggregate<'source> {
    fn declared(
        source: &'source str,
        declaration: &AggregateDecl,
        pointers: &mut TypeTable<PointerType>,
    ) -> Result<Self, Diagnostic> {
        let mut members: HashMap<&str, Member> = HashMap::new();
        let mut stores_borrows = false;
        let mut register = |index, span: Span, is_variant, private, referent| {
            let name = &source[span.start..span.end];
            if let Some(earlier) = members.insert(
                name,
                Member {
                    span,
                    index,
                    private,
                    referent,
                },
            ) {
                let (id, kind) = if is_variant {
                    ("FNG0030", "variant")
                } else {
                    ("FNG0024", "field")
                };
                let mut diagnostic =
                    Diagnostic::source(id, format!("duplicate {kind} `{name}`"), span);
                diagnostic.related = Some((earlier.span, "first declared here"));
                return Err(diagnostic);
            }
            Ok(())
        };
        let (kind, ir) = match &declaration.kind {
            AggregateKind::Record(fields) => {
                let mut types = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    let referent = field.borrowed.then_some(field.ty);
                    register(index, field.name, false, field.private, referent)?;
                    let ty = if let Some(pointee) = referent {
                        if declaration.copy {
                            return Err(Diagnostic::source(
                                "FNG0040",
                                "a borrowed field requires a move-only native struct",
                                field.name,
                            ));
                        }
                        stores_borrows = true;
                        Type::Pointer(pointers.intern(
                            PointerType {
                                pointee,
                                mutable: false,
                            },
                            field.name,
                        ))
                    } else {
                        field.ty
                    };
                    types.push(ty);
                }
                (Shape::Record, AggregateIr::Record(types))
            }
            AggregateKind::Enum(variants) => {
                let mut payloads = Vec::new();
                for (index, variant) in variants.iter().enumerate() {
                    register(index, variant.name, true, false, None)?;
                    payloads.push(variant.payload.clone());
                }
                (Shape::Enum, sum(payloads))
            }
        };
        Ok(Self {
            name: declaration.name,
            copy: declaration.copy,
            c_layout: declaration.c_layout,
            stores_borrows,
            public: declaration.public,
            module: declaration.module,
            members,
            kind,
            ir,
        })
    }

    fn field_types(&self) -> impl Iterator<Item = Type> {
        match &self.ir {
            AggregateIr::Record(fields) => std::slice::from_ref(fields),
            AggregateIr::Sum { variants, .. } => variants.as_slice(),
        }
        .iter()
        .flatten()
        .copied()
    }
}

fn sum(variants: Vec<Vec<Type>>) -> AggregateIr {
    AggregateIr::Sum {
        variants,
        payload_size: 0,
        payload_alignment: 1,
    }
}

impl Layout {
    const EMPTY: Self = Self {
        size: 0,
        alignment: 1,
    };

    fn scalar(bytes: u64) -> Self {
        Self {
            size: bytes,
            alignment: bytes,
        }
    }

    fn of(ty: Type, known: &[Self], arrays: &[ArrayType], span: Span) -> Result<Self, Diagnostic> {
        Ok(match ty {
            Type::Unit => Self::EMPTY,
            Type::Bool => Self::scalar(1),
            Type::Char | Type::Float(FloatType::F32) => Self::scalar(4),
            Type::Float(FloatType::F64) => Self::scalar(8),
            Type::Pointer(_) | Type::Function(_) => {
                Self::scalar(u64::from(crate::target::POINTER_BYTES))
            }
            Type::Integer(ty) => Self::scalar(u64::from(ty.bits()) / 8),
            Type::Aggregate(id) => known[id],
            Type::Array(id) => {
                let array = arrays[id];
                Self::of(array.element, known, arrays, span)?
                    .array(array.length.expect("array has a length"), span)?
            }
            Type::Slice(_) | Type::Str => {
                let word = u64::from(crate::target::POINTER_BYTES);
                Self {
                    size: word * 2,
                    alignment: word,
                }
            }
        })
    }

    fn array(self, length: u64, span: Span) -> Result<Self, Diagnostic> {
        Self::checked(self.size.saturating_mul(length), self.alignment, span)
    }

    fn structure(
        fields: &[Type],
        known: &[Self],
        arrays: &[ArrayType],
        span: Span,
    ) -> Result<Self, Diagnostic> {
        fields
            .iter()
            .try_fold(Self::EMPTY, |layout, &ty| {
                layout.extend(Self::of(ty, known, arrays, span)?, span)
            })?
            .finish(span)
    }

    fn extend(self, field: Self, span: Span) -> Result<Self, Diagnostic> {
        let size = self.size.next_multiple_of(field.alignment) + field.size;
        Self::checked(size, self.alignment.max(field.alignment), span)
    }

    fn finish(self, span: Span) -> Result<Self, Diagnostic> {
        Self::checked(
            self.size.next_multiple_of(self.alignment),
            self.alignment,
            span,
        )
    }

    fn checked(size: u64, alignment: u64, span: Span) -> Result<Self, Diagnostic> {
        if size > crate::ir::IntegerType::Isize.maximum() as u64 {
            return Err(Diagnostic::source(
                "FNG0025",
                "type exceeds the target object size limit",
                span,
            ));
        }
        Ok(Self { size, alignment })
    }
}
