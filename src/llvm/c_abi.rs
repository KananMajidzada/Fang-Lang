use super::{LlvmOperand, LlvmType};
use crate::ir::{AggregateIr, Callee, FloatType, FunctionIr, ProgramIr, Type, Value};
use crate::target::Architecture;
use std::fmt::{self, Display, Write as _};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Empty,
    Sse,
    Integer,
}

#[derive(Clone, Copy)]
struct Chunk {
    class: Class,
    bytes: u64,
}

impl Display for Chunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.class {
            Class::Integer => write!(f, "i{}", 8 * self.bytes),
            Class::Sse if self.bytes == 4 => f.write_str("float"),
            Class::Sse => f.write_str("double"),
            Class::Empty => unreachable!("a nonempty C record has no empty eightbytes"),
        }
    }
}

#[derive(Clone, Copy)]
enum Passing {
    Scalar(Type),
    Registers(Type, [Chunk; 2], usize),
    Memory(Type),
}

impl Passing {
    fn classify(ty: Type, program: &ProgramIr<'_>) -> Self {
        let Type::Aggregate(id) = ty else {
            return Self::Scalar(ty);
        };
        let bytes = program.aggregate_layouts[id].size;
        if bytes > 16 {
            return Self::Memory(ty);
        }
        let mut classes = [Class::Empty; 2];
        classify_fields(ty, 0, program, &mut classes);
        let chunks = std::array::from_fn(|i| Chunk {
            class: classes[i],
            bytes: bytes.saturating_sub(i as u64 * 8).min(8),
        });
        Self::Registers(ty, chunks, bytes.div_ceil(8) as usize)
    }
}

fn classify_fields(ty: Type, offset: u64, program: &ProgramIr<'_>, classes: &mut [Class; 2]) {
    if let Type::Aggregate(id) = ty {
        let AggregateIr::Record(fields) = &program.aggregates[id] else {
            unreachable!("C ABI permits only record aggregates");
        };
        let mut field_offset = offset;
        for &field in fields {
            let (size, alignment) = match field {
                Type::Aggregate(nested) => {
                    let layout = program.aggregate_layouts[nested];
                    (layout.size, layout.alignment)
                }
                Type::Integer(integer) => {
                    let bytes = u64::from(integer.bits()) / 8;
                    (bytes, bytes)
                }
                Type::Bool => (1, 1),
                Type::Float(FloatType::F32) => (4, 4),
                _ => (8, 8),
            };
            field_offset = field_offset.next_multiple_of(alignment);
            classify_fields(field, field_offset, program, classes);
            field_offset += size;
        }
    } else {
        let class = &mut classes[(offset / 8) as usize];
        if matches!(ty, Type::Float(_)) {
            if *class == Class::Empty {
                *class = Class::Sse;
            }
        } else {
            *class = Class::Integer;
        }
    }
}

struct Extension(Type, Architecture);

impl Display for Extension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Type::Integer(ty) if ty.bits() == 32 && self.1 == Architecture::Riscv64 => {
                f.write_str("signext ")
            }
            Type::Bool => f.write_str("zeroext "),
            Type::Integer(ty) if ty.bits() < 32 => {
                f.write_str(if ty.signed() { "signext " } else { "zeroext " })
            }
            _ => Ok(()),
        }
    }
}

pub(super) struct Signature {
    architecture: Architecture,
    result: Passing,
    parameters: Vec<Passing>,
    variadic: bool,
}

impl Signature {
    fn new(
        program: &ProgramIr<'_>,
        result: Type,
        parameters: impl Iterator<Item = Type>,
        variadic: bool,
    ) -> Self {
        let result = Passing::classify(result, program);
        let mut integer = if matches!(result, Passing::Memory(_)) {
            5_u8
        } else {
            6
        };
        let mut sse = 8_u8;
        let parameters = parameters
            .map(|ty| match Passing::classify(ty, program) {
                Passing::Scalar(Type::Float(_)) => {
                    sse = sse.saturating_sub(1);
                    Passing::Scalar(ty)
                }
                Passing::Scalar(_) => {
                    integer = integer.saturating_sub(1);
                    Passing::Scalar(ty)
                }
                Passing::Registers(_, chunks, count) => {
                    let floats = chunks[..count]
                        .iter()
                        .filter(|c| c.class == Class::Sse)
                        .count() as u8;
                    let words = count as u8 - floats;
                    // Either the whole argument fits or the stack receives it.
                    if floats > sse || words > integer {
                        Passing::Memory(ty)
                    } else {
                        sse -= floats;
                        integer -= words;
                        Passing::Registers(ty, chunks, count)
                    }
                }
                memory => memory,
            })
            .collect();
        Self {
            architecture: program.architecture,
            result,
            parameters,
            variadic,
        }
    }

    pub(super) fn for_function(program: &ProgramIr<'_>, function: &FunctionIr<'_>) -> Self {
        Self::new(
            program,
            function.return_type,
            function.parameter_types.iter().copied(),
            function.variadic,
        )
    }

    fn return_type(&self) -> String {
        match self.result {
            Passing::Scalar(ty) => format!("{}{}", Extension(ty, self.architecture), LlvmType(ty)),
            Passing::Memory(_) => "void".into(),
            Passing::Registers(_, chunks, 1) => chunks[0].to_string(),
            Passing::Registers(_, chunks, _) => format!("{{ {}, {} }}", chunks[0], chunks[1]),
        }
    }

    pub(super) fn header(&self, ir: &mut String, symbol: &str, declaration: bool) {
        let keyword = if declaration { "declare" } else { "define" };
        let mut arguments = Vec::new();
        if let Passing::Memory(ty) = self.result {
            let name = if declaration { "" } else { " %foreign_result" };
            arguments.push(format!("ptr sret({}){name}", LlvmType(ty)));
        }
        for (i, passing) in self.parameters.iter().enumerate() {
            match *passing {
                Passing::Scalar(ty) => {
                    let name = if declaration {
                        String::new()
                    } else {
                        format!("%arg{i}")
                    };
                    arguments.push(format!(
                        "{} {}{name}",
                        LlvmType(ty),
                        Extension(ty, self.architecture)
                    ));
                }
                Passing::Registers(_, chunks, count) => {
                    for (part, chunk) in chunks.iter().take(count).enumerate() {
                        let name = if declaration {
                            String::new()
                        } else {
                            format!(" %foreign_arg{i}_{part}")
                        };
                        arguments.push(format!("{chunk}{name}"));
                    }
                }
                Passing::Memory(ty) => {
                    let name = if declaration {
                        String::new()
                    } else {
                        format!(" %foreign_arg{i}_ptr")
                    };
                    arguments.push(format!("ptr byval({}) align 8{name}", LlvmType(ty)));
                }
            }
        }
        if self.variadic {
            arguments.push("...".into());
        }
        let _ = write!(
            ir,
            "{keyword} {} @{symbol}({}",
            self.return_type(),
            arguments.join(", ")
        );
    }

    pub(super) fn entry(&self, ir: &mut String) {
        if let Passing::Registers(ty, _, _) = self.result {
            let _ = writeln!(
                ir,
                "  %foreign_return_slot = alloca {}, align 8",
                LlvmType(ty)
            );
        }
        for (i, passing) in self.parameters.iter().enumerate() {
            match *passing {
                Passing::Scalar(_) => {}
                Passing::Registers(ty, chunks, count) => {
                    let slot = format!("%foreign_input{i}");
                    let ty = LlvmType(ty);
                    let _ = writeln!(ir, "  {slot} = alloca {ty}, align 8");
                    for (part, chunk) in chunks.iter().take(count).enumerate() {
                        let pointer = offset(ir, &slot, part);
                        let _ = writeln!(
                            ir,
                            "  store {chunk} %foreign_arg{i}_{part}, ptr {pointer}, align 8"
                        );
                    }
                    let _ = writeln!(ir, "  %arg{i} = load {ty}, ptr {slot}");
                }
                Passing::Memory(ty) => {
                    let _ = writeln!(
                        ir,
                        "  %arg{i} = load {}, ptr %foreign_arg{i}_ptr",
                        LlvmType(ty)
                    );
                }
            }
        }
    }

    pub(super) fn return_value(&self, ir: &mut String, block: usize, value: Value) {
        match self.result {
            Passing::Scalar(Type::Unit) => ir.push_str("  ret void\n"),
            Passing::Scalar(ty) => {
                let _ = writeln!(ir, "  ret {} {}", LlvmType(ty), LlvmOperand(value));
            }
            Passing::Memory(ty) => {
                let _ = writeln!(
                    ir,
                    "  store {} {}, ptr %foreign_result\n  ret void",
                    LlvmType(ty),
                    LlvmOperand(value)
                );
            }
            Passing::Registers(ty, chunks, count) => {
                let slot = "%foreign_return_slot";
                let _ = writeln!(
                    ir,
                    "  store {} {}, ptr {slot}",
                    LlvmType(ty),
                    LlvmOperand(value)
                );
                let name = format!("%foreign_return{block}");
                let values: Vec<_> = chunks
                    .iter()
                    .take(count)
                    .enumerate()
                    .map(|(part, chunk)| {
                        let pointer = offset_named(ir, slot, part, &name);
                        load_chunk(ir, &format!("{name}_{part}"), *chunk, &pointer)
                    })
                    .collect();
                if count == 1 {
                    let _ = writeln!(ir, "  ret {} {}", chunks[0], values[0]);
                } else {
                    let ret = self.return_type();
                    let _ = writeln!(
                        ir,
                        "  {name}_pair = insertvalue {ret} poison, {} {}, 0\n  {name}_pair_full = insertvalue {ret} {name}_pair, {} {}, 1\n  ret {ret} {name}_pair_full",
                        chunks[0], values[0], chunks[1], values[1]
                    );
                }
            }
        }
    }

    fn variadic_types(&self) -> String {
        let mut types = Vec::new();
        if matches!(self.result, Passing::Memory(_)) {
            types.push("ptr".to_owned());
        }
        for passing in &self.parameters {
            match *passing {
                Passing::Scalar(ty) => types.push(LlvmType(ty).to_string()),
                Passing::Memory(_) => types.push("ptr".to_owned()),
                Passing::Registers(_, chunks, count) => {
                    types.extend(chunks[..count].iter().map(ToString::to_string));
                }
            }
        }
        types.push("...".into());
        format!("({}) ", types.join(", "))
    }
}

pub(super) fn call_slots(ir: &mut String, name: &str, result: Type, arguments: &[Value]) {
    if matches!(result, Type::Aggregate(_)) {
        let _ = writeln!(ir, "  {name}_ret = alloca {}, align 8", LlvmType(result));
    }
    for (i, arg) in arguments.iter().enumerate() {
        if matches!(arg.ty(), Type::Aggregate(_)) {
            let _ = writeln!(
                ir,
                "  {name}_arg{i} = alloca {}, align 8",
                LlvmType(arg.ty())
            );
        }
    }
}

pub(super) fn call(
    ir: &mut String,
    program: &ProgramIr<'_>,
    name: &str,
    callee: Callee,
    result: Option<usize>,
    arguments: &[Value],
) {
    let (signature, target) = match callee {
        Callee::Direct(id) => {
            let function = &program.functions[id];
            (
                Signature::for_function(program, function),
                format!("@{}", function.symbol),
            )
        }
        Callee::Indirect(value) => {
            let Type::Function(id) = value.ty() else {
                unreachable!("verified C function type")
            };
            let ty = &program.function_types[id];
            let signature = Signature::new(
                program,
                ty.return_type,
                ty.parameters.iter().map(|p| p.ty),
                ty.variadic,
            );
            (signature, LlvmOperand(value).to_string())
        }
    };
    let mut params = Vec::with_capacity(arguments.len() + 1);
    if let Passing::Memory(ty) = signature.result {
        params.push(format!("ptr sret({}) {name}_ret", LlvmType(ty)));
    }
    for (i, &value) in arguments.iter().enumerate() {
        let passing = signature
            .parameters
            .get(i)
            .copied()
            .unwrap_or(Passing::Scalar(value.ty()));
        let operand = LlvmOperand(value);
        let slot = format!("{name}_arg{i}");
        match passing {
            Passing::Scalar(ty) => params.push(format!(
                "{} {}{operand}",
                LlvmType(ty),
                Extension(ty, program.architecture)
            )),
            Passing::Registers(ty, chunks, count) => {
                let _ = writeln!(ir, "  store {} {operand}, ptr {slot}", LlvmType(ty));
                for (part, &chunk) in chunks.iter().take(count).enumerate() {
                    let pointer = offset(ir, &slot, part);
                    let value = load_chunk(ir, &format!("{slot}_part{part}"), chunk, &pointer);
                    params.push(format!("{chunk} {value}"));
                }
            }
            Passing::Memory(ty) => {
                let ty = LlvmType(ty);
                let _ = writeln!(ir, "  store {ty} {operand}, ptr {slot}");
                params.push(format!("ptr byval({ty}) align 8 {slot}"));
            }
        }
    }
    let assignment = match (signature.result, result) {
        (Passing::Scalar(_), Some(result)) => format!("%v{result} = "),
        (Passing::Registers(..), _) => format!("{name}_incoming = "),
        _ => String::new(),
    };
    let function_type = if signature.variadic {
        signature.variadic_types()
    } else {
        String::new()
    };
    let ret = signature.return_type();
    let _ = writeln!(
        ir,
        "  {assignment}call {ret} {function_type}{target}({})",
        params.join(", ")
    );
    let slot = format!("{name}_ret");
    match signature.result {
        Passing::Scalar(_) => {}
        Passing::Memory(ty) => load_result(ir, result, ty, &slot),
        Passing::Registers(ty, chunks, count) => {
            for (part, chunk) in chunks.iter().take(count).enumerate() {
                let pointer = offset(ir, &slot, part);
                let value = if count == 1 {
                    format!("{name}_incoming")
                } else {
                    let value = format!("{name}_incoming{part}");
                    let _ = writeln!(ir, "  {value} = extractvalue {ret} {name}_incoming, {part}");
                    value
                };
                let _ = writeln!(ir, "  store {chunk} {value}, ptr {pointer}, align 8");
            }
            load_result(ir, result, ty, &slot);
        }
    }
}

fn load_result(ir: &mut String, result: Option<usize>, ty: Type, slot: &str) {
    let result = result.expect("C record call has a result");
    let _ = writeln!(ir, "  %v{result} = load {}, ptr {slot}", LlvmType(ty));
}

fn offset(ir: &mut String, slot: &str, part: usize) -> String {
    offset_named(ir, slot, part, slot)
}

fn offset_named(ir: &mut String, slot: &str, part: usize, name: &str) -> String {
    if part == 0 {
        return slot.into();
    }
    let pointer = format!("{name}_high");
    let _ = writeln!(ir, "  {pointer} = getelementptr i8, ptr {slot}, i64 8");
    pointer
}

fn load_chunk(ir: &mut String, name: &str, chunk: Chunk, pointer: &str) -> String {
    // An aggregate store can leave padding undefined. Only actual field bits
    // have source meaning, so stabilize the coerce value at the ABI boundary.
    let _ = writeln!(
        ir,
        "  {name}_raw = load {chunk}, ptr {pointer}, align 8\n  {name} = freeze {chunk} {name}_raw"
    );
    name.into()
}
