use super::*;

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn array_value(
        &mut self,
        elements: &'ast [Expression],
        expected: Option<Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let length = elements.len() as u64;
        let mut element = expected
            .and_then(|ty| match ty {
                Type::Array(_) => self.types.array(ty),
                _ => None,
            })
            .map(|array| array.element);
        if element.is_none() {
            element = self.array_element_hint(elements);
        }
        let mut values = Vec::with_capacity(elements.len());
        for expression in elements {
            let value = self.expression(expression, element)?;
            let ty = *element.get_or_insert(value.ty());
            self.require_type(value, ty, expression.span())?;
            values.push(value);
        }
        let element = element.ok_or_else(|| {
            Diagnostic::source(
                "FNG0033",
                "an empty array requires an expected array type",
                span,
            )
        })?;
        let ty = self.types.array_type(element, length, span)?;
        for &value in &values {
            self.transfer_temporary(value);
        }
        let value = self.compute(
            ty,
            Operation::Array {
                ty,
                elements: values,
            },
        );
        Ok(self.own_temporary(value))
    }

    pub(super) fn array_element_hint(&self, elements: &[Expression]) -> Option<Type> {
        elements.iter().find_map(|element| {
            self.type_hints(&element.nodes, None)
                .last()
                .and_then(|hint| hint.ty)
                .filter(|ty| !matches!(ty, Type::Slice(_) | Type::Str))
        })
    }

    pub(super) fn index_place(
        &mut self,
        ty: Type,
        base: Option<Place>,
        expression: &'ast Expression,
        span: Span,
    ) -> Result<(Type, Option<Place>), Diagnostic> {
        let array = self.types.array(ty).ok_or_else(|| {
            Diagnostic::source("FNG0033", "indexing requires an array or slice", span)
        })?;
        let index = self.expression(expression, Some(Type::USIZE))?;
        self.require_type(index, Type::USIZE, expression.span())?;
        let base = base.expect("arrays and slice views have storage");
        let result = self.temporary();
        self.emit(Instruction::Index {
            result,
            base,
            length: array.length,
            element: array.element,
            index,
        });
        let place = (array.element != Type::Unit).then_some(Place::Projection {
            index: result,
            ty: array.element,
        });
        Ok((array.element, place))
    }

    pub(super) fn length(
        &mut self,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let [argument] = arguments else {
            return Err(Diagnostic::source(
                "FNG0019",
                "`len` requires one argument",
                span,
            ));
        };
        if argument.mode != BorrowMode::Shared {
            return Err(Diagnostic::source(
                "FNG0020",
                "`len` requires a shared argument",
                argument.span,
            ));
        }
        if let [
            ExprNode {
                kind: ExprKind::String(literal),
                ..
            },
        ] = argument.value.nodes.as_slice()
        {
            let (_, text) = lexer::quoted(self.source, literal.start)?;
            return Ok(usize_constant(text.len() as u64));
        }
        let (ty, place) = if let Some((_, local)) = self.named_place(&argument.value.nodes)? {
            self.require_raw_access(local, argument.span)?;
            self.check_live(local, argument.span)?;
            self.check_access(local, false, argument.span)?;
            (local.ty, local.place)
        } else {
            let temporary = self.temporary_place(&argument.value, None)?;
            (temporary.ty, temporary.place)
        };
        match ty {
            Type::Array(_) => Ok(usize_constant(
                self.types
                    .array(ty)
                    .and_then(|ty| ty.length)
                    .expect("array length"),
            )),
            Type::Slice(_) | Type::Str => {
                let place = place.expect("view arguments name parameters");
                Ok(self.compute(Type::USIZE, Operation::ViewLength(place)))
            }
            _ => Err(Diagnostic::source(
                "FNG0033",
                "`len` requires an array, slice, or str view",
                argument.span,
            )),
        }
    }

    pub(super) fn string_byte(
        &mut self,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let [text, index] = arguments else {
            return Err(Diagnostic::source(
                "FNG0019",
                "string byte access takes two arguments",
                span,
            ));
        };
        let checkpoint = self.loan_roots.len();
        let base = self
            .argument(
                text,
                Parameter {
                    name: span,
                    ty: Type::Str,
                    mode: BorrowMode::Shared,
                },
            )?
            .expect("str argument has a descriptor");
        let index_value = self.expression(&index.value, Some(Type::USIZE))?;
        self.require_type(index_value, Type::USIZE, index.span)?;
        let element = Type::Integer(IntegerType::U8);
        let result = self.temporary();
        self.emit(Instruction::Index {
            result,
            base,
            length: None,
            element,
            index: index_value,
        });
        let value = self.compute(
            element,
            Operation::Load(Place::Projection {
                index: result,
                ty: element,
            }),
        );
        self.release_loans(checkpoint);
        Ok(value)
    }

    pub(super) fn write_text(
        &mut self,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let [descriptor, text, offset] = arguments else {
            return Err(Diagnostic::source(
                "FNG0019",
                "text write takes a descriptor, a string, and an offset",
                span,
            ));
        };
        if arguments
            .iter()
            .any(|argument| argument.mode != BorrowMode::Shared)
        {
            return Err(Diagnostic::source(
                "FNG0020",
                "text write takes shared arguments",
                span,
            ));
        }
        let result_ty = Type::Integer(IntegerType::I64);
        let descriptor_value = self.expression(&descriptor.value, Some(result_ty))?;
        self.require_type(descriptor_value, result_ty, descriptor.span)?;
        let checkpoint = self.loan_roots.len();
        let view = self
            .argument(
                text,
                Parameter {
                    name: span,
                    ty: Type::Str,
                    mode: BorrowMode::Shared,
                },
            )?
            .expect("str argument has a descriptor");
        let offset_value = self.expression(&offset.value, Some(Type::USIZE))?;
        self.require_type(offset_value, Type::USIZE, offset.span)?;
        self.release_loans(checkpoint);
        Ok(self.compute(
            result_ty,
            Operation::WriteText {
                descriptor: descriptor_value,
                view,
                offset: offset_value,
            },
        ))
    }

    pub(super) fn slice_argument(
        &mut self,
        outer: &Argument,
        inner: &'ast [Argument],
        parameter: Parameter,
    ) -> Result<Local, Diagnostic> {
        let exclusive = outer.mode == BorrowMode::Exclusive;
        let local = self.slice_place(inner, parameter.ty, exclusive, outer.span)?;
        let kind = if exclusive {
            LoanKind::Exclusive
        } else {
            LoanKind::Shared
        };
        self.borrow(local, kind, outer.span)?;
        Ok(local)
    }

    pub(super) fn slice_place(
        &mut self,
        inner: &'ast [Argument],
        view_ty: Type,
        exclusive: bool,
        span: Span,
    ) -> Result<Local, Diagnostic> {
        let [argument] = inner else {
            return Err(Diagnostic::source(
                "FNG0019",
                "`slice` requires one array place",
                span,
            ));
        };
        let invalid_place =
            || Diagnostic::source("FNG0033", "`slice` requires an array place", argument.span);
        if argument.mode != BorrowMode::Shared {
            return Err(invalid_place());
        }
        let (_, local) = self
            .named_place(&argument.value.nodes)?
            .ok_or_else(invalid_place)?;
        self.require_raw_access(local, argument.span)?;
        self.check_live(local, argument.span)?;
        let array = self
            .types
            .array(local.ty)
            .and_then(|array| Some((array.element, array.length?)))
            .ok_or_else(invalid_place)?;
        let required = self
            .types
            .array(view_ty)
            .expect("parameter has slice type")
            .element;
        self.require_matching_type(array.0, required, argument.span)?;
        if exclusive && !local.kind.is_mutable() {
            let mut diagnostic = Diagnostic::source(
                "FNG0021",
                "a `mut` slice requires a mutable array place",
                span,
            );
            diagnostic.related = Some((local.declaration, "array binding declared here"));
            return Err(diagnostic);
        }
        self.check_access(local, exclusive, span)?;
        let base = local.place.expect("an array has storage");
        let view = self.compute(
            view_ty,
            Operation::Slice {
                base,
                length: array.1,
            },
        );
        Ok(Local {
            ty: view_ty,
            place: self.materialize(view),
            ..local
        })
    }
}

fn usize_constant(value: u64) -> Value {
    Value::Integer {
        value: i128::from(value),
        ty: IntegerType::Usize,
    }
}
