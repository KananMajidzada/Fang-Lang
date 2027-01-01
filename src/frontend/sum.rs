use super::*;

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn enum_name(&self, name: Span) -> Option<AggregateId> {
        let text = self.text(name);
        if self.find_local(text).is_some() {
            return None;
        }
        let &id = self.types.names.get(&(self.module, text))?;
        matches!(self.types.items[id].kind, Shape::Enum).then_some(id)
    }

    pub(super) fn enum_in(&self, module: ModuleId, name: Span) -> Result<AggregateId, Diagnostic> {
        let spelling = self.text(name);
        let &id = self.types.names.get(&(module, spelling)).ok_or_else(|| {
            Diagnostic::source("FNG0030", format!("unknown enum `{spelling}`"), name)
        })?;
        let item = &self.types.items[id];
        if module != self.module && !item.public {
            let mut error =
                Diagnostic::source("FNG0035", "enum is private in the imported module", name);
            error.related = Some((item.name, "private enum declared here"));
            return Err(error);
        }
        if !matches!(item.kind, Shape::Enum) {
            return Err(Diagnostic::source(
                "FNG0030",
                "variant selection requires an enum type",
                name,
            ));
        }
        Ok(id)
    }

    pub(super) fn qualified_call(
        &mut self,
        qualifier: &[Span],
        name: Span,
        arguments: &'ast [Argument],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if let [root, rest @ ..] = qualifier
            && self.find_local(self.text(*root)).is_some()
        {
            return self.call_place(
                *root,
                rest.iter().copied().chain(std::iter::once(name)),
                arguments,
                span,
            );
        }
        match *qualifier {
            [base] => {
                if let Some(module) = self.module_alias(base) {
                    return self.call(module, name, arguments, span);
                }
                if let Some(id) = self.enum_name(base) {
                    return self.enum_construct(id, name, Some(arguments), span);
                }
            }
            [base, ty] => {
                if let Some(module) = self.module_alias(base) {
                    let id = self.enum_in(module, ty)?;
                    return self.enum_construct(id, name, Some(arguments), span);
                }
            }
            _ => {}
        }
        Err(Diagnostic::source(
            "FNG0018",
            "unknown qualified call target",
            span,
        ))
    }

    pub(super) fn enum_construct(
        &mut self,
        id: AggregateId,
        name: Span,
        arguments: Option<&'ast [Argument]>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let aggregate = &self.types.items[id];
        let member = aggregate.members.get(self.text(name)).ok_or_else(|| {
            Diagnostic::source(
                "FNG0030",
                format!(
                    "enum `{}` has no variant `{}`",
                    self.text(aggregate.name),
                    self.text(name)
                ),
                name,
            )
        })?;
        let fields = &aggregate.payloads().expect("enum has payload types")[member.index];
        if arguments.is_some() == fields.is_empty()
            || arguments.unwrap_or_default().len() != fields.len()
        {
            let message = if fields.is_empty() {
                "a payload-free variant is constructed without parentheses".into()
            } else {
                format!("variant requires {} payload value(s)", fields.len())
            };
            let mut diagnostic = Diagnostic::source("FNG0030", message, span);
            diagnostic.related = Some((member.span, "variant declared here"));
            return Err(diagnostic);
        }
        let mut values = Vec::with_capacity(fields.len());
        for (argument, &ty) in arguments.unwrap_or_default().iter().zip(fields) {
            if argument.mode == BorrowMode::Exclusive {
                return Err(Diagnostic::source(
                    "FNG0030",
                    "a variant constructor takes owned payload values",
                    argument.span,
                ));
            }
            let value = self.expression(&argument.value, Some(ty))?;
            self.require_type(value, ty, argument.value.span())?;
            values.push(value);
        }
        Ok(self.tagged(Type::Aggregate(id), member.index as u32, &values))
    }

    pub(super) fn result_types(&self, ty: Type) -> Option<(Type, Type)> {
        if let Type::Aggregate(id) = ty
            && let Shape::Result { ok, error } = self.types.items[id].kind
        {
            return Some((ok, error));
        }
        None
    }

    pub(super) fn construct_result(
        &mut self,
        ok: bool,
        operand: &'ast Expression,
        expected: Option<Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let (ty, (success, error)) = expected
            .and_then(|ty| Some((ty, self.result_types(ty)?)))
            .ok_or_else(|| {
                Diagnostic::source(
                    "FNG0032",
                    "a result constructor requires an expected result type",
                    span,
                )
            })?;
        let payload = if ok { success } else { error };
        let value = self.expression(operand, Some(payload))?;
        self.require_type(value, payload, operand.span())?;
        Ok(self.tagged(ty, u32::from(!ok), &[value]))
    }

    fn tagged(&mut self, ty: Type, tag: u32, payload: &[Value]) -> Value {
        let initialized = self.compute(ty, Operation::Tagged { ty, tag });
        if payload.iter().all(|value| value.ty() == Type::Unit) {
            return self.own_temporary(initialized);
        }
        let base = self
            .materialize(initialized)
            .expect("tagged values have storage");
        for (index, &value) in payload.iter().enumerate() {
            self.transfer_temporary(value);
            if let Some(place) = self.payload_place(ty, base, tag, index, value.ty()) {
                self.emit(Instruction::Store { place, value });
            }
        }
        let value = self.compute(ty, Operation::Load(base));
        self.own_temporary(value)
    }

    fn payload_place(
        &mut self,
        sum: Type,
        base: Place,
        tag: u32,
        field: usize,
        ty: Type,
    ) -> Option<Place> {
        if ty == Type::Unit {
            return None;
        }
        let index = self.temporary();
        self.emit(Instruction::PayloadProject {
            result: index,
            base,
            ty: sum,
            tag,
            field,
        });
        Some(Place::Projection { index, ty })
    }

    fn tag(&mut self, value: Value) -> Value {
        self.compute(Type::Integer(IntegerType::U32), Operation::Tag(value))
    }

    fn tag_is(&mut self, tag: Value, value: u32) -> Value {
        let right = Value::Integer {
            ty: IntegerType::U32,
            value: i128::from(value),
        };
        self.compute(
            Type::Bool,
            Operation::Compare {
                op: Comparison::Equal,
                left: tag,
                right,
            },
        )
    }

    fn payload_value(&mut self, sum: Type, base: Place, tag: u32, ty: Type) -> Value {
        self.payload_place(sum, base, tag, 0, ty)
            .map_or(Value::Unit, |place| {
                self.compute(ty, Operation::Load(place))
            })
    }

    pub(super) fn propagate(&mut self, value: Value, span: Span) -> Result<Value, Diagnostic> {
        self.reject_in_cleanup(span, "error propagation")?;
        let Some((ok, error)) = self.result_types(value.ty()) else {
            return Err(Diagnostic::source(
                "FNG0032",
                "`?` requires a result value",
                span,
            ));
        };
        if self.borrowed_return.is_some()
            || !self
                .result_types(self.return_type)
                .is_some_and(|(_, expected)| error == expected)
        {
            return Err(Diagnostic::source(
                "FNG0032",
                "`?` requires an enclosing function result with the same error type",
                span,
            ));
        }
        let base = self
            .temporary_storage(value)
            .expect("a result value has storage");
        self.transfer_temporary(value);
        let tag = self.tag(value);
        let succeeded = self.tag_is(tag, 0);
        let (on_success, on_error) = self.split(succeeded);
        let checkpoint = self.owned_temporaries.len();
        self.current = on_error;
        let error = self.payload_value(value.ty(), base, 1, error);
        let propagated = self.tagged(self.return_type, 1, &[error]);
        self.emit_exit(propagated, true)?;
        self.finish_temporaries(checkpoint);
        self.current = on_success;
        let value = self.payload_value(value.ty(), base, 0, ok);
        Ok(self.own_temporary(value))
    }

    pub(super) fn finish_return(&mut self, value: Value) -> Result<(), Diagnostic> {
        if self.result_types(value.ty()).is_some()
            && self.scopes.iter().any(|scope| {
                scope.actions.iter().any(
                    |action| matches!(action, ScopeAction::Cleanup(cleanup) if cleanup.on_error),
                )
            })
        {
            let tag = self.tag(value);
            let succeeded = self.tag_is(tag, 0);
            let (on_success, on_error) = self.split(succeeded);
            self.current = on_error;
            self.emit_exit(value, true)?;
            self.current = on_success;
        }
        self.emit_exit(value, false)
    }
}

struct MatchInput {
    value: Value,
    place: Option<Place>,
    root: usize,
    authority: Option<usize>,
    consuming: bool,
}

impl<'source, 'ast> Lowerer<'source, 'ast> {
    pub(super) fn match_value(
        &mut self,
        scrutinee: &'ast Expression,
        arms: &'ast [MatchArm],
        expected: Option<Type>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let loan_checkpoint = self.loan_roots.len();
        let temp_checkpoint = self.owned_temporaries.len();
        let match_depth = self.scopes.len();
        self.scopes.push(Scope::default());
        let input = self.match_input(scrutinee, match_depth)?;
        let ty = input.value.ty();
        let tags = self.match_tags(ty, arms, span)?;
        let tag_value = if ty == Type::Bool {
            input.value
        } else {
            self.tag(input.value)
        };
        let mut next = self.current;
        let entry_moves = self.moves.clone();
        let mut end = None;
        let mut end_moves = Moves::new();
        let mut result_ty = expected;
        let mut slot = None;
        for (index, (arm, tag)) in arms.iter().zip(tags).enumerate() {
            self.current = next;
            self.moves.clone_from(&entry_moves);
            if let Some(tag) = tag.filter(|_| index + 1 < arms.len()) {
                let condition = if ty == Type::Bool {
                    match tag_value {
                        Value::Bool(constant) => Value::Bool(constant == (tag == 1)),
                        _ => self.compute(
                            Type::Bool,
                            Operation::Compare {
                                op: Comparison::Equal,
                                left: tag_value,
                                right: Value::Bool(tag == 1),
                            },
                        ),
                    }
                } else {
                    self.tag_is(tag_value, tag)
                };
                (self.current, next) = self.split(condition);
            }
            let skipped = self.current.is_none();
            let arm_value = self.match_arm(&input, arm, tag, result_ty)?;
            if self.current.is_some() || (skipped && matches!(arm.body, MatchBody::Expression(_))) {
                let result = *result_ty.get_or_insert(arm_value.ty());
                self.require_type(arm_value, result, arm.span)?;
                if self.current.is_some() && result != Type::Unit {
                    let slot = *slot.get_or_insert_with(|| self.slot(result));
                    self.emit(Instruction::Store {
                        place: Place::Slot(slot),
                        value: arm_value,
                    });
                }
            }
            self.join_moves(end, end_moves, arm.span)?;
            end = self.join(end, self.current);
            end_moves = std::mem::take(&mut self.moves);
        }
        self.current = end;
        self.moves = if end.is_some() {
            end_moves
        } else {
            entry_moves
        };
        self.finish_temporaries(temp_checkpoint);
        self.scopes.pop();
        self.release_loans(loan_checkpoint);
        let result_ty = result_ty.unwrap_or(Type::Unit);
        Ok(match slot {
            Some(slot) => {
                let value = self.compute(result_ty, Operation::Load(Place::Slot(slot)));
                self.own_temporary(value)
            }
            None if result_ty == Type::Unit => Value::Unit,
            None => {
                debug_assert!(self.current.is_none());
                Value::Temporary {
                    index: self.temporary(),
                    ty: result_ty,
                }
            }
        })
    }

    fn match_input(
        &mut self,
        scrutinee: &'ast Expression,
        depth: usize,
    ) -> Result<MatchInput, Diagnostic> {
        if let Some((_, local)) = self.named_place(&scrutinee.nodes)? {
            self.require_raw_access(local, scrutinee.span())?;
            self.check_live(local, scrutinee.span())?;
            self.begin_loan(
                local,
                LoanKind::Shared,
                scrutinee.span(),
                LoanLifetime::Lexical(depth),
            )?;
            let value = self.read(local);
            return Ok(MatchInput {
                value,
                place: local.place,
                root: local.root,
                authority: local.authority,
                consuming: false,
            });
        }
        let TemporaryPlace { ty, place, value } = self.temporary_place(scrutinee, None)?;
        let value = value.unwrap_or_else(|| {
            place.map_or(Value::Unit, |place| {
                self.compute(ty, Operation::Load(place))
            })
        });
        let root = self.loans.len();
        self.loans.push(Vec::new());
        let consuming = matches!(
            scrutinee.nodes.as_slice(),
            [ExprNode {
                kind: ExprKind::Move(_),
                ..
            }]
        );
        if consuming {
            self.transfer_temporary(value);
        }
        Ok(MatchInput {
            value,
            place,
            root,
            authority: None,
            consuming,
        })
    }

    fn match_tags(
        &self,
        ty: Type,
        arms: &[MatchArm],
        span: Span,
    ) -> Result<Vec<Option<u32>>, Diagnostic> {
        let count = match ty {
            Type::Bool => 2,
            Type::Aggregate(id) => self.types.items[id]
                .payloads()
                .map_or(0, <[Vec<Type>]>::len),
            _ => 0,
        };
        if count == 0 {
            return Err(Diagnostic::source(
                "FNG0031",
                "match requires a boolean, enum, or result",
                span,
            ));
        }
        let mut tags = Vec::new();
        let mut seen = vec![false; count];
        let mut remaining = count;
        for arm in arms {
            if remaining == 0 {
                return Err(Diagnostic::source(
                    "FNG0031",
                    "this match arm is unreachable",
                    arm.span,
                ));
            }
            let tag = self.pattern_tag(ty, &arm.pattern, arm.span)?;
            if let Some(tag) = tag {
                if std::mem::replace(&mut seen[tag as usize], true) {
                    return Err(Diagnostic::source(
                        "FNG0031",
                        "duplicate match pattern",
                        arm.span,
                    ));
                }
                remaining -= 1;
            } else {
                remaining = 0;
            }
            tags.push(tag);
        }
        if remaining != 0 {
            return Err(Diagnostic::source(
                "FNG0031",
                "match is nonexhaustive",
                span,
            ));
        }
        Ok(tags)
    }

    fn pattern_tag(
        &self,
        ty: Type,
        pattern: &Pattern,
        span: Span,
    ) -> Result<Option<u32>, Diagnostic> {
        match pattern {
            Pattern::Wildcard => Ok(None),
            Pattern::Bool(value) if ty == Type::Bool => Ok(Some(u32::from(*value))),
            Pattern::Case {
                name,
                qualifier,
                bindings,
                has_payload,
            } => {
                let Type::Aggregate(id) = ty else {
                    return Err(Diagnostic::source(
                        "FNG0031",
                        "boolean patterns require `true`, `false`, or `_`",
                        span,
                    ));
                };
                let item = &self.types.items[id];
                let qualified = match qualifier.as_slice() {
                    [] => Some(id),
                    [ty] => self
                        .types
                        .names
                        .get(&(self.module, self.text(*ty)))
                        .copied(),
                    [alias, ty] => self.programs[self.module]
                        .aliases
                        .get(self.text(*alias))
                        .and_then(|&module| self.enum_in(module, *ty).ok()),
                    _ => None,
                };
                if qualified != Some(id)
                    || (!qualifier.is_empty() && !matches!(item.kind, Shape::Enum))
                {
                    return Err(Diagnostic::source(
                        "FNG0031",
                        "pattern qualifier must name the matched enum",
                        span,
                    ));
                }
                let variant = item.members.get(self.text(*name)).ok_or_else(|| {
                    Diagnostic::source(
                        "FNG0031",
                        format!("unknown match variant `{}`", self.text(*name)),
                        *name,
                    )
                })?;
                let payloads = item.payloads().expect("match has a tagged type");
                let fields = &payloads[variant.index];
                if fields.len() != bindings.len() || fields.is_empty() == *has_payload {
                    return Err(Diagnostic::source(
                        "FNG0031",
                        "pattern does not match the variant's payload",
                        span,
                    ));
                }
                Ok(Some(variant.index as u32))
            }
            Pattern::Bool(_) => Err(Diagnostic::source(
                "FNG0031",
                "boolean pattern requires a boolean scrutinee",
                span,
            )),
        }
    }

    fn match_arm(
        &mut self,
        input: &MatchInput,
        arm: &'ast MatchArm,
        tag: Option<u32>,
        expected: Option<Type>,
    ) -> Result<Value, Diagnostic> {
        let level = self.scopes.len();
        let loan_checkpoint = self.loan_roots.len();
        let temp_checkpoint = self.owned_temporaries.len();
        let outer_roots = self.loans.len();
        self.scopes.push(Scope::default());
        if let (Pattern::Case { bindings, .. }, Some(tag), Type::Aggregate(id)) =
            (&arm.pattern, tag, input.value.ty())
        {
            let fields = &self.types.items[id]
                .payloads()
                .expect("pattern has payload types")[tag as usize];
            for (field, (binding, &ty)) in bindings.iter().zip(fields).enumerate() {
                if let Some(name) = *binding {
                    self.bind_pattern(input, name, tag, field, ty)?;
                } else if input.consuming && self.types.requires_drop(ty) {
                    let place = self
                        .payload_place(
                            input.value.ty(),
                            input.place.expect("tagged scrutinee has storage"),
                            tag,
                            field,
                            ty,
                        )
                        .expect("destructible payload has storage");
                    self.register_destruction(place, ty, None);
                }
            }
        } else if input.consuming && self.types.requires_drop(input.value.ty()) {
            self.register_destruction(
                input.place.expect("destructible scrutinee has storage"),
                input.value.ty(),
                None,
            );
        }
        let value = match &arm.body {
            MatchBody::Expression(expression) => self.expression(expression, expected)?,
            MatchBody::Block(body) => {
                self.statements(body, self.return_type)?;
                Value::Unit
            }
        };
        self.transfer_temporary(value);
        self.finish_temporaries(temp_checkpoint);
        self.cleanups_from(level, false, false)?;
        self.release_loans(loan_checkpoint);
        self.scopes.pop();
        self.moves.split_off(&outer_roots);
        Ok(value)
    }

    fn bind_pattern(
        &mut self,
        input: &MatchInput,
        name: Span,
        tag: u32,
        field: usize,
        ty: Type,
    ) -> Result<(), Diagnostic> {
        let spelling = self.fresh_name(name)?;
        let base = input.place.expect("tagged scrutinee has storage");
        let place = self.payload_place(input.value.ty(), base, tag, field, ty);
        if input.consuming || self.is_copy(ty) {
            let value = place.map_or(Value::Unit, |place| {
                self.compute(ty, Operation::Load(place))
            });
            let place = self.materialize(value);
            self.declare(spelling, name, BindingKind::Let, ty, place);
        } else {
            self.bind_local(
                spelling,
                Local {
                    root: input.root,
                    authority: input.authority,
                    ty,
                    declaration: name,
                    place,
                    kind: BindingKind::SharedParameter,
                },
            );
        }
        Ok(())
    }
}
