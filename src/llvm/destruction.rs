use super::*;

struct DropSymbol(Type);

impl fmt::Display for DropSymbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Type::Aggregate(id) => write!(f, "@fang.drop.aggregate.{id}"),
            Type::Array(id) => write!(f, "@fang.drop.array.{id}"),
            _ => unreachable!("only aggregates require destruction"),
        }
    }
}

pub(super) fn destroy(ir: &mut String, ty: Type, place: impl fmt::Display) {
    let _ = writeln!(ir, "  call void {}(ptr {place})", DropSymbol(ty));
}

pub(super) fn drop_functions(ir: &mut String, program: &ProgramIr<'_>) {
    for (id, metadata) in program.aggregate_drops.iter().enumerate() {
        if !metadata.required {
            continue;
        }
        let ty = Type::Aggregate(id);
        let _ = writeln!(
            ir,
            "define internal void {}(ptr %value) {{\nentry:",
            DropSymbol(ty)
        );
        if let Some(hook) = metadata.hook {
            let _ = writeln!(
                ir,
                "  call void @{}(ptr %value)",
                program.functions[hook].symbol
            );
        }
        match &program.aggregates[id] {
            AggregateIr::Record(fields) => drop_fields(ir, program, LlvmType(ty), "%value", fields),
            AggregateIr::Sum { variants, .. } => drop_variants(ir, program, ty, variants),
        }
        ir.push_str("  ret void\n}\n");
    }

    for (id, array) in program.arrays.iter().enumerate() {
        let ty = Type::Array(id);
        let Some(length) = array
            .length
            .filter(|&length| length != 0 && needs_drop(program, array.element))
        else {
            continue;
        };
        let element = StorageType(array.element);
        let _ = writeln!(
            ir,
            "define internal void {}(ptr %value) {{
entry:
  br label %loop
loop:
  %remaining = phi i64 [{length}, %entry], [%index, %loop]
  %index = sub i64 %remaining, 1
  %element = getelementptr {element}, ptr %value, i64 %index",
            DropSymbol(ty)
        );
        destroy(ir, array.element, "%element");
        ir.push_str("  %done = icmp eq i64 %index, 0\n  br i1 %done, label %exit, label %loop\nexit:\n  ret void\n}\n");
    }
}

fn drop_variants(ir: &mut String, program: &ProgramIr<'_>, ty: Type, variants: &[Vec<Type>]) {
    let cases = variants
        .iter()
        .enumerate()
        .filter(|(_, fields)| fields.iter().any(|&ty| needs_drop(program, ty)));
    ir.push_str("  %tag = load i32, ptr %value\n  switch i32 %tag, label %done [\n");
    for (tag, _) in cases.clone() {
        let _ = writeln!(ir, "    i32 {tag}, label %case{tag}");
    }
    ir.push_str("  ]\n");
    for (tag, fields) in cases {
        let _ = writeln!(
            ir,
            "case{tag}:\n  %payload{tag} = getelementptr {}, ptr %value, i32 0, i32 1",
            LlvmType(ty)
        );
        drop_fields(
            ir,
            program,
            LlvmPayload(ty, tag as u32),
            &format!("%payload{tag}"),
            fields,
        );
        ir.push_str("  br label %done\n");
    }
    ir.push_str("done:\n");
}

fn drop_fields(
    ir: &mut String,
    program: &ProgramIr<'_>,
    record: impl fmt::Display,
    base: &str,
    fields: &[Type],
) {
    for (index, &ty) in fields.iter().enumerate().rev() {
        if needs_drop(program, ty) {
            // Include the payload name so fields from different variants have distinct SSA names.
            let field = format!("{base}.field{index}");
            let _ = writeln!(
                ir,
                "  {field} = getelementptr {record}, ptr {base}, i32 0, i32 {index}"
            );
            destroy(ir, ty, field);
        }
    }
}

fn needs_drop(program: &ProgramIr<'_>, ty: Type) -> bool {
    crate::ir::requires_drop(ty, &program.aggregate_drops, &program.arrays)
}
