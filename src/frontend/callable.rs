use super::*;

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn function_value_type(&self, module: ModuleId, name: Span) -> Option<Type> {
        let signature = self.signature(module, name)?;
        if (module != self.module && !signature.public) || signature.stored_return.is_some() {
            return None;
        }
        let parameters = signature
            .parameters
            .iter()
            .map(|parameter| ParameterType {
                ty: parameter.ty,
                mode: parameter.mode,
            })
            .collect();
        let ty = FunctionType {
            c_abi: signature.foreign.is_some(),
            variadic: signature.variadic,
            unsafe_to_call: signature.unsafe_to_call,
            parameters,
            return_type: signature.return_type,
            borrowed_return: signature.borrowed_return,
        };
        let index = self
            .types
            .function_types
            .borrow_mut()
            .intern(ty, signature.declaration);
        Some(Type::Function(index))
    }

    pub(super) fn function_value(
        &mut self,
        module: ModuleId,
        name: Span,
    ) -> Result<Value, Diagnostic> {
        let signature = self
            .signature(module, name)
            .expect("declared function value");
        if module != self.module && !signature.public {
            let mut error = Diagnostic::source(
                "FNG0035",
                "function is private in the imported module",
                name,
            );
            error.related = Some((signature.declaration, "private function declared here"));
            return Err(error);
        }
        if signature.stored_return.is_some() {
            return Err(Diagnostic::source(
                "FNG0040",
                "a holder-returning function must be called by name",
                name,
            ));
        }
        let ty = self
            .function_value_type(module, name)
            .expect("accessible function has a value type");
        Ok(self.compute(ty, Operation::FunctionAddress(signature.id)))
    }

    pub(super) fn function_result(&self, ty: Type) -> Option<Type> {
        if let Type::Function(id) = ty {
            Some(self.types.function_types.borrow().types[id].return_type)
        } else {
            None
        }
    }

    pub(super) fn indirect_call(
        &mut self,
        callee: Value,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let (ty, origin) = self.callable_signature(callee.ty(), span)?;
        if ty.unsafe_to_call {
            self.require_unsafe(span, "a call to an unsafe function")?;
        }
        if ty.borrowed_return.is_some() {
            return Err(Diagnostic::source(
                "FNG0038",
                "bind a borrowed result with `let name from call(…)`",
                span,
            ));
        }
        if arguments.len() < ty.parameters.len()
            || (!ty.variadic && ty.parameters.len() != arguments.len())
        {
            let mut error = Diagnostic::source(
                "FNG0019",
                format!(
                    "indirect call has the wrong number of arguments (expected {}, found {})",
                    ty.parameters.len(),
                    arguments.len(),
                ),
                span,
            );
            error.related = Some((origin, "function type originates here"));
            return Err(error);
        }
        let parameters = ty.parameters.into_iter().map(|parameter| Parameter {
            name: origin,
            ty: parameter.ty,
            mode: parameter.mode,
        });
        if ty.c_abi {
            return self.call_foreign(
                Callee::Indirect(callee),
                ty.return_type,
                parameters,
                arguments,
                span,
            );
        }
        let places = self.prepare_call(arguments, parameters)?;
        let ty = ty.return_type;
        let result = (ty != Type::Unit).then(|| self.temporary());
        self.emit(Instruction::IndirectCall {
            callee,
            arguments: places,
            return_type: ty,
            result,
        });
        let value = result.map_or(Value::Unit, |index| Value::Temporary { index, ty });
        Ok(self.own_temporary(value))
    }

    pub(super) fn callable_signature(
        &self,
        ty: Type,
        span: Span,
    ) -> Result<(FunctionType, Span), Diagnostic> {
        let Type::Function(id) = ty else {
            return Err(Diagnostic::source(
                "FNG0018",
                "call requires a function value",
                span,
            ));
        };
        let types = self.types.function_types.borrow();
        Ok((types.types[id].clone(), types.origins[id]))
    }

    pub(super) fn call_place(
        &mut self,
        root: Span,
        fields: impl Iterator<Item = Span>,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let callee = self.read_callable_place(root, fields, span)?;
        self.indirect_call(callee, arguments, span)
    }

    pub(super) fn read_callable_place(
        &mut self,
        root: Span,
        fields: impl Iterator<Item = Span>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let mut local = self.local(root)?;
        for field in fields {
            local = self.project_local_field(local, field, span)?;
        }
        self.check_access(local, false, span)?;
        self.check_live(local, span)?;
        self.require_copy(local.ty, span)?;
        Ok(self.read(local))
    }
}
