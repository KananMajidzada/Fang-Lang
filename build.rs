use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=LLVM_CONFIG");
    let llvm_config = env::var_os("LLVM_CONFIG").unwrap_or_else(|| "llvm-config".into());
    let query = |arguments: &[&str]| {
        let output = Command::new(&llvm_config)
            .args(arguments)
            .output()
            .unwrap_or_else(|error| panic!("could not run {llvm_config:?}: {error}"));
        assert!(
            output.status.success(),
            "{llvm_config:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("llvm-config returned invalid UTF-8")
            .trim()
            .to_owned()
    };
    assert_eq!(env::var("CARGO_CFG_TARGET_OS").as_deref(), Ok("linux"));
    assert_eq!(env::var("CARGO_CFG_TARGET_ARCH").as_deref(), Ok("x86_64"));
    assert_eq!(query(&["--version"]), "23.1.7", "Fang requires LLVM 23.1.7");
    let components = [
        "core",
        "irreader",
        "analysis",
        "passes",
        "target",
        "x86codegen",
        "aarch64codegen",
        "riscvcodegen",
    ];
    let available = query(&["--targets-built"]);
    for required in ["X86", "AArch64", "RISCV"] {
        assert!(
            available
                .split_whitespace()
                .any(|target| target == required),
            "LLVM is missing {required} code generation"
        );
    }
    let libdir = query(&["--libdir"]);
    let mut arguments = vec!["--link-shared", "--libnames"];
    arguments.extend(components);
    let libraries = query(&arguments);
    println!("cargo:rustc-link-search=native={libdir}");
    for library in libraries.split_whitespace() {
        let name = library
            .strip_prefix("lib")
            .and_then(|name| name.strip_suffix(".so"))
            .expect("expected a linkable LLVM shared library");
        let path = PathBuf::from(&libdir).join(library);
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    assert!(
        !libraries.is_empty(),
        "llvm-config returned no shared libraries"
    );
}
