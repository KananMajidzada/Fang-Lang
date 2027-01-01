use std::ffi::CStr;

pub const POINTER_BYTES: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Architecture {
    #[default]
    X86_64,
    Aarch64,
    Riscv64,
}

pub struct Target {
    pub triple: &'static CStr,
    pub cpu: &'static CStr,
    pub features: &'static CStr,
    pub abi: Option<&'static CStr>,
    pub linker_emulation: &'static str,
}

impl Architecture {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "x86_64-unknown-linux-gnu" => Some(Self::X86_64),
            "aarch64-unknown-linux-gnu" => Some(Self::Aarch64),
            "riscv64-unknown-linux-gnu" => Some(Self::Riscv64),
            _ => None,
        }
    }

    pub fn target(self) -> Target {
        match self {
            Self::X86_64 => Target {
                triple: c"x86_64-unknown-linux-gnu",
                cpu: c"x86-64",
                features: c"",
                abi: None,
                linker_emulation: "elf_x86_64",
            },
            Self::Aarch64 => Target {
                triple: c"aarch64-unknown-linux-gnu",
                cpu: c"generic",
                features: c"",
                abi: None,
                linker_emulation: "aarch64linux",
            },
            Self::Riscv64 => Target {
                triple: c"riscv64-unknown-linux-gnu",
                cpu: c"generic-rv64",
                features: c"+m,+a,+f,+d,+c,+zicsr,+zifencei",
                abi: Some(c"lp64d"),
                linker_emulation: "elf64lriscv",
            },
        }
    }
}
