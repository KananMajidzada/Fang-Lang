use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let directory =
                std::env::temp_dir().join(format!("fang-test-{}-{id}", std::process::id()));
            match fs::create_dir(&directory) {
                Ok(()) => return Self(directory),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("could not create test directory: {error}"),
            }
        }
    }

    fn source(&self, name: &str, source: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), source).unwrap();
    }

    fn fang(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fang"))
            .current_dir(&self.0)
            .args(arguments)
            .output()
            .unwrap()
    }

    fn native_status(&self, name: &str) -> ExitStatus {
        Self::fixture_status(Command::new(self.0.join(name)).current_dir(&self.0), name)
    }

    fn fixture_status(command: &mut Command, name: &str) -> ExitStatus {
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = child.kill();
        child.wait().unwrap();
        panic!("fixture {name} did not exit within five seconds");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn assert_success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn check_build_and_run_linux_executable() {
    let fixture = Fixture::new();
    fixture.source("answer.fang", "fn main() -> i32 { return 42 }\n");
    assert_success(fixture.fang(&["check", "answer.fang"]));
    assert!(!fixture.0.join("answer").exists());
    assert_success(fixture.fang(&["build", "answer.fang", "-o", "native"]));
    assert_eq!(fixture.native_status("native").code(), Some(42));
    assert_eq!(
        fixture.fang(&["run", "answer.fang"]).status.code(),
        Some(42)
    );

    let bytes = fs::read(fixture.0.join("native")).unwrap();
    assert_eq!(&bytes[..6], b"\x7fELF\x02\x01");
    assert_eq!(&bytes[16..20], &[2, 0, 62, 0]); // ET_EXEC, EM_X86_64
    let program_headers = u64::from_le_bytes(bytes[32..40].try_into().unwrap()) as usize;
    let header_size = u16::from_le_bytes(bytes[54..56].try_into().unwrap()) as usize;
    let header_count = u16::from_le_bytes(bytes[56..58].try_into().unwrap()) as usize;
    for header in bytes[program_headers..][..header_count * header_size].chunks_exact(header_size) {
        let kind = u32::from_le_bytes(header[..4].try_into().unwrap());
        assert!(!matches!(kind, 2 | 3), "unexpected PT_DYNAMIC or PT_INTERP");
    }
    assert_success(fixture.fang(&["build", "answer.fang", "-o", "native-again"]));
    assert_eq!(bytes, fs::read(fixture.0.join("native-again")).unwrap());
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 3);
}

#[test]
fn object_is_relocatable_and_has_no_implicit_entry() {
    let fixture = Fixture::new();
    fixture.source("lib.part.fang", "fn answer() -> i32 { return 37 }\n");
    assert_success(fixture.fang(&["build", "--emit=obj", "lib.part.fang"]));
    let bytes = fs::read(fixture.0.join("lib.part.o")).unwrap();
    assert_eq!(&bytes[..6], b"\x7fELF\x02\x01");
    assert_eq!(&bytes[16..20], &[1, 0, 62, 0]); // ET_REL, EM_X86_64
    assert!(
        bytes
            .windows(b"fang_answer\0".len())
            .any(|window| window == b"fang_answer\0")
    );
    assert!(
        !bytes
            .windows(b"_start\0".len())
            .any(|window| window == b"_start\0")
    );

    let failed = fixture.fang(&["build", "lib.part.fang"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(
        String::from_utf8(failed.stderr)
            .unwrap()
            .contains("FNG0008")
    );
    assert!(!fixture.0.join("lib.part").exists());
}

#[test]
fn static_libraries_link_with_fang_and_c_and_isolate_native_symbols() {
    let fixture = Fixture::new();
    fixture.source(
        "first.part.fang",
        r#"
pub fn adjust(value: i32) -> i32 { return value + 1 }
fn main() {}
extern "C" fn external_increment(value: i32) -> i32
extern "C" fn add_two(value: i32) -> i32 {
    unsafe { return external_increment(adjust(value)) }
}
"#,
    );
    fixture.source(
        "second.fang",
        r#"
pub fn adjust(value: i32) -> i32 { return value + 3 }
extern "C" fn add_three(value: i32) -> i32 { return adjust(value) }
extern "C" fn external_increment(value: i32) -> i32 { return value + 1 }
"#,
    );
    assert_success(fixture.fang(&["build", "--emit=staticlib", "first.part.fang"]));
    assert_success(fixture.fang(&["build", "--emit=staticlib", "second.fang"]));
    let bytes = fs::read(fixture.0.join("libfirst.part.a")).unwrap();
    assert!(bytes.starts_with(b"!<arch>\n/               "));
    fs::create_dir(fixture.0.join("outputs with spaces")).unwrap();
    assert_success(fixture.fang(&[
        "build",
        "--emit=staticlib",
        "first.part.fang",
        "-o",
        "outputs with spaces/renamed.a",
    ]));
    assert_eq!(
        bytes,
        fs::read(fixture.0.join("outputs with spaces/renamed.a")).unwrap()
    );

    let symbols = Command::new("llvm-nm")
        .current_dir(&fixture.0)
        .args(["--defined-only", "--extern-only", "libfirst.part.a"])
        .output()
        .unwrap();
    assert!(symbols.status.success());
    let symbols = String::from_utf8(symbols.stdout).unwrap();
    let names: Vec<_> = symbols
        .lines()
        .filter_map(|line| line.split_ascii_whitespace().nth(2))
        .collect();
    assert_eq!(names, ["add_two"], "{symbols}");

    fixture.source(
        "caller.fang",
        r#"
extern "C" fn add_two(value: i32) -> i32
extern "C" fn add_three(value: i32) -> i32
fn main() -> i32 {
    unsafe { return add_two(17) + add_three(20) }
}
test "archive calls" {
    unsafe { assert add_two(17) + add_three(20) == 42 }
}
"#,
    );
    let inputs = [
        "--link-object",
        "libfirst.part.a",
        "--link-object",
        "libsecond.a",
    ];
    let mut run = vec!["run", "caller.fang"];
    run.extend(inputs);
    assert_eq!(fixture.fang(&run).status.code(), Some(42));
    let mut tests = vec!["test", "caller.fang"];
    tests.extend(inputs);
    assert_success(fixture.fang(&tests));

    fixture.source(
        "caller.c",
        "extern int add_two(int);\nextern int add_three(int);\n\
         int c_entry(void) { return add_two(17) + add_three(20); }\n",
    );
    fixture.source(
        "start.s",
        r#"
.text
.globl _start
_start:
    andq $-16, %rsp
    call c_entry
    movl %eax, %edi
    movl $60, %eax
    syscall
    ud2
"#,
    );
    let clang = std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into());
    for (source, output) in [("caller.c", "caller.o"), ("start.s", "start.o")] {
        assert_success(
            Command::new(&clang)
                .current_dir(&fixture.0)
                .args([
                    "-ffreestanding",
                    "-fno-stack-protector",
                    "-c",
                    source,
                    "-o",
                    output,
                ])
                .output()
                .unwrap(),
        );
    }
    assert_success(
        Command::new(std::env::var_os("FANG_LLD").unwrap_or_else(|| "ld.lld".into()))
            .current_dir(&fixture.0)
            .args([
                "-static",
                "--entry=_start",
                "start.o",
                "caller.o",
                "libfirst.part.a",
                "libsecond.a",
                "-o",
                "c-caller",
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(fixture.native_status("c-caller").code(), Some(42));
}

#[test]
fn static_library_failures_preserve_existing_outputs() {
    let fixture = Fixture::new();
    fixture.source(
        "answer.fang",
        "extern \"C\" fn answer() -> i32 { return 42 }\n",
    );
    let arguments = ["build", "--emit=staticlib", "answer.fang"];
    assert_success(fixture.fang(&arguments));
    let path = fixture.0.join("libanswer.a");
    let original = fs::read(&path).unwrap();

    for conflicting in [
        &["--emit=obj"][..],
        &["--emit=staticlib"][..],
        &["--freestanding", "--entry", "boot"][..],
        &["--linker-script", "program.ld"][..],
        &["--link-object", "extra.o"][..],
        &["-o", "answer.fang"][..],
    ] {
        let mut invalid = arguments.to_vec();
        invalid.extend(conflicting);
        let failure = fixture.fang(&invalid);
        assert_eq!(failure.status.code(), Some(2), "{conflicting:?}");
        assert!(
            String::from_utf8(failure.stderr)
                .unwrap()
                .contains("FNG0101")
        );
    }

    for (tool, status, message) in [
        (
            fixture.0.join("missing-llvm-ar"),
            3,
            "could not run llvm-ar",
        ),
        (PathBuf::from("/bin/false"), 1, "llvm-ar failed"),
    ] {
        let failure = Command::new(env!("CARGO_BIN_EXE_fang"))
            .current_dir(&fixture.0)
            .env("FANG_LLVM_AR", tool)
            .arg("--json")
            .args(arguments)
            .output()
            .unwrap();
        assert_eq!(failure.status.code(), Some(status));
        let diagnostic = String::from_utf8(failure.stderr).unwrap();
        assert!(diagnostic.contains(r#""id":"FNG0109""#), "{diagnostic}");
        assert!(diagnostic.contains(message), "{diagnostic}");
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    fixture.source(
        "answer.fang",
        "extern \"C\" fn answer() -> i32 { return () }\n",
    );
    assert_eq!(fixture.fang(&arguments).status.code(), Some(1));
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
}

#[test]
fn standard_library_files_round_trip_and_stderr_is_separate() {
    let fixture = Fixture::new();
    fixture.source("payload", "longer original contents");
    fixture.source(
        "files.fang",
        r#"
use std.fs
use std.io

fn exercise() -> bool ! fs.FileError {
    var scratch: [u8, 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    let data: [u8, 3] = [0, 65, 255]
    var writer = fs.create("payload", mut slice(scratch))?
    var bytes: [u8, 4] = [99, 99, 99, 99]
    match fs.read(mut writer, mut slice(bytes)) {
        err(error) => {
            match error {
                ReadFailed(code) => { if code != -9 { return ok(false) } }
                _ => { return ok(false) }
            }
        }
        ok(_) => { return ok(false) }
    }
    fs.write_all(mut writer, slice(data))?
    fs.close(move writer)?
    var reader = fs.open_read("payload", mut slice(scratch))?
    match fs.write_all(mut reader, slice(data)) {
        err(error) => {
            match error {
                WriteFailed(code) => { if code != -9 { return ok(false) } }
                _ => { return ok(false) }
            }
        }
        ok(_) => { return ok(false) }
    }
    let count = fs.read(mut reader, mut slice(bytes))?
    if count != 3 || bytes[0] != 0 || bytes[1] != 65 || bytes[2] != 255 || bytes[3] != 99 {
        return ok(false)
    }
    if fs.read(mut reader, mut slice(bytes))? != 0 { return ok(false) }
    fs.close(move reader)?
    match move fs.open_read("bad\0path", mut slice(scratch)) {
        err(error) => {
            match error {
                InvalidPath => {}
                _ => { return ok(false) }
            }
        }
        _ => { return ok(false) }
    }
    match move fs.open_read("does-not-exist", mut slice(scratch)) {
        err(error) => {
            match error {
                OpenFailed(code) => { return ok(code == -2) }
                _ => { return ok(false) }
            }
        }
        _ => { return ok(false) }
    }
}

fn main() -> i32 {
    match exercise() {
        ok(value) => { if !value { return 1 } }
        err(_) => { return 2 }
    }
    match io.println("stdout") {
        ok(_) => {}
        err(_) => { return 3 }
    }
    return match io.eprintln("stderr") {
        ok(_) => 0
        err(_) => 4
    }
}
"#,
    );
    let run = fixture.fang(&["run", "files.fang"]);
    assert_success(run.clone());
    assert_eq!(run.stdout, b"stdout\n");
    assert_eq!(run.stderr, b"stderr\n");
    assert_eq!(fs::read(fixture.0.join("payload")).unwrap(), [0, 65, 255]);
    let rejected = fixture.fang(&["check", "--freestanding", "files.fang"]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("cannot import `std`"));
}

#[test]
fn utf8_validation_and_buffer_resize_preserve_safe_byte_access() {
    let fixture = Fixture::new();
    fixture.source(
        "bytes.fang",
        r#"
use core.mem
use core.utf8
use std.alloc

unsafe fn never_allocate(size: usize, alignment: usize) -> * mut u8 {
    unsafe { return null }
}
unsafe fn no_release(pointer: * mut u8, size: usize, alignment: usize) {}

fn resize_data() -> bool ! mem.BufferError {
    let allocator = alloc.system_allocator()
    var buffer = mem.new(allocator, 2)?
    mem.set(mut buffer, 1, 42)?
    mem.resize(mut buffer, allocator, 6)?
    if mem.length(buffer) != 6 || mem.get(buffer, 1)? != 42 || mem.get(buffer, 5)? != 0 {
        return ok(false)
    }
    let failing = unsafe_allocator()
    match mem.resize(mut buffer, failing, 10) {
        err(error) => {
            match error {
                AllocationFailed => {}
                _ => { return ok(false) }
            }
        }
        _ => { return ok(false) }
    }
    if mem.length(buffer) != 6 || mem.get(buffer, 1)? != 42 { return ok(false) }
    mem.resize(mut buffer, allocator, 1)?
    if mem.length(buffer) != 1 || mem.get(buffer, 0)? != 0 { return ok(false) }
    mem.resize(mut buffer, allocator, 0)?
    return ok(mem.length(buffer) == 0)
}

fn unsafe_allocator() -> mem.Allocator {
    unsafe { return mem.from_callbacks(never_allocate, no_release) }
}

test "resize" {
    assert match resize_data() {
        ok(value) => value
        err(_) => false
    }
}

test "UTF-8" {
    let valid: [u8, 8] = [0, 195, 169, 240, 159, 153, 130, 65]
    let overlong: [u8, 2] = [192, 128]
    let surrogate: [u8, 3] = [237, 160, 128]
    let large: [u8, 4] = [244, 144, 128, 128]
    let truncated: [u8, 2] = [226, 130]
    let continuation: [u8, 3] = [226, 130, 65]
    assert utf8.is_valid(slice(valid))
    assert !utf8.is_valid(slice(overlong))
    assert !utf8.is_valid(slice(surrogate))
    assert !utf8.is_valid(slice(large))
    assert !utf8.is_valid(slice(truncated))
    assert !utf8.is_valid(slice(continuation))
    assert utf8.scalar_count("\0é🙂A") == 4
    assert utf8.byte_at("é", 1) == 169
}
"#,
    );
    assert_success(fixture.fang(&["test", "bytes.fang"]));
    fixture.source(
        "trap.fang",
        "use core.utf8\nfn main() -> i32 { return utf8.byte_at(\"é\", 2) as i32 }\n",
    );
    let trap = fixture.fang(&["run", "trap.fang"]);
    assert_eq!(trap.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&trap.stderr).contains("FNG0105"));
}

#[test]
fn version_and_machine_readable_test_summary_keep_streams_separate() {
    let fixture = Fixture::new();
    let version = fixture.fang(&["version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap(),
        format!("fang {}\n", env!("CARGO_PKG_VERSION"))
    );
    let json = fixture.fang(&["--json", "--version"]);
    assert!(json.status.success());
    assert_eq!(
        String::from_utf8(json.stdout).unwrap(),
        format!(
            "{{\"schema_version\":1,\"version\":\"{}\"}}\n",
            env!("CARGO_PKG_VERSION")
        )
    );
    fixture.source(
        "summary.fang",
        r#"
use std.io
test "ordinary" {
    match io.println("child output") {
        ok(_) => {}
        err(_) => {}
    }
}
test "property"(sample: u64) { assert sample == 0 }
"#,
    );
    let result = fixture.fang(&[
        "--json",
        "test",
        "summary.fang",
        "--summary=json",
        "--cases",
        "3",
        "--seed",
        "7",
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        result.stdout,
        b"{\"schema_version\":1,\"passed\":1,\"failed\":1,\"cases\":2}\n"
    );
    let diagnostics = String::from_utf8(result.stderr).unwrap();
    assert!(diagnostics.contains("\"id\":\"FNG0106\""), "{diagnostics}");
    assert!(diagnostics.contains("case 0 with seed 7"), "{diagnostics}");
    assert!(!diagnostics.contains("child output"), "{diagnostics}");
    fixture.source("empty.fang", "fn helper() {}");
    let empty = fixture.fang(&["test", "empty.fang", "--summary=json"]);
    assert!(empty.status.success());
    assert_eq!(
        empty.stdout,
        b"{\"schema_version\":1,\"passed\":0,\"failed\":0,\"cases\":0}\n"
    );
}

#[test]
fn debug_builds_preserve_source_line_tables_across_modules() {
    let fixture = Fixture::new();
    fixture.source(
        "lines.fang",
        "use helper\nfn main() -> i32 {\n    let answer = helper.value(21)\n    return answer\n}\n",
    );
    fixture.source(
        "helper.fang",
        "use std.io\npub fn value(x: i32) -> i32 {\n    return match io.print(\"debug\") {\n        ok(_) => x + 21\n        err(_) => 1\n    }\n}\n",
    );
    assert_success(fixture.fang(&["build", "-g", "lines.fang"]));
    assert_success(fixture.fang(&["build", "--emit=obj", "-g", "lines.fang"]));
    let execution = Command::new(fixture.0.join("lines")).output().unwrap();
    assert_eq!(execution.status.code(), Some(42));
    assert_eq!(execution.stdout, b"debug");
    for artifact in ["lines", "lines.o"] {
        let dwarf = Command::new("llvm-dwarfdump")
            .current_dir(&fixture.0)
            .args(["--verify", artifact])
            .output()
            .unwrap();
        assert_success(dwarf);
        let lines = Command::new("llvm-dwarfdump")
            .current_dir(&fixture.0)
            .args(["--debug-line", artifact])
            .output()
            .unwrap();
        assert!(lines.status.success());
        let lines = String::from_utf8(lines.stdout).unwrap();
        assert!(lines.contains("name: \"lines.fang\""), "{lines}");
        assert!(lines.contains("name: \"helper.fang\""), "{lines}");
        assert!(
            lines.lines().any(|line| {
                let mut fields = line.split_ascii_whitespace();
                fields
                    .next()
                    .is_some_and(|address| address.starts_with("0x"))
                    && fields.next() == Some("3")
            }),
            "{lines}"
        );
    }
}

#[test]
fn shared_libraries_export_only_fang_c_definitions_and_link_with_c() {
    let fixture = Fixture::new();
    fixture.source(
        "library.fang",
        r#"
fn native(value: i32) -> i32 { return value + 1 }
extern "C" fn support(value: i32) -> i32
extern "C" fn answer(value: i32) -> i32 {
    unsafe { return support(native(value)) }
}
extern "C" fn local() -> i32 { return 0 }
"#,
    );
    fixture.source("support.c", "int support(int value) { return value * 2; }");
    fixture.source(
        "caller.c",
        "#include <dlfcn.h>\nint main(void) {\n\
         void * lib = dlopen(\"./liblibrary.so\", RTLD_NOW);\n\
         if (!lib || dlsym(lib, \"support\") || !dlsym(lib, \"local\")) return 1;\n\
         int (*answer)(int) = (int (*)(int))dlsym(lib, \"answer\");\n\
         if (!answer) return 2;\n\
         int result = answer(20);\n\
         return dlclose(lib) == 0 ? result : 3;\n}\n",
    );
    let clang = std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into());
    assert_success(
        Command::new(&clang)
            .current_dir(&fixture.0)
            .args(["-fPIC", "-c", "support.c", "-o", "support.o"])
            .output()
            .unwrap(),
    );
    assert_success(fixture.fang(&[
        "build",
        "--emit=sharedlib",
        "-g",
        "library.fang",
        "--link-object",
        "support.o",
    ]));
    let library = fixture.0.join("liblibrary.so");
    let bytes = fs::read(&library).unwrap();
    assert_eq!(&bytes[..6], b"\x7fELF\x02\x01");
    assert_eq!(&bytes[16..20], &[3, 0, 62, 0]);
    assert_success(
        Command::new(clang)
            .current_dir(&fixture.0)
            .args(["-fuse-ld=lld", "caller.c", "-ldl", "-o", "caller"])
            .output()
            .unwrap(),
    );
    assert_eq!(fixture.native_status("caller").code(), Some(42));
    let undefined = fixture.fang(&["--json", "build", "--emit=sharedlib", "library.fang"]);
    assert_eq!(undefined.status.code(), Some(1));
    let diagnostic = String::from_utf8(undefined.stderr).unwrap();
    assert!(diagnostic.contains("\"id\":\"FNG0104\"") && diagnostic.contains("support"));
    assert_eq!(fs::read(library).unwrap(), bytes);
    let unsupported = fixture.fang(&[
        "build",
        "--emit=sharedlib",
        "--freestanding",
        "library.fang",
    ]);
    assert_eq!(unsupported.status.code(), Some(2));
}

#[test]
fn unit_and_negative_returns_have_expected_process_status() {
    let fixture = Fixture::new();
    for (source, expected) in [("fn main() {}", 0), ("fn main() -> i32 { return -1 }", 255)] {
        fixture.source("main.fang", source);
        assert_eq!(
            fixture.fang(&["run", "main.fang"]).status.code(),
            Some(expected)
        );
    }
}

#[test]
fn diagnostic_snapshots_include_the_primary_and_related_ranges() {
    let fixture = Fixture::new();
    fixture.source("bad.fang", "fn f() {}\nfn f() {}\n");
    let human = fixture.fang(&["check", "bad.fang"]);
    assert_eq!(human.status.code(), Some(1));
    assert!(human.stdout.is_empty());
    assert_eq!(
        String::from_utf8(human.stderr).unwrap(),
        "error[FNG0006]: duplicate function `f`\n --> bad.fang:2:4\n   2 | fn f() {}\n     |    ^\n --> bad.fang:1:4\n   1 | fn f() {}\n     |    ^ first declared here\n",
    );
    let json = fixture.fang(&["--json", "check", "bad.fang"]);
    assert_eq!(json.status.code(), Some(1));
    assert!(json.stdout.is_empty());
    assert_eq!(
        String::from_utf8(json.stderr).unwrap(),
        concat!(
            r#"{"schema_version":1,"id":"FNG0006","severity":"error","message":"duplicate function `f`","#,
            r#""primary":{"file":"bad.fang","start":{"byte":13,"line":2,"column":4},"end":{"byte":14,"line":2,"column":5}},"#,
            r#""related":[{"label":"first declared here","span":{"file":"bad.fang","start":{"byte":3,"line":1,"column":4},"end":{"byte":4,"line":1,"column":5}}}],"suggestions":[]}"#,
            "\n",
        ),
    );
}

#[test]
fn invalid_source_and_failed_build_do_not_clobber_outputs() {
    let fixture = Fixture::new();
    fixture.source("invalid.fang", [0xff]);
    assert_eq!(
        fixture.fang(&["check", "invalid.fang"]).status.code(),
        Some(1)
    );
    fixture.source("program", "earlier artifact");
    fixture.source("main.fang", "fn main() -> i32 { return () }");
    assert_eq!(
        fixture
            .fang(&["build", "main.fang", "-o", "program"])
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("program")).unwrap(),
        "earlier artifact"
    );
    fixture.source("main.fang", "fn main() {}");
    assert_eq!(
        fixture
            .fang(&["build", "main.fang", "-o", "main.fang"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("main.fang")).unwrap(),
        "fn main() {}"
    );
}

#[test]
fn executable_evaluates_locals_and_checked_arithmetic() {
    let fixture = Fixture::new();
    fixture.source(
        "arithmetic.fang",
        r#"
fn empty() {
    var value: () = ()
    (value) = ()
    value
}

fn main() -> i32 {
    let saved: i32 = 3 + 4 * 2
    var value = saved
    (value) += 5
    value -= 2
    value *= -3
    value /= 5
    value %= 3
    value = -value
    return (
        saved * 4 - value
    )
}
"#,
    );
    assert_success(fixture.fang(&["check", "arithmetic.fang"]));
    assert_success(fixture.fang(&["build", "arithmetic.fang"]));
    assert_eq!(fixture.native_status("arithmetic").code(), Some(42));
}

#[test]
fn arithmetic_traps_survive_optimization_and_unused_results() {
    let fixture = Fixture::new();
    for body in [
        "let value = 2147483647 + 1",
        "let value = -2147483648 - 1",
        "let value = 1073741824 * 2",
        "let value = -(-2147483648)",
        "let value = 8 / 0",
        "let value = 8 % 0",
        "let value = -2147483648 / -1",
        "let value = -2147483648 % -1",
        "var value = 2147483647\nvalue += 1",
    ] {
        fixture.source("trap.fang", format!("fn main() {{\n{body}\n}}"));
        assert_success(fixture.fang(&["check", "trap.fang"]));
        assert_success(fixture.fang(&["build", "trap.fang"]));
        // LLVM emits ud2 on Linux x86-64. An unguarded idiv would raise SIGFPE instead.
        assert_eq!(fixture.native_status("trap").signal(), Some(4), "{body}");
    }
    let launched = fixture.fang(&["run", "trap.fang"]);
    assert_eq!(launched.status.code(), Some(3));
    assert!(
        String::from_utf8(launched.stderr)
            .unwrap()
            .contains("FNG0105")
    );
}

#[test]
fn statements_after_return_are_checked_but_never_executed() {
    let fixture = Fixture::new();
    fixture.source(
        "early.fang",
        "fn main() -> i32 {\nreturn 42\nlet later = 1 / 0\nreturn later\n}\n",
    );
    assert_eq!(fixture.fang(&["run", "early.fang"]).status.code(), Some(42));
}

#[test]
fn immutable_assignment_reports_the_use_and_declaration() {
    let fixture = Fixture::new();
    fixture.source(
        "immutable.fang",
        "fn main() {\n    let value = 1\n    value = 2\n}\n",
    );
    let result = fixture.fang(&["check", "immutable.fang", "--json"]);
    assert_eq!(result.status.code(), Some(1));
    let diagnostic = String::from_utf8(result.stderr).unwrap();
    assert!(diagnostic.contains(r#""id":"FNG0011""#));
    assert!(diagnostic.contains(r#""start":{"byte":34,"line":3,"column":5}"#));
    assert!(diagnostic.contains(r#""related":[{"label":"declared with let""#));
    assert!(diagnostic.contains(r#""start":{"byte":20,"line":2,"column":9}"#));
}

#[test]
fn branches_join_mutations_and_keep_shadowing_local() {
    let fixture = Fixture::new();
    for (flag, expected) in [(true, 42), (false, 23)] {
        fixture.source(
            "join.fang",
            format!(
                r#"
fn main() -> i32 {{
    var answer = 20
    let original = answer
    var gate: bool = {flag}
    if gate {{
        let answer = answer + 1
        if answer == 21 {{
            gate = false
        }} else {{
            return 100
        }}
    }} else if original >= 20 {{
        answer += 1
    }} else {{
        return 99
    }}
    if !gate && answer <= original {{
        answer += original
    }}
    return answer + 2
}}
"#
            ),
        );
        assert_success(fixture.fang(&["check", "join.fang"]));
        assert_eq!(
            fixture.fang(&["run", "join.fang"]).status.code(),
            Some(expected)
        );
    }
}

#[test]
fn short_circuit_and_branch_selection_preserve_traps() {
    let fixture = Fixture::new();
    fixture.source(
        "skip.fang",
        r#"
fn main() -> i32 {
    var disabled = false
    var enabled = true
    let stopped = disabled && (1 / 0 == 0)
    let continued = enabled || (-2147483648 % -1 == 0)
    if !stopped && continued != disabled && !(stopped || disabled) {
        return 42
    } else {
        return 1 / 0
    }
}
"#,
    );
    assert_eq!(fixture.fang(&["run", "skip.fang"]).status.code(), Some(42));
    for condition in ["flag || (1 / 0 == 0)", "!flag && (1 / 0 == 0)", "!flag"] {
        fixture.source(
            "take.fang",
            format!(
                r#"
fn main() -> i32 {{
    var flag = false
    if {condition} {{
        return 1 / 0
    }} else {{
        return 42
    }}
}}
"#
            ),
        );
        assert_success(fixture.fang(&["build", "take.fang"]));
        assert_eq!(
            fixture.native_status("take").signal(),
            Some(4),
            "{condition}"
        );
    }
}

#[test]
fn boolean_return_types_are_allowed_for_objects_but_not_hosted_main() {
    let fixture = Fixture::new();
    fixture.source(
        "boolean.fang",
        "fn main() -> bool {\nvar n = -1\nreturn n < 0 && n > -2\n}\n",
    );
    assert_success(fixture.fang(&["check", "boolean.fang"]));
    assert_success(fixture.fang(&["build", "--emit=obj", "boolean.fang"]));
    let rejected = fixture.fang(&["build", "boolean.fang", "--json"]);
    assert_eq!(rejected.status.code(), Some(1));
    let diagnostic = String::from_utf8(rejected.stderr).unwrap();
    assert!(diagnostic.contains(r#""id":"FNG0015""#));
    assert!(diagnostic.contains(r#""start":{"byte":3,"line":1,"column":4}"#));
}

#[test]
fn while_rechecks_conditions_and_initializes_locals_each_iteration() {
    let fixture = Fixture::new();
    fixture.source(
        "iterations.fang",
        r#"
fn main() -> i32 {
    var i = 0
    var total = 0
    while false { return 1 / 0 }
    while i < 0 && (1 / i == 0) { return 2 }
    while i < 6 {
        let step = i + 1
        i += 1
        if step % 2 == 0 { continue }
        var value = step
        value *= 2
        total += value
    }
    return total + 24
}
"#,
    );
    assert_success(fixture.fang(&["check", "iterations.fang"]));
    assert_success(fixture.fang(&["build", "iterations.fang"]));
    assert_eq!(fixture.native_status("iterations").code(), Some(42));
}

#[test]
fn nested_loops_break_and_continue_the_innermost_loop() {
    let fixture = Fixture::new();
    fixture.source(
        "nested.fang",
        r#"
fn main() -> i32 {
    var row = 0
    var total = 0
    while true {
        row += 1
        var column = 0
        while true {
            column += 1
            if column == 2 { continue }
            if column == 4 { break }
            total += row
        }
        if row == 2 { continue }
        if row == 3 { break }
        total += 5
    }
    return total + 25
}
"#,
    );
    assert_success(fixture.fang(&["build", "nested.fang"]));
    assert_eq!(fixture.native_status("nested").code(), Some(42));
}

#[test]
fn return_exits_the_function_from_a_loop() {
    let fixture = Fixture::new();
    fixture.source(
        "return.fang",
        r#"
fn spin() -> i32 {
    while true {
        if false { break }
        continue
    }
}

fn main() -> i32 {
    var count = 0
    while true {
        while true {
            if count == 42 { return count }
            break
        }
        count += 1
    }
}
"#,
    );
    assert_success(fixture.fang(&["build", "return.fang"]));
    assert_eq!(fixture.native_status("return").code(), Some(42));
}

#[test]
fn loop_condition_preserves_trap_when_its_right_operand_becomes_reachable() {
    let fixture = Fixture::new();
    fixture.source(
        "condition.fang",
        r#"
fn main() {
    var cursor = 0
    while cursor < 3 || (1 / (3 - cursor) == 0) {
        cursor += 1
        continue
    }
}
"#,
    );
    assert_success(fixture.fang(&["build", "condition.fang"]));
    assert_eq!(fixture.native_status("condition").signal(), Some(4));
}

#[test]
fn direct_calls_use_scalar_and_unit_results_and_resolve_forward() {
    let fixture = Fixture::new();
    fixture.source(
        "calls.fang",
        r#"
fn main() -> i32 {
    initialize(
        // Empty argument lists can span lines.
    )
    let answer = -(number)()
    if ready() { return answer }
    return 1
}

fn number() -> i32 { return -magnitude() }
fn ready() -> bool { return true }
fn initialize() {
    let completed: () = prepare()
    return completed
}
fn prepare() {}
fn magnitude() -> i32 { return 42 }
"#,
    );
    assert_success(fixture.fang(&["check", "calls.fang"]));
    assert_success(fixture.fang(&["build", "calls.fang"]));
    assert_eq!(fixture.native_status("calls").code(), Some(42));
    assert_eq!(fixture.fang(&["run", "calls.fang"]).status.code(), Some(42));
}

#[test]
fn mutually_recursive_declarations_compile_before_optimization() {
    let fixture = Fixture::new();
    fixture.source(
        "recursive.fang",
        r#"
fn main() -> i32 { return first() }
fn first() -> i32 { return second() }
fn second() -> i32 {
    var repeat = false
    if repeat { return first() }
    return 42
}

fn forever() { forever() }
"#,
    );
    assert_success(fixture.fang(&["build", "--emit=obj", "recursive.fang"]));
    assert_success(fixture.fang(&["build", "recursive.fang"]));
    assert_eq!(fixture.native_status("recursive").code(), Some(42));
}

#[test]
fn calls_obey_reachability_and_preserve_traps_with_unused_results() {
    let fixture = Fixture::new();
    let helpers = r#"
fn trap_unit() { let ignored = 1 / 0 }
fn trap_bool() -> bool { return 1 / 0 == 0 }
fn trap_scalar() -> i32 { return 1 / 0 }
"#;
    fixture.source(
        "skip.fang",
        format!(
            r#"
fn main() -> i32 {{
    var take = false
    if take {{ trap_unit() }}
    if take && trap_bool() {{ return trap_scalar() }}
    return 42
}}
{helpers}
"#
        ),
    );
    assert_success(fixture.fang(&["build", "skip.fang"]));
    assert_eq!(fixture.native_status("skip").code(), Some(42));
    for body in ["trap_unit()", "let unused = trap_scalar()"] {
        fixture.source("trap.fang", format!("fn main() {{ {body} }}\n{helpers}"));
        assert_success(fixture.fang(&["build", "trap.fang"]));
        assert_eq!(fixture.native_status("trap").signal(), Some(4), "{body}");
    }
}

#[test]
fn calls_borrow_locals_temporaries_and_parameters() {
    let fixture = Fixture::new();
    fixture.source(
        "borrow.fang",
        r#"
fn main() -> i32 {
    var value = 20
    let enabled = true
    if ready(enabled, false) {
        value = double((value), ())
    }
    return add(value, add(1, 1,),)
}

fn ready(left: bool, right: bool) -> bool { return left && !right }
fn double(number: i32, unit: ()) -> i32 {
    acknowledge(unit)
    return add(number, number)
}
fn acknowledge(unit: ()) { unit }
fn add(left: i32, right: i32) -> i32 { return left + right }
"#,
    );
    assert_success(fixture.fang(&["check", "borrow.fang"]));
    assert_success(fixture.fang(&["build", "borrow.fang"]));
    assert_eq!(fixture.native_status("borrow").code(), Some(42));
}

#[test]
fn scalar_borrows_support_recursion_and_stack_arguments() {
    let fixture = Fixture::new();
    fixture.source(
        "recursive_args.fang",
        r#"
fn main() -> i32 {
    return collect(1, 2, 3, 4, 5, 6, (), triangular(6))
}
fn triangular(n: i32) -> i32 {
    if n <= 0 { return 0 }
    return n + triangular(n - 1)
}
fn collect(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, unit: (), g: i32) -> i32 {
    if a == 1 {
        let a = a + b
        return a + c + d + e + f + g
    }
    return 0
}
"#,
    );
    assert_success(fixture.fang(&["build", "recursive_args.fang"]));
    assert_eq!(fixture.native_status("recursive_args").code(), Some(42));
}

#[test]
fn unit_arguments_are_evaluated_before_later_arguments() {
    let fixture = Fixture::new();
    fixture.source(
        "unit_order.fang",
        r#"
fn main() {
    use_values(trap(), spin())
}
fn use_values(unit: (), number: i32) {
    unit
    let kept = number
}
fn trap() { let boom = 1 / 0 }
fn spin() -> i32 { while true {} }
"#,
    );
    assert_success(fixture.fang(&["build", "unit_order.fang"]));
    assert_eq!(fixture.native_status("unit_order").signal(), Some(4));
}

#[test]
fn hosted_main_requires_zero_source_parameters() {
    let fixture = Fixture::new();
    fixture.source(
        "entry_param.fang",
        "fn main(token: ()) -> i32 { return 42 }\n",
    );
    assert_success(fixture.fang(&["check", "entry_param.fang"]));
    assert_success(fixture.fang(&["build", "--emit=obj", "entry_param.fang"]));
    let rejection = fixture.fang(&["build", "entry_param.fang", "--json"]);
    assert_eq!(rejection.status.code(), Some(1));
    let diagnostic = String::from_utf8(rejection.stderr).unwrap();
    assert!(diagnostic.contains(r#""id":"FNG0015""#));
    assert!(diagnostic.contains("main must take no parameters"));
}

#[test]
fn mutable_parameters_write_through_caller_places_and_reborrow() {
    let fixture = Fixture::new();
    fixture.source(
        "mutate.fang",
        r#"
fn main() -> i32 {
    var left = 20
    var right = true
    var marker = ()
    forward(mut (left), mut right, mut marker)
    if right { return 1 }
    pair(read(left), mut left)
    return left
}
fn forward(mut left: i32, mut right: bool, mut marker: ()) {
    increment(mut left, 1)
    right = !right
    marker = ()
}
fn increment(mut x: i32, delta: i32) { x += delta }
fn read(value: i32) -> i32 { return value }
fn pair(before: i32, mut x: i32) { x += before }
"#,
    );
    assert_success(fixture.fang(&["check", "mutate.fang"]));
    assert_success(fixture.fang(&["build", "mutate.fang"]));
    assert_eq!(fixture.native_status("mutate").code(), Some(42));
}

#[test]
fn overlapping_argument_reports_the_earlier_loan() {
    let fixture = Fixture::new();
    fixture.source("alias.fang", "fn main() {\nvar x = 0\nuse_both(mut x, x)\n}\nfn use_both(mut first: i32, second: i32) {}");
    let result = fixture.fang(&["check", "alias.fang", "--json"]);
    assert_eq!(result.status.code(), Some(1));
    let diagnostic = String::from_utf8(result.stderr).unwrap();
    assert!(diagnostic.contains(r#""id":"FNG0022""#));
    assert!(diagnostic.contains(r#""line":3,"column":17"#));
    assert!(diagnostic.contains(r#""label":"exclusive loan starts here""#));
    assert!(diagnostic.contains(r#""line":3,"column":10"#));
}

#[test]
fn checked_integers_preserve_width_signedness_and_context() {
    let fixture = Fixture::new();
    fixture.source(
        "integers.fang",
        r#"
fn main() -> i32 {
    let large: u64 = 18446744073709551615
    if large / 3 != 6148914691236517205 { return 1 }
    let small: i8 = -128
    if small / 3 != -42 || small % 3 != -2 { return 2 }
    let half: i16 = -32768
    let word: u16 = 65535
    let bigger: u32 = 4294967295
    let wide: i64 = -9223372036854775808
    let signed_size: isize = -9223372036854775808
    let size: usize = 18446744073709551615
    if half >= 0 || word < 1 || bigger != 4294967295 { return 3 }
    if wide != signed_size as i64 || large != size as u64 { return 4 }
    var n: u8 = 20
    add(mut n, 1 + 1)
    let answer = 1 + 19 + n
    return answer as i32
}
fn add(mut n: u8, amount: u8) { n += amount }
"#,
    );
    assert_success(fixture.fang(&["build", "integers.fang"]));
    assert_eq!(fixture.native_status("integers").code(), Some(42));
}

#[test]
fn narrow_arithmetic_and_integer_casts_trap_on_invalid_values() {
    let fixture = Fixture::new();
    for body in [
        "let n: u8 = 255\nlet bad = n + 1",
        "let n: i8 = -128\nlet bad = n % -1",
        "let n: u16 = 0\nlet bad = n - 1",
        "let n: u64 = 18446744073709551615\nlet bad = n / 0",
        "let bad = 256 as u8",
        "let bad = -1 as u64",
        "let n: u64 = 18446744073709551615\nlet bad = n as i64",
    ] {
        fixture.source("integer_trap.fang", format!("fn main() {{\n{body}\n}}"));
        assert_success(fixture.fang(&["build", "integer_trap.fang"]));
        assert_eq!(
            fixture.native_status("integer_trap").signal(),
            Some(4),
            "{body}"
        );
    }
}

#[test]
fn float_operations_preserve_precision_nan_and_checked_conversion() {
    let fixture = Fixture::new();
    fixture.source(
        "float.fang",
        r#"
fn main() -> i32 {
    let rounded: f32 = 16777217.0
    if rounded != 16777216.0 { return 1 }
    let nan: f64 = 0.0 / 0.0
    if nan == nan || !(nan != nan) || nan >= 0.0 { return 2 }
    let huge = 1e50 as f32
    if huge <= 3.4e38 { return 3 }
    let min = -2147483648.0 as f32 as i32
    let small = -128.9 as i8
    let tiny = -0.75 as u8
    if min != -2147483648 || small != -128 || tiny != 0 { return 4 }
    let a: f32 = half(84.0)
    return a as i32
}
fn half(n: f32) -> f32 { return n / 2.0 }
"#,
    );
    assert_success(fixture.fang(&["build", "float.fang"]));
    assert_eq!(fixture.native_status("float").code(), Some(42));
}

#[test]
fn float_conversion_traps_for_nan_infinity_and_out_of_range_values() {
    let fixture = Fixture::new();
    for expression in [
        "(0.0 / 0.0) as i32",
        "(1.0 / 0.0) as i32",
        "128.0 as i8",
        "-1.0 as u8",
        "2147483648.0 as f32 as i32",
        "18446744073709551616.0 as u64",
    ] {
        fixture.source(
            "float_trap.fang",
            format!("fn main() {{ let unused = {expression} }}"),
        );
        assert_success(fixture.fang(&["build", "float_trap.fang"]));
        assert_eq!(
            fixture.native_status("float_trap").signal(),
            Some(4),
            "{expression}"
        );
    }
    for (expression, id) in [
        ("1e999", "FNG0007"),
        ("1e-", "FNG0002"),
        ("1 + 2.0", "FNG0013"),
        ("3.0 % 2.0", "FNG0013"),
    ] {
        fixture.source(
            "float_bad.fang",
            format!("fn main() {{ let unused = {expression} }}"),
        );
        let result = fixture.fang(&["--json", "check", "float_bad.fang"]);
        assert_eq!(result.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(id),
            "{expression}"
        );
    }
}

#[test]
fn characters_are_unicode_scalars_with_checked_u32_conversions() {
    let fixture = Fixture::new();
    fixture.source(
        "characters.fang",
        r#"
fn main() -> i32 {
    let a = 'é'
    if a != '\u{e9}' || '\n' >= 'a' { return 1 }
    let scalar: u32 = 128578
    if (scalar as char) != '🙂' { return 2 }
    return ('*' as u32) as i32
}
"#,
    );
    assert_success(fixture.fang(&["build", "characters.fang"]));
    assert_eq!(fixture.native_status("characters").code(), Some(42));
    for scalar in ["55296", "57343", "1114112"] {
        fixture.source(
            "bad_char.fang",
            format!("fn main() {{ let code: u32 = {scalar}\nlet invalid = code as char }}"),
        );
        assert_success(fixture.fang(&["build", "bad_char.fang"]));
        assert_eq!(fixture.native_status("bad_char").signal(), Some(4));
    }
    for literal in ["'ab'", "''", r"'\u{d800}'", r"'\q'"] {
        fixture.source(
            "bad_char.fang",
            format!("fn main() {{ let invalid = {literal} }}"),
        );
        assert_eq!(
            fixture.fang(&["check", "bad_char.fang"]).status.code(),
            Some(1)
        );
    }
}

#[test]
fn struct_values_preserve_layout_evaluation_and_place_identity() {
    let fixture = Fixture::new();
    fixture.source(
        "structs.fang",
        r#"
struct Outer {
    empty: ()
    inner: Inner,
    other: i32,
}
struct Inner { v: i32 }
copy struct Small { small: u8, wide: u64 }
copy struct Empty {}

fn next(mut n: i32) -> i32 { n += 1
    return n
}
fn make(mut n: i32) -> Outer {
    return Outer.{
        other: next(mut n),
        empty: (),
        inner: Inner.{ v: next(mut n) }
    }
}
fn inspect(x: Inner) -> i32 { return x.v }
fn update(mut x: Inner) { x.v += 3 }
fn main() -> i32 {
    var n = 4
    var result = make(mut n)
    if result.other != 5 || result.inner.v != 6 { return 1 }
    update(mut (result.inner))
    if inspect(result.inner) != 9 { return 2 }
    if inspect(make(mut n).inner) != 8 { return 3 }
    if make(mut n).inner.v != 10 { return 4 }
    result.inner = Inner.{ v: 42 }
    let empty = Empty.{}
    let empty_copy = empty
    var wide: Small = Small.{ wide: 42, small: 1 }
    let saved = wide
    wide.wide = 3
    if saved.wide != 42 || wide.small != 1 { return 5 }
    return result.inner.v
}
"#,
    );
    assert_success(fixture.fang(&["build", "structs.fang"]));
    assert_eq!(fixture.native_status("structs").code(), Some(42));
}

#[test]
fn invalid_struct_declarations_initializers_and_loans_report_source() {
    let fixture = Fixture::new();
    for (source, id, message) in [
        ("struct T { x: Missing }", "FNG0023", "unknown type"),
        ("struct T {}\nstruct T {}", "FNG0023", "duplicate struct"),
        ("struct T { x: i32, x: u32 }", "FNG0024", "duplicate field"),
        (
            "struct T { x: U }\nstruct U { y: T }",
            "FNG0025",
            "recursive",
        ),
        (
            "struct M {}\ncopy struct T { m: M }",
            "FNG0026",
            "Copy fields",
        ),
        (
            "struct T { x: i32 }\nfn f() { let v = T.{} }",
            "FNG0024",
            "missing initializer",
        ),
        (
            "struct T { x: i32 }\nfn f() { let v = T.{ x: 0, x: 1 } }",
            "FNG0024",
            "more than once",
        ),
        (
            "struct T {}\nfn f() { let v = T.{ x: 0 } }",
            "FNG0024",
            "has no field",
        ),
        (
            "struct T {}\nfn f(v: T) { let two = v }",
            "FNG0026",
            "move-only",
        ),
        (
            "struct T { a: i32, b: i32 }\nfn both(mut a: i32, b: i32) {}\nfn f(mut t: T) { both(mut t.a, t.b) }",
            "FNG0022",
            "exclusive loan",
        ),
        (
            "struct T {}\nstruct U {}\nfn f(v: T) {}\nfn g() { f(U.{}) }",
            "FNG0013",
            "expected a value of type `T`",
        ),
    ] {
        fixture.source("bad_structure.fang", source);
        let result = fixture.fang(&["check", "bad_structure.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(
            stderr.contains(id) && stderr.contains(message),
            "{source}\n{stderr}"
        );
    }
}

#[test]
fn move_owned_values_reinitialize_and_cross_reaching_edges() {
    let fixture = Fixture::new();
    fixture.source(
        "moves.fang",
        r#"
struct Parcel { value: i32 }
fn relay(move p: Parcel) -> Parcel { return move p }
fn inspect(p: Parcel) -> i32 { return p.value }
fn consume(move p: Parcel) {}
fn pick(flag: bool, move p: Parcel) -> Parcel {
    if flag { return relay(move p) }
    consume(move p)
    return Parcel.{ value: 2 }
}
fn main() -> i32 {
    var p = pick(true, (move Parcel.{ value: 37 }))
    let was = inspect(p)
    var i = 0
    while i < 2 {
        let old = relay(move p)
        p = Parcel.{ value: old.value + 1 }
        i += 1
        continue
    }
    let flag = was == 37
    if flag { consume(move p) } else { consume(move p) }
    p = Parcel.{ value: 42 }
    while true {
        if flag { consume(move p)
            break
        }
        consume(move p)
        break
    }
    p = Parcel.{ value: 42 }
    return inspect(p)
}
"#,
    );
    assert_success(fixture.fang(&["build", "moves.fang"]));
    assert_eq!(fixture.native_status("moves").code(), Some(42));
}

#[test]
fn ownership_rejects_moved_uses_partial_moves_loans_and_inconsistent_edges() {
    let fixture = Fixture::new();
    const DEFINITIONS: &str = "struct P { value: i32 }\nstruct O { p: P }\nfn take(move p: P) {}\nfn use_p(p: P) {}\nfn returns_bool(move p: P) -> bool { return true }\nfn both(p: P, move q: P) {}\n";
    for (body, id) in [
        ("let p = P.{ value: 1 }\ntake(move p)\nuse_p(p)", "FNG0027"),
        (
            "let x = O.{ p: P.{ value: 1 } }\nlet y = move x.p",
            "FNG0027",
        ),
        ("let p = P.{ value: 1 }\nboth(p, move p)", "FNG0022"),
        (
            "var p = P.{ value: 1 }\ntake(move p)\np.value = 0",
            "FNG0027",
        ),
        ("var p = P.{ value: 1 }\np = move p", "FNG0022"),
        ("let p = P.{ value: 1 }\ntake(p)", "FNG0020"),
        (
            "let p = P.{ value: 1 }\nif flag { take(move p) }",
            "FNG0028",
        ),
        (
            "let p = P.{ value: 1 }\nwhile flag { take(move p) }",
            "FNG0028",
        ),
        (
            "let p = P.{ value: 1 }\nwhile flag { take(move p)\ncontinue }",
            "FNG0028",
        ),
        (
            "let p = P.{ value: 1 }\nwhile flag { take(move p)\nbreak }",
            "FNG0028",
        ),
        (
            "let p = P.{ value: 1 }\nwhile returns_bool(move p) {}",
            "FNG0028",
        ),
        (
            "let p = P.{ value: 1 }\nlet b = flag && returns_bool(move p)",
            "FNG0028",
        ),
        ("let x = move 1", "FNG0026"),
    ] {
        fixture.source(
            "bad_move.fang",
            format!("{DEFINITIONS}fn f(flag: bool) {{\n{body}\n}}"),
        );
        let result = fixture.fang(&["--json", "check", "bad_move.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{body}\n{stderr}");
        assert!(stderr.contains(id), "{body}\n{stderr}");
    }
    fixture.source(
        "bad_move.fang",
        format!("{DEFINITIONS}fn f(p: P) {{ take(move p) }}"),
    );
    let result = fixture.fang(&["check", "bad_move.fang"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("cannot move a borrowed parameter"));
}

#[test]
fn defer_runs_in_reverse_order_for_each_lexical_exit() {
    let fixture = Fixture::new();
    fixture.source(
        "cleanup.fang",
        r#"
fn finish(mut status: i32) -> i32 {
    var code = 12
    defer { status += code }
    defer { code += 10 }
    return code
}
fn ordinary(mut status: i32) {
    defer { status += 2 }
    errdefer { status += 100 }
    if true {
        defer { status *= 2 }
        defer { status += 1 }
        status += 1
    }
}
fn main() -> i32 {
    var status = 0
    let saved = finish(mut status)
    if saved != 12 || status != 22 { return 1 }
    ordinary(mut status)
    if status != 50 { return 2 }
    var i = 0
    while i < 5 {
        defer { status -= i }
        i += 1
        if i == 1 { continue }
        if i == 2 { break }
    }
    if status != 47 { return 3 }
    var x = 5
    if true {
        defer { status -= x }
        let x = 100
    }
    return status
}
"#,
    );
    assert_success(fixture.fang(&["build", "cleanup.fang"]));
    assert_eq!(fixture.native_status("cleanup").code(), Some(42));
}

#[test]
fn cleanup_checks_captures_and_rejects_control_transfers_at_registration() {
    let fixture = Fixture::new();
    for (body, id) in [
        (
            "let p = P.{}\ndefer { inspect(p) }\nlet moved = move p",
            "FNG0029",
        ),
        ("let p = P.{}\ndefer { let moved = move p }", "FNG0029"),
        (
            "let p = P.{}\nlet moved = move p\ndefer { inspect(p) }",
            "FNG0027",
        ),
        ("defer { return }", "FNG0029"),
        ("while true { defer { break } }", "FNG0029"),
        ("while true { defer { continue } }", "FNG0029"),
        ("defer { defer {} }", "FNG0029"),
        ("defer { inspect(p) }\nlet p = P.{}", "FNG0009"),
    ] {
        fixture.source(
            "bad_cleanup.fang",
            format!("struct P {{}}\nfn inspect(p: P) {{}}\nfn main() {{\n{body}\n}}"),
        );
        let result = fixture.fang(&["--json", "check", "bad_cleanup.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{body}\n{stderr}");
        assert!(stderr.contains(id), "{body}\n{stderr}");
    }
}

#[test]
fn enums_and_results_exercise_tags_payloads_moves_and_cleanup() {
    let fixture = Fixture::new();
    fixture.source(
        "results.fang",
        r#"
copy enum Error { Negative, Other(u8) }
struct Counter { n: i32 }
enum Shape { Empty, Square(f32), Count(Counter, u8, ()) }

fn area(s: Shape) -> f32 {
    return match s {
        Shape.Empty => 0.0
        Square(x) => x * x
        Count(c, _, _) => c.n as f32
    }
}
fn read(move s: Shape) -> i32 {
    return match move s {
        Count(c, _, _) => own(move c)
        _ => 0
    }
}
fn own(move c: Counter) -> i32 { return c.n }
fn accept(n: i32) -> i32 ! Error {
    if n < 0 { return err(Error.Negative) }
    return ok(n)
}
fn update(mut status: i32, n: i32) -> i32 {
    status += 3
    return n * 2
}
fn task(n: i32, mut status: i32) -> i32 ! Error {
    defer { status += 1 }
    errdefer { status *= 2 }
    if true { errdefer { status += 100 } }
    let doubled = update(mut status, accept(n)?)
    return ok(doubled)
}
fn explicit_error(mut status: i32) -> () ! Error {
    errdefer { status += 7 }
    return err(Error.Other(3))
}
fn with_count() -> Counter ! Error {
    return ok(Counter.{ n: 42 })
}
fn unwrap() -> i32 ! Error {
    let counter = with_count()
    let owned = (move counter)?
    return ok(owned.n)
}
fn main() -> i32 {
    if area(Shape.Square(3.0)) != 9.0 { return 1 }
    if area(Shape.Empty) != 0.0 { return 2 }
    let shape = Shape.Count(Counter.{ n: 42 }, 8, ())
    if area(shape) != 42.0 { return 3 }
    if read(move shape) != 42 { return 3 }
    var status = 5
    let from_error = match task(-1, mut status) {
        ok(_) => 0
        err(_) => status
    }
    if from_error != 11 { return 4 }
    let from_success = match task(3, mut status) {
        ok(n) => n
        err(_) => 0
    }
    if from_success != 6 || status != 15 { return 5 }
    match explicit_error(mut status) {
        ok(_) => {}
        err(e) => { match e { Negative => {}, Other(code) => { status += code as i32 } } }
    }
    if status != 25 { return 6 }
    return match unwrap() {
        err(_) => 0
        ok(value) => value
    }
}
"#,
    );
    assert_success(fixture.fang(&["build", "results.fang"]));
    assert_eq!(fixture.native_status("results").code(), Some(42));
}

#[test]
fn invalid_results_matches_and_enum_layouts_are_diagnosed() {
    let fixture = Fixture::new();
    for (source, id) in [
        ("enum E {}", "FNG0030"),
        ("enum E { A, A(i32) }", "FNG0030"),
        ("enum E { A(E) }", "FNG0025"),
        ("struct S {}\ncopy enum E { A(S) }", "FNG0026"),
        ("enum E { A }\nfn f() { let v = E.A() }", "FNG0030"),
        ("enum E { A(i32) }\nfn f() { let v = E.A }", "FNG0030"),
        ("enum E { A(i32) }\nfn f() { let v = E.A(true) }", "FNG0013"),
        ("fn f() { let bad = ok(1) }", "FNG0032"),
        ("struct E {}\nfn f() -> i32 ! E { return ok(1) }", "FNG0032"),
        (
            "enum E { A }\nfn g() -> i32 ! E { return ok(1) }\nfn f() { let v = g()? }",
            "FNG0032",
        ),
        (
            "enum E { A }\nenum F { B }\nfn g() -> i32 ! E { return ok(1) }\nfn f() -> i32 ! F { return ok(g()?) }",
            "FNG0032",
        ),
        (
            "enum E { A }\nfn g() -> i32 ! E { return ok(1) }\nfn f() -> i32 ! E { defer { let x = g()? }\nreturn ok(0) }",
            "FNG0029",
        ),
        (
            "fn f(b: bool) -> i32 { return match b { true => 1 } }",
            "FNG0031",
        ),
        (
            "fn f(b: bool) -> i32 { return match b { _ => 1, true => 2 } }",
            "FNG0031",
        ),
        (
            "enum E { A, B }\nfn f(e: E) -> i32 { return match e { A => 1, A => 2, B => 3 } }",
            "FNG0031",
        ),
        (
            "struct P {}\nenum E { A(P) }\nfn f(e: E) { match e { A(p) => { let v = move p } } }",
            "FNG0027",
        ),
        (
            "enum E { A }\nfn f(mut e: E) { match e { A => { e = E.A } } }",
            "FNG0022",
        ),
        ("enum E { A }\nfn f() -> i32 ! E { return 1 }", "FNG0005"),
        (
            "enum E { A }\nfn f() { let v: i32 ! E = ok(1)\nv }",
            "FNG0026",
        ),
    ] {
        fixture.source("bad_sum.fang", source);
        let result = fixture.fang(&["--json", "check", "bad_sum.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn arrays_slices_and_str_views_use_checked_places_and_utf8_lengths() {
    let fixture = Fixture::new();
    fixture.source(
        "arrays.fang",
        r#"
struct Point { x: i32 }
copy struct Numbers { cells: [[u8, 2], 2] }
fn first(items: [Point]) -> i32 { return items[0].x }
fn add(mut items: [Point], n: i32) { items[0].x += n }
fn pass(mut items: [Point]) { add(mut items, 5) }
fn measure(s: str) -> usize { return len(s) }
fn forward(s: str) -> usize { return measure(s) }
fn point(a: i32) -> Point { return Point.{ x: a } }
fn main() -> i32 {
    let later: u8 = 22
    let inferred = [20, later]
    if inferred[1] != 22 { return 1 }
    let n = Numbers.{ cells: [
        [1, 2],
        [3, 4],
    ] }
    let c = n
    if c.cells[1][0] != 3 { return 2 }
    var items = [point(37), point(3)]
    pass(mut slice(items))
    if len(items) != 2 || len("aé\0🙂") != 8 || forward("aé\0🙂") != 8 { return 3 }
    let empty: [i32, 0] = []
    if len(empty) != 0 { return 4 }
    let unit = [(), ()]
    unit[1]
    return first(slice(items))
}
"#,
    );
    assert_success(fixture.fang(&["build", "arrays.fang"]));
    assert_eq!(fixture.native_status("arrays").code(), Some(42));
}

#[test]
fn out_of_bounds_arrays_and_slices_trap_and_invalid_views_are_rejected() {
    let fixture = Fixture::new();
    for (functions, body) in [
        ("", "let result = [10, 20][2]"),
        (
            "fn access(s: [u8], i: usize) -> u8 { return s[i] }\n",
            "let a: [u8, 2] = [1, 2]\nlet result = access(slice(a), 2)",
        ),
        ("", "let a: [(), 0] = []\na[0]"),
    ] {
        fixture.source(
            "bounds.fang",
            format!("{functions}fn main() {{\n{body}\n}}"),
        );
        assert_success(fixture.fang(&["build", "bounds.fang"]));
        assert_eq!(fixture.native_status("bounds").signal(), Some(4), "{body}");
    }
    for (source, id) in [
        ("fn f() { let a = [] }", "FNG0033"),
        ("fn f() { let a: [u8, 1] = [1, 2] }", "FNG0013"),
        ("fn f() { let a = \"string\" }", "FNG0033"),
        ("fn f() -> str { return \"string\" }", "FNG0033"),
        ("fn f(mut s: str) {}", "FNG0033"),
        ("fn f(move s: [u8]) {}", "FNG0033"),
        ("fn f(s: [u8]) { let bad = s }", "FNG0033"),
        ("fn f(s: [[u64, 18446744073709551615]]) {}", "FNG0025"),
        ("struct R { r: [R, 0] }", "FNG0025"),
        ("fn f() { let i: i32 = 0\nlet v = [1][i] }", "FNG0013"),
        ("fn f() { let a = [0]\nlet v = slice(a) }", "FNG0033"),
        (
            "fn f(mut a: [i32]) {}\nfn g() { let a = [1]\nf(mut slice(a)) }",
            "FNG0021",
        ),
        ("fn f(a: [i32]) {}\nfn g() { let a = [1]\nf(a) }", "FNG0013"),
        (
            "fn f(mut a: [i32], b: i32) {}\nfn g() { var a = [1]\nf(mut slice(a), a[0]) }",
            "FNG0022",
        ),
    ] {
        fixture.source("bad_view.fang", source);
        let result = fixture.fang(&["--json", "check", "bad_view.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn test_runner_isolates_traps_and_keeps_discovery_order() {
    let fixture = Fixture::new();
    fixture.source(
        "suite.fang",
        r#"
fn answer() -> i32 { return 42 }
test "first" { assert answer() == 42 }
test "fails" { assert false }
test "last" { assert true }
fn main() -> i32 { return answer() }
"#,
    );
    let result = fixture.fang(&["--json", "test", "suite.fang"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("\"id\":\"FNG0106\""));
    let output = String::from_utf8(result.stdout).unwrap();
    let first = output.find("test \"first\" passed").unwrap();
    let failed = output.find("test \"fails\" failed").unwrap();
    let last = output.find("test \"last\" passed").unwrap();
    assert!(first < failed && failed < last);
    assert_success(fixture.fang(&["build", "suite.fang"]));
    assert_eq!(fixture.native_status("suite").code(), Some(42));
    let artifact = fs::read(fixture.0.join("suite")).unwrap();
    assert!(
        !artifact
            .windows(b"fang.test.".len())
            .any(|slice| slice == b"fang.test.")
    );

    let count = 13;
    fixture.source(
        "passing.fang",
        (0..count)
            .map(|n| format!("test \"case {n}\" {{ assert true }}\n"))
            .collect::<String>(),
    );
    let passing = fixture.fang(&["test", "passing.fang"]);
    assert!(String::from_utf8_lossy(&passing.stdout).contains("13 tests passed"));
    assert_success(passing);

    for source in [
        "fn f() { assert true }",
        "test \"x\" {}\ntest \"x\" {}",
        "test \"v\" { assert 42 }",
    ] {
        fixture.source("bad_test.fang", source);
        assert_eq!(
            fixture.fang(&["check", "bad_test.fang"]).status.code(),
            Some(1)
        );
    }
}

#[test]
fn formatter_preserves_literals_comments_and_program_behavior() {
    let fixture = Fixture::new();
    let original = "fn main() ->i32{ // keep\r\n\tlet a= [40,2]   \r\n return a[0]+a[1]\r\n}";
    fixture.source("format.fang", original);
    assert_eq!(
        fixture
            .fang(&["fmt", "--check", "format.fang"])
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("format.fang")).unwrap(),
        original
    );
    assert_success(fixture.fang(&["fmt", "format.fang"]));
    assert_eq!(
        fs::read_to_string(fixture.0.join("format.fang")).unwrap(),
        "fn main() -> i32 { // keep\n    let a = [40, 2]\n    return a[0] + a[1]\n}\n"
    );
    assert_success(fixture.fang(&["fmt", "--check", "format.fang"]));
    assert_success(fixture.fang(&["build", "format.fang"]));
    assert_eq!(fixture.native_status("format").code(), Some(42));
    fixture.source("literal.fang", "fn f(s:str){}\nfn a(){f(\"// x    y\")}\n");
    assert_success(fixture.fang(&["fmt", "literal.fang"]));
    assert!(
        fs::read_to_string(fixture.0.join("literal.fang"))
            .unwrap()
            .contains("\"// x    y\"")
    );
}

#[test]
fn root_relative_modules_export_types_and_callables() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("game")).unwrap();
    fixture.source(
        "game/math.fang",
        r#"
use parts
pub struct Config { value: i32 }
pub copy enum Input { Read, Value(i32) }
fn local(n: i32) -> i32 { return parts.adjust(n) }
pub fn calculate(c: Config, input: Input) -> i32 {
    return match input {
        Read => local(c.value)
        Value(n) => local(n)
    }
}
"#,
    );
    fixture.source(
        "parts.fang",
        "pub fn adjust(n: i32) -> i32 { return n + 1 }",
    );
    fixture.source(
        "modules.fang",
        r#"
use game.math
fn main() -> i32 {
    let c: math.Config = math.Config.{ value: 41 }
    let default = math.Input.Read
    if math.calculate(c, default) != 42 { return 1 }
    let other = math.Input.Value(41)
    return match other {
        math.Input.Read => 0
        Value(n) => math.calculate(c, math.Input.Value(n))
    }
}
"#,
    );
    assert_success(fixture.fang(&["build", "modules.fang"]));
    assert_eq!(fixture.native_status("modules").code(), Some(42));
    assert_success(fixture.fang(&["build", "modules.fang", "-o", "modules-copy"]));
    assert_eq!(
        fs::read(fixture.0.join("modules")).unwrap(),
        fs::read(fixture.0.join("modules-copy")).unwrap()
    );
}

#[test]
fn module_errors_reference_both_files_and_reject_cycles_and_alias_conflicts() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("nested")).unwrap();
    fixture.source(
        "dep.fang",
        "struct Private {}\nfn hidden() {}\npub fn visible() {}",
    );
    for source in [
        "use dep\nfn main() { dep.hidden() }",
        "use dep\nfn main() { let p = dep.Private.{} }",
    ] {
        fixture.source("root.fang", source);
        let result = fixture.fang(&["--json", "check", "root.fang"]);
        let diagnostic = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(
            diagnostic.contains("FNG0035")
                && diagnostic.contains("\"file\":\"root.fang\"")
                && diagnostic.contains("\"file\":\"dep.fang\""),
            "{diagnostic}"
        );
    }

    fixture.source("root.fang", "use dep\nuse nested.dep\nfn main() {}");
    fixture.source("nested/dep.fang", "");
    let duplicate = fixture.fang(&["check", "root.fang"]);
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("duplicate module alias"));
    fixture.source("root.fang", "use dep\nfn main() {}");
    fixture.source("dep.fang", "use root");
    let cycle = fixture.fang(&["check", "root.fang"]);
    assert_eq!(cycle.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cycle.stderr).contains("module import cycle"));
    fixture.source("dep.fang", "use missing");
    let missing = fixture.fang(&["check", "root.fang"]);
    assert_eq!(missing.status.code(), Some(1));
    let message = String::from_utf8_lossy(&missing.stderr);
    assert!(
        message.contains("missing.fang") && message.contains("import chain root.fang -> dep.fang")
    );
    fixture.source("dep.fang", "struct Hidden {}\npub fn reveal(v: Hidden) {}");
    let exposed = fixture.fang(&["check", "root.fang"]);
    assert_eq!(exposed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&exposed.stderr).contains("exposes a private type"));
}

#[test]
fn pinned_library_supports_hosted_output_and_freestanding_core() {
    let fixture = Fixture::new();
    fixture.source(
        "standard.fang",
        r#"
use core.math
use std.io
fn main() -> i32 {
    let value = math.max_i32(21, 42)
    return match io.println("Fang🙂") {
        ok(_) => value
        err(_) => 1
    }
}
"#,
    );
    let output = fixture.fang(&["run", "standard.fang"]);
    assert_eq!(
        output.status.code(),
        Some(42),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, "Fang🙂\n".as_bytes());
    assert!(output.stderr.is_empty());
    let rejected = fixture.fang(&["check", "--freestanding", "standard.fang"]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("cannot import `std`"));
    fixture.source(
        "core.fang",
        "use core.math\nfn answer() -> i32 { return math.min_i32(42, 50) }",
    );
    assert_success(fixture.fang(&["build", "--freestanding", "core.fang"]));
    assert!(!fixture.0.join("core").exists());
    assert_eq!(
        &fs::read(fixture.0.join("core.o")).unwrap()[16..20],
        &[1, 0, 62, 0]
    );
}

#[test]
fn unsafe_raw_pointers_are_copy_values_and_mutate_live_storage() {
    let fixture = Fixture::new();
    fixture.source(
        "pointers.fang",
        r#"
copy struct Record { value: i32, flag: u8 }
fn identity(p: *mut Record) -> *mut Record { return p }
fn main() -> i32 {
    var live = Record.{ value: 22, flag: 3 }
    unsafe {
        let handle = addr_mut(live)
        let fixed = addr(live)
        let absent: *const Record = null
        if fixed == absent || null == fixed { return 1 }
        let p = identity(handle)
        (*p).value += 20
        let field = addr((*p).value)
        if *field != 42 { return 2 }
    }
    return live.value
}
"#,
    );
    assert_success(fixture.fang(&["build", "pointers.fang"]));
    assert_eq!(fixture.native_status("pointers").code(), Some(42));
}

#[test]
fn raw_access_and_foreign_declarations_require_applicable_safety_and_types() {
    let fixture = Fixture::new();
    for (source, id) in [
        ("fn read(p: *const i32) -> i32 { return *p }", "FNG0036"),
        ("fn f() { let p: *const i32 = null }", "FNG0036"),
        ("fn f() { unsafe { let p = null } }", "FNG0036"),
        ("fn f(p: *const i32) { unsafe { *p = 4 } }", "FNG0011"),
        (
            "struct P {}\nfn f(p: *const P) { unsafe { let x = *p } }",
            "FNG0036",
        ),
        ("fn f(p: *const i32) -> bool { return p == p }", "FNG0036"),
        (
            "fn f(p: *const i32) -> bool { unsafe { return p < p } }",
            "FNG0036",
        ),
        (
            "fn f(p: *const i32, q: *mut i32) -> bool { unsafe { return p == q } }",
            "FNG0013",
        ),
        ("fn f() { let x = 1\nlet p = addr(x) }", "FNG0036"),
        ("extern \"js\" fn f()", "FNG0037"),
        ("extern \"C\" fn f(x: char)", "FNG0037"),
        ("extern \"C\" fn f(mut n: i32)", "FNG0037"),
        ("extern \"C\" fn f()\nfn g() { f() }", "FNG0036"),
        (
            "extern \"C\" fn f(n: i32)\nfn g() { var n = 1\nunsafe { f(mut n) } }",
            "FNG0037",
        ),
    ] {
        fixture.source("bad_unsafe.fang", source);
        let result = fixture.fang(&["--json", "check", "bad_unsafe.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn independent_c_fixture_calls_fang_and_fang_calls_c() {
    let fixture = Fixture::new();
    fixture.source(
        "partner.c",
        r#"
extern signed char fang_c_i8(signed char, unsigned short);
extern unsigned short fang_c_u16(short);
extern float fang_c_f32(float, double, int *);
extern void fang_c_void(int *);

signed char c_i8(signed char x, unsigned short add) { return (signed char)(x + add); }
int check_c(void) {
    int x = 5;
    if (fang_c_i8(-60, 9) != -51 || fang_c_u16(-1) != 65535) return 1;
    if (fang_c_f32(3.25f, 2.5, &x) != 5.75f || x != 13) return 2;
    fang_c_void(&x);
    return x;
}
"#,
    );
    fixture.source(
        "abi.fang",
        r#"
extern "C" fn c_i8(x: i8, add: u16) -> i8
extern "C" fn check_c() -> i32
extern "C" fn fang_c_i8(x: i8, add: u16) -> i8 {
    unsafe { return c_i8(x, add) }
}
extern "C" fn fang_c_u16(x: i16) -> u16 {
    if x == -1 { return 65535 }
    return x as u16
}
extern "C" fn fang_c_f32(left: f32, right: f64, target: *mut i32) -> f32 {
    unsafe { *target += 8 }
    return left + (right as f32)
}
extern "C" fn fang_c_void(value: *mut i32) {
    unsafe { *value += 29 }
}
fn main() -> i32 {
    unsafe { return check_c() }
}
"#,
    );
    let cc = std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into());
    let compiled = Command::new(cc)
        .current_dir(&fixture.0)
        .args([
            "--target=x86_64-unknown-linux-gnu",
            "-ffreestanding",
            "-fno-stack-protector",
            "-fno-pic",
            "-c",
            "partner.c",
            "-o",
            "partner.o",
        ])
        .output()
        .unwrap();
    assert_success(compiled);
    let missing = fixture.fang(&["build", "abi.fang"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("FNG0104"));
    assert_success(fixture.fang(&["build", "abi.fang", "--link-object", "partner.o"]));
    assert_eq!(fixture.native_status("abi").code(), Some(42));
    let run = fixture.fang(&["run", "abi.fang", "--link-object", "partner.o"]);
    assert_eq!(
        run.status.code(),
        Some(42),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn native_function_values_use_exact_types_and_evaluate_the_callee_first() {
    let fixture = Fixture::new();
    fixture.source(
        "callables.fang",
        r#"
struct Bundle { value: i32 }
copy struct Callback { call: fn(i32) -> i32 }
fn add(n: i32) -> i32 { return n + 2 }
fn replacement(n: i32) -> i32 { return n + 100 }
fn change(mut action: fn(i32) -> i32) -> i32 {
    action = replacement
    return 40
}
fn forward(action: fn(i32) -> i32) -> fn(i32) -> i32 { return action }
fn apply(action: fn(mut i32), mut n: i32) { action(mut n) }
fn consume(move n: Bundle) -> i32 { return n.value }
fn take(action: fn(move Bundle) -> i32, move n: Bundle) -> i32 { return action(move n) }
fn increment(mut n: i32) { n += 2 }
fn main() -> i32 {
    let callback = Callback.{ call: add }
    if callback.call(40) != 42 { return 1 }
    let array: [fn(i32) -> i32, 1] = [add]
    if array[0](40) != 42 || forward(add)(40) != 42 { return 2 }
    var target = add
    if target(change(mut target)) != 42 { return 3 }
    if target(5) != 105 { return 4 }
    var mutable = 40
    apply(increment, mut mutable)
    if mutable != 42 { return 5 }
    return take(consume, move Bundle.{ value: mutable })
}
"#,
    );
    assert_success(fixture.fang(&["build", "callables.fang"]));
    assert_eq!(fixture.native_status("callables").code(), Some(42));
}

#[test]
fn native_function_value_mismatches_and_foreign_abi_conflicts_are_rejected() {
    let fixture = Fixture::new();
    for (source, id) in [
        (
            "fn f(mut n: i32) {}\nfn main() { let g: fn(i32) = f }",
            "FNG0013",
        ),
        (
            "fn f(n: i32) {}\nfn main() { let here = f\nhere() }",
            "FNG0019",
        ),
        (
            "fn f(mut n: i32) {}\nfn main() { let here = f\nvar n = 1\nhere(n) }",
            "FNG0020",
        ),
        ("fn f() { }\nfn g() { let here = f\nhere()() }", "FNG0018"),
        ("fn f(action: fn(move i32)) {}", "FNG0026"),
        ("extern \"C\" fn f(a: fn())", "FNG0037"),
    ] {
        fixture.source("bad_callable.fang", source);
        let result = fixture.fang(&["--json", "check", "bad_callable.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn freestanding_object_links_with_a_caller_supplied_linux_entry() {
    let fixture = Fixture::new();
    fixture.source(
        "boot.fang",
        "use core.math\nextern \"C\" fn boot_value() -> i32 { return math.max_i32(17, 42) }",
    );
    fixture.source(
        "start.s",
        r#"
.text
.globl boot_entry
.type boot_entry,@function
boot_entry:
    andq $-16, %rsp
    call boot_value
    movl %eax, %edi
    movl $60, %eax
    syscall
    ud2
.size boot_entry, .-boot_entry
"#,
    );
    assert_success(fixture.fang(&["build", "--freestanding", "boot.fang"]));
    let compile = Command::new(std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into()))
        .current_dir(&fixture.0)
        .args([
            "--target=x86_64-unknown-linux-gnu",
            "-c",
            "start.s",
            "-o",
            "start.o",
        ])
        .output()
        .unwrap();
    assert_success(compile);
    let link = Command::new(std::env::var_os("FANG_LLD").unwrap_or_else(|| "ld.lld".into()))
        .current_dir(&fixture.0)
        .args([
            "-m",
            "elf_x86_64",
            "-static",
            "--entry=boot_entry",
            "-z",
            "noexecstack",
            "start.o",
            "boot.o",
            "-o",
            "boot",
        ])
        .output()
        .unwrap();
    assert_success(link);
    assert_eq!(fixture.native_status("boot").code(), Some(42));
    fixture.source(
        "layout.ld",
        "SECTIONS { . = 0x500000; .text : { *(.text .text.*) } }",
    );
    assert_success(fixture.fang(&[
        "build",
        "--freestanding",
        "boot.fang",
        "--entry",
        "boot_entry",
        "--linker-script",
        "layout.ld",
        "--link-object",
        "start.o",
        "-o",
        "custom-boot",
    ]));
    assert_eq!(fixture.native_status("custom-boot").code(), Some(42));
    let elf = fs::read(fixture.0.join("custom-boot")).unwrap();
    assert_eq!(&elf[..6], b"\x7fELF\x02\x01");
    let entry = u64::from_le_bytes(elf[24..32].try_into().unwrap());
    assert!((0x500000..0x501000).contains(&entry));
    let table = u64::from_le_bytes(elf[32..40].try_into().unwrap()) as usize;
    let size = u16::from_le_bytes(elf[54..56].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(elf[56..58].try_into().unwrap()) as usize;
    for header in elf[table..][..size * count].chunks_exact(size) {
        assert!(!matches!(
            u32::from_le_bytes(header[..4].try_into().unwrap()),
            2 | 3
        ));
    }
    for (entry, objects, missing_symbol) in [
        (
            "missing_entry",
            &["--link-object", "start.o"][..],
            "missing_entry",
        ),
        ("boot_entry", &[][..], "boot_entry"),
    ] {
        let mut args = vec![
            "--json",
            "build",
            "--freestanding",
            "boot.fang",
            "--entry",
            entry,
        ];
        args.extend(objects);
        let failed = fixture.fang(&args);
        let error = String::from_utf8(failed.stderr).unwrap();
        assert_eq!(failed.status.code(), Some(1), "{error}");
        assert!(
            error.contains("FNG0104") && error.contains(missing_symbol),
            "{error}"
        );
    }
    fixture.source("boot.fang", "extern \"C\" fn missing()\nextern \"C\" fn boot_value() -> i32 { unsafe { missing() }\nreturn 42 }");
    let broken = fixture.fang(&[
        "build",
        "--freestanding",
        "boot.fang",
        "--entry",
        "boot_entry",
        "--link-object",
        "start.o",
        "-o",
        "custom-boot",
    ]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&broken.stderr).contains("undefined symbol: missing"));
    assert_eq!(fs::read(fixture.0.join("custom-boot")).unwrap(), elf);
    let symbols = Command::new("llvm-nm")
        .current_dir(&fixture.0)
        .args(["-u", "custom-boot"])
        .output()
        .unwrap();
    assert!(symbols.status.success() && symbols.stdout.is_empty());
}

#[test]
fn hosted_large_aggregate_copies_link_and_execute_without_libc() {
    let fixture = Fixture::new();
    let contents = std::iter::repeat_n("0", 128).collect::<Vec<_>>().join(", ");
    fixture.source(
        "large.fang",
        format!(
            r#"
extern "C" fn copy_data(dst: *mut [u64, 128], src: *const [u64, 128]) {{
    unsafe {{ *dst = *src }}
}}
fn main() -> i32 {{
    var source: [u64, 128] = [{contents}]
    var target: [u64, 128] = [{contents}]
    source[127] = 42
    unsafe {{ copy_data(addr_mut(target), addr(source)) }}
    return target[127] as i32
}}
"#
        ),
    );
    assert_success(fixture.fang(&["build", "large.fang"]));
    assert_eq!(fixture.native_status("large").code(), Some(42));
    let symbols = Command::new("llvm-nm")
        .current_dir(&fixture.0)
        .args(["-u", "large"])
        .output()
        .unwrap();
    assert!(symbols.status.success() && symbols.stdout.is_empty());
}

#[test]
fn literal_match_moves_contextual_arrays_and_temporary_loans_stay_consistent() {
    let fixture = Fixture::new();
    fixture.source(
        "edges.fang",
        r#"
struct P { n: i32 }
struct Holder { items: [P, 1] }
fn consume(move n: P) {}
fn make() -> Holder { return Holder.{ items: [P.{ n: 42 }] } }
fn addr_unit(x: ()) -> *const () { unsafe { return addr(x) } }
fn main() -> i32 {
    let owned = P.{ n: 1 }
    match true { true => consume(move owned), false => {} }
    let narrow: u8 = 42
    let table = [[1, 2], [narrow, 4]]
    let projected: u8 = [42][0]
    if len(make().items) != 1 || projected != table[1][0] { return 1 }
    let marker = ()
    unsafe {
        let p = addr(marker)
        if p != addr_unit(marker) || p != addr(*p) { return 2 }
    }
    return projected as i32
}
"#,
    );
    assert_success(fixture.fang(&["build", "edges.fang"]));
    assert_eq!(fixture.native_status("edges").code(), Some(42));
}

#[test]
fn actionable_syntax_diagnostics_render_the_related_span_and_correction() {
    let fixture = Fixture::new();
    fixture.source(
        "else.fang",
        "fn main() {\n    if true {} // trailing comment\n    else {}\n}\n",
    );
    let json = fixture.fang(&["--json", "check", "else.fang"]);
    assert_eq!(json.status.code(), Some(1));
    let stderr = String::from_utf8(json.stderr).unwrap();
    assert!(stderr.contains("\"id\":\"FNG0003\""));
    assert!(stderr.contains("\"label\":\"preceding if body closes here\""));
    assert!(stderr.contains(
        "\"suggestions\":[{\"message\":\"Place `else` after this brace on the same line"
    ));
    let human = fixture.fang(&["check", "else.fang"]);
    assert!(String::from_utf8_lossy(&human.stderr).contains("help: Place `else`"));
}

#[test]
fn brace_lists_accept_newlines_on_either_side_of_commas() {
    let fixture = Fixture::new();
    fixture.source(
        "separators.fang",
        r#"
copy struct Pair {
    left: i32
    ,
    right: i32
    ,
}
copy enum Choice {
    Left
    ,
    Right
}
fn main() -> i32 {
    let pair = Pair.{
        left: 17
        , right: 42
    }
    return match Choice.Right {
        Left => pair.left
        ,
        Right => pair.right
    }
}
"#,
    );
    assert_success(fixture.fang(&["build", "separators.fang"]));
    assert_eq!(fixture.native_status("separators").code(), Some(42));

    fixture.source(
        "malformed.fang",
        "struct Broken { left: i32\n,\n, right: i32 }",
    );
    let invalid = fixture.fang(&["--json", "check", "malformed.fang"]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("FNG0003"));
}

#[test]
fn projected_roots_are_checked_before_index_evaluation_exits() {
    let fixture = Fixture::new();
    fixture.source(
        "index_move.fang",
        r#"
struct Item { value: i32 }
fn consume(move items: [Item, 1]) {}
fn rejected(flag: bool) {
    let items = [Item.{ value: 1 }]
    consume(move items)
    let value = items[match flag { true => { return }, false => { return } }].value
}
"#,
    );
    let moved = fixture.fang(&["--json", "check", "index_move.fang"]);
    assert_eq!(moved.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&moved.stderr).contains("FNG0027"));

    fixture.source(
        "index_loan.fang",
        r#"
fn take(mut items: [i32, 1], value: i32) {}
fn rejected(flag: bool) {
    var items = [1]
    take(mut items, items[match flag { true => { return }, false => { return } }])
}
"#,
    );
    let exclusive = fixture.fang(&["--json", "check", "index_loan.fang"]);
    assert_eq!(exclusive.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&exclusive.stderr).contains("FNG0022"));
}

#[test]
fn a_native_trap_terminates_without_running_registered_cleanup() {
    let fixture = Fixture::new();
    fixture.source(
        "trap_cleanup.fang",
        r#"
use std.io

fn report(text: str) {
    match io.print(text) {
        ok(_) => {}
        err(_) => {}
    }
}

fn main() {
    defer { report("cleanup") }
    report("before")
    let unused = 1 / 0
}
"#,
    );
    let trapped = fixture.fang(&["--json", "run", "trap_cleanup.fang"]);
    assert_eq!(trapped.status.code(), Some(3));
    assert_eq!(trapped.stdout, b"before");
    assert!(String::from_utf8_lossy(&trapped.stderr).contains("FNG0105"));
}

#[test]
fn returned_borrows_forward_places_and_end_at_the_binding_scope() {
    let fixture = Fixture::new();
    fixture.source(
        "returned.fang",
        r#"
struct Cell { value: i32 }

fn choose(mut cells: [Cell, 2], choose_first: bool) -> mut Cell from cells {
    if choose_first { return mut cells[0] }
    return mut cells[1]
}

fn value(mut cells: [Cell, 2]) -> mut i32 from cells {
    let cell from choose(mut cells, true)
    return mut cell.value
}

fn forwarded(mut cells: [Cell, 2]) -> mut i32 from cells {
    return mut value(mut cells)
}

fn inspect(cells: [Cell, 2]) -> i32 from cells {
    return cells[0].value
}

fn main() -> i32 {
    var cells = [Cell.{ value: 20 }, Cell.{ value: 9 }]
    unsafe {
        let expected = addr(cells[0].value)
        let first from forwarded(mut cells)
        if addr(first) != expected { return 1 }
        first += 20
        defer { first += 1 }
    }
    cells[0].value += 1
    let one from inspect(cells)
    let two from inspect(cells)
    if one != two { return 2 }
    return one
}
"#,
    );
    assert_success(fixture.fang(&["build", "returned.fang"]));
    assert_eq!(fixture.native_status("returned").code(), Some(42));
}

#[test]
fn returned_borrows_reject_invalid_origins_and_overlapping_access() {
    let fixture = Fixture::new();
    let cases = [
        ("fn bad(x: i32) -> i32 from other { return x }", "FNG0038"),
        (
            "fn bad(x: i32) -> mut i32 from x { return mut x }",
            "FNG0038",
        ),
        (
            "fn bad(mut x: i32) -> mut i32 from x { return x }",
            "FNG0038",
        ),
        (
            "fn bad(x: i32, y: i32) -> i32 from x { return y }",
            "FNG0038",
        ),
        (
            "fn bad(x: i32) -> i32 from x { let local = x\nreturn local }",
            "FNG0038",
        ),
        ("fn bad() -> mut i32 { return 1 }", "FNG0038"),
        ("fn bad(mut x: i32) -> i32 { return mut x }", "FNG0038"),
        ("extern \"C\" fn bad(x: i32) -> i32 from x", "FNG0038"),
        (
            "fn view(x: i32) -> i32 from x { return x }\nfn bad() { let a from view(40) }",
            "FNG0038",
        ),
        (
            "fn view(x: i32) -> i32 from x { return x }\nfn bad(x: i32) { let a = view(x) }",
            "FNG0038",
        ),
        (
            "fn view(x: i32) -> i32 from x { return x }\nfn bad(x: i32) { let a = view\nlet y = a(x) }",
            "FNG0038",
        ),
        (
            "fn view(mut x: i32) -> mut i32 from x { return mut x }\nfn bad(mut x: i32) { let a from view(mut x)\nx += 1 }",
            "FNG0022",
        ),
        (
            "fn view(x: i32) -> i32 from x { return x }\nfn bad(mut x: i32) { let a from view(x)\nx += 1 }",
            "FNG0022",
        ),
        (
            "fn view(mut x: i32, y: i32) -> mut i32 from x { return mut x }\nfn bad(mut x: i32) { let a from view(mut x, x) }",
            "FNG0022",
        ),
        (
            "fn view(mut x: i32) -> mut i32 from x { return mut x }\nfn bad(mut x: i32) { let a from view(mut x)\nlet b from view(mut a)\nlet n = a }",
            "FNG0022",
        ),
        (
            "fn bad(mut x: i32) -> i32 from x { defer { x += 1 }\nreturn x }",
            "FNG0022",
        ),
        (
            "struct Cell { value: i32 }\nfn view(x: Cell) -> Cell from x { return x }\nfn bad(x: Cell) { let a from view(x)\nlet b = move a }",
            "FNG0027",
        ),
    ];
    for (source, id) in cases {
        fixture.source("rejected.fang", source);
        let result = fixture.fang(&["--json", "check", "rejected.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn borrowed_views_and_indirect_returns_preserve_their_origin() {
    let fixture = Fixture::new();
    fixture.source(
        "returned_views.fang",
        r#"
fn as_view(mut data: [i32, 2]) -> mut [i32] from data {
    return mut slice(data)
}

fn forward(mut data: [i32]) -> mut [i32] from data {
    return mut data
}

fn text_view(text: str) -> str from text {
    return text
}

fn text_bytes(text: str) -> usize {
    let view from text_view(text)
    return len(view)
}

fn route() -> fn(mut [i32]) -> mut [i32] from 0 {
    return forward
}

fn marker(x: ()) -> () from x { return x }

fn main() -> i32 {
    var data = [20, 7]
    if true {
        let view from as_view(mut data)
        let entry from route()(mut view)
        entry[0] += 20
    }
    if true {
        let indirect: fn(mut [i32]) -> mut [i32] from 0 = forward
        let view from indirect(mut slice(data))
        view[0] += 2
    }
    let x = ()
    let tag from marker(x)
    if text_bytes("é") != 2 { return 1 }
    return data[0]
}
"#,
    );
    assert_success(fixture.fang(&["build", "returned_views.fang"]));
    assert_eq!(fixture.native_status("returned_views").code(), Some(42));
}

#[test]
fn borrowed_callable_types_check_origin_positions_and_view_loans() {
    let fixture = Fixture::new();
    for (source, id) in [
        ("fn bad(f: fn(i32) -> i32 from 1) {}", "FNG0038"),
        ("fn bad(f: fn(i32) -> mut i32 from 0) {}", "FNG0038"),
        (
            "fn left(a: i32, b: i32) -> i32 from a { return a }\nfn bad() { let f: fn(i32, i32) -> i32 from 1 = left }",
            "FNG0013",
        ),
        (
            "fn view(a: [i32]) -> [i32] from a { return a }\nfn bad(mut a: [i32, 2]) { let result from view(slice(a))\na[1] = 4 }",
            "FNG0022",
        ),
        (
            "fn bad(a: [i32, 2]) -> [i32] from a { let b = [1, 2]\nreturn slice(b) }",
            "FNG0038",
        ),
        (
            "fn bad(text: str) -> mut str from text { return mut text }",
            "FNG0038",
        ),
    ] {
        fixture.source("rejected_view.fang", source);
        let result = fixture.fang(&["--json", "check", "rejected_view.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{source}\n{stderr}");
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn private_fields_keep_record_invariants_in_the_defining_module() {
    let fixture = Fixture::new();
    fixture.source(
        "container.fang",
        r#"
struct Contents { amount: i32 }
pub struct Container {
    private data: Contents,
    private: i32,
}
pub fn make(amount: i32) -> Container {
    return Container.{ data: Contents.{ amount: amount }, private: 2 }
}
pub fn amount(c: Container) -> i32 {
    return c.data.amount
}
"#,
    );
    fixture.source(
        "root.fang",
        "use container\nfn main() -> i32 { let box = container.make(40)\nreturn container.amount(box) + box.private }",
    );
    assert_success(fixture.fang(&["build", "root.fang"]));
    assert_eq!(fixture.native_status("root").code(), Some(42));
    for body in [
        "let box = container.make(42)\nlet n = box.data.amount",
        "let invalid = container.Container.{ private: 0 }",
    ] {
        fixture.source(
            "root.fang",
            format!("use container\nfn main() {{ {body} }}"),
        );
        let result = fixture.fang(&["--json", "check", "root.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains("FNG0035") && stderr.contains("container.fang"),
            "{stderr}"
        );
    }
}

const DESTRUCTION_FIXTURE: &str = r#"
use std.io

copy enum Label { A, B, C }
struct Owner { label: Label }
enum Envelope { Empty, One(Owner), Two(Owner, Owner) }
copy enum Failure { Failed }

fn print(text: str) {
    match io.print(text) { ok(_) => {}, err(_) => {} }
}

fn make(label: Label) -> Owner { return Owner.{ label: label } }
fn ignore(value: Owner) {}
fn accept(move value: Owner, check: i32) {}
fn check(value: Owner) -> bool { return true }
fn fail() -> i32 ! Failure { return err(Failure.Failed) }
fn success() -> Owner ! Failure { return ok(make(Label.C)) }

drop item: Owner {
    match item.label { A => print("A"), B => print("B"), C => print("C") }
}
"#;

#[test]
fn destructors_follow_lexical_registration_and_structural_order() {
    let fixture = Fixture::new();
    fixture.source(
        "destruction.fang",
        format!(
            r#"{DESTRUCTION_FIXTURE}
fn main() {{
    let outer = make(Label.A)
    defer {{ print("D") }}
    if true {{ let list = [make(Label.B), make(Label.C)] }}
    var old = make(Label.B)
    old = make(Label.A)
    ignore(make(Label.C))
    let envelope = Envelope.Two(make(Label.B), make(Label.C))
    match move envelope {{
        Two(first, _) => {{ accept(move first, 0) }}
        _ => {{}}
    }}
    match Envelope.One(make(Label.B)) {{
        One(_) => print("M")
        _ => {{}}
    }}
}}
"#
        ),
    );
    let result = fixture.fang(&["run", "destruction.fang"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"CBBCBCMBADA");
}

#[test]
fn destruction_tracks_pending_arguments_and_active_result_payloads() {
    let fixture = Fixture::new();
    fixture.source(
        "destruction_exits.fang",
        format!(
            r#"{DESTRUCTION_FIXTURE}
fn take_then_fail() -> () ! Failure {{
    defer {{ print("D") }}
    errdefer {{ print("E") }}
    let pending = make(Label.A)
    accept(move pending, fail()?)
    return ok(())
}}

fn take_success() -> () ! Failure {{
    let kept = success()?
    ignore(kept)
    return ok(())
}}

fn maybe(flag: bool) {{
    if flag && check(make(Label.B)) {{}}
    print("z")
}}

fn main() {{
    match take_then_fail() {{ err(_) => print("!"), ok(_) => {{}} }}
    match take_success() {{ err(_) => {{}}, ok(_) => print(".") }}
    if false && check(make(Label.A)) {{ print("?") }}
    print("x")
    maybe(false)
    maybe(true)
}}
"#
        ),
    );
    let result = fixture.fang(&["run", "destruction_exits.fang"]);
    assert!(result.status.success(), "{:?}", result);
    assert_eq!(result.stdout, b"AED!C.xzBz");
}

#[test]
fn destruction_runs_once_on_each_loop_exit_and_rejects_invalid_hooks() {
    let fixture = Fixture::new();
    fixture.source(
        "loop_drops.fang",
        format!(
            r#"{DESTRUCTION_FIXTURE}
fn main() {{
    var i = 0
    while true {{
        let value = make(Label.C)
        defer {{ print("D") }}
        i += 1
        if i == 1 {{ continue }}
        break
    }}
    return
}}
"#
        ),
    );
    let output = fixture.fang(&["run", "loop_drops.fang"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"DCDC");

    for source in [
        "copy struct Item {}\ndrop item: Item {}",
        "struct Item {}\ndrop item: Item {}\ndrop duplicate: Item {}",
        "enum Item { Value }\ndrop item: Item {}",
        "drop item: i32 {}",
        "pub drop item: i32 {}",
    ] {
        fixture.source("bad_drop.fang", source);
        let output = fixture.fang(&["--json", "check", "bad_drop.fang"]);
        assert_eq!(output.status.code(), Some(1), "{source}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("FNG0039"));
    }
}

#[test]
fn hosted_buffer_has_zeroed_storage_and_checked_access() {
    let fixture = Fixture::new();
    fixture.source(
        "buffer.fang",
        r#"
use core.mem
use std.alloc

fn owner() -> mem.Buffer ! mem.BufferError {
    let allocator = alloc.system_allocator()
    var buffer = mem.new(allocator, 8193)?
    mem.set(mut buffer, 8192, 42)?
    return ok(move buffer)
}

fn check() -> bool ! mem.BufferError {
    var buffer = owner()?
    if mem.length(buffer) != 8193 { return ok(false) }
    if mem.get(buffer, 0)? != 0 { return ok(false) }
    if mem.get(buffer, 8192)? != 42 { return ok(false) }
    mem.fill(mut buffer, 19)
    if mem.get(buffer, 0)? != 19 { return ok(false) }
    if mem.get(buffer, 8192)? != 19 { return ok(false) }
    let bytes: [u8, 2] = [7, 8]
    mem.write(mut buffer, 8191, slice(bytes))?
    var output: [u8, 2] = [0, 0]
    mem.read(buffer, 8191, mut slice(output))?
    if output[0] != 7 || output[1] != 8 { return ok(false) }
    match mem.read(buffer, 8192, mut slice(output)) {
        ok(value) => { return ok(false) }
        err(error) => {}
    }
    if output[0] != 7 || output[1] != 8 { return ok(false) }
    let empty: [u8, 0] = []
    mem.write(mut buffer, 8193, slice(empty))?
    match mem.get(buffer, 8193) {
        ok(byte) => { return ok(false) }
        err(error) => {
            match error {
                OutOfBounds => {}
                _ => { return ok(false) }
            }
        }
    }
    return ok(true)
}

fn main() -> i32 {
    match check() {
        ok(value) => { if !value { return 1 } }
        err(error) => { return 2 }
    }
    return 0
}
"#,
    );
    assert_success(fixture.fang(&["run", "buffer.fang"]));
    let freestanding = fixture.fang(&["check", "--freestanding", "buffer.fang"]);
    assert_eq!(freestanding.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&freestanding.stderr).contains("cannot import `std`"));
}

#[test]
fn custom_allocator_outlives_its_binding_and_releases_exactly_once() {
    let fixture = Fixture::new();
    fixture.source(
        "partner.c",
        r#"
static unsigned char bytes[31], larger[63];
static int allocations, releases, active;
unsigned char *alloc_bytes(unsigned long size, unsigned long alignment) {
    int slot = size == sizeof(bytes) ? 1 : size == sizeof(larger) ? 2 : 0;
    if (!slot || active & slot || alignment != 1) return 0;
    ++allocations;
    active |= slot;
    return slot == 1 ? bytes : larger;
}
void release_bytes(unsigned char *p, unsigned long size, unsigned long alignment) {
    int slot = p == bytes && size == sizeof(bytes) ? 1 : p == larger && size == sizeof(larger) ? 2 : 0;
    if (!(active & slot) || alignment != 1) __builtin_trap();
    ++releases;
    active &= ~slot;
}
int verify_counts(void) { return allocations == 3 && releases == 3 && !active; }
__attribute__((naked)) void boot_buffer(void) {
    __asm__("andq $-16, %rsp\ncall exercise_buffer\nmovl %eax, %edi\nmovl $60, %eax\nsyscall\nud2");
}
"#,
    );
    fixture.source(
        "buffer.fang",
        r#"
use core.mem
extern "C" fn alloc_bytes(size: usize, alignment: usize) -> *mut u8
extern "C" fn release_bytes(data: *mut u8, size: usize, alignment: usize)
extern "C" fn verify_counts() -> i32

unsafe fn allocate(size: usize, alignment: usize) -> *mut u8 {
    unsafe { return alloc_bytes(size, alignment) }
}
unsafe fn release(data: *mut u8, size: usize, alignment: usize) {
    unsafe { release_bytes(data, size, alignment) }
}
fn allocator() -> mem.Allocator {
    unsafe { return mem.from_callbacks(allocate, release) }
}
fn owner() -> mem.Buffer ! mem.BufferError {
    let capability = allocator()
    return mem.new(capability, 31)
}
fn fail() -> () ! mem.BufferError {
    let buffer = owner()?
    let unallocated = owner()?
    return ok(())
}
fn check() -> bool ! mem.BufferError {
    let capability = allocator()
    var buffer = owner()?
    mem.set(mut buffer, 30, 47)?
    mem.resize(mut buffer, capability, 63)?
    if mem.get(buffer, 30)? != 47 || mem.get(buffer, 62)? != 0 { return ok(false) }
    mem.resize(mut buffer, capability, 0)?
    if mem.length(buffer) != 0 { return ok(false) }
    match mem.new(capability, 9223372036854775808) {
        ok(unexpected) => { return ok(false) }
        err(error) => {
            match error {
                TooLarge => {}
                _ => { return ok(false) }
            }
        }
    }
    match fail() {
        ok(value) => { return ok(false) }
        err(error) => {
            match error {
                AllocationFailed => {}
                _ => { return ok(false) }
            }
        }
    }
    return ok(true)
}
extern "C" fn exercise_buffer() -> i32 {
    match check() {
        ok(value) => { if !value { return 1 } }
        err(error) => { return 2 }
    }
    unsafe { return 1 - verify_counts() }
}
"#,
    );
    let output = Command::new(std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into()))
        .current_dir(&fixture.0)
        .args([
            "--target=x86_64-unknown-linux-gnu",
            "-ffreestanding",
            "-fno-stack-protector",
            "-c",
            "partner.c",
            "-o",
            "partner.o",
        ])
        .output()
        .unwrap();
    assert_success(output);
    assert_success(fixture.fang(&["build", "--freestanding", "buffer.fang"]));
    assert_success(fixture.fang(&[
        "build",
        "--freestanding",
        "buffer.fang",
        "--entry",
        "boot_buffer",
        "--link-object",
        "partner.o",
    ]));
    assert!(fixture.native_status("buffer").success());
}

#[test]
fn unsafe_callable_contracts_apply_to_both_call_forms() {
    let fixture = Fixture::new();
    for (source, id) in [
        ("unsafe fn danger() {}\nfn main() { danger() }", "FNG0036"),
        (
            "unsafe fn danger() {}\nfn main() { let call = danger\ncall() }",
            "FNG0036",
        ),
        (
            "unsafe fn danger() {}\nfn main() { let call: fn() = danger }",
            "FNG0013",
        ),
        (
            "unsafe fn danger(p: *const u8) -> u8 { return *p }",
            "FNG0036",
        ),
        (
            "fn danger(p: *const u8) -> *const u8 { return offset_ptr(p, 1) }",
            "FNG0036",
        ),
        (
            "use core.mem\nfn danger(a: mem.Allocator) { let allocate = a.allocate }",
            "FNG0035",
        ),
    ] {
        fixture.source("unsafe.fang", source);
        let output = fixture.fang(&["--json", "check", "unsafe.fang"]);
        assert_eq!(output.status.code(), Some(1), "{source}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(id), "{source}\n{stderr}");
    }
}

#[test]
fn system_v_records_callbacks_variadics_and_bools_match_clang() {
    let fixture = Fixture::new();
    fixture.source(
        "partner.c",
        r#"
#include <stdarg.h>
typedef struct { signed char a; unsigned char b, c; } Tiny;
typedef struct { float left, right; } Floats;
typedef struct { double scale; int number; _Bool flag; } Mixed;
typedef struct { Mixed start; long end; } Wide;
typedef Mixed (*Transform)(Mixed, _Bool);

extern Tiny fang_tiny(Tiny);
extern Mixed fang_pressure(int, int, int, int, int, int, Mixed, double);
extern Wide fang_wide(Wide, long, long, long, long, long, Mixed);
extern int fang_call(Transform, Mixed);
extern _Bool fang_bool(_Bool, _Bool);

_Bool c_bool(_Bool lhs, _Bool rhs) { return lhs != rhs; }
Tiny c_tiny(Tiny x) { ++x.a; x.c += x.b; return x; }
Floats c_floats(Floats x) { return (Floats){ x.right * 2, x.left + 1 }; }
static Mixed transform(Mixed x, _Bool flag) {
    return (Mixed){ x.scale * 2, x.number + 10, x.flag == flag };
}
Mixed c_callback(Transform call, Mixed x) { return call(x, 1); }
int c_variadic(int fixed, ...) {
    va_list args;
    va_start(args, fixed);
    double number = va_arg(args, double);
    int tiny = va_arg(args, int);
    long wide = va_arg(args, long);
    Transform call = va_arg(args, Transform);
    va_end(args);
    Mixed m = call((Mixed){number, tiny, 0}, 0);
    return fixed + (int)m.scale + m.number + m.flag + (int)wide;
}
Wide c_wide(Wide x, long a, long b, long c, long d, long e, Mixed y) {
    return (Wide){ { x.start.scale + y.scale, x.start.number + y.number, y.flag },
                   x.end + a + b + c + d + e };
}
Mixed c_pressure(int a, int b, int c, int d, int e, int f, Mixed x, double extra) {
    return (Mixed){ x.scale + extra, x.number + a + b + c + d + e + f, x.flag };
}
int c_checks(void) {
    Tiny tiny = fang_tiny((Tiny){ -9, 5, 7 });
    if (tiny.a != -8 || tiny.b != 5 || tiny.c != 12) return 1;
    if (fang_bool(0, 0) || !fang_bool(1, 0) || fang_bool(1, 1)) return 2;
    Mixed pressure = fang_pressure(1, 2, 3, 4, 5, 6, (Mixed){3.75, 41, 1}, 6.5);
    if (pressure.scale != 10.25 || pressure.number != 62 || !pressure.flag) return 3;
    Wide wide = fang_wide((Wide){{2.0, 10, 1}, 7}, 1, 2, 3, 4, 5, (Mixed){2.5, 11, 0});
    if (wide.start.scale != 4.5 || wide.start.number != 21 || wide.start.flag || wide.end != 22) return 4;
    return fang_call(transform, (Mixed){3.25, 10, 1});
}
"#,
    );
    fixture.source(
        "abi.fang",
        r#"
extern "C" struct Tiny { a: i8, b: u8, c: u8 }
extern "C" struct Floats { left: f32, right: f32 }
extern "C" struct Mixed { scale: f64, number: i32, flag: bool }
extern "C" struct Wide { start: Mixed, end: i64 }

extern "C" fn c_checks() -> i32
extern "C" fn c_bool(lhs: bool, rhs: bool) -> bool
extern "C" fn c_tiny(x: Tiny) -> Tiny
extern "C" fn c_floats(x: Floats) -> Floats
extern "C" fn c_wide(x: Wide, a: i64, b: i64, c: i64, d: i64, e: i64, y: Mixed) -> Wide
extern "C" fn c_pressure(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, x: Mixed, extra: f64) -> Mixed
extern "C" fn c_callback(call: extern "C" fn(Mixed, bool) -> Mixed, x: Mixed) -> Mixed
extern "C" fn c_variadic(fixed: i32, ...) -> i32

extern "C" fn fang_tiny(x: Tiny) -> Tiny {
    unsafe { return c_tiny(x) }
}
extern "C" fn fang_bool(lhs: bool, rhs: bool) -> bool {
    unsafe { return c_bool(lhs, rhs) }
}
extern "C" fn fang_pressure(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, x: Mixed, extra: f64) -> Mixed {
    return Mixed.{ scale: x.scale + extra, number: x.number + a + b + c + d + e + f, flag: x.flag }
}
extern "C" fn fang_wide(x: Wide, a: i64, b: i64, c: i64, d: i64, e: i64, y: Mixed) -> Wide {
    return Wide.{
        start: Mixed.{ scale: x.start.scale + y.scale, number: x.start.number + y.number, flag: y.flag },
        end: x.end + a + b + c + d + e,
    }
}
extern "C" fn fang_call(call: extern "C" fn(Mixed, bool) -> Mixed, x: Mixed) -> i32 {
    unsafe {
        let result = call(x, true)
        if result.scale != 6.5 || result.number != 20 || !result.flag { return 5 }
        return 42
    }
}
extern "C" fn change(x: Mixed, flag: bool) -> Mixed {
    return Mixed.{ scale: x.scale + 1.0, number: x.number + 2, flag: flag == x.flag }
}
fn main() -> i32 {
    unsafe {
        if c_checks() != 42 { return 6 }
        let base = Mixed.{ scale: 1.5, number: 28, flag: true }
        let pressure = c_pressure(1, 1, 1, 1, 1, 1, base, 2.25)
        if pressure.scale != 3.75 || pressure.number != 34 || !pressure.flag { return 11 }
        let wide = c_wide(Wide.{ start: base, end: 1 }, 2, 2, 2, 2, 2, pressure)
        if wide.end != 11 || wide.start.scale != 5.25 || wide.start.number != 62 || !wide.start.flag { return 12 }
        let pair = c_floats(Floats.{ left: 8.0, right: 0.75 })
        if pair.left != 1.5 || pair.right != 9.0 { return 7 }
        let mixed = c_callback(change, Mixed.{ scale: 1.25, number: 11, flag: false })
        if mixed.scale != 2.25 || mixed.number != 13 || mixed.flag { return 8 }
        let variadic: extern "C" fn(i32, ...) -> i32 = c_variadic
        let result = variadic(20, 5.5 as f64, -4, 17 as i64, change)
        if result != 42 { return 9 }
        return c_variadic(20, 5.5 as f64, -4, 17 as i64, change)
    }
}
"#,
    );
    let output = Command::new(std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into()))
        .current_dir(&fixture.0)
        .args([
            "--target=x86_64-unknown-linux-gnu",
            "-ffreestanding",
            "-fno-stack-protector",
            "-c",
            "partner.c",
            "-o",
            "partner.o",
        ])
        .output()
        .unwrap();
    assert_success(output);
    assert_success(fixture.fang(&["build", "abi.fang", "--link-object", "partner.o"]));
    assert_eq!(fixture.native_status("abi").code(), Some(42));
}

#[test]
fn c_boundaries_reject_incompatible_records_and_calls() {
    let fixture = Fixture::new();
    for (source, id) in [
        (
            "struct Native { n: i32 }\nextern \"C\" fn f(n: Native)",
            "FNG0037",
        ),
        ("extern \"C\" struct Empty {}", "FNG0037"),
        ("extern \"C\" struct Unicode { letter: char }", "FNG0037"),
        ("extern \"C\" fn f(n: i32, ...) {}", "FNG0037"),
        ("extern \"C\" fn f(...) ", "FNG0037"),
        (
            "extern \"C\" fn f(n: i32, ...)\nfn main() { unsafe { f(1, true) } }",
            "FNG0037",
        ),
        (
            "extern \"C\" fn f(n: i32)\nfn main() { let cb = f\ncb(5) }",
            "FNG0036",
        ),
        (
            "extern \"C\" fn f(n: i32)\nfn main() { let cb: fn(i32) = f }",
            "FNG0013",
        ),
        (
            "fn f(n: i32) {}\nextern \"C\" fn g(cb: extern \"C\" fn(i32))\nfn main() { unsafe { g(f) } }",
            "FNG0013",
        ),
    ] {
        fixture.source("bad_abi.fang", source);
        let output = fixture.fang(&["--json", "check", "bad_abi.fang"]);
        let json = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{source}\n{json}");
        assert!(json.contains(id), "{source}\n{json}");
    }
}

#[test]
fn hosted_clock_returns_ordered_normalized_timestamps() {
    let fixture = Fixture::new();
    fixture.source(
        "clock.fang",
        r#"
use std.time

fn sample() -> bool ! time.ClockError {
    let first = time.monotonic()?
    let second = time.monotonic()?
    let left = time.nanoseconds(first)
    let right = time.nanoseconds(second)
    let earlier = time.seconds(first)
    let later = time.seconds(second)
    return ok(left < 1000000000 && right < 1000000000 &&
        (later > earlier || (later == earlier && right >= left)))
}

fn main() -> i32 {
    match sample() {
        ok(good) => { if good { return 42 } }
        err(error) => { return 1 }
    }
    return 2
}
"#,
    );
    assert_success(fixture.fang(&["build", "clock.fang"]));
    assert_eq!(fixture.native_status("clock").code(), Some(42));
    let symbols = Command::new("llvm-nm")
        .current_dir(&fixture.0)
        .args(["-u", "clock"])
        .output()
        .unwrap();
    assert!(symbols.status.success() && symbols.stdout.is_empty());
    let freestanding = fixture.fang(&["check", "clock.fang", "--freestanding"]);
    assert_eq!(freestanding.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&freestanding.stderr).contains("cannot import `std`"));
}

#[test]
fn hosted_build_prunes_unreachable_native_functions_after_checking_them() {
    let fixture = Fixture::new();
    fixture.source(
        "reachable.fang",
        "fn hidden() -> i32 { return 6 }\nfn called() -> i32 { return 42 }\nfn main() -> i32 { return called() }",
    );
    assert_success(fixture.fang(&["build", "reachable.fang"]));
    assert_eq!(fixture.native_status("reachable").code(), Some(42));
    assert_success(fixture.fang(&["build", "reachable.fang", "--emit=obj"]));
    let executable = fs::read(fixture.0.join("reachable")).unwrap();
    let object = fs::read(fixture.0.join("reachable.o")).unwrap();
    let hidden = b"fang_hidden\0";
    assert!(!executable.windows(hidden.len()).any(|s| s == hidden));
    assert!(object.windows(hidden.len()).any(|s| s == hidden));

    fixture.source(
        "reachable.fang",
        "fn hidden() -> i32 { return false }\nfn main() -> i32 { return 42 }",
    );
    let invalid = fixture.fang(&["--json", "build", "reachable.fang"]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("FNG0005"));
    assert_eq!(fs::read(fixture.0.join("reachable")).unwrap(), executable);
}

#[test]
fn stored_borrows_keep_their_origin_through_holder_moves() {
    let fixture = Fixture::new();
    fixture.source(
        "stored.fang",
        r#"
struct Source { byte: u8, spare: u8 }
struct View { byte: ref u8, extra: ref i32, nothing: ref () }
struct ref { number: i32 }
struct Legacy { item: ref }

fn read(byte: u8) -> i32 { return byte as i32 }
fn see(value: ()) {}

fn main() -> i32 {
    var source = Source.{ byte: 39, spare: 0 }
    var extra = 1
    let unit = ()
    let original = View.{ byte from source.byte, extra from extra, nothing from unit }
    var result = 0
    if true {
        let transferred = move original
        let view = move transferred
        see(view.nothing)
        if view.byte != 39 { return 1 }
        result = read(view.byte) + view.extra
    }
    source.spare = 1
    extra = 2
    let legacy = Legacy.{ item: ref.{ number: 1 } }
    return result + (source.spare as i32) + legacy.item.number
}
"#,
    );
    assert_success(fixture.fang(&["build", "stored.fang"]));
    assert_eq!(fixture.native_status("stored").code(), Some(42));
}

#[test]
fn stored_borrows_release_in_lexical_cleanup_order_on_every_exit() {
    let fixture = Fixture::new();
    fixture.source(
        "cleanup.fang",
        r#"
use std.io
struct Resource { marker: u8 }
struct Holder { data: ref i32, resource: Resource }
enum Failure { Failed }

fn print(text: str) {
    match io.print(text) {
        ok(_) => {}
        err(_) => {}
    }
}

drop resource: Resource { print("D") }

fn fail() -> Resource ! Failure {
    return err(Failure.Failed)
}
fn registered(mut total: i32) -> () ! Failure {
    var source = 2
    defer {
        source = 3
        total += source
        print("A")
    }
    let holder = Holder.{ data from source, resource: Resource.{ marker: 0 } }
    defer {
        total += holder.data
        print("B")
    }
    let failed = fail()?
    return ok(())
}
fn pending(mut total: i32) -> () ! Failure {
    var source = 1
    errdefer {
        source = 5
        total += source
        print("P")
    }
    let holder = Holder.{ data from source, resource: fail()? }
    return ok(())
}
fn early_return() -> i32 {
    var source = 7
    defer {
        source = 8
        print("R")
    }
    let holder = Holder.{ data from source, resource: Resource.{ marker: 0 } }
    return holder.data
}
fn main() -> i32 {
    var total = 0
    match registered(mut total) {
        ok(_) => { return 1 }
        err(_) => {}
    }
    match pending(mut total) {
        ok(_) => { return 2 }
        err(_) => {}
    }
    if early_return() != 7 { return 3 }
    var source = 2
    var i = 0
    while i < 3 {
        let holder = Holder.{ data from source, resource: Resource.{ marker: 0 } }
        total += holder.data
        i += 1
        if i == 1 { continue }
        if i == 2 { break }
    }
    source = 28
    return total + source
}
"#,
    );
    let output = fixture.fang(&["run", "cleanup.fang"]);
    assert_eq!(
        output.status.code(),
        Some(42),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"BDAPDRDD");
}

#[test]
fn stored_borrow_diagnostics_reject_conflicts_and_escapes() {
    let fixture = Fixture::new();
    let declarations = "struct Source { data: i32 }\nstruct View { data: ref i32 }\n";
    for (suffix, id) in [
        (
            "fn main() { var s = Source.{ data: 1 }\nlet v = View.{ data from s.data }\ns.data = 2 }",
            "FNG0022",
        ),
        (
            "fn main() { let s = Source.{ data: 1 }\nlet v = View.{ data from s.data }\nlet m = move s }",
            "FNG0022",
        ),
        (
            "fn main() { let s = 1\nlet v = View.{ data from s }\nlet moved = move v\nlet n = v.data }",
            "FNG0027",
        ),
        (
            "fn main() { let s = 1\nvar v = View.{ data from s } }",
            "FNG0040",
        ),
        (
            "fn main() { let v = View.{ data from (1 + 2) } }",
            "FNG0040",
        ),
        ("fn f(n: i32) { let v = View.{ data from n } }", "FNG0040"),
        (
            "fn main() { let numbers: [i32, 1] = [0]\nlet v = View.{ data from numbers[0] } }",
            "FNG0040",
        ),
        (
            "fn main() { let s = 0\nlet v = View.{ data: s } }",
            "FNG0040",
        ),
        (
            "fn main() { let s = 0\nlet v = View.{ data from s }\nlet v2 = View.{ data from v.data } }",
            "FNG0040",
        ),
        (
            "fn main() { let s = 0\nlet v = View.{ data from s }\nunsafe { let raw = addr(v.data) } }",
            "FNG0040",
        ),
        (
            "struct Holder { data: ref i32, extra: i32 }\nfn change(mut data: i32) -> i32 { return 2 }\nfn main() { var s = 0\nlet v = Holder.{ data from s, extra: change(mut s) } }",
            "FNG0022",
        ),
        (
            "fn main() { var s = 0\nlet v = View.{ data from s }\ndefer { s = 2 } }",
            "FNG0022",
        ),
        (
            "fn id(n: i32) -> i32 from n { return n }\nfn main() { let s = 0\nlet v = View.{ data from s }\nlet again from id(v.data) }",
            "FNG0038",
        ),
        (
            "fn f(n: bool) { let s = 0\nlet v = View.{ data from s }\nif n { let taken = move v } }",
            "FNG0028",
        ),
        (
            "fn main() { let s = 0\nlet v = View.{ data from s }\nlet array = [move v] }",
            "FNG0040",
        ),
        ("fn f(mut v: View) {}", "FNG0040"),
        ("struct Nest { fields: [View, 1] }", "FNG0040"),
        (
            "enum Error { Failed }\nfn fail() -> View ! Error { return err(Error.Failed) }",
            "FNG0040",
        ),
        ("copy struct Bad { data: ref i32 }", "FNG0040"),
        ("extern \"C\" struct Bad { data: ref i32 }", "FNG0040"),
        ("drop v: View {}", "FNG0040"),
    ] {
        let input = format!("{declarations}{suffix}");
        fixture.source("bad.fang", input);
        let output = fixture.fang(&["--json", "check", "bad.fang"]);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{suffix}\n{stderr}");
        assert!(stderr.contains(id), "{suffix}\n{stderr}");
        if id == "FNG0022" {
            assert!(stderr.contains("shared loan starts here"), "{stderr}");
        }
    }
    fixture.source(
        "bad.fang",
        "struct View { data: ref i32 }\nfn main() {\nvar source = 0\nlet view = View.{ data from source }\nsource = 1\n}",
    );
    let output = fixture.fang(&["check", "bad.fang"]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("bad.fang:5:1"), "{stderr}");
    assert!(stderr.contains("shared loan starts here"), "{stderr}");
}

#[test]
fn cross_targets_emit_and_link_freestanding_elf() {
    let fixture = Fixture::new();
    fixture.source(
        "cross.fang",
        r#"
use core.math
use core.utf8

struct Input { value: i32 }
extern "C" fn partner(value: i32, marker: u32) -> i32
extern "C" fn fang_step(value: i32) -> i32 { return value * 2 }

fn field(input: Input) -> i32 from input { return input.value }

extern "C" fn fang_entry(number: i32) -> i32 {
    let input = Input.{ value: number }
    let source from field(input)
    let bytes: [u8, 3] = [source as u8, 195, 169]
    if !utf8.is_valid(slice(bytes)) { return 1 }
    unsafe { return partner(math.max_i32(source, 21), 4294967295) }
}
"#,
    );
    fixture.source(
        "partner.c",
        r#"
extern int fang_step(int);
int partner(int value, unsigned marker) {
    return marker == 4294967295u ? fang_step(value) : 1;
}
"#,
    );
    for (triple, name, machine, startup, machine_flags, emulator) in [
        (
            "aarch64-unknown-linux-gnu",
            "arm",
            183_u16,
            "mov w0, #17\nbl fang_entry\nmov x8, #93\nsvc #0\nbrk #0\n",
            &[][..],
            "FANG_QEMU_AARCH64",
        ),
        (
            "riscv64-unknown-linux-gnu",
            "riscv",
            243_u16,
            "li a0, 17\ncall fang_entry\nli a7, 93\necall\nebreak\n",
            &["-march=rv64gc", "-mabi=lp64d"][..],
            "FANG_QEMU_RISCV64",
        ),
    ] {
        fixture.source(
            "entry.s",
            format!(".text\n.globl boot\n.type boot, %function\nboot:\n{startup}"),
        );
        for (source, output) in [("entry.s", "entry.o"), ("partner.c", "partner.o")] {
            let compiled =
                Command::new(std::env::var_os("FANG_CLANG").unwrap_or_else(|| "clang".into()))
                    .current_dir(&fixture.0)
                    .arg(format!("--target={triple}"))
                    .args(machine_flags)
                    .args([
                        "-ffreestanding",
                        "-fno-stack-protector",
                        "-c",
                        source,
                        "-o",
                        output,
                    ])
                    .output()
                    .unwrap();
            assert_success(compiled);
        }
        let options = ["--freestanding", "--target", triple, "cross.fang"];
        let mut check = vec!["check"];
        check.extend(options);
        assert_success(fixture.fang(&check));
        let mut object = vec!["build"];
        object.extend(options);
        assert_success(fixture.fang(&object));
        let relocatable = fs::read(fixture.0.join("cross.o")).unwrap();
        assert_eq!(&relocatable[..6], b"\x7fELF\x02\x01");
        assert_eq!(
            u16::from_le_bytes(relocatable[16..18].try_into().unwrap()),
            1
        );
        assert_eq!(
            u16::from_le_bytes(relocatable[18..20].try_into().unwrap()),
            machine
        );
        if machine == 243 {
            let flags = u32::from_le_bytes(relocatable[48..52].try_into().unwrap());
            assert_eq!(
                flags & 6,
                4,
                "RISC-V ELF should record the double-float ABI"
            );
        }
        let mut executable = object;
        executable.extend([
            "--entry",
            "boot",
            "--link-object",
            "entry.o",
            "--link-object",
            "partner.o",
            "-o",
            name,
        ]);
        assert_success(fixture.fang(&executable));
        let image = fs::read(fixture.0.join(name)).unwrap();
        assert_eq!(u16::from_le_bytes(image[16..18].try_into().unwrap()), 2);
        assert_eq!(
            u16::from_le_bytes(image[18..20].try_into().unwrap()),
            machine
        );
        assert_ne!(u64::from_le_bytes(image[24..32].try_into().unwrap()), 0);
        let symbols = Command::new("llvm-nm")
            .current_dir(&fixture.0)
            .args(["-u", name])
            .output()
            .unwrap();
        assert!(
            symbols.status.success() && symbols.stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&symbols.stderr)
        );
        let archive = format!("lib{name}.a");
        let mut library = vec!["build", "--emit=staticlib"];
        library.extend(options);
        library.extend(["-o", &archive]);
        assert_success(fixture.fang(&library));
        fixture.source("consumer.fang", "fn unused() {}\n");
        let library_executable = format!("{name}-archive");
        assert_success(fixture.fang(&[
            "build",
            "--freestanding",
            "--target",
            triple,
            "consumer.fang",
            "--entry",
            "boot",
            "--link-object",
            "entry.o",
            "--link-object",
            &archive,
            "--link-object",
            "partner.o",
            "-o",
            &library_executable,
        ]));
        let Some(qemu) = std::env::var_os(emulator) else {
            assert!(
                std::env::var_os("FANG_REQUIRE_CROSS_EXECUTION").is_none(),
                "cross-target execution was required, but {emulator} is unset"
            );
            continue;
        };
        for executable in [name, &library_executable] {
            let status = Fixture::fixture_status(
                Command::new(&qemu).arg(fixture.0.join(executable)),
                executable,
            );
            assert_eq!(status.code(), Some(42), "{triple} {executable}: {status}");
        }
    }
}

#[test]
fn cross_targets_report_unsupported_profiles_and_foreign_types() {
    let fixture = Fixture::new();
    fixture.source("hosted.fang", "use std.io\nfn main() {}");
    fixture.source(
        "aggregate.fang",
        "extern \"C\" struct Record { n: u32 }\nextern \"C\" fn take(value: Record)",
    );
    fixture.source("varargs.fang", "extern \"C\" fn take(value: u32, ...)");
    for (arguments, status, id, message) in [
        (
            &[
                "build",
                "hosted.fang",
                "--target",
                "aarch64-unknown-linux-gnu",
            ][..],
            2,
            "FNG0101",
            "requires `--freestanding`",
        ),
        (
            &[
                "build",
                "hosted.fang",
                "--target",
                "unsupported",
                "--freestanding",
            ][..],
            2,
            "FNG0101",
            "unsupported target",
        ),
        (
            &[
                "check",
                "hosted.fang",
                "--target",
                "aarch64-unknown-linux-gnu",
                "--freestanding",
            ][..],
            1,
            "FNG0035",
            "cannot import `std`",
        ),
        (
            &[
                "check",
                "aggregate.fang",
                "--target",
                "riscv64-unknown-linux-gnu",
                "--freestanding",
            ][..],
            1,
            "FNG0037",
            "interoperable by-value types",
        ),
        (
            &[
                "check",
                "varargs.fang",
                "--target",
                "riscv64-unknown-linux-gnu",
                "--freestanding",
            ][..],
            1,
            "FNG0037",
            "only supported on x86-64",
        ),
    ] {
        let mut args = vec!["--json"];
        args.extend(arguments);
        let failure = fixture.fang(&args);
        let stderr = String::from_utf8(failure.stderr).unwrap();
        assert_eq!(failure.status.code(), Some(status), "{stderr}");
        assert!(stderr.contains(id) && stderr.contains(message), "{stderr}");
    }
}

#[test]
fn seeded_property_tests_replay_a_single_failing_input() {
    let fixture = Fixture::new();
    fixture.source(
        "property.fang",
        r#"
test "ordinary" { assert true }
test "seeded input"(sample: u64) {
    assert sample != 17864077645780634326
}
test "separate later property"(sample: u64) {
    assert sample >= 0
}
"#,
    );
    let result = fixture.fang(&[
        "--json",
        "test",
        "property.fang",
        "--seed",
        "42",
        "--cases",
        "5",
    ]);
    let stdout = String::from_utf8(result.stdout).unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert!(stdout.contains("test \"ordinary\" passed"));
    assert!(stdout.contains("property test \"separate later property\" passed (5 cases, seed 42)"));
    assert!(
        stderr.contains("FNG0106")
            && stderr.contains("case 3 with seed 42 and input 17864077645780634326"),
        "{stderr}"
    );
    let replay = fixture.fang(&[
        "--json",
        "test",
        "property.fang",
        "--exact",
        "seeded input",
        "--seed",
        "42",
        "--case",
        "3",
    ]);
    assert_eq!(replay.status.code(), Some(1));
    assert_eq!(replay.stderr, stderr.as_bytes());
    let stdout = String::from_utf8(replay.stdout).unwrap();
    assert!(!stdout.contains("ordinary") && !stdout.contains("separate later property"));
    assert_success(fixture.fang(&[
        "test",
        "property.fang",
        "--exact",
        "seeded input",
        "--seed",
        "42",
        "--case",
        "2",
    ]));
    for (args, status) in [
        (&["--case", "3", "--cases", "3"][..], 2),
        (&["--cases", "0"][..], 2),
        (&["--seed", "18446744073709551616"][..], 2),
        (&["--exact", "missing"][..], 1),
        (&["--exact", "ordinary", "--case", "2"][..], 1),
    ] {
        let mut invocation = vec!["test", "property.fang"];
        invocation.extend(args);
        assert_eq!(fixture.fang(&invocation).status.code(), Some(status));
    }
    fixture.source(
        "case_range.fang",
        "test \"wrap\"(sample: u64) { assert sample == 1121634878891211298 }",
    );
    assert_success(fixture.fang(&[
        "test",
        "case_range.fang",
        "--seed",
        "18446744073709551615",
        "--case",
        "4294967295",
    ]));
    fixture.source("bad.fang", "test \"wrong input type\"(value: i32) {}");
    let bad = fixture.fang(&["check", "bad.fang"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("FNG0034"));
}

#[test]
fn bitwise_and_byte_encoding_properties_match_numeric_expectations() {
    let fixture = Fixture::new();
    fixture.source(
        "bits.fang",
        r#"
use core.bytes

fn verify(sample: u64) -> bool ! bytes.RangeError {
    let value = (sample & 4294967295) as u32
    let other = (sample >> 32) as u32
    if (value ^ other) ^ other != value { return ok(false) }
    if value >> 8 != value / 256 { return ok(false) }
    if ~value + value != 4294967295 { return ok(false) }
    if value & 1 == 0 && value % 2 != 0 { return ok(false) }

    var data: [u8, 6] = [19, 0, 0, 0, 0, 23]
    bytes.write_u32_le(mut slice(data), 1, value)?
    if (data[1] as u32) != value % 256 || (data[4] as u32) != value / 16777216 {
        return ok(false)
    }
    if bytes.read_u32_le(slice(data), 1)? != value { return ok(false) }

    bytes.write_u32_be(mut slice(data), 1, other)?
    if (data[1] as u32) != other / 16777216 || (data[4] as u32) != other % 256 {
        return ok(false)
    }
    if bytes.read_u32_be(slice(data), 1)? != other { return ok(false) }

    match bytes.write_u32_le(mut slice(data), 3, 0) {
        ok(_) => { return ok(false) }
        err(_) => {}
    }
    if bytes.read_u32_be(slice(data), 1)? != other { return ok(false) }
    return ok(data[0] == 19 && data[5] == 23)
}
test "integer widths and byte order"(sample: u64) {
    match verify(sample) {
        ok(value) => { assert value }
        err(_) => { assert false }
    }
}
test "signed shifts and precedence" {
    let low: i8 = -128
    let largest: u8 = 255
    assert low >> 7 == -1
    assert low << 1 == 0
    assert largest << 7 == 128
    assert 1 | 2 ^ 3 & 7 << 1 + 0 == 1
}
"#,
    );
    assert_success(fixture.fang(&["test", "bits.fang", "--seed", "12345", "--cases", "48"]));
    assert_success(fixture.fang(&["build", "bits.fang", "--freestanding"]));
}

#[test]
fn invalid_shift_counts_trap_and_bitwise_type_errors_are_checked() {
    let fixture = Fixture::new();
    for expression in ["1 << 32", "1 << -1", "2 >> 32", "2 >> -1"] {
        fixture.source(
            "shift.fang",
            format!("fn main() -> i32 {{ return {expression} }}"),
        );
        let result = fixture.fang(&["run", "shift.fang"]);
        assert_eq!(result.status.code(), Some(3), "{expression}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("FNG0105"));
    }
    for expression in ["true & false", "1.0 | 2.0", "~true", "1 as u8 << 1 as u32"] {
        fixture.source(
            "shift.fang",
            format!("fn main() {{ let value = {expression} }}"),
        );
        let result = fixture.fang(&["check", "shift.fang"]);
        assert_eq!(result.status.code(), Some(1), "{expression}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("FNG0013"));
    }
}

#[test]
fn shared_holders_cross_native_calls_with_a_declared_result_origin() {
    let fixture = Fixture::new();
    fixture.source(
        "views.fang",
        r#"
pub struct Pair { first: i32, second: i32 }
pub struct View { number: ref i32, adjacent: ref i32, bias: i32 }

pub fn make(pair: Pair, swap: bool) -> move View from pair {
    if swap {
        return View.{ number from pair.second, adjacent from pair.first, bias: 1 }
    }
    let local = View.{ number from pair.first, adjacent from pair.second, bias: 2 }
    return move local
}

pub fn total(view: View) -> i32 { return view.number + view.adjacent + view.bias }
pub fn bias(view: View) -> i32 from view { return view.bias }
"#,
    );
    fixture.source(
        "stored_calls.fang",
        r#"
use views

fn forward(pair: views.Pair) -> move views.View from pair {
    return views.make(pair, false)
}

fn total(view: views.View) -> i32 {
    let calculate: fn(views.View) -> i32 = views.total
    return calculate(view)
}

fn main() -> i32 {
    var pair = views.Pair.{ first: 20, second: 19 }
    var sum = 0
    if true {
        let view = forward(pair)
        let bias from views.bias(view)
        sum = total(view) + bias - 1
    }
    pair.second = 0
    return sum
}
"#,
    );
    assert_success(fixture.fang(&["build", "stored_calls.fang"]));
    assert_eq!(fixture.native_status("stored_calls").code(), Some(42));
}

#[test]
fn holders_returned_by_calls_check_origins_and_forbid_escapes() {
    let fixture = Fixture::new();
    let definitions = r#"
struct Source { value: i32, unrelated: i32 }
struct View { value: ref i32 }
fn make(source: Source) -> move View from source {
    return View.{ value from source.value }
}
"#;
    for (tail, expected) in [
        (
            "fn main() { var source = Source.{ value: 42, unrelated: 0 }\nlet holder = make(source)\nsource.unrelated = 1 }",
            "FNG0022",
        ),
        (
            "fn bad(source: Source) -> move View from source { let local = 0\nreturn View.{ value from local } }",
            "FNG0040",
        ),
        (
            "fn bad(source: Source, other: Source) -> move View from source { return make(other) }",
            "FNG0040",
        ),
        (
            "fn bad(mut source: Source) -> move View from source { return View.{ value from source.value } }",
            "FNG0040",
        ),
        (
            "fn bad(source: Source) -> View from source { let result = make(source)\nreturn result }",
            "FNG0040",
        ),
        (
            "fn bad(source: Source) -> move View { return View.{ value from source.value } }",
            "FNG0040",
        ),
        (
            "fn take(view: View) {}\nfn main() { let source = Source.{ value: 42, unrelated: 0 }\ntake(make(source)) }",
            "FNG0040",
        ),
        (
            "fn main() { let holder = make(Source.{ value: 42, unrelated: 0 }) }",
            "FNG0040",
        ),
        ("fn main() { let callback = make }", "FNG0040"),
        (
            "fn invalid(view: View) -> i32 from view { return view.value }",
            "FNG0038",
        ),
        ("extern \"C\" fn through_c(view: View)", "FNG0040"),
        ("fn consume(move view: View) {}", "FNG0040"),
    ] {
        fixture.source("bad.fang", format!("{definitions}\n{tail}"));
        let result = fixture.fang(&["--json", "check", "bad.fang"]);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{tail}\n{stderr}");
        assert!(stderr.contains(expected), "{tail}\n{stderr}");
    }
}

#[test]
fn exact_test_selection_preserves_names_that_look_like_options() {
    let fixture = Fixture::new();
    fixture.source(
        "selection.fang",
        "test \"--json\" { assert true }\ntest \"ordinary\" { assert false }\n",
    );
    let result = fixture.fang(&["test", "selection.fang", "--exact", "--json"]);
    assert_success(result);

    fixture.source("selection.fang", "test \"--json\" { assert false }");
    let result = fixture.fang(&["test", "selection.fang", "--exact", "--json", "--json"]);
    let diagnostic = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(1), "{diagnostic}");
    assert!(diagnostic.starts_with("{\"schema_version\":1,"));
    assert!(diagnostic.contains("FNG0106") && diagnostic.contains("test \\\"--json\\\""));
}
