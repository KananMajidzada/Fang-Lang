mod c_abi;
mod debug;
mod destruction;
mod ffi;
mod linux_x86_64;

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_int};
use std::fmt::{self, Write as _};
use std::ptr::null_mut;
use std::sync::Once;

use crate::ir::{
    AggregateIr, BinaryOp, BitwiseOp, BorrowResult, Callee, Comparison, FloatType, Foreign,
    FunctionIr, Instruction, IntegerType, Operation, Place, ProgramIr, Terminator, Type, Value,
};

use crate::source::Sources;
use crate::target::{Architecture, Target};
static INIT: Once = Once::new();

#[derive(Clone, Copy)]
pub enum Entry {
    Unit,
    I32,
    Tests,
}

pub struct ObjectOptions<'a> {
    pub internalize: bool,
    pub pic: bool,
    pub debug_sources: Option<&'a Sources>,
}

pub fn object(
    program: &ProgramIr<'_>,
    entry: Option<Entry>,
    options: ObjectOptions<'_>,
) -> Result<Vec<u8>, String> {
    if entry.is_some() && program.architecture != Architecture::X86_64 {
        return Err("hosted startup requires Linux x86-64".into());
    }
    let startup_calls_main = matches!(entry, Some(Entry::Unit | Entry::I32));
    let mut debug = options
        .debug_sources
        .map(debug::DebugInfo::new)
        .transpose()?;
    let mut ir = String::from("source_filename = \"fang\"\ndeclare void @llvm.trap()\n");
    for bits in [8, 16, 32, 64] {
        for signedness in ["s", "u"] {
            for op in ["add", "sub", "mul"] {
                let _ = writeln!(
                    ir,
                    "declare {{ i{bits}, i1 }} @llvm.{signedness}{op}.with.overflow.i{bits}(i{bits}, i{bits})"
                );
            }
        }
    }
    ir.push_str(
        "%fang.view = type {ptr, i64}\n@.fang.unit = private constant {} zeroinitializer\n",
    );
    for (id, array) in program.arrays.iter().enumerate() {
        if let Some(length) = array.length {
            let _ = writeln!(
                ir,
                "{} = type {{[{length} x {}]}}",
                LlvmType(Type::Array(id)),
                StorageType(array.element)
            );
        }
    }
    for (id, aggregate) in program.aggregates.iter().enumerate() {
        let ty = Type::Aggregate(id);
        match aggregate {
            AggregateIr::Record(fields) => lower_struct_type(&mut ir, LlvmType(ty), fields),
            AggregateIr::Sum {
                variants,
                payload_size,
                payload_alignment,
            } => {
                let count = payload_size / payload_alignment;
                let bits = payload_alignment * 8;
                let _ = writeln!(ir, "{} = type {{i32, [{count} x i{bits}]}}", LlvmType(ty));
                for (tag, fields) in variants.iter().enumerate() {
                    lower_struct_type(&mut ir, LlvmPayload(ty, tag as u32), fields);
                }
            }
        }
    }
    destruction::drop_functions(&mut ir, program);
    let mut globals = String::new();
    let definitions: HashSet<_> = program
        .functions
        .iter()
        .filter(|function| function.foreign != Some(Foreign::Import))
        .map(|function| function.symbol.as_str())
        .collect();
    let mut declarations = HashSet::new();
    for (id, function) in program.functions.iter().enumerate() {
        if function.foreign == Some(Foreign::Import)
            && (definitions.contains(function.symbol.as_str())
                || !declarations.insert(function.symbol.as_str()))
        {
            continue;
        }
        lower_function(
            &mut ir,
            &mut globals,
            id,
            function,
            program,
            options.internalize && !(startup_calls_main && function.symbol == "fang_main"),
            debug.as_mut(),
        );
    }
    ir.push_str(&globals);
    let startup = entry.map(|entry| startup(entry, program, &mut ir));
    if let Some(debug) = debug {
        debug.finish(&mut ir);
    }
    emit(
        &ir,
        startup.as_deref(),
        options.internalize,
        options.pic,
        program.architecture.target(),
    )
}

fn startup(entry: Entry, program: &ProgramIr<'_>, ir: &mut String) -> String {
    let mut code = String::from(".text\n.globl _start\n.type _start,@function\n_start:\n");
    if matches!(entry, Entry::Tests) {
        let count = test_dispatch(ir, &program.functions);
        linux_x86_64::test_startup(&mut code, count);
    } else {
        code.push_str("andq $-16, %rsp\ncall fang_main\n");
        let exit_status = if matches!(entry, Entry::Unit) {
            "xorl %edi, %edi\n"
        } else {
            "movl %eax, %edi\n"
        };
        code.push_str(exit_status);
    }
    code.push_str("movl $60, %eax\nsyscall\nud2\n.size _start, .-_start\n");
    linux_x86_64::memory_helpers(&mut code, |name| {
        !program
            .functions
            .iter()
            .any(|function| function.symbol == name)
    });
    code
}

fn test_dispatch(ir: &mut String, functions: &[FunctionIr<'_>]) -> usize {
    let tests: Vec<_> = functions
        .iter()
        .filter(|function| function.test_name.is_some())
        .collect();
    ir.push_str("define i32 @.fang.dispatch.tests(i64 %index, i64 %input) {\nentry:\n  %sample = alloca i64\n  store i64 %input, ptr %sample\n  switch i64 %index, label %bad [\n");
    for index in 0..tests.len() {
        let _ = writeln!(ir, "    i64 {index}, label %test{index}");
    }
    ir.push_str("  ]\nbad:\n  ret i32 2\n");
    for (index, test) in tests.iter().enumerate() {
        let argument = if test.parameter_types.is_empty() {
            ""
        } else {
            "ptr %sample"
        };
        let _ = writeln!(
            ir,
            "test{index}:\n  call void @{}({argument})\n  ret i32 0",
            test.symbol
        );
    }
    ir.push_str("}\n");
    tests.len()
}

fn lower_struct_type(ir: &mut String, name: impl fmt::Display, fields: &[Type]) {
    let _ = write!(ir, "{name} = type {{");
    for (index, &ty) in fields.iter().enumerate() {
        if index != 0 {
            ir.push_str(", ");
        }
        let _ = write!(ir, "{}", StorageType(ty));
    }
    ir.push_str("}\n");
}

struct LlvmPayload(Type, u32);

impl fmt::Display for LlvmPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.payload.{}", LlvmType(self.0), self.1)
    }
}

struct StorageType(Type);

impl fmt::Display for StorageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == Type::Unit {
            f.write_str("{}")
        } else {
            LlvmType(self.0).fmt(f)
        }
    }
}

fn lower_function(
    ir: &mut String,
    globals: &mut String,
    id: usize,
    function: &FunctionIr<'_>,
    program: &ProgramIr<'_>,
    internal: bool,
    mut debug: Option<&mut debug::DebugInfo<'_>>,
) {
    let functions = &program.functions;
    let ty = if function.borrowed_return.is_some() && !function.return_type.is_view() {
        "ptr".to_owned()
    } else {
        LlvmType(function.return_type).to_string()
    };
    let declaration = function.foreign == Some(Foreign::Import);
    let foreign = function
        .foreign
        .map(|_| c_abi::Signature::for_function(program, function));
    if let Some(signature) = &foreign {
        signature.header(ir, &function.symbol, declaration);
    } else {
        let linkage = if internal { "internal " } else { "" };
        let _ = write!(ir, "define {linkage}{ty} @{}(", function.symbol);
        let parameters = function
            .parameter_types
            .iter()
            .enumerate()
            .filter(|&(_, ty)| *ty != Type::Unit);
        for (position, (index, _)) in parameters.enumerate() {
            if position != 0 {
                ir.push_str(", ");
            }
            let _ = write!(ir, "ptr %arg{index}");
        }
    }
    if declaration {
        ir.push_str(")\n");
        return;
    }
    let scope = debug.as_mut().map(|debug| debug.function(function));
    ir.push(')');
    if let Some(scope) = scope {
        let _ = write!(ir, " !dbg !{scope}");
    }
    ir.push_str(" {\n");
    let mut needs_trap = false;
    for (block_id, block) in function.blocks.iter().enumerate() {
        let _ = writeln!(ir, "bb{block_id}:");
        if block_id == 0 {
            let start = ir.len();
            for (slot, &ty) in function.slots.iter().enumerate() {
                let _ = writeln!(ir, "  %slot{slot} = alloca {}", StorageType(ty));
            }
            if let Some(signature) = &foreign {
                signature.entry(ir);
            }
            for (block, code) in function.blocks.iter().enumerate() {
                for (index, instruction) in code.instructions.iter().enumerate() {
                    if let Instruction::ForeignCall {
                        return_type,
                        arguments,
                        ..
                    } = instruction
                    {
                        c_abi::call_slots(
                            ir,
                            &format!("%foreign_call{block}_{index}"),
                            *return_type,
                            arguments,
                        );
                    }
                }
            }
            if let (Some(debug), Some(scope)) = (debug.as_mut(), scope) {
                debug.annotate(ir, start, scope, function.name_span);
            }
        }
        for (instruction_id, instruction) in block.instructions.iter().enumerate() {
            let start = ir.len();
            match *instruction {
                Instruction::Assert { condition, success } => {
                    needs_trap = true;
                    let _ = writeln!(
                        ir,
                        "  br i1 {}, label %ok{success}, label %trap\nok{success}:",
                        LlvmOperand(condition)
                    );
                }
                Instruction::Call {
                    callee,
                    ref arguments,
                    result,
                } => {
                    let target = &functions[callee];
                    lower_native_call(
                        ir,
                        format_args!("@{}", target.symbol),
                        LlvmType(target.return_type),
                        arguments,
                        result.map(|index| ('v', index)),
                    );
                }
                Instruction::IndirectCall {
                    callee,
                    ref arguments,
                    return_type,
                    result,
                } => {
                    lower_native_call(
                        ir,
                        LlvmOperand(callee),
                        LlvmType(return_type),
                        arguments,
                        result.map(|index| ('v', index)),
                    );
                }
                Instruction::BorrowCall {
                    callee,
                    ref arguments,
                    result,
                    ..
                } => match callee {
                    Callee::Direct(callee) => lower_borrow_call(
                        ir,
                        format_args!("@{}", functions[callee].symbol),
                        arguments,
                        result,
                    ),
                    Callee::Indirect(value) => {
                        lower_borrow_call(ir, LlvmOperand(value), arguments, result)
                    }
                },
                Instruction::ForeignCall {
                    callee,
                    ref arguments,
                    result,
                    ..
                } => {
                    c_abi::call(
                        ir,
                        program,
                        &format!("%foreign_call{block_id}_{instruction_id}"),
                        callee,
                        result,
                        arguments,
                    );
                }
                Instruction::Store { place, value } => {
                    let _ = writeln!(
                        ir,
                        "  store {} {}, ptr {}",
                        LlvmType(value.ty()),
                        LlvmOperand(value),
                        LlvmPlace(place),
                    );
                }
                Instruction::Destroy { place, ty } => {
                    destruction::destroy(ir, ty, LlvmPlace(place));
                }
                Instruction::Project {
                    result,
                    base,
                    record,
                    field,
                } => {
                    let _ = writeln!(
                        ir,
                        "  %p{result} = getelementptr {}, ptr {}, i32 0, i32 {field}",
                        LlvmType(Type::Aggregate(record)),
                        LlvmPlace(base)
                    );
                }
                Instruction::PayloadProject {
                    result,
                    base,
                    ty,
                    tag,
                    field,
                } => {
                    let _ = writeln!(
                        ir,
                        "  %payload{result} = getelementptr {}, ptr {}, i32 0, i32 1\n  %p{result} = getelementptr {}, ptr %payload{result}, i32 0, i32 {field}",
                        LlvmType(ty),
                        LlvmPlace(base),
                        LlvmPayload(ty, tag)
                    );
                }
                Instruction::Index {
                    result,
                    base,
                    length,
                    element,
                    index,
                } => {
                    let bound = match length {
                        Some(length) => length.to_string(),
                        None => view_length(ir, result, base),
                    };
                    needs_trap = true;
                    let index = LlvmOperand(index);
                    let _ = writeln!(
                        ir,
                        "  %outside{result} = icmp uge i64 {index}, {bound}\n  br i1 %outside{result}, label %trap, label %ok{result}\nok{result}:"
                    );
                    if element != Type::Unit {
                        let base = if length.is_some() {
                            LlvmPlace(base).to_string()
                        } else {
                            let name = format!("%data{result}");
                            let _ = writeln!(ir, "  {name} = load ptr, ptr {}", LlvmPlace(base));
                            name
                        };
                        let _ = writeln!(
                            ir,
                            "  %p{result} = getelementptr {}, ptr {base}, i64 {index}",
                            StorageType(element)
                        );
                    }
                }
                Instruction::Compute {
                    result,
                    ref operation,
                    ..
                } => match *operation {
                    Operation::CheckedArithmetic { op, left, right } => {
                        lower_checked(ir, result, op, left, right);
                        needs_trap = true;
                    }
                    Operation::IntegerCast { value, from, to } => {
                        lower_integer_cast(ir, result, value, from, to);
                        needs_trap = true;
                    }
                    Operation::FloatArithmetic { op, left, right } => {
                        let mnemonic = match op {
                            BinaryOp::Add => "fadd",
                            BinaryOp::Subtract => "fsub",
                            BinaryOp::Multiply => "fmul",
                            BinaryOp::Divide => "fdiv",
                            BinaryOp::Remainder => unreachable!("float remainder is disabled"),
                        };
                        let _ = writeln!(
                            ir,
                            "  %v{result} = {mnemonic} {} {}, {}",
                            LlvmType(left.ty()),
                            LlvmOperand(left),
                            LlvmOperand(right)
                        );
                    }
                    Operation::Bitwise { op, left, right } => {
                        needs_trap |= lower_bitwise(ir, result, op, left, right);
                    }
                    Operation::BitNot(value) => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = xor {} {}, -1",
                            LlvmType(value.ty()),
                            LlvmOperand(value)
                        );
                    }
                    Operation::FloatNegate(value) => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = fneg {} {}",
                            LlvmType(value.ty()),
                            LlvmOperand(value)
                        );
                    }
                    Operation::FloatCast { value, to } => {
                        needs_trap |= lower_float_cast(ir, result, value, to);
                    }
                    Operation::CharCast { value, to } => {
                        let value = LlvmOperand(value);
                        if to == Type::Char {
                            needs_trap = true;
                            let _ = writeln!(
                                ir,
                                "  %toolarge{result} = icmp ugt i32 {value}, 1114111\n\
                                 \x20 %lower{result} = icmp uge i32 {value}, 55296\n\
                                 \x20 %upper{result} = icmp ule i32 {value}, 57343\n\
                                 \x20 %surrogate{result} = and i1 %lower{result}, %upper{result}\n\
                                 \x20 %bad{result} = or i1 %toolarge{result}, %surrogate{result}\n\
                                 \x20 br i1 %bad{result}, label %trap, label %ok{result}\n\
                                 ok{result}:"
                            );
                        }
                        let _ = writeln!(ir, "  %v{result} = add i32 {value}, 0");
                    }
                    Operation::Compare { op, left, right } => {
                        let signed = matches!(left.ty(), Type::Integer(ty) if ty.signed());
                        let float = matches!(left.ty(), Type::Float(_));
                        let predicate = if float {
                            match op {
                                Comparison::Equal => "oeq",
                                Comparison::NotEqual => "une",
                                Comparison::Less => "olt",
                                Comparison::LessEqual => "ole",
                                Comparison::Greater => "ogt",
                                Comparison::GreaterEqual => "oge",
                            }
                        } else {
                            match op {
                                Comparison::Equal => "eq",
                                Comparison::NotEqual => "ne",
                                Comparison::Less => {
                                    if signed {
                                        "slt"
                                    } else {
                                        "ult"
                                    }
                                }
                                Comparison::LessEqual => {
                                    if signed {
                                        "sle"
                                    } else {
                                        "ule"
                                    }
                                }
                                Comparison::Greater => {
                                    if signed {
                                        "sgt"
                                    } else {
                                        "ugt"
                                    }
                                }
                                Comparison::GreaterEqual => {
                                    if signed {
                                        "sge"
                                    } else {
                                        "uge"
                                    }
                                }
                            }
                        };
                        let instruction = if float { "fcmp" } else { "icmp" };
                        let _ = writeln!(
                            ir,
                            "  %v{result} = {instruction} {predicate} {} {}, {}",
                            LlvmType(left.ty()),
                            LlvmOperand(left),
                            LlvmOperand(right),
                        );
                    }
                    Operation::Not(value) => {
                        let _ = writeln!(ir, "  %v{result} = xor i1 {}, true", LlvmOperand(value));
                    }
                    Operation::FunctionAddress(callee) => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = freeze ptr @{}",
                            functions[callee].symbol
                        );
                    }
                    Operation::Address(place) => {
                        let _ = writeln!(ir, "  %v{result} = freeze ptr {}", LlvmPlace(place));
                    }
                    Operation::PointerOffset { pointer, count } => {
                        let Type::Pointer(id) = pointer.ty() else {
                            unreachable!("verified offset pointer type");
                        };
                        let _ = writeln!(
                            ir,
                            "  %v{result} = getelementptr {}, ptr {}, i64 {}",
                            StorageType(program.pointers[id].pointee),
                            LlvmOperand(pointer),
                            LlvmOperand(count)
                        );
                    }
                    Operation::MonotonicClock(place) => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = call i64 asm sideeffect \"syscall\", \"={{rax}},0,{{rdi}},{{rsi}},~{{rcx}},~{{r11}},~{{memory}},~{{cc}}\"(i64 228, i64 1, ptr {})",
                            LlvmPlace(place)
                        );
                    }
                    Operation::FileSyscall { number, arguments } => {
                        let [first, second, third] = arguments;
                        let _ = writeln!(
                            ir,
                            "  %v{result} = call i64 asm sideeffect \"syscall\", \"={{rax}},0,{{rdi}},{{rsi}},{{rdx}},~{{rcx}},~{{r11}},~{{memory}},~{{cc}}\"(i64 {number}, {} {}, {} {}, {} {})",
                            LlvmType(first.ty()),
                            LlvmOperand(first),
                            LlvmType(second.ty()),
                            LlvmOperand(second),
                            LlvmType(third.ty()),
                            LlvmOperand(third)
                        );
                    }
                    Operation::MapMemory(size) => {
                        let _ = writeln!(
                            ir,
                            "  %mapping{result} = call i64 asm sideeffect \"syscall\", \"={{rax}},0,{{rdi}},{{rsi}},{{rdx}},{{r10}},{{r8}},{{r9}},~{{rcx}},~{{r11}},~{{memory}},~{{cc}}\"(i64 9, i64 0, i64 {}, i64 3, i64 34, i64 -1, i64 0)\n  %map_error{result} = icmp slt i64 %mapping{result}, 0\n  %map_address{result} = inttoptr i64 %mapping{result} to ptr\n  %v{result} = select i1 %map_error{result}, ptr null, ptr %map_address{result}",
                            LlvmOperand(size)
                        );
                    }
                    Operation::UnmapMemory { pointer, size } => {
                        needs_trap = true;
                        let _ = writeln!(
                            ir,
                            "  %v{result} = call i64 asm sideeffect \"syscall\", \"={{rax}},0,{{rdi}},{{rsi}},~{{rcx}},~{{r11}},~{{memory}},~{{cc}}\"(i64 11, ptr {}, i64 {})\n  %unmap_error{result} = icmp ne i64 %v{result}, 0\n  br i1 %unmap_error{result}, label %trap, label %ok{result}\nok{result}:",
                            LlvmOperand(pointer),
                            LlvmOperand(size)
                        );
                    }
                    Operation::Load(place) => {
                        let ty = match place {
                            Place::Slot(slot) => function.slots[slot],
                            Place::Parameter(index) => function.parameter_types[index],
                            Place::Projection { ty, .. } | Place::Raw { ty, .. } => ty,
                            Place::UnitAddress => {
                                unreachable!("unit addresses do not carry loadable storage")
                            }
                        };
                        let _ = writeln!(
                            ir,
                            "  %v{result} = load {}, ptr {}",
                            LlvmType(ty),
                            LlvmPlace(place),
                        );
                    }
                    Operation::Record { id, ref fields } => {
                        let ty = LlvmType(Type::Aggregate(id));
                        let mut current = String::from("zeroinitializer");
                        for &(field, value) in fields {
                            if value.ty() == Type::Unit {
                                continue;
                            }
                            let next = format!("%record{result}.{field}");
                            let _ = writeln!(
                                ir,
                                "  {next} = insertvalue {ty} {current}, {} {}, {field}",
                                LlvmType(value.ty()),
                                LlvmOperand(value)
                            );
                            current = next;
                        }
                        let _ = writeln!(ir, "  %v{result} = freeze {ty} {current}");
                    }
                    Operation::Tag(value) => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = extractvalue {} {}, 0",
                            LlvmType(value.ty()),
                            LlvmOperand(value)
                        );
                    }
                    Operation::Tagged { ty, tag } => {
                        let _ = writeln!(
                            ir,
                            "  %v{result} = insertvalue {} zeroinitializer, i32 {tag}, 0",
                            LlvmType(ty)
                        );
                    }
                    Operation::Array { ty, ref elements } => {
                        let ty = LlvmType(ty);
                        let mut current = String::from("zeroinitializer");
                        for (index, &value) in elements.iter().enumerate() {
                            if value.ty() == Type::Unit {
                                continue;
                            }
                            let next = format!("%array{result}.{index}");
                            let _ = writeln!(
                                ir,
                                "  {next} = insertvalue {ty} {current}, {} {}, 0, {index}",
                                LlvmType(value.ty()),
                                LlvmOperand(value)
                            );
                            current = next;
                        }
                        let _ = writeln!(ir, "  %v{result} = freeze {ty} {current}");
                    }
                    Operation::Slice { base, length } => {
                        lower_view(ir, result, LlvmPlace(base), length)
                    }
                    Operation::String(ref contents) => {
                        let symbol = format!("@.fang.str.{id}.{result}");
                        let length = contents.len();
                        let _ = write!(
                            globals,
                            "{symbol} = private unnamed_addr constant [{length} x i8] c\""
                        );
                        for byte in contents.bytes() {
                            let _ = write!(globals, "\\{byte:02X}");
                        }
                        globals.push_str("\"\n");
                        lower_view(ir, result, symbol, length as u64);
                    }
                    Operation::ViewLength(base) => {
                        let length = view_length(ir, result, base);
                        let _ = writeln!(ir, "  %v{result} = add i64 {length}, 0");
                    }
                    Operation::WriteText {
                        descriptor,
                        view,
                        offset,
                    } => {
                        let descriptor = LlvmOperand(descriptor);
                        let length = view_length(ir, result, view);
                        let offset = LlvmOperand(offset);
                        needs_trap = true;
                        let _ = writeln!(
                            ir,
                            "  %outside{result} = icmp ugt i64 {offset}, {length}\n  br i1 %outside{result}, label %trap, label %ok{result}\nok{result}:\n                             \x20 %strdata{result} = load ptr, ptr {}\n  %start{result} = getelementptr i8, ptr %strdata{result}, i64 {offset}\n                             \x20 %remaining{result} = sub i64 {length}, {offset}\n                             \x20 %v{result} = call i64 asm sideeffect \"syscall\", \"={{rax}},0,{{rdi}},{{rsi}},{{rdx}},~{{rcx}},~{{r11}},~{{memory}},~{{cc}}\"(i64 1, i64 {descriptor}, ptr %start{result}, i64 %remaining{result})",
                            LlvmPlace(view)
                        );
                    }
                },
            }
            if let (Some(debug), Some(scope)) = (debug.as_mut(), scope) {
                let span = block.instruction_spans[instruction_id].unwrap_or(function.name_span);
                debug.annotate(ir, start, scope, span);
            }
        }
        let start = ir.len();
        match block.terminator {
            Terminator::Return(value) if let Some(signature) = &foreign => {
                signature.return_value(ir, block_id, value)
            }
            Terminator::Return(Value::Unit) => ir.push_str("  ret void\n"),
            Terminator::Return(value) => {
                let _ = writeln!(ir, "  ret {ty} {}", LlvmOperand(value));
            }
            Terminator::ReturnPlace(place) => {
                if function.return_type.is_view() {
                    let _ = writeln!(
                        ir,
                        "  %return_view{block_id} = load %fang.view, ptr {}\n  ret %fang.view %return_view{block_id}",
                        LlvmPlace(place)
                    );
                } else {
                    let _ = writeln!(ir, "  ret ptr {}", LlvmPlace(place));
                }
            }
            Terminator::Jump(target) => {
                let _ = writeln!(ir, "  br label %bb{target}");
            }
            Terminator::Branch {
                condition,
                on_true,
                on_false,
            } => {
                let _ = writeln!(
                    ir,
                    "  br i1 {}, label %bb{on_true}, label %bb{on_false}",
                    LlvmOperand(condition)
                );
            }
        }
        if let (Some(debug), Some(scope)) = (debug.as_mut(), scope) {
            debug.annotate(
                ir,
                start,
                scope,
                block.terminator_span.unwrap_or(function.name_span),
            );
        }
    }
    if needs_trap {
        let start = ir.len();
        ir.push_str("trap:\n  call void @llvm.trap()\n  unreachable\n");
        if let (Some(debug), Some(scope)) = (debug.as_mut(), scope) {
            debug.annotate(ir, start, scope, function.name_span);
        }
    }
    ir.push_str("}\n");
}

fn lower_borrow_call(
    ir: &mut String,
    name: impl fmt::Display,
    arguments: &[Place],
    result: BorrowResult,
) {
    match result {
        BorrowResult::Place(index) => {
            lower_native_call(ir, name, "ptr", arguments, Some(('p', index)));
        }
        BorrowResult::View { index, slot } => {
            lower_native_call(ir, name, "%fang.view", arguments, Some(('v', index)));
            let _ = writeln!(ir, "  store %fang.view %v{index}, ptr %slot{slot}");
        }
    }
}

fn lower_native_call(
    ir: &mut String,
    callee: impl fmt::Display,
    return_type: impl fmt::Display,
    arguments: &[Place],
    result: Option<(char, usize)>,
) {
    ir.push_str("  ");
    if let Some((prefix, result)) = result {
        let _ = write!(ir, " %{prefix}{result} = ");
    }
    let _ = write!(ir, "call {return_type} {callee}(");
    for (index, &place) in arguments.iter().enumerate() {
        if index != 0 {
            ir.push_str(", ");
        }
        let _ = write!(ir, "ptr {}", LlvmPlace(place));
    }
    ir.push_str(")\n");
}

fn lower_view(ir: &mut String, result: usize, data: impl fmt::Display, length: u64) {
    let _ = writeln!(
        ir,
        "  %view{result} = insertvalue %fang.view zeroinitializer, ptr {data}, 0\n  %v{result} = insertvalue %fang.view %view{result}, i64 {length}, 1"
    );
}

fn view_length(ir: &mut String, index: usize, base: Place) -> String {
    let _ = writeln!(
        ir,
        "  %lenptr{index} = getelementptr %fang.view, ptr {}, i32 0, i32 1\n  %len{index} = load i64, ptr %lenptr{index}",
        LlvmPlace(base)
    );
    format!("%len{index}")
}

struct LlvmPlace(Place);

impl fmt::Display for LlvmPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Place::Slot(index) => write!(f, "%slot{index}"),
            Place::Parameter(index) => write!(f, "%arg{index}"),
            Place::Projection { index, .. } => write!(f, "%p{index}"),
            Place::Raw { pointer, .. } => LlvmOperand(pointer).fmt(f),
            Place::UnitAddress => f.write_str("@.fang.unit"),
        }
    }
}

struct LlvmType(Type);

impl fmt::Display for LlvmType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Type::Unit => "void",
            Type::Bool => "i1",
            Type::Char => "i32",
            Type::Float(FloatType::F32) => "float",
            Type::Float(FloatType::F64) => "double",
            Type::Integer(ty) => match ty.bits() {
                8 => "i8",
                16 => "i16",
                32 => "i32",
                64 => "i64",
                _ => unreachable!("unsupported integer width"),
            },
            Type::Aggregate(id) => return write!(f, "%fang.aggregate.{id}"),
            Type::Array(id) => return write!(f, "%fang.array.{id}"),
            Type::Slice(_) | Type::Str => "%fang.view",
            Type::Pointer(_) | Type::Function(_) => "ptr",
        })
    }
}

fn lower_bitwise(ir: &mut String, result: usize, op: BitwiseOp, left: Value, right: Value) -> bool {
    let Type::Integer(integer) = left.ty() else {
        unreachable!("verified integer operation");
    };
    let ty = LlvmType(left.ty());
    let right = LlvmOperand(right);
    let shift = matches!(op, BitwiseOp::ShiftLeft | BitwiseOp::ShiftRight);
    if shift {
        // Unsigned comparison also rejects negative counts on signed operands.
        let width = integer.bits();
        let _ = writeln!(
            ir,
            "  %outside{result} = icmp uge {ty} {right}, {width}\n  br i1 %outside{result}, label %trap, label %ok{result}\nok{result}:"
        );
    }
    let mnemonic = match op {
        BitwiseOp::And => "and",
        BitwiseOp::Or => "or",
        BitwiseOp::Xor => "xor",
        BitwiseOp::ShiftLeft => "shl",
        BitwiseOp::ShiftRight if integer.signed() => "ashr",
        BitwiseOp::ShiftRight => "lshr",
    };
    let _ = writeln!(
        ir,
        "  %v{result} = {mnemonic} {ty} {}, {right}",
        LlvmOperand(left)
    );
    shift
}

fn lower_checked(ir: &mut String, index: usize, op: BinaryOp, lhs: Value, rhs: Value) {
    let Type::Integer(integer) = lhs.ty() else {
        unreachable!("checked arithmetic requires an integer")
    };
    let ty = LlvmType(lhs.ty());
    let left = LlvmOperand(lhs);
    let right = LlvmOperand(rhs);
    let overflow_intrinsic = match op {
        BinaryOp::Add => Some("add"),
        BinaryOp::Subtract => Some("sub"),
        BinaryOp::Multiply => Some("mul"),
        BinaryOp::Divide | BinaryOp::Remainder => None,
    };
    let signedness = if integer.signed() { "s" } else { "u" };
    if let Some(intrinsic) = overflow_intrinsic {
        let _ = writeln!(
            ir,
            "  %pair{index} = call {{ {ty}, i1 }} @llvm.{signedness}{intrinsic}.with.overflow.{ty}({ty} {left}, {ty} {right})\n\
             \x20 %bad{index} = extractvalue {{ {ty}, i1 }} %pair{index}, 1\n\
             \x20 br i1 %bad{index}, label %trap, label %ok{index}\n\
             ok{index}:\n\
             \x20 %v{index} = extractvalue {{ {ty}, i1 }} %pair{index}, 0"
        );
    } else {
        let instruction = if op == BinaryOp::Divide { "div" } else { "rem" };
        let _ = writeln!(ir, "  %zero{index} = icmp eq {ty} {right}, 0");
        let bad = if integer.signed() {
            // LLVM division and remainder both require the signed overflow check.
            let minimum = integer.minimum();
            let _ = writeln!(
                ir,
                "  %min{index} = icmp eq {ty} {left}, {minimum}\n\
                 \x20 %negone{index} = icmp eq {ty} {right}, -1\n\
                 \x20 %overflow{index} = and i1 %min{index}, %negone{index}\n\
                 \x20 %bad{index} = or i1 %zero{index}, %overflow{index}"
            );
            "bad"
        } else {
            "zero"
        };
        let _ = writeln!(
            ir,
            "  br i1 %{bad}{index}, label %trap, label %ok{index}\n\
             ok{index}:\n\
             \x20 %v{index} = {signedness}{instruction} {ty} {left}, {right}"
        );
    }
}

fn lower_integer_cast(
    ir: &mut String,
    index: usize,
    value: Value,
    from: IntegerType,
    to: IntegerType,
) {
    let from_ty = LlvmType(Type::Integer(from));
    let to_ty = LlvmType(Type::Integer(to));
    let extend = if from.signed() { "sext" } else { "zext" };
    let value = LlvmOperand(value);
    let min = to.minimum();
    let max = to.maximum();
    // i128 can represent every supported signed and unsigned integer exactly.
    let _ = writeln!(
        ir,
        "  %wide{index} = {extend} {from_ty} {value} to i128\n\
         \x20 %below{index} = icmp slt i128 %wide{index}, {min}\n\
         \x20 %above{index} = icmp sgt i128 %wide{index}, {max}\n\
         \x20 %bad{index} = or i1 %below{index}, %above{index}\n\
         \x20 br i1 %bad{index}, label %trap, label %ok{index}\n\
         ok{index}:\n\
         \x20 %v{index} = trunc i128 %wide{index} to {to_ty}"
    );
}

fn lower_float_cast(ir: &mut String, index: usize, value: Value, to: Type) -> bool {
    let from = value.ty();
    let from_ty = LlvmType(from);
    let to_ty = LlvmType(to);
    let operand = LlvmOperand(value);
    let mnemonic = match (from, to) {
        (Type::Integer(integer), Type::Float(_)) => {
            if integer.signed() {
                "sitofp"
            } else {
                "uitofp"
            }
        }
        (Type::Float(FloatType::F32), Type::Float(FloatType::F64)) => "fpext",
        (Type::Float(FloatType::F64), Type::Float(FloatType::F32)) => "fptrunc",
        (Type::Float(float), Type::Integer(integer)) => {
            let truncate = if integer.signed() { "fptosi" } else { "fptoui" };
            let quantize = |value: i128| match float {
                FloatType::F32 => value as f32 as f64,
                FloatType::F64 => value as f64,
            };
            let min = quantize(integer.minimum());
            let lower = quantize(integer.minimum() - 1);
            let upper = quantize(integer.maximum() + 1);
            // Check the float before fptosi/fptoui can produce poison. If MIN-1
            // rounds back to MIN there is no representable float in between.
            let lower_predicate = if lower == min { "oge" } else { "ogt" };
            let lower = lower.to_bits();
            let upper = upper.to_bits();
            let _ = writeln!(
                ir,
                "  %lower{index} = fcmp {lower_predicate} {from_ty} {operand}, 0x{lower:016X}\n\
                 \x20 %upper{index} = fcmp olt {from_ty} {operand}, 0x{upper:016X}\n\
                 \x20 %valid{index} = and i1 %lower{index}, %upper{index}\n\
                 \x20 br i1 %valid{index}, label %ok{index}, label %trap\n\
                 ok{index}:\n\
                 \x20 %v{index} = {truncate} {from_ty} {operand} to {to_ty}"
            );
            return true;
        }
        _ => unreachable!("invalid float conversion"),
    };
    let _ = writeln!(
        ir,
        "  %v{index} = {mnemonic} {from_ty} {operand} to {to_ty}"
    );
    false
}

struct LlvmOperand(Value);

impl fmt::Display for LlvmOperand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Value::Integer { value, .. } => write!(f, "{value}"),
            Value::Float { bits, ty } => {
                // LLVM spells float hexadecimal literals with double bits.
                let hex = match ty {
                    FloatType::F32 => (f32::from_bits(bits as u32) as f64).to_bits(),
                    FloatType::F64 => bits,
                };
                write!(f, "0x{hex:016X}")
            }
            Value::Bool(value) => write!(f, "{value}"),
            Value::Char(value) => write!(f, "{}", u32::from(value)),
            Value::Null(_) => f.write_str("null"),
            Value::Incoming { index, .. } => write!(f, "%arg{index}"),
            Value::Temporary { index, .. } => write!(f, "%v{index}"),
            Value::Unit => unreachable!("unit has no LLVM operand"),
        }
    }
}

fn emit(
    ir: &str,
    startup: Option<&str>,
    internalize: bool,
    pic: bool,
    profile: Target,
) -> Result<Vec<u8>, String> {
    // LLVM's global target tables are initialized once before any target lookup.
    INIT.call_once(|| unsafe {
        ffi::LLVMInitializeX86TargetInfo();
        ffi::LLVMInitializeX86Target();
        ffi::LLVMInitializeX86TargetMC();
        ffi::LLVMInitializeX86AsmPrinter();
        ffi::LLVMInitializeX86AsmParser();
        ffi::LLVMInitializeRISCVTargetInfo();
        ffi::LLVMInitializeRISCVTarget();
        ffi::LLVMInitializeRISCVTargetMC();
        ffi::LLVMInitializeRISCVAsmPrinter();
        ffi::LLVMInitializeRISCVAsmParser();
        ffi::LLVMInitializeAArch64TargetInfo();
        ffi::LLVMInitializeAArch64Target();
        ffi::LLVMInitializeAArch64TargetMC();
        ffi::LLVMInitializeAArch64AsmPrinter();
        ffi::LLVMInitializeAArch64AsmParser();
    });
    let mut error = null_mut();
    let mut target = null_mut();
    // Each owner is dropped before the handle it depends on. LLVM's IR reader
    // borrows the input buffer and the module borrows its context.
    unsafe {
        status(
            ffi::LLVMGetTargetFromTriple(profile.triple.as_ptr(), &mut target, &mut error),
            error,
            "locating the target",
        )?;
        let options = ffi::LLVMCreateTargetMachineOptions();
        ffi::LLVMTargetMachineOptionsSetCPU(options, profile.cpu.as_ptr());
        ffi::LLVMTargetMachineOptionsSetFeatures(options, profile.features.as_ptr());
        if let Some(abi) = profile.abi {
            ffi::LLVMTargetMachineOptionsSetABI(options, abi.as_ptr());
        }
        ffi::LLVMTargetMachineOptionsSetCodeGenOptLevel(options, ffi::CODEGEN_DEFAULT);
        let reloc = if pic {
            ffi::RELOC_PIC
        } else {
            ffi::RELOC_STATIC
        };
        ffi::LLVMTargetMachineOptionsSetRelocMode(options, reloc);
        ffi::LLVMTargetMachineOptionsSetCodeModel(options, ffi::CODE_MODEL_DEFAULT);
        let machine = Machine(ffi::LLVMCreateTargetMachineWithOptions(
            target,
            profile.triple.as_ptr(),
            options,
        ));
        ffi::LLVMDisposeTargetMachineOptions(options);
        if machine.0.is_null() {
            return Err("LLVM could not create the requested target machine".into());
        }
        let context = Context(ffi::LLVMContextCreate());
        let buffer = Buffer(ffi::LLVMCreateMemoryBufferWithMemoryRangeCopy(
            ir.as_ptr().cast(),
            ir.len(),
            c"fang".as_ptr(),
        ));
        let mut module = null_mut();
        error = null_mut();
        status(
            ffi::LLVMParseIRInContext2(context.0, buffer.0, &mut module, &mut error),
            error,
            "parsing generated LLVM IR",
        )?;
        let module = Module(module);
        ffi::LLVMSetTarget(module.0, profile.triple.as_ptr());
        let layout = ffi::LLVMCreateTargetDataLayout(machine.0);
        let layout_string = ffi::LLVMCopyStringRepOfTargetData(layout);
        ffi::LLVMSetDataLayout(module.0, layout_string);
        ffi::LLVMDisposeMessage(layout_string);
        ffi::LLVMDisposeTargetData(layout);
        if let Some(startup) = startup {
            ffi::LLVMSetModuleInlineAsm2(module.0, startup.as_ptr().cast(), startup.len());
        }
        verify(&module)?;
        let options = ffi::LLVMCreatePassBuilderOptions();
        let pipeline = if internalize {
            c"globaldce,default<O1>"
        } else {
            c"default<O1>"
        };
        let error_ref = ffi::LLVMRunPasses(module.0, pipeline.as_ptr(), machine.0, options);
        ffi::LLVMDisposePassBuilderOptions(options);
        if !error_ref.is_null() {
            let message = ffi::LLVMGetErrorMessage(error_ref);
            let detail = CStr::from_ptr(message).to_string_lossy().into_owned();
            ffi::LLVMDisposeErrorMessage(message);
            return Err(format!("LLVM optimization failed: {detail}"));
        }
        verify(&module)?;
        let mut object = null_mut();
        error = null_mut();
        status(
            ffi::LLVMTargetMachineEmitToMemoryBuffer(
                machine.0,
                module.0,
                ffi::OBJECT_FILE,
                &mut error,
                &mut object,
            ),
            error,
            "emitting the object",
        )?;
        let object = Buffer(object);
        let bytes = std::slice::from_raw_parts(
            ffi::LLVMGetBufferStart(object.0).cast(),
            ffi::LLVMGetBufferSize(object.0),
        );
        Ok(bytes.to_vec())
    }
}

fn verify(module: &Module) -> Result<(), String> {
    let mut error = null_mut();
    // ReturnStatusAction reports verifier failures without aborting.
    unsafe {
        status(
            ffi::LLVMVerifyModule(module.0, ffi::RETURN_STATUS, &mut error),
            error,
            "verifying LLVM IR",
        )
    }
}

unsafe fn status(code: c_int, message: *mut c_char, action: &str) -> Result<(), String> {
    let detail = if message.is_null() {
        String::new()
    } else {
        // LLVM status messages have their own allocator, including on success.
        let detail = unsafe { CStr::from_ptr(message) }
            .to_string_lossy()
            .into_owned();
        unsafe { ffi::LLVMDisposeMessage(message) };
        detail
    };
    if code == 0 {
        Ok(())
    } else {
        Err(format!("LLVM failed while {action}: {detail}"))
    }
}

struct Context(*mut ffi::Context);
impl Drop for Context {
    fn drop(&mut self) {
        unsafe { ffi::LLVMContextDispose(self.0) }
    }
}

struct Module(*mut ffi::Module);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe { ffi::LLVMDisposeModule(self.0) }
    }
}

struct Buffer(*mut ffi::Buffer);
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe { ffi::LLVMDisposeMemoryBuffer(self.0) }
    }
}

struct Machine(*mut ffi::Machine);
impl Drop for Machine {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ffi::LLVMDisposeTargetMachine(self.0) }
        }
    }
}
