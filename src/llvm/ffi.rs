// The subset of llvm-c used by this backend, matched to LLVM 23.1.7.
#![allow(non_snake_case)]

use std::ffi::{c_char, c_int, c_uint};

macro_rules! opaque {
    ($($name:ident),+ $(,)?) => {
        $(
            #[repr(C)]
            pub struct $name {
                _private: [u8; 0],
            }
        )+
    };
}

opaque!(
    Context,
    Module,
    Buffer,
    Target,
    Machine,
    MachineOptions,
    DataLayout,
    PassOptions,
    Error
);

pub const RETURN_STATUS: c_uint = 2;
pub const CODEGEN_DEFAULT: c_uint = 2;
pub const RELOC_STATIC: c_uint = 1;
pub const RELOC_PIC: c_uint = 2;
pub const CODE_MODEL_DEFAULT: c_uint = 0;
pub const OBJECT_FILE: c_uint = 1;

unsafe extern "C" {
    pub fn LLVMInitializeX86TargetInfo();
    pub fn LLVMInitializeX86Target();
    pub fn LLVMInitializeX86TargetMC();
    pub fn LLVMInitializeX86AsmPrinter();
    pub fn LLVMInitializeX86AsmParser();
    pub fn LLVMInitializeRISCVTargetInfo();
    pub fn LLVMInitializeRISCVTarget();
    pub fn LLVMInitializeRISCVTargetMC();
    pub fn LLVMInitializeRISCVAsmPrinter();
    pub fn LLVMInitializeRISCVAsmParser();
    pub fn LLVMInitializeAArch64TargetInfo();
    pub fn LLVMInitializeAArch64Target();
    pub fn LLVMInitializeAArch64TargetMC();
    pub fn LLVMInitializeAArch64AsmPrinter();
    pub fn LLVMInitializeAArch64AsmParser();
    pub fn LLVMContextCreate() -> *mut Context;
    pub fn LLVMContextDispose(context: *mut Context);
    pub fn LLVMDisposeModule(module: *mut Module);
    pub fn LLVMDisposeMessage(message: *mut c_char);
    pub fn LLVMCreateMemoryBufferWithMemoryRangeCopy(
        bytes: *const c_char,
        length: usize,
        name: *const c_char,
    ) -> *mut Buffer;
    pub fn LLVMDisposeMemoryBuffer(buffer: *mut Buffer);
    pub fn LLVMGetBufferStart(buffer: *mut Buffer) -> *const c_char;
    pub fn LLVMGetBufferSize(buffer: *mut Buffer) -> usize;
    pub fn LLVMParseIRInContext2(
        context: *mut Context,
        buffer: *mut Buffer,
        module: *mut *mut Module,
        error: *mut *mut c_char,
    ) -> c_int;
    pub fn LLVMSetTarget(module: *mut Module, triple: *const c_char);
    pub fn LLVMSetDataLayout(module: *mut Module, layout: *const c_char);
    pub fn LLVMSetModuleInlineAsm2(module: *mut Module, text: *const c_char, length: usize);
    pub fn LLVMVerifyModule(
        module: *mut Module,
        action: c_uint,
        message: *mut *mut c_char,
    ) -> c_int;
    pub fn LLVMGetTargetFromTriple(
        triple: *const c_char,
        target: *mut *mut Target,
        message: *mut *mut c_char,
    ) -> c_int;
    pub fn LLVMCreateTargetMachineOptions() -> *mut MachineOptions;
    pub fn LLVMDisposeTargetMachineOptions(options: *mut MachineOptions);
    pub fn LLVMTargetMachineOptionsSetCPU(options: *mut MachineOptions, cpu: *const c_char);
    pub fn LLVMTargetMachineOptionsSetFeatures(
        options: *mut MachineOptions,
        features: *const c_char,
    );
    pub fn LLVMTargetMachineOptionsSetABI(options: *mut MachineOptions, abi: *const c_char);
    pub fn LLVMTargetMachineOptionsSetCodeGenOptLevel(
        options: *mut MachineOptions,
        opt_level: c_uint,
    );
    pub fn LLVMTargetMachineOptionsSetRelocMode(options: *mut MachineOptions, reloc: c_uint);
    pub fn LLVMTargetMachineOptionsSetCodeModel(options: *mut MachineOptions, code_model: c_uint);
    pub fn LLVMCreateTargetMachineWithOptions(
        target: *mut Target,
        triple: *const c_char,
        options: *mut MachineOptions,
    ) -> *mut Machine;
    pub fn LLVMDisposeTargetMachine(machine: *mut Machine);
    pub fn LLVMCreateTargetDataLayout(machine: *mut Machine) -> *mut DataLayout;
    pub fn LLVMCopyStringRepOfTargetData(layout: *mut DataLayout) -> *mut c_char;
    pub fn LLVMDisposeTargetData(layout: *mut DataLayout);
    pub fn LLVMCreatePassBuilderOptions() -> *mut PassOptions;
    pub fn LLVMDisposePassBuilderOptions(options: *mut PassOptions);
    pub fn LLVMRunPasses(
        module: *mut Module,
        pipeline: *const c_char,
        machine: *mut Machine,
        options: *mut PassOptions,
    ) -> *mut Error;
    pub fn LLVMGetErrorMessage(error: *mut Error) -> *mut c_char;
    pub fn LLVMDisposeErrorMessage(message: *mut c_char);
    pub fn LLVMTargetMachineEmitToMemoryBuffer(
        machine: *mut Machine,
        module: *mut Module,
        kind: c_uint,
        error: *mut *mut c_char,
        buffer: *mut *mut Buffer,
    ) -> c_int;
}
