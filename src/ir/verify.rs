use super::*;

type Check<T = ()> = Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Definition {
    Value(Type),
    Place(Type),
    Label,
}

pub fn verify(program: &ProgramIr<'_>) -> Result<(), String> {
    if program.aggregate_drops.len() != program.aggregates.len()
        || program.aggregate_layouts.len() != program.aggregates.len()
    {
        return Err(
            "invalid Fang IR: destruction metadata disagrees with type declarations".into(),
        );
    }
    for (id, metadata) in program.aggregate_drops.iter().enumerate() {
        if let Some(hook) = metadata.hook {
            let valid = program.functions.get(hook).is_some_and(|function| {
                function.foreign.is_none()
                    && function.borrowed_return.is_none()
                    && function.parameter_types == [Type::Aggregate(id)]
                    && function.parameter_modes == [PassMode::Exclusive]
                    && function.return_type == Type::Unit
            });
            if !metadata.required || !valid {
                return Err(format!(
                    "invalid Fang IR: wrong destruction hook for aggregate {id}"
                ));
            }
        }
    }
    for function in &program.functions {
        let verifier = Verifier {
            program,
            function,
            definitions: vec![None; function.temporary_count],
        };
        verifier
            .function()
            .map_err(|reason| format!("invalid Fang IR in `{}`: {reason}", function.symbol))?;
    }
    Ok(())
}

struct Verifier<'program, 'source> {
    program: &'program ProgramIr<'source>,
    function: &'program FunctionIr<'source>,
    definitions: Vec<Option<Definition>>,
}

impl Verifier<'_, '_> {
    fn function(mut self) -> Check {
        let function = self.function;
        require(
            function.parameter_modes.len() == function.parameter_types.len(),
            "inconsistent parameter signature",
        )?;
        if let Some(borrow) = function.borrowed_return {
            let mode = function.parameter_modes.get(borrow.source);
            require(
                function.foreign.is_none()
                    && matches!(mode, Some(PassMode::Shared | PassMode::Exclusive))
                    && (!borrow.mutable || mode == Some(&PassMode::Exclusive)),
                "invalid borrowed return signature",
            )?;
        }
        if function.foreign == Some(Foreign::Import) {
            return require(
                function.blocks.is_empty() && function.slots.is_empty(),
                "an imported function has a body",
            );
        }
        require(!function.blocks.is_empty(), "missing entry block")?;
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Some((id, definition)) = self.definition(instruction)? {
                let slot = self
                    .definitions
                    .get_mut(id)
                    .ok_or("instruction result is out of range")?;
                require(
                    slot.replace(definition).is_none(),
                    "duplicate instruction result",
                )?;
            }
        }
        for block in &function.blocks {
            for instruction in &block.instructions {
                self.instruction(instruction)?;
            }
            match block.terminator {
                Terminator::Return(value) => {
                    require(
                        function.borrowed_return.is_none(),
                        "borrowed-return function returns an owned value",
                    )?;
                    self.value_type(value, function.return_type)?;
                }
                Terminator::ReturnPlace(place) => {
                    require(
                        function.borrowed_return.is_some(),
                        "owned-return function returns a place",
                    )?;
                    self.place_type(place, function.return_type)?;
                }
                Terminator::Jump(target) => self.block(target)?,
                Terminator::Branch {
                    condition,
                    on_true,
                    on_false,
                } => {
                    self.value_type(condition, Type::Bool)?;
                    self.block(on_true)?;
                    self.block(on_false)?;
                }
            }
        }
        Ok(())
    }

    fn definition(&self, instruction: &Instruction) -> Check<Option<(usize, Definition)>> {
        Ok(match *instruction {
            Instruction::Assert { success, .. } => Some((success, Definition::Label)),
            Instruction::Store { .. } | Instruction::Destroy { .. } => None,
            Instruction::Compute { result, ty, .. } => {
                require(ty != Type::Unit, "unit instruction result")?;
                Some((result, Definition::Value(ty)))
            }
            Instruction::Project {
                result,
                record,
                field,
                ..
            } => Some((result, Definition::Place(self.field(record, field)?))),
            Instruction::PayloadProject {
                result,
                ty,
                tag,
                field,
                ..
            } => Some((result, Definition::Place(self.payload(ty, tag, field)?))),
            Instruction::Index {
                result, element, ..
            } => Some((result, Definition::Place(element))),
            Instruction::BorrowCall { ty, result, .. } => match result {
                BorrowResult::Place(index) => {
                    require(!ty.is_view(), "a view return needs a descriptor slot")?;
                    Some((index, Definition::Place(ty)))
                }
                BorrowResult::View { index, slot } => {
                    require(ty.is_view(), "a place return cannot use a view descriptor")?;
                    self.place_type(Place::Slot(slot), ty)?;
                    Some((index, Definition::Value(ty)))
                }
            },
            Instruction::Call { callee, result, .. } => {
                Self::call_result(result, self.callee(callee)?.return_type)?
            }
            Instruction::ForeignCall {
                return_type,
                result,
                ..
            } => Self::call_result(result, return_type)?,
            Instruction::IndirectCall {
                return_type,
                result,
                ..
            } => Self::call_result(result, return_type)?,
        })
    }

    fn call_result(result: Option<usize>, ty: Type) -> Check<Option<(usize, Definition)>> {
        require(
            result.is_some() == (ty != Type::Unit),
            "call result disagrees with return type",
        )?;
        Ok(result.map(|id| (id, Definition::Value(ty))))
    }

    fn instruction(&self, instruction: &Instruction) -> Check {
        match *instruction {
            Instruction::Assert { condition, .. } => self.value_type(condition, Type::Bool),
            Instruction::Compute {
                ty, ref operation, ..
            } => self.operation(operation, ty),
            Instruction::Store { place, value } => {
                require(value.ty() != Type::Unit, "unit store")?;
                self.value_type(value, self.place(place)?)
            }
            Instruction::Destroy { place, ty } => {
                require(
                    requires_drop(ty, &self.program.aggregate_drops, &self.program.arrays),
                    "destruction has no registered work",
                )?;
                self.place_type(place, ty)
            }
            Instruction::Project { base, record, .. } => {
                self.place_type(base, Type::Aggregate(record))
            }
            Instruction::PayloadProject { base, ty, .. } => self.place_type(base, ty),
            Instruction::Index {
                base,
                length,
                element,
                index,
                ..
            } => {
                self.value_type(index, Type::USIZE)?;
                let base_ty = self.place(base)?;
                if base_ty == Type::Str {
                    return require(
                        length.is_none() && element == Type::Integer(IntegerType::U8),
                        "invalid string byte index",
                    );
                }
                let array = self.array(base_ty)?;
                require(
                    array.length == length && array.element == element,
                    "index disagrees with its array or view",
                )
            }
            Instruction::Call {
                callee,
                ref arguments,
                ..
            } => {
                let target = self.callee(callee)?;
                require(
                    target.foreign.is_none() && target.borrowed_return.is_none(),
                    "owned call targets an incompatible signature",
                )?;
                self.borrow_arguments(arguments, target.parameter_types.iter().copied())
            }
            Instruction::BorrowCall {
                callee,
                ty,
                ref arguments,
                ..
            } => match callee {
                Callee::Direct(callee) => {
                    let target = self.callee(callee)?;
                    require(
                        target.foreign.is_none()
                            && target.borrowed_return.is_some()
                            && target.return_type == ty,
                        "borrowed call targets an incompatible signature",
                    )?;
                    self.borrow_arguments(arguments, target.parameter_types.iter().copied())
                }
                Callee::Indirect(callee) => {
                    let signature = self.signature(self.value(callee)?)?;
                    require(
                        signature.borrowed_return.is_some() && signature.return_type == ty,
                        "indirect borrowed call targets an incompatible signature",
                    )?;
                    self.borrow_arguments(
                        arguments,
                        signature.parameters.iter().map(|parameter| parameter.ty),
                    )
                }
            },
            Instruction::IndirectCall {
                callee,
                ref arguments,
                return_type,
                ..
            } => {
                let signature = self.signature(self.value(callee)?)?;
                require(
                    !signature.c_abi
                        && signature.borrowed_return.is_none()
                        && signature.return_type == return_type,
                    "indirect call has a mismatched result type",
                )?;
                self.borrow_arguments(
                    arguments,
                    signature.parameters.iter().map(|parameter| parameter.ty),
                )
            }
            Instruction::ForeignCall {
                callee,
                return_type,
                ref arguments,
                ..
            } => match callee {
                Callee::Direct(id) => {
                    let target = self.callee(id)?;
                    require(target.foreign.is_some(), "C call requires a C target")?;
                    require(
                        target.return_type == return_type,
                        "C call return type disagrees with target",
                    )?;
                    self.c_arguments(
                        arguments,
                        target.parameter_types.iter().copied(),
                        target.variadic,
                    )
                }
                Callee::Indirect(value) => {
                    let target = self.signature(self.value(value)?)?;
                    require(target.c_abi, "indirect C call requires a C target")?;
                    require(
                        target.return_type == return_type,
                        "C call return type disagrees with target",
                    )?;
                    self.c_arguments(
                        arguments,
                        target.parameters.iter().map(|param| param.ty),
                        target.variadic,
                    )
                }
            },
        }
    }

    fn c_arguments(
        &self,
        arguments: &[Value],
        parameters: impl ExactSizeIterator<Item = Type>,
        variadic: bool,
    ) -> Check {
        let fixed = parameters.len();
        require(
            arguments.len() >= fixed && (variadic || arguments.len() == fixed),
            "C call argument count disagrees with target",
        )?;
        for (&value, ty) in arguments[..fixed].iter().zip(parameters) {
            self.value_type(value, ty)?;
        }
        for &value in &arguments[fixed..] {
            require(
                is_c_variadic_value(self.value(value)?, &self.program.function_types),
                "invalid C variadic argument",
            )?;
        }
        Ok(())
    }

    fn operation(&self, operation: &Operation, ty: Type) -> Check {
        match *operation {
            Operation::CheckedArithmetic { left, right, .. }
            | Operation::Bitwise { left, right, .. } => {
                require(
                    matches!(ty, Type::Integer(_)),
                    "integer operation requires an integer type",
                )?;
                self.values(&[left, right], &[ty, ty])
            }
            Operation::BitNot(value) => {
                require(
                    matches!(ty, Type::Integer(_)),
                    "bit complement requires an integer type",
                )?;
                self.value_type(value, ty)
            }
            Operation::FloatArithmetic { left, right, .. } => {
                require(
                    matches!(ty, Type::Float(_)),
                    "float arithmetic requires a float type",
                )?;
                self.values(&[left, right], &[ty, ty])
            }
            Operation::FloatNegate(value) => {
                require(
                    matches!(ty, Type::Float(_)),
                    "float negation requires a float type",
                )?;
                self.value_type(value, ty)
            }
            Operation::IntegerCast { value, from, to } => {
                require(
                    ty == Type::Integer(to),
                    "integer cast has an incorrect result type",
                )?;
                self.value_type(value, Type::Integer(from))
            }
            Operation::FloatCast { value, to } => {
                let from = self.value(value)?;
                require(
                    ty == to
                        && ty.is_numeric()
                        && from.is_numeric()
                        && (matches!(ty, Type::Float(_)) || matches!(from, Type::Float(_))),
                    "invalid float conversion",
                )
            }
            Operation::CharCast { value, to } => {
                let from = self.value(value)?;
                let u32 = Type::Integer(IntegerType::U32);
                require(
                    ty == to
                        && ((from == u32 && to == Type::Char) || (from == Type::Char && to == u32)),
                    "invalid char conversion",
                )
            }
            Operation::Compare { left, right, .. } => {
                require(ty == Type::Bool, "comparison must produce bool")?;
                self.value_type(right, self.value(left)?)
            }
            Operation::Not(value) => {
                require(ty == Type::Bool, "logical negation must produce bool")?;
                self.value_type(value, Type::Bool)
            }
            Operation::Address(place) => self.place_type(place, self.pointee(ty)?),
            Operation::PointerOffset { pointer, count } => {
                self.pointee(ty)?;
                self.value_type(pointer, ty)?;
                self.value_type(count, Type::USIZE)
            }
            Operation::MonotonicClock(place) => {
                let array = self.array(self.place(place)?)?;
                require(
                    ty == Type::Integer(IntegerType::I64)
                        && array.element == ty
                        && array.length == Some(2),
                    "invalid native clock output",
                )
            }
            Operation::MapMemory(size) => {
                self.mapping_pointer(ty)?;
                self.value_type(size, Type::USIZE)
            }
            Operation::FileSyscall {
                number,
                arguments: [first, second, third],
            } => {
                let integer = Type::Integer(IntegerType::I64);
                require(
                    self.program.architecture == crate::target::Architecture::X86_64,
                    "file operation requires Linux x86-64",
                )?;
                require(ty == integer, "invalid file operation result")?;
                let pointer = |value: Value, mutable| {
                    self.value(value)?;
                    let Type::Pointer(id) = value.ty() else {
                        return Err("file operation requires a byte pointer");
                    };
                    let pointer = self
                        .program
                        .pointers
                        .get(id)
                        .ok_or("invalid file pointer type")?;
                    require(
                        pointer.pointee == Type::Integer(IntegerType::U8)
                            && pointer.mutable == mutable,
                        "invalid file byte pointer type",
                    )
                };
                match number {
                    0 | 1 => {
                        self.value_type(first, integer)?;
                        pointer(second, number == 0)?;
                        self.value_type(third, Type::USIZE)
                    }
                    2 => {
                        pointer(first, false)?;
                        self.value_type(second, integer)?;
                        self.value_type(third, integer)
                    }
                    3 => {
                        self.value_type(first, integer)?;
                        self.value_type(second, integer)?;
                        self.value_type(third, integer)
                    }
                    _ => Err("invalid file operation number"),
                }
            }
            Operation::UnmapMemory { pointer, size } => {
                self.mapping_pointer(pointer.ty())?;
                self.value(pointer)?;
                require(
                    ty == Type::Integer(IntegerType::I64),
                    "incorrect unmap result",
                )?;
                self.value_type(size, Type::USIZE)
            }
            Operation::FunctionAddress(callee) => {
                let signature = self.signature(ty)?;
                let target = self.callee(callee)?;
                require(
                    signature.c_abi == target.foreign.is_some()
                        && signature.variadic == target.variadic
                        && signature.unsafe_to_call == target.unsafe_to_call
                        && signature.borrowed_return == target.borrowed_return
                        && signature.return_type == target.return_type
                        && signature.parameters.len() == target.parameter_types.len()
                        && signature
                            .parameters
                            .iter()
                            .zip(target.parameter_types.iter().zip(&target.parameter_modes))
                            .all(|(a, (&ty, &mode))| a.ty == ty && a.mode == mode),
                    "function address has a mismatched signature",
                )
            }
            Operation::Load(place) => self.place_type(place, ty),
            Operation::Record { id, ref fields } => {
                let Some(AggregateIr::Record(expected)) = self.program.aggregates.get(id) else {
                    return Err("record construction requires a record type");
                };
                require(
                    ty == Type::Aggregate(id) && expected.len() == fields.len(),
                    "invalid record construction",
                )?;
                let mut registered = vec![false; expected.len()];
                for &(field, value) in fields {
                    let entry = registered
                        .get_mut(field)
                        .ok_or("record field out of range")?;
                    require(!std::mem::replace(entry, true), "repeated record field")?;
                    self.value_type(value, expected[field])?;
                }
                Ok(())
            }
            Operation::Tag(value) => {
                require(
                    ty == Type::Integer(IntegerType::U32),
                    "tag must produce u32",
                )?;
                self.variants(self.value(value)?).map(|_| ())
            }
            Operation::Tagged { ty: tagged, tag } => require(
                ty == tagged && (tag as usize) < self.variants(tagged)?.len(),
                "invalid tagged construction",
            ),
            Operation::Array {
                ty: array,
                ref elements,
            } => {
                let signature = self.array(array)?;
                require(
                    ty == array && signature.length == Some(elements.len() as u64),
                    "array length disagrees with initializer",
                )?;
                elements
                    .iter()
                    .try_for_each(|&value| self.value_type(value, signature.element))
            }
            Operation::Slice { base, length } => {
                let view = self.array(ty)?;
                let storage = self.array(self.place(base)?)?;
                require(
                    view.length.is_none()
                        && storage.length == Some(length)
                        && view.element == storage.element,
                    "slice view disagrees with backing array",
                )
            }
            Operation::String(_) => require(ty == Type::Str, "string must produce a str view"),
            Operation::ViewLength(place) => require(
                ty == Type::USIZE && matches!(self.place(place)?, Type::Slice(_) | Type::Str),
                "length operation requires a view and returns usize",
            ),
            Operation::WriteText {
                descriptor,
                view,
                offset,
            } => {
                require(
                    ty == Type::Integer(IntegerType::I64),
                    "incorrect native write result type",
                )?;
                self.value_type(descriptor, Type::Integer(IntegerType::I64))?;
                self.place_type(view, Type::Str)?;
                self.value_type(offset, Type::USIZE)
            }
        }
    }

    fn value(&self, value: Value) -> Check<Type> {
        let ty = value.ty();
        match value {
            Value::Temporary { index, .. } => require(
                self.definitions.get(index) == Some(&Some(Definition::Value(ty))),
                "undefined or mistyped value",
            )?,
            Value::Incoming { index, .. } => require(
                self.function.foreign == Some(Foreign::Definition)
                    && self.function.parameter_types.get(index) == Some(&ty),
                "invalid incoming C parameter",
            )?,
            Value::Null(_) => {
                self.pointee(ty)?;
            }
            _ => {}
        }
        Ok(ty)
    }

    fn place(&self, place: Place) -> Check<Type> {
        match place {
            Place::Slot(id) => self.function.slots.get(id).copied().ok_or("unknown slot"),
            Place::Parameter(id) => {
                require(
                    self.function.foreign.is_none(),
                    "Fang parameter place in a foreign function",
                )?;
                self.function
                    .parameter_types
                    .get(id)
                    .copied()
                    .ok_or("unknown parameter")
            }
            Place::Projection { index, ty } => {
                require(
                    self.definitions.get(index) == Some(&Some(Definition::Place(ty))),
                    "undefined or mistyped place",
                )?;
                Ok(ty)
            }
            Place::UnitAddress => Ok(Type::Unit),
            Place::Raw { pointer, ty } => {
                require(
                    self.pointee(self.value(pointer)?)? == ty,
                    "raw place disagrees with pointer type",
                )?;
                Ok(ty)
            }
        }
    }

    fn place_type(&self, place: Place, ty: Type) -> Check {
        require(
            self.place(place)? == ty,
            "place disagrees with expected type",
        )
    }

    fn value_type(&self, value: Value, ty: Type) -> Check {
        require(
            self.value(value)? == ty,
            "value disagrees with expected type",
        )
    }

    fn values(&self, values: &[Value], types: &[Type]) -> Check {
        require(values.len() == types.len(), "wrong number of operands")?;
        values
            .iter()
            .zip(types)
            .try_for_each(|(&value, &ty)| self.value_type(value, ty))
    }

    fn borrow_arguments(
        &self,
        arguments: &[Place],
        parameters: impl Iterator<Item = Type>,
    ) -> Check {
        let mut arguments = arguments.iter().copied();
        for ty in parameters.filter(|ty| *ty != Type::Unit) {
            self.place_type(arguments.next().ok_or("missing call argument place")?, ty)?;
        }
        require(arguments.next().is_none(), "extra call argument place")
    }

    fn field(&self, record: AggregateId, field: usize) -> Check<Type> {
        let Some(AggregateIr::Record(fields)) = self.program.aggregates.get(record) else {
            return Err("field projection requires a record");
        };
        fields
            .get(field)
            .copied()
            .ok_or("field projection out of range")
    }

    fn variants(&self, ty: Type) -> Check<&[Vec<Type>]> {
        if let Type::Aggregate(id) = ty
            && let Some(AggregateIr::Sum { variants, .. }) = self.program.aggregates.get(id)
        {
            return Ok(variants);
        }
        Err("expected a tagged type")
    }

    fn payload(&self, ty: Type, tag: u32, field: usize) -> Check<Type> {
        self.variants(ty)?
            .get(tag as usize)
            .and_then(|variant| variant.get(field))
            .copied()
            .ok_or("payload project out of range")
    }

    fn array(&self, ty: Type) -> Check<ArrayType> {
        match ty {
            Type::Array(id) | Type::Slice(id) => self
                .program
                .arrays
                .get(id)
                .copied()
                .ok_or("unknown array or view type"),
            _ => Err("expected an array or slice type"),
        }
    }

    fn mapping_pointer(&self, ty: Type) -> Check<()> {
        require(
            self.pointee(ty)? == Type::Integer(IntegerType::U8),
            "invalid mapping pointer",
        )
    }

    fn pointee(&self, ty: Type) -> Check<Type> {
        if let Type::Pointer(id) = ty {
            return self
                .program
                .pointers
                .get(id)
                .map(|ptr| ptr.pointee)
                .ok_or("unknown pointer type");
        }
        Err("expected a raw pointer type")
    }

    fn signature(&self, ty: Type) -> Check<&FunctionType> {
        if let Type::Function(id) = ty {
            return self
                .program
                .function_types
                .get(id)
                .ok_or("unknown function value type");
        }
        Err("expected a function value type")
    }

    fn callee(&self, id: FunctionId) -> Check<&FunctionIr<'_>> {
        self.program
            .functions
            .get(id)
            .ok_or("unknown function target")
    }

    fn block(&self, target: BlockId) -> Check {
        require(
            target < self.function.blocks.len(),
            "branch target out of range",
        )
    }
}

fn require(condition: bool, reason: &'static str) -> Check {
    if condition { Ok(()) } else { Err(reason) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_broken_control_flow_and_value_links_before_llvm() {
        let source = "fn value(n: i32) -> i32 { return n + 1 }";
        let module = crate::parser::Module {
            tokens: crate::lexer::lex(source).unwrap(),
            ..Default::default()
        };
        let mut program = crate::frontend::compile(
            source,
            &[module],
            false,
            crate::target::Architecture::X86_64,
            false,
        )
        .unwrap();
        let block = &mut program.functions[0].blocks[0];
        let original = std::mem::replace(&mut block.terminator, Terminator::Jump(42));
        assert!(
            verify(&program)
                .unwrap_err()
                .contains("branch target out of range")
        );
        program.functions[0].blocks[0].terminator = original;
        program.functions[0].blocks[0].instructions.remove(0);
        assert!(
            verify(&program)
                .unwrap_err()
                .contains("undefined or mistyped value")
        );
    }
}
