use super::*;

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn require_unsafe(&self, span: Span, action: &str) -> Result<(), Diagnostic> {
        if self.in_unsafe {
            Ok(())
        } else {
            Err(Diagnostic::source(
                "FNG0036",
                format!("{action} requires an `unsafe` block"),
                span,
            ))
        }
    }

    pub(super) fn null(&self, hint: Option<Type>, span: Span) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "`null`")?;
        let ty = hint
            .filter(|ty| matches!(ty, Type::Pointer(_)))
            .ok_or_else(|| {
                Diagnostic::source(
                    "FNG0036",
                    "`null` requires an expected raw pointer type",
                    span,
                )
            })?;
        Ok(Value::Null(ty))
    }

    pub(super) fn raw_place(
        &mut self,
        operand: &'ast Expression,
        span: Span,
    ) -> Result<Local, Diagnostic> {
        self.require_unsafe(span, "raw pointer dereference")?;
        let pointer = self.expression(operand, None)?;
        let ty = self.types.pointer(pointer.ty()).ok_or_else(|| {
            Diagnostic::source(
                "FNG0036",
                "dereference requires a raw pointer",
                operand.span(),
            )
        })?;
        let root = self.loans.len();
        self.loans.push(Vec::new());
        Ok(Local {
            root,
            authority: None,
            declaration: span,
            kind: BindingKind::Raw {
                mutable: ty.mutable,
                copy: self.is_copy(ty.pointee),
            },
            ty: ty.pointee,
            place: Some(Place::Raw {
                pointer,
                ty: ty.pointee,
            }),
        })
    }

    pub(super) fn require_raw_access(&self, local: Local, span: Span) -> Result<(), Diagnostic> {
        if matches!(local.kind, BindingKind::Raw { copy: false, .. }) {
            return Err(Diagnostic::source(
                "FNG0036",
                "raw access requires a Copy pointee",
                span,
            ));
        }
        Ok(())
    }

    pub(super) fn address(
        &mut self,
        operands: &'ast [Argument],
        mutable: bool,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "raw address formation")?;
        let [argument] = operands else {
            return Err(Diagnostic::source(
                "FNG0019",
                "raw address formation requires one place",
                span,
            ));
        };
        let invalid = || {
            Diagnostic::source(
                "FNG0036",
                "raw address formation requires a sized place",
                argument.span,
            )
        };
        if argument.mode != BorrowMode::Shared {
            return Err(invalid());
        }
        let (_, local) = self
            .named_place(&argument.value.nodes)?
            .ok_or_else(invalid)?;
        if matches!(local.ty, Type::Str | Type::Slice(_)) {
            return Err(invalid());
        }
        if matches!(local.kind, BindingKind::StoredBorrow)
            || self.stored_fields.contains_key(&local.root)
        {
            return Err(Diagnostic::source(
                "FNG0040",
                "raw address formation cannot access a stored borrow or its holder",
                argument.span,
            ));
        }
        if mutable && !local.kind.is_mutable() {
            return Err(Diagnostic::source(
                "FNG0036",
                "`addr_mut` requires a mutable place",
                argument.span,
            ));
        }
        self.check_live(local, argument.span)?;
        self.check_access(local, mutable, argument.span)?;
        let ty = self.types.pointer_type(local.ty, mutable, span);
        let place = local.place.unwrap_or(Place::UnitAddress);
        Ok(self.compute(ty, Operation::Address(place)))
    }
    pub(super) fn offset_pointer(
        &mut self,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "raw pointer offset")?;
        let [pointer, count] = arguments else {
            return Err(Diagnostic::source(
                "FNG0019",
                "`offset_ptr` takes a pointer and an element count",
                span,
            ));
        };
        self.require_intrinsic_values(arguments)?;
        let pointer = self.expression(&pointer.value, None)?;
        if !matches!(pointer.ty(), Type::Pointer(_)) {
            return Err(Diagnostic::source(
                "FNG0036",
                "offset requires a raw pointer",
                span,
            ));
        }
        let offset = self.expression(&count.value, Some(Type::USIZE))?;
        self.require_type(offset, Type::USIZE, count.span)?;
        Ok(self.compute(
            pointer.ty(),
            Operation::PointerOffset {
                pointer,
                count: offset,
            },
        ))
    }

    pub(super) fn mapping(
        &mut self,
        name: &str,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "native memory mapping")?;
        self.require_intrinsic_values(arguments)?;
        let pointer_ty = self
            .types
            .pointer_type(Type::Integer(IntegerType::U8), true, span);
        match (name, arguments) {
            ("__fang_map", [size]) => {
                let value = self.expression(&size.value, Some(Type::USIZE))?;
                self.require_type(value, Type::USIZE, size.span)?;
                Ok(self.compute(pointer_ty, Operation::MapMemory(value)))
            }
            ("__fang_unmap", [pointer, size]) => {
                let address = self.expression(&pointer.value, Some(pointer_ty))?;
                self.require_type(address, pointer_ty, pointer.span)?;
                let count = self.expression(&size.value, Some(Type::USIZE))?;
                self.require_type(count, Type::USIZE, size.span)?;
                Ok(self.compute(
                    Type::Integer(IntegerType::I64),
                    Operation::UnmapMemory {
                        pointer: address,
                        size: count,
                    },
                ))
            }
            _ => Err(Diagnostic::source(
                "FNG0019",
                "incorrect memory mapping argument count",
                span,
            )),
        }
    }

    pub(super) fn monotonic_clock(
        &mut self,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "native clock read")?;
        let [output] = arguments else {
            return Err(Diagnostic::source(
                "FNG0019",
                "clock read requires one output",
                span,
            ));
        };
        let result_type = Type::Integer(IntegerType::I64);
        let ty = self.types.array_type(result_type, 2, span)?;
        let checkpoint = self.loan_roots.len();
        let place = self
            .argument(
                output,
                Parameter {
                    name: span,
                    ty,
                    mode: BorrowMode::Exclusive,
                },
            )?
            .expect("clock output array has storage");
        self.release_loans(checkpoint);
        Ok(self.compute(result_type, Operation::MonotonicClock(place)))
    }

    pub(super) fn file_syscall(
        &mut self,
        name: &str,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "native file operation")?;
        self.require_intrinsic_values(arguments)?;
        let integer = Type::Integer(IntegerType::I64);
        let byte = Type::Integer(IntegerType::U8);
        let shared = self.types.pointer_type(byte, false, span);
        let exclusive = self.types.pointer_type(byte, true, span);
        let (number, types): (_, &[Type]) = match name {
            "__fang_file_open" => (2, &[shared, integer, integer]),
            "__fang_file_close" => (3, &[integer]),
            "__fang_file_read" => (0, &[integer, exclusive, Type::USIZE]),
            "__fang_file_write" => (1, &[integer, shared, Type::USIZE]),
            _ => unreachable!("unknown file intrinsic"),
        };
        if arguments.len() != types.len() {
            return Err(Diagnostic::source(
                "FNG0019",
                "incorrect file operation argument count",
                span,
            ));
        }
        let mut values = [Value::Integer {
            value: 0,
            ty: IntegerType::I64,
        }; 3];
        for ((argument, &ty), value) in arguments.iter().zip(types).zip(&mut values) {
            *value = self.expression(&argument.value, Some(ty))?;
            self.require_type(*value, ty, argument.span)?;
        }
        Ok(self.compute(
            integer,
            Operation::FileSyscall {
                number,
                arguments: values,
            },
        ))
    }

    fn require_intrinsic_values(&self, arguments: &[Argument]) -> Result<(), Diagnostic> {
        for argument in arguments {
            if argument.mode != BorrowMode::Shared {
                return Err(Diagnostic::source(
                    "FNG0020",
                    "expected a value argument",
                    argument.span,
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_c_signature(&self, function: &Function<'_>) -> Result<(), Diagnostic> {
        if function.variadic && self.types.architecture != crate::target::Architecture::X86_64 {
            return Err(Diagnostic::source(
                "FNG0037",
                "variadic C signatures are only supported on x86-64",
                function.name_span,
            ));
        }
        if !self.types.c_types(
            function.return_type,
            function.parameters.iter().map(|parameter| parameter.ty),
            &self.types.function_types.borrow(),
        ) {
            return Err(Diagnostic::source(
                "FNG0037",
                "C signature requires interoperable by-value types",
                function.name_span,
            ));
        }
        Ok(())
    }

    pub(super) fn call_foreign(
        &mut self,
        callee: Callee,
        result_type: Type,
        mut parameters: impl Iterator<Item = Parameter>,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        self.require_unsafe(span, "a C ABI call")?;
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            if argument.mode != BorrowMode::Shared {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "C ABI arguments are passed by value",
                    argument.span,
                ));
            }
            let parameter = parameters.next();
            let value = self.expression(&argument.value, parameter.map(|p| p.ty))?;
            if let Some(parameter) = parameter {
                self.require_argument_type(value.ty(), parameter, argument.value.span())?;
            } else if !crate::ir::is_c_variadic_value(
                value.ty(),
                &self.types.function_types.borrow().types,
            ) {
                return Err(Diagnostic::source(
                    "FNG0037",
                    "a C variadic argument needs an explicitly promoted scalar type",
                    argument.span,
                ));
            }
            values.push(value);
        }
        let result = (result_type != Type::Unit).then(|| self.temporary());
        self.emit(Instruction::ForeignCall {
            callee,
            return_type: result_type,
            arguments: values,
            result,
        });
        Ok(result.map_or(Value::Unit, |index| Value::Temporary {
            index,
            ty: result_type,
        }))
    }
}
