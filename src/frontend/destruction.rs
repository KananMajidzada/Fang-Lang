use super::*;

pub(super) fn hook_target(
    types: &Types<'_>,
    module: ModuleId,
    ty: Type,
    span: Span,
) -> Result<AggregateId, Diagnostic> {
    if let Type::Aggregate(id) = ty {
        let owner = &types.items[id];
        if owner.fields().is_some() && !owner.copy && owner.module == module {
            return Ok(id);
        }
    }
    Err(Diagnostic::source(
        "FNG0039",
        "a destruction hook requires a move-only struct in its defining module",
        span,
    ))
}

impl Lowerer<'_, '_> {
    pub(super) fn register_destruction(&mut self, place: Place, ty: Type, binding: Option<usize>) {
        self.scopes
            .last_mut()
            .expect("destruction is registered inside a scope")
            .actions
            .push(ScopeAction::Destroy { place, ty, binding });
    }
}

#[derive(Clone, Copy)]
pub(super) struct OwnedTemporary {
    value: Value,
    place: Place,
    live: Slot,
    level: usize,
}

impl Lowerer<'_, '_> {
    pub(super) fn own_temporary(&mut self, value: Value) -> Value {
        if self.current.is_some() && self.types.requires_drop(value.ty()) {
            let place = self
                .materialize(value)
                .expect("a destructible temporary has storage");
            let live = self.slot(Type::Bool);
            self.temporary_flags.push(live);
            self.emit(Instruction::Store {
                place: Place::Slot(live),
                value: Value::Bool(true),
            });
            self.owned_temporaries.push(OwnedTemporary {
                value,
                place,
                live,
                level: self.scopes.len() - 1,
            });
        }
        value
    }

    pub(super) fn temporary_storage(&mut self, value: Value) -> Option<Place> {
        self.owned_temporaries
            .iter()
            .rev()
            .find(|temp| temp.value == value)
            .map(|temp| temp.place)
            .or_else(|| self.materialize(value))
    }

    pub(super) fn transfer_temporary(&mut self, value: Value) {
        if let Some(owned) = self
            .owned_temporaries
            .iter()
            .rev()
            .find(|temp| temp.value == value)
        {
            self.clear_temporary(owned.live);
        }
    }

    pub(super) fn transfer_temporary_place(&mut self, place: Place) {
        if let Some(owned) = self
            .owned_temporaries
            .iter()
            .rev()
            .find(|temp| temp.place == place)
        {
            self.clear_temporary(owned.live);
        }
    }

    fn clear_temporary(&mut self, live: Slot) {
        self.emit(Instruction::Store {
            place: Place::Slot(live),
            value: Value::Bool(false),
        });
    }

    pub(super) fn finish_temporaries(&mut self, checkpoint: usize) {
        while self.owned_temporaries.len() > checkpoint {
            let temporary = self.owned_temporaries.pop().expect("pending temporary");
            self.destroy_temporary(temporary);
        }
    }

    pub(super) fn destroy_temporaries_in(&mut self, level: usize) {
        for index in (0..self.owned_temporaries.len()).rev() {
            let temporary = self.owned_temporaries[index];
            if temporary.level == level {
                self.destroy_temporary(temporary);
            }
        }
    }

    fn destroy_temporary(&mut self, temporary: OwnedTemporary) {
        if self.current.is_none() {
            return;
        }
        let ty = temporary.value.ty();
        let live = self.compute(Type::Bool, Operation::Load(Place::Slot(temporary.live)));
        let (destroy, skipped) = self.split(live);
        self.current = destroy;
        self.emit(Instruction::Destroy {
            place: temporary.place,
            ty,
        });
        self.clear_temporary(temporary.live);
        self.current = self.join(self.current, skipped);
    }
}
