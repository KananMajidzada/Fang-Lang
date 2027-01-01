use super::*;

pub(super) fn resolve(
    source: &str,
    function: &Function<'_>,
) -> Result<Option<BorrowReturn>, Diagnostic> {
    let Some(declaration) = function.borrowed_return else {
        return Ok(None);
    };
    let span = declaration.origin;
    if declaration.retained {
        return Ok(None);
    }
    if function.foreign.is_some() {
        return Err(Diagnostic::source(
            "FNG0038",
            "a foreign function cannot return a Fang borrow",
            span,
        ));
    }
    if function.return_type == Type::Str && declaration.mutable {
        return Err(Diagnostic::source(
            "FNG0038",
            "a str return must be shared",
            span,
        ));
    }
    let name = &source[span.start..span.end];
    let (index, parameter) = function
        .parameters
        .iter()
        .enumerate()
        .find(|(_, parameter)| &source[parameter.name.start..parameter.name.end] == name)
        .ok_or_else(|| {
            Diagnostic::source("FNG0038", format!("`{name}` is not a parameter"), span)
        })?;
    if parameter.mode == BorrowMode::Move
        || (declaration.mutable && parameter.mode != BorrowMode::Exclusive)
    {
        let mut error = Diagnostic::source(
            "FNG0038",
            "the named parameter cannot provide the declared borrow mode",
            span,
        );
        error.related = Some((parameter.name, "origin parameter declared here"));
        return Err(error);
    }
    Ok(Some(BorrowReturn {
        source: index,
        mutable: declaration.mutable,
    }))
}

struct BorrowedSignature<'ast> {
    callee: Callee,
    parameters: Cow<'ast, [Parameter]>,
    ty: Type,
    borrow: Option<BorrowReturn>,
    declaration: Span,
}

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn bind_from(
        &mut self,
        name: Span,
        initializer: &'ast Expression,
    ) -> Result<(), Diagnostic> {
        let spelling = self.fresh_name(name)?;
        let mut place = self.borrowed_call(initializer)?;
        let index = self.loans[place.root].len();
        self.begin_loan(
            place,
            result_loan(place.kind.is_mutable()),
            initializer.span(),
            LoanLifetime::Lexical(self.scopes.len() - 1),
        )?;
        if self.current.is_some() {
            place.authority = Some(index);
        }
        place.declaration = name;
        self.bind_local(spelling, place);
        Ok(())
    }

    pub(super) fn return_borrow(
        &mut self,
        expression: &'ast Expression,
        mutable: bool,
        borrow: BorrowReturn,
    ) -> Result<(), Diagnostic> {
        let span = expression.span();
        if mutable != borrow.mutable {
            let message = if borrow.mutable {
                "an exclusive borrowed return requires `return mut`"
            } else {
                "a shared borrowed return uses `return`"
            };
            return Err(Diagnostic::source("FNG0038", message, span));
        }
        let place = if let Some((_, place)) = self.named_place(&expression.nodes)? {
            place
        } else if let [
            ExprNode {
                kind:
                    ExprKind::Call {
                        qualifier,
                        name,
                        arguments,
                    },
                ..
            },
        ] = expression.nodes.as_slice()
        {
            if qualifier.is_empty()
                && self.text(*name) == "slice"
                && matches!(self.return_type, Type::Slice(_))
            {
                self.slice_place(arguments, self.return_type, mutable, span)?
            } else {
                self.borrowed_call(expression)?
            }
        } else if matches!(
            expression.nodes.last().map(|node| &node.kind),
            Some(ExprKind::IndirectCall { .. })
        ) {
            self.borrowed_call(expression)?
        } else {
            return Err(Diagnostic::source(
                "FNG0038",
                "a borrowed return must select a place from its declared parameter",
                span,
            ));
        };
        if place.root != borrow.source
            || matches!(
                place.kind,
                BindingKind::Raw { .. } | BindingKind::StoredBorrow
            )
        {
            return Err(Diagnostic::source(
                "FNG0038",
                "the returned place has a different origin",
                span,
            ));
        }
        if mutable && !place.kind.is_mutable() {
            return Err(Diagnostic::source(
                "FNG0038",
                "the returned place is not writable",
                span,
            ));
        }
        self.check_live(place, span)?;
        self.require_matching_type(place.ty, self.return_type, span)?;
        let checkpoint = self.loan_roots.len();
        self.begin_loan(place, result_loan(mutable), span, LoanLifetime::Returned)?;
        self.emit_exit_with(
            Terminator::ReturnPlace(place.place.unwrap_or(Place::UnitAddress)),
            false,
        )?;
        self.release_loans(checkpoint);
        Ok(())
    }

    fn borrowed_call(&mut self, expression: &'ast Expression) -> Result<Local, Diagnostic> {
        let (call, callee_nodes) = expression
            .nodes
            .split_last()
            .expect("borrow expression has a root");
        let span = call.span;
        let (signature, arguments) = match &call.kind {
            ExprKind::Call {
                qualifier,
                name,
                arguments,
            } => (self.borrowed_signature(qualifier, *name, span)?, arguments),
            ExprKind::IndirectCall { arguments } => {
                let callee = self.expression_nodes(callee_nodes, None)?;
                (self.indirect_borrowed_signature(callee, span)?, arguments)
            }
            _ => {
                return Err(Diagnostic::source(
                    "FNG0038",
                    "`from` requires a borrowed-return call",
                    span,
                ));
            }
        };
        let Some(borrow) = signature.borrow else {
            let mut error =
                Diagnostic::source("FNG0038", "this function returns an owned value", span);
            error.related = Some((signature.declaration, "function signature declared here"));
            return Err(error);
        };
        if arguments.len() != signature.parameters.len() {
            let mut error = Diagnostic::source(
                "FNG0019",
                format!(
                    "call expects {} arguments, found {}",
                    signature.parameters.len(),
                    arguments.len()
                ),
                span,
            );
            error.related = Some((signature.declaration, "function signature declared here"));
            return Err(error);
        }

        let checkpoint = self.loan_roots.len();
        let (origin, places) =
            self.prepare_borrow_call(arguments, &signature.parameters, borrow.source)?;
        self.release_loans(checkpoint);

        let index = self.temporary();
        let ty = signature.ty;
        let (result, place) = if ty.is_view() {
            let slot = self.slot(ty);
            (BorrowResult::View { index, slot }, Place::Slot(slot))
        } else {
            (BorrowResult::Place(index), Place::Projection { index, ty })
        };
        self.emit(Instruction::BorrowCall {
            callee: signature.callee,
            ty,
            arguments: places,
            result,
        });
        Ok(Local {
            kind: BindingKind::ReturnedBorrow {
                mutable: borrow.mutable,
            },
            ty,
            place: Some(place),
            ..origin
        })
    }

    fn borrowed_signature(
        &mut self,
        qualifier: &[Span],
        name: Span,
        span: Span,
    ) -> Result<BorrowedSignature<'ast>, Diagnostic> {
        if qualifier.is_empty() && self.find_local(self.text(name)).is_some() {
            let callee = self.read_callable_place(name, std::iter::empty(), span)?;
            return self.indirect_borrowed_signature(callee, span);
        }
        if let [root, fields @ ..] = qualifier
            && self.find_local(self.text(*root)).is_some()
        {
            let fields = fields.iter().copied().chain(std::iter::once(name));
            let callee = self.read_callable_place(*root, fields, span)?;
            return self.indirect_borrowed_signature(callee, span);
        }
        let module = match qualifier {
            [] => Some(self.module),
            [alias] => self.module_alias(*alias),
            _ => None,
        };
        let Some(signature) = module.and_then(|module| self.signature(module, name)) else {
            return Err(Diagnostic::source(
                "FNG0017",
                "unknown borrowed-return function",
                name,
            ));
        };
        if module != Some(self.module) && !signature.public {
            let mut error =
                Diagnostic::source("FNG0035", "borrowed-return function is private", name);
            error.related = Some((signature.declaration, "private declaration"));
            return Err(error);
        }
        if signature.unsafe_to_call {
            self.require_unsafe(span, "a call to an unsafe function")?;
        }
        Ok(BorrowedSignature {
            callee: Callee::Direct(signature.id),
            parameters: Cow::Borrowed(signature.parameters),
            ty: signature.return_type,
            borrow: signature.borrowed_return,
            declaration: signature.declaration,
        })
    }

    fn indirect_borrowed_signature(
        &self,
        callee: Value,
        span: Span,
    ) -> Result<BorrowedSignature<'ast>, Diagnostic> {
        let (signature, declaration) = self.callable_signature(callee.ty(), span)?;
        if signature.unsafe_to_call {
            self.require_unsafe(span, "a call to an unsafe function")?;
        }
        let parameters = signature
            .parameters
            .into_iter()
            .map(|parameter| Parameter {
                name: declaration,
                ty: parameter.ty,
                mode: parameter.mode,
            })
            .collect();
        Ok(BorrowedSignature {
            callee: Callee::Indirect(callee),
            parameters: Cow::Owned(parameters),
            ty: signature.return_type,
            borrow: signature.borrowed_return,
            declaration,
        })
    }

    pub(super) fn prepare_borrow_call(
        &mut self,
        arguments: &'ast [Argument],
        parameters: &[Parameter],
        origin_index: usize,
    ) -> Result<(Local, Vec<Place>), Diagnostic> {
        let mut origin = None;
        let mut places = Vec::with_capacity(parameters.len());
        let mut transfers = Vec::new();
        for (index, (argument, &parameter)) in arguments.iter().zip(parameters).enumerate() {
            if index == origin_index {
                self.require_argument_mode(argument, parameter)?;
                let local = if matches!(parameter.ty, Type::Slice(_))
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
                    self.slice_argument(argument, arguments, parameter)?
                } else {
                    let (name, local) =
                        self.named_place(&argument.value.nodes)?.ok_or_else(|| {
                            Diagnostic::source(
                                "FNG0038",
                                "the origin argument must name a place that outlives the call",
                                argument.span,
                            )
                        })?;
                    if local.ty != Type::Unit && local.place.is_none() {
                        return Err(Diagnostic::source(
                            "FNG0038",
                            "this place cannot be the origin of a returned borrow",
                            argument.span,
                        ));
                    }
                    self.prepare_loan_argument(name, local, argument, parameter)?;
                    local
                };
                if matches!(
                    local.kind,
                    BindingKind::Raw { .. } | BindingKind::StoredBorrow
                ) {
                    return Err(Diagnostic::source(
                        "FNG0038",
                        "raw storage or a stored borrow cannot be the origin of a returned borrow",
                        argument.span,
                    ));
                }
                origin = Some(local);
                if local.ty != Type::Unit {
                    places.extend(local.place);
                }
            } else {
                let place = self.argument(argument, parameter)?;
                if parameter.mode == BorrowMode::Move && self.types.requires_drop(parameter.ty) {
                    transfers.extend(place);
                }
                places.extend(place);
            }
        }
        for place in transfers {
            self.transfer_temporary_place(place);
        }
        Ok((
            origin.expect("origin was resolved against the signature"),
            places,
        ))
    }
}

fn result_loan(mutable: bool) -> LoanKind {
    if mutable {
        LoanKind::Exclusive
    } else {
        LoanKind::Shared
    }
}
