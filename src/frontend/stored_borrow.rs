use super::*;

pub(super) fn resolve_return(
    source: &str,
    function: &Function<'_>,
    types: &Types<'_>,
) -> Result<Option<usize>, Diagnostic> {
    let Some(declaration) = function.borrowed_return.filter(|result| result.retained) else {
        return Ok(None);
    };
    if function.foreign.is_some() || !types.stores_borrows(function.return_type) {
        return Err(Diagnostic::source(
            "FNG0040",
            "a `move` return requires a native struct with stored borrows",
            function.name_span,
        ));
    }
    let name = &source[declaration.origin.start..declaration.origin.end];
    let origin = function
        .parameters
        .iter()
        .position(|param| &source[param.name.start..param.name.end] == name);
    let Some(index) = origin else {
        return Err(Diagnostic::source(
            "FNG0040",
            format!("`{name}` is not an origin parameter"),
            declaration.origin,
        ));
    };
    let parameter = function.parameters[index];
    if parameter.mode != BorrowMode::Shared
        || parameter.ty.is_view()
        || types.stores_borrows(parameter.ty)
    {
        let mut error = Diagnostic::source(
            "FNG0040",
            "the stored-borrow origin must be a sized shared parameter without stored borrows",
            declaration.origin,
        );
        error.related = Some((parameter.name, "origin parameter declared here"));
        return Err(error);
    }
    Ok(Some(index))
}

#[derive(Clone, Copy)]
pub(super) struct StoredField {
    origin: Local,
    span: Span,
}

enum HolderInitializer<'ast> {
    Record(AggregateId, &'ast [FieldInitializer]),
    Move(Span),
    Call {
        signature: Signature<'ast>,
        imported: bool,
        name: Span,
        arguments: &'ast [Argument],
    },
}

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn stored_binding(
        &mut self,
        spelling: &'source str,
        name: Span,
        mutable: bool,
        annotation: Option<Type>,
        initializer: &'ast Expression,
    ) -> Option<Result<(), Diagnostic>> {
        let holder = self.holder_initializer(initializer)?;
        Some(self.bind_holder(
            spelling,
            name,
            mutable,
            annotation,
            holder,
            initializer.span(),
        ))
    }

    fn holder_initializer(&self, initializer: &'ast Expression) -> Option<HolderInitializer<'ast>> {
        let [node] = initializer.nodes.as_slice() else {
            return None;
        };
        match &node.kind {
            ExprKind::Record { id, fields } if self.types.stores_borrows(Type::Aggregate(*id)) => {
                Some(HolderInitializer::Record(*id, fields))
            }
            ExprKind::Move(operand) => {
                let [
                    ExprNode {
                        kind: ExprKind::Name(origin),
                        ..
                    },
                ] = operand.nodes.as_slice()
                else {
                    return None;
                };
                let local = self.find_local(self.text(*origin))?;
                self.types
                    .stores_borrows(local.ty)
                    .then_some(HolderInitializer::Move(*origin))
            }
            ExprKind::Call {
                qualifier,
                name,
                arguments,
            } => {
                let module = match qualifier.as_slice() {
                    [] if self.find_local(self.text(*name)).is_none() => self.module,
                    [alias] => self.module_alias(*alias)?,
                    _ => return None,
                };
                let signature = *self.signature(module, *name)?;
                signature.stored_return?;
                Some(HolderInitializer::Call {
                    signature,
                    imported: module != self.module,
                    name: *name,
                    arguments,
                })
            }
            _ => None,
        }
    }

    fn bind_holder(
        &mut self,
        spelling: &'source str,
        name: Span,
        mutable: bool,
        annotation: Option<Type>,
        initializer: HolderInitializer<'ast>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if mutable {
            return Err(Diagnostic::source(
                "FNG0040",
                "a struct with borrowed fields requires an immutable `let` binding",
                name,
            ));
        }
        let (value, fields) = self.initialize_holder(initializer, span)?;
        let ty = value.ty();
        if let Some(expected) = annotation {
            self.require_type(value, expected, span)?;
        }

        self.transfer_temporary(value);
        let place = self.materialize(value);
        let root = self.loans.len();
        for (_, field) in &fields {
            self.begin_loan(
                field.origin,
                LoanKind::Shared,
                field.span,
                LoanLifetime::Stored(root),
            )?;
        }
        self.stored_fields.insert(root, fields);

        // Reverse registration order releases these loans after structural destruction.
        if self.current.is_some() {
            self.scopes
                .last_mut()
                .expect("holder has a scope")
                .actions
                .push(ScopeAction::ReleaseStored(root));
        }
        self.declare(spelling, name, BindingKind::Let, ty, place);
        Ok(())
    }

    fn initialize_holder(
        &mut self,
        initializer: HolderInitializer<'ast>,
        span: Span,
    ) -> Result<(Value, Vec<(usize, StoredField)>), Diagnostic> {
        match initializer {
            HolderInitializer::Record(record, initializers) => {
                let checkpoint = self.loan_roots.len();
                let mut fields = Vec::new();
                let value = self.record_value(record, initializers, span, Some(&mut fields))?;
                self.release_loans(checkpoint);
                Ok((value, fields))
            }
            HolderInitializer::Move(source) => {
                let local = self.local(source)?;
                let value = self.move_local(local, span)?;
                Ok((value, self.stored_fields[&local.root].clone()))
            }
            HolderInitializer::Call {
                signature,
                imported,
                name,
                arguments,
            } => {
                if imported && !signature.public {
                    let mut error =
                        Diagnostic::source("FNG0035", "holder-returning function is private", name);
                    error.related = Some((signature.declaration, "private declaration"));
                    return Err(error);
                }
                if signature.unsafe_to_call {
                    self.require_unsafe(span, "a call to an unsafe function")?;
                }
                self.require_call_arity(name, signature, arguments.len(), span)?;
                let position = signature
                    .stored_return
                    .expect("holder result has an origin");
                let argument = &arguments[position].value;
                self.stored_origin_root(argument)?;

                let checkpoint = self.loan_roots.len();
                let (origin, places) =
                    self.prepare_borrow_call(arguments, signature.parameters, position)?;
                self.release_loans(checkpoint);
                let value = self.call_native(signature.id, signature.return_type, places);
                Ok((
                    value,
                    self.holder_fields(signature.return_type, origin, argument.span()),
                ))
            }
        }
    }

    pub(super) fn bind_holder_parameter(&mut self, spelling: &str) {
        let parameter = self
            .find_local(spelling)
            .expect("holder parameter was declared");
        let fields = self.holder_fields(parameter.ty, parameter, parameter.declaration);
        self.stored_fields.insert(parameter.root, fields);
    }

    fn holder_fields(&self, ty: Type, origin: Local, span: Span) -> Vec<(usize, StoredField)> {
        let Type::Aggregate(id) = ty else {
            unreachable!("holder has record type");
        };
        let mut fields: Vec<_> = self.types.items[id]
            .members
            .values()
            .filter(|member| member.referent.is_some())
            .map(|member| (member.index, StoredField { origin, span }))
            .collect();
        fields.sort_unstable_by_key(|(index, _)| *index);
        fields
    }

    pub(super) fn return_holder(
        &mut self,
        expression: &'ast Expression,
        origin: usize,
    ) -> Result<(), Diagnostic> {
        let span = expression.span();
        let initializer = self.holder_initializer(expression).ok_or_else(|| {
            Diagnostic::source(
                "FNG0040",
                "return a fresh holder or explicitly move a local holder",
                span,
            )
        })?;
        let (value, fields) = self.initialize_holder(initializer, span)?;
        self.require_type(value, self.return_type, span)?;
        let checkpoint = self.loan_roots.len();
        for (_, field) in fields {
            if field.origin.root != origin {
                let mut error = Diagnostic::source(
                    "FNG0040",
                    "every returned holder field must derive from the declared parameter",
                    span,
                );
                error.related = Some((field.span, "this field borrows a different source"));
                return Err(error);
            }
            self.begin_loan(
                field.origin,
                LoanKind::Shared,
                field.span,
                LoanLifetime::Returned,
            )?;
        }
        // Materialize the result before cleanup and release its temporary owner.
        let result = self.finish_return(value);
        self.release_loans(checkpoint);
        result
    }

    fn stored_origin_root(&self, expression: &Expression) -> Result<Span, Diagnostic> {
        let invalid = || {
            Diagnostic::source(
                "FNG0040",
                "use an owned local, the declared origin parameter, or their ordinary fields as the stored-borrow source",
                expression.span(),
            )
        };
        let [
            ExprNode {
                kind: ExprKind::Name(name),
                ..
            },
            fields @ ..,
        ] = expression.nodes.as_slice()
        else {
            return Err(invalid());
        };
        if fields
            .iter()
            .any(|node| !matches!(node.kind, ExprKind::Field(_)))
        {
            return Err(invalid());
        }
        let local = self.find_local(self.text(*name)).ok_or_else(invalid)?;
        let is_eligible = matches!(local.kind, BindingKind::Let | BindingKind::Var)
            || (matches!(local.kind, BindingKind::SharedParameter)
                && self.stored_return == Some(local.root));
        if !is_eligible || self.types.stores_borrows(local.ty) {
            return Err(invalid());
        }
        Ok(*name)
    }

    pub(super) fn initialize_stored_field(
        &mut self,
        expression: &'ast Expression,
        referent: Type,
        storage_type: Type,
    ) -> Result<(Value, StoredField), Diagnostic> {
        let span = expression.span();
        let name = self.stored_origin_root(expression)?;
        let mut origin = self.local(name)?;
        for node in &expression.nodes[1..] {
            origin = self.project(origin, node)?;
        }
        self.check_live(origin, span)?;
        self.require_matching_type(origin.ty, referent, span)?;
        // While later fields are evaluated, an early exit treats this as an
        // ordinary expression loan. It becomes a stored loan after the bind.
        self.borrow(origin, LoanKind::Shared, span)?;
        let place = origin.place.unwrap_or(Place::UnitAddress);
        let address = self.compute(storage_type, Operation::Address(place));
        Ok((address, StoredField { origin, span }))
    }

    pub(super) fn stored_projection(
        &mut self,
        holder: Local,
        field: usize,
        place: Option<Place>,
        storage_type: Type,
        referent: Type,
        span: Span,
    ) -> Result<Local, Diagnostic> {
        let metadata = self
            .stored_fields
            .get(&holder.root)
            .and_then(|fields| fields.iter().find(|(index, _)| *index == field))
            .map(|(_, metadata)| *metadata)
            .ok_or_else(|| {
                Diagnostic::source(
                    "FNG0040",
                    "a borrowed field must be selected through its local holder",
                    span,
                )
            })?;
        let place = if referent == Type::Unit {
            None
        } else {
            let pointer = self.compute(
                storage_type,
                Operation::Load(place.expect("borrowed field stores an address")),
            );
            Some(Place::Raw {
                pointer,
                ty: referent,
            })
        };
        Ok(Local {
            root: metadata.origin.root,
            authority: None,
            declaration: metadata.span,
            kind: BindingKind::StoredBorrow,
            ty: referent,
            place,
        })
    }

    pub(super) fn stored_loan_is_active(&self, lifetime: LoanLifetime) -> bool {
        match lifetime {
            LoanLifetime::Stored(holder) => {
                !self.moves.contains_key(&holder) && !self.released_holders.contains(&holder)
            }
            _ => true,
        }
    }
}
