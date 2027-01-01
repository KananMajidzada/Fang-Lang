mod diagnostic;
mod format;
mod frontend;
mod ir;
mod lexer;
mod llvm;
mod parser;
mod source;
mod target;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::num::NonZeroU32;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use diagnostic::{Diagnostic, Span};
use ir::{FunctionIr, Type};
use source::Sources;
use target::Architecture;

const USAGE: &str = concat!(
    "Usage: fang [--json] check FILE [--freestanding] [--target TRIPLE]\n",
    "       fang [--json] build FILE [--emit=obj | --freestanding] [--target TRIPLE] [-o PATH] [--link-object PATH]\n",
    "       fang [--json] build FILE --freestanding --entry SYMBOL [--target TRIPLE] [--linker-script PATH] [-o PATH] [--link-object PATH]\n",
    "       fang [--json] run FILE [--link-object PATH]\n",
    "       fang [--json] test FILE [--link-object PATH] [--exact NAME] [--seed SEED] [--cases COUNT | --case INDEX]\n",
    "       fang [--json] fmt FILE [--check]",
);

fn main() -> ExitCode {
    let (args, json) = diagnostic_args(env::args_os().skip(1));
    if args.as_slice() == ["--help"] || args.as_slice() == ["-h"] {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let command = match parse_args(&args) {
        Ok(command) => command,
        Err(error) => return report(error, None, json),
    };
    let bytes = match fs::read(&command.file) {
        Ok(bytes) => bytes,
        Err(error) => return report(io_error("read", &command.file, error), None, json),
    };
    let mut sources = Sources::new(&command.file, bytes);
    match execute(&command, &mut sources, json) {
        Ok(code) => ExitCode::from(code),
        Err(error) => report(error, Some(&sources), json),
    }
}

fn diagnostic_args(mut input: impl Iterator<Item = OsString>) -> (Vec<OsString>, bool) {
    let mut args = Vec::new();
    let mut json = false;
    while let Some(argument) = input.next() {
        if argument == "--json" {
            json = true;
            continue;
        }
        let takes_value = matches!(
            argument.to_str(),
            Some(
                "--target"
                    | "--entry"
                    | "--linker-script"
                    | "--link-object"
                    | "-o"
                    | "--exact"
                    | "--seed"
                    | "--cases"
                    | "--case"
            )
        );
        args.push(argument);
        if takes_value {
            args.extend(input.next());
        }
    }
    (args, json)
}

struct Invocation {
    action: Action,
    file: PathBuf,
    freestanding: bool,
    architecture: Architecture,
    link_entry: Option<OsString>,
    linker_script: Option<PathBuf>,
    link_objects: Vec<PathBuf>,
}

enum Action {
    Check,
    Build {
        object: bool,
        output: Option<PathBuf>,
    },
    Run,
    Test(TestOptions),
    Format {
        check: bool,
    },
}

fn parse_args(args: &[OsString]) -> Result<Invocation, Diagnostic> {
    let Some((command, arguments)) = args.split_first() else {
        return Err(usage("missing command"));
    };
    let mut action = match command.to_str() {
        Some("check") => Action::Check,
        Some("build") => Action::Build {
            object: false,
            output: None,
        },
        Some("run") => Action::Run,
        Some("test") => Action::Test(TestOptions::default()),
        Some("fmt") => Action::Format { check: false },
        _ => return Err(usage(format!("unknown command {command:?}"))),
    };
    let mut file = None;
    let mut freestanding = false;
    let mut architecture = None;
    let mut link_entry = None;
    let mut linker_script = None;
    let mut link_objects = Vec::new();
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match (&mut action, argument.to_str()) {
            (Action::Check | Action::Build { .. }, Some("--freestanding")) if !freestanding => {
                freestanding = true;
            }
            (Action::Check | Action::Build { .. }, Some("--target")) if architecture.is_none() => {
                let name = arguments
                    .next()
                    .ok_or_else(|| usage("missing triple after --target"))?;
                architecture = Some(
                    name.to_str()
                        .and_then(Architecture::parse)
                        .ok_or_else(|| usage(format!("unsupported target {name:?}")))?,
                );
            }
            (Action::Test(options), Some("--exact")) if options.exact.is_none() => {
                let name = arguments
                    .next()
                    .and_then(|arg| arg.to_str())
                    .ok_or_else(|| usage("expected a UTF-8 test name after --exact"))?;
                options.exact = Some(name.to_owned());
            }
            (Action::Test(options), Some("--seed")) if options.seed.is_none() => {
                options.seed = Some(parse_test_number(arguments.next(), "--seed", "a u64 seed")?);
            }
            (Action::Test(options), Some("--cases")) if options.count.is_none() => {
                options.count = Some(parse_test_number(
                    arguments.next(),
                    "--cases",
                    "a positive u32 count",
                )?);
            }
            (Action::Test(options), Some("--case")) if options.case.is_none() => {
                options.case = Some(parse_test_number(
                    arguments.next(),
                    "--case",
                    "a u32 case index",
                )?);
            }
            (Action::Format { check }, Some("--check")) if !*check => *check = true,
            (Action::Build { object, .. }, Some("--emit=obj")) if !*object => *object = true,
            (Action::Build { .. }, Some("--entry")) if link_entry.is_none() => {
                link_entry = Some(
                    arguments
                        .next()
                        .filter(|name| {
                            !name.is_empty() && !name.as_encoded_bytes().starts_with(b"-")
                        })
                        .ok_or_else(|| usage("missing symbol after --entry"))?
                        .clone(),
                );
            }
            (Action::Build { .. }, Some("--linker-script")) if linker_script.is_none() => {
                linker_script = Some(
                    arguments
                        .next()
                        .ok_or_else(|| usage("missing path after --linker-script"))?
                        .into(),
                );
            }
            (Action::Build { .. } | Action::Run | Action::Test(_), Some("--link-object")) => {
                let path = arguments
                    .next()
                    .ok_or_else(|| usage("missing object path after --link-object"))?;
                link_objects.push(PathBuf::from(path));
            }
            (Action::Build { output, .. }, Some("-o")) if output.is_none() => {
                *output = Some(
                    arguments
                        .next()
                        .ok_or_else(|| usage("missing output path after -o"))?
                        .into(),
                );
            }
            (_, _) if argument.as_encoded_bytes().starts_with(b"-") => {
                return Err(usage(format!("unexpected option {argument:?}")));
            }
            (_, _) if file.is_none() => file = Some(PathBuf::from(argument)),
            _ => return Err(usage(format!("unexpected argument {argument:?}"))),
        }
    }
    let file = file.ok_or_else(|| usage("missing Fang source file"))?;
    if file.extension().is_none_or(|extension| extension != "fang") {
        return Err(usage("the input file must have a .fang extension"));
    }
    if let Action::Test(options) = &action
        && options.count.is_some()
        && options.case.is_some()
    {
        return Err(usage("`--cases` and `--case` cannot be combined"));
    }
    let architecture = architecture.unwrap_or_default();
    if architecture != Architecture::X86_64 && !freestanding {
        return Err(usage("this target requires `--freestanding`"));
    }
    let object = matches!(action, Action::Build { object: true, .. });
    if link_entry.is_some() && (!freestanding || object) {
        return Err(usage("`--entry` requires a freestanding executable link"));
    }
    if linker_script.is_some() && link_entry.is_none() {
        return Err(usage("`--linker-script` requires `--entry`"));
    }
    if !link_objects.is_empty() && (object || (freestanding && link_entry.is_none())) {
        return Err(usage("`--link-object` requires an executable link"));
    }
    Ok(Invocation {
        action,
        file,
        freestanding,
        architecture,
        link_entry,
        linker_script,
        link_objects,
    })
}

fn execute(command: &Invocation, sources: &mut Sources, json: bool) -> Result<u8, Diagnostic> {
    if let Action::Format { check } = command.action {
        return format_file(&command.file, sources.text(0)?, check);
    }
    let modules = sources.load(!command.freestanding)?;
    let program = frontend::compile(
        sources.joined_text(),
        &modules,
        matches!(command.action, Action::Check | Action::Test(_)),
        command.architecture,
    )?;
    let end = sources.root_end();
    match &command.action {
        Action::Check => Ok(0),
        Action::Format { .. } => unreachable!("formatting stops before semantic checks"),
        Action::Test(options) => run_tests(&program, &command.link_objects, sources, options, json),
        Action::Build { object, output } => {
            let link = if let Some(entry) = &command.link_entry {
                Link::Freestanding {
                    entry,
                    script: command.linker_script.as_deref(),
                }
            } else if *object || command.freestanding {
                Link::Object
            } else {
                Link::Hosted(entry_point(&program.functions, end)?)
            };
            let output = output.clone().unwrap_or_else(|| {
                let mut filename = command.file.file_stem().unwrap().to_owned();
                if matches!(link, Link::Object) {
                    filename.push(".o");
                }
                PathBuf::from(filename)
            });
            if let Ok(destination) = output.canonicalize() {
                if sources.contains_file(&destination) {
                    return Err(usage("the output path would overwrite a source file"));
                }
                if command
                    .link_objects
                    .iter()
                    .any(|path| path.canonicalize().is_ok_and(|input| input == destination))
                {
                    return Err(usage("the output path would overwrite a linked object"));
                }
                if command
                    .linker_script
                    .as_ref()
                    .is_some_and(|path| path.canonicalize().is_ok_and(|input| input == destination))
                {
                    return Err(usage("the output path would overwrite the linker script"));
                }
            }
            let parent = output
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let directory = Scratch::create(parent)?;
            let artifact = build(&program, link, &directory, &command.link_objects)?;
            fs::rename(&artifact, &output).map_err(|error| io_error("write", &output, error))?;
            Ok(0)
        }
        Action::Run => {
            let entry = entry_point(&program.functions, end)?;
            let directory = Scratch::create(&env::temp_dir())?;
            let executable = build(
                &program,
                Link::Hosted(entry),
                &directory,
                &command.link_objects,
            )?;
            let status = launch(&mut Command::new(&executable), json).map_err(|error| {
                Diagnostic::driver(
                    "FNG0105",
                    format!("could not execute Fang program: {error}"),
                    3,
                )
            })?;
            status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .ok_or_else(|| {
                    Diagnostic::driver(
                        "FNG0105",
                        format!("Fang program terminated with {status}"),
                        3,
                    )
                })
        }
    }
}

fn format_file(file: &Path, source: &str, check: bool) -> Result<u8, Diagnostic> {
    let formatted = format::source(source)?;
    if formatted == source {
        return Ok(0);
    }
    if check {
        let mut error = Diagnostic::driver(
            "FNG0107",
            format!("{} requires formatting", file.display()),
            1,
        );
        error.suggestion = Some("Run `fang fmt` on this file to apply formatting.");
        return Err(error);
    }
    let target = file
        .canonicalize()
        .map_err(|error| io_error("open", file, error))?;
    let parent = target.parent().expect("canonical file has a parent");
    let directory = Scratch::create(parent)?;
    let temporary = directory.0.join("formatted.fang");
    let permissions = fs::metadata(&target)
        .map_err(|error| io_error("read", file, error))?
        .permissions();
    fs::write(&temporary, formatted)
        .and_then(|()| fs::set_permissions(&temporary, permissions))
        .map_err(|error| io_error("write", file, error))?;
    let latest = fs::read(&target).map_err(|error| io_error("read", file, error))?;
    if latest != source.as_bytes() {
        return Err(Diagnostic::driver(
            "FNG0107",
            format!("{} changed during formatting", file.display()),
            3,
        ));
    }
    fs::rename(&temporary, target).map_err(|error| io_error("replace", file, error))?;
    Ok(0)
}

#[derive(Default)]
struct TestOptions {
    exact: Option<String>,
    seed: Option<u64>,
    count: Option<NonZeroU32>,
    case: Option<u32>,
}

fn parse_test_number<T: std::str::FromStr>(
    argument: Option<&OsString>,
    option: &str,
    description: &str,
) -> Result<T, Diagnostic> {
    argument
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit()))
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| usage(format!("expected {description} after {option}")))
}

fn property_input(seed: u64, case: u32) -> u64 {
    let input = seed
        .wrapping_add(u64::from(case))
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    let input = (input ^ (input >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let input = (input ^ (input >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    input ^ (input >> 31)
}

fn run_tests(
    program: &ir::ProgramIr<'_>,
    link_objects: &[PathBuf],
    sources: &Sources,
    options: &TestOptions,
    json: bool,
) -> Result<u8, Diagnostic> {
    let tests: Vec<_> = program
        .functions
        .iter()
        .filter(|function| function.test_name.is_some())
        .enumerate()
        .filter(|(_, function)| {
            options
                .exact
                .as_ref()
                .is_none_or(|name| function.test_name.as_ref() == Some(name))
                && (options.case.is_none() || !function.parameter_types.is_empty())
        })
        .collect();
    if tests.is_empty() {
        if options.exact.is_some() || options.case.is_some() {
            return Err(Diagnostic::driver(
                "FNG0106",
                "no tests match the requested selection",
                1,
            ));
        }
        println!("No tests found");
        return Ok(0);
    }
    let directory = Scratch::create(&env::temp_dir())?;
    let executable = build(
        program,
        Link::Hosted(llvm::Entry::Tests),
        &directory,
        link_objects,
    )?;
    let seed = options.seed.unwrap_or_default();
    let count = options.count.map_or(64, NonZeroU32::get);
    let mut failures = Vec::new();
    for &(index, function) in &tests {
        let name = function.test_name.as_deref().expect("selected test");
        let property = !function.parameter_types.is_empty();
        let cases = if let Some(case) = options.case {
            case..=case
        } else if property {
            0..=count - 1
        } else {
            0..=0
        };
        let expected = u64::from(*cases.end()) - u64::from(*cases.start()) + 1;
        let mut failed = false;
        for case in cases {
            let input = if property {
                property_input(seed, case)
            } else {
                0
            };
            let mut child = Command::new(&executable);
            child.arg(index.to_string()).arg(input.to_string());
            let status = launch(&mut child, json).map_err(|error| {
                Diagnostic::driver(
                    "FNG0105",
                    format!("could not execute Fang test {name:?}: {error}"),
                    3,
                )
            })?;
            if !status.success() {
                failed = true;
                let label = if property {
                    format!("property test {name:?} case {case} with seed {seed} and input {input}")
                } else {
                    format!("test {name:?}")
                };
                println!("{label} failed ({status})");
                failures.push((
                    function.name_span,
                    Diagnostic::source(
                        "FNG0106",
                        format!("{label} terminated with {status}"),
                        function.name_span,
                    ),
                ));
                break;
            }
        }
        if !failed {
            if property {
                println!("property test {name:?} passed ({expected} cases, seed {seed})");
            } else {
                println!("test {name:?} passed");
            }
        }
    }
    if failures.is_empty() {
        println!("{} tests passed", tests.len());
        return Ok(0);
    }
    failures.sort_by_key(|(span, _)| {
        sources
            .location(*span)
            .map(|(file, _, span)| (file, span.start))
    });
    println!(
        "{} passed, {} failed",
        tests.len() - failures.len(),
        failures.len()
    );
    for (_, error) in failures {
        let _ = report(error, Some(sources), json);
    }
    Ok(1)
}

fn launch(child: &mut Command, json: bool) -> io::Result<ExitStatus> {
    use std::io::Write as _;
    if json {
        // Keep compiler diagnostics on stderr even when foreign code writes to
        // the child program's stderr.
        let output = child.stderr(Stdio::piped()).spawn()?.wait_with_output()?;
        io::stdout().write_all(&output.stderr)?;
        Ok(output.status)
    } else {
        child.status()
    }
}

fn entry_point(functions: &[FunctionIr<'_>], end: usize) -> Result<llvm::Entry, Diagnostic> {
    let function = functions
        .iter()
        .find(|function| {
            function.module == 0 && function.name == "main" && function.foreign.is_none()
        })
        .ok_or_else(|| {
            Diagnostic::source(
                "FNG0008",
                "an executable requires a main function",
                Span { start: end, end },
            )
        })?;
    if function.unsafe_to_call {
        return Err(Diagnostic::source(
            "FNG0015",
            "a hosted main cannot require an unsafe caller contract",
            function.name_span,
        ));
    }
    if !function.parameter_types.is_empty() {
        return Err(Diagnostic::source(
            "FNG0015",
            "an executable main must take no parameters",
            function.name_span,
        ));
    }
    match function.return_type {
        Type::Unit => Ok(llvm::Entry::Unit),
        Type::I32 => Ok(llvm::Entry::I32),
        _ => Err(Diagnostic::source(
            "FNG0015",
            "an executable main must return unit or i32",
            function.name_span,
        )),
    }
}

enum Link<'a> {
    Object,
    Hosted(llvm::Entry),
    Freestanding {
        entry: &'a OsStr,
        script: Option<&'a Path>,
    },
}

fn build(
    program: &ir::ProgramIr<'_>,
    link: Link<'_>,
    directory: &Scratch,
    link_objects: &[PathBuf],
) -> Result<PathBuf, Diagnostic> {
    let object = directory.0.join("program.o");
    let startup = match link {
        Link::Hosted(entry) => Some(entry),
        _ => None,
    };
    let bytes = llvm::object(program, startup, link_objects.is_empty())
        .map_err(|error| Diagnostic::driver("FNG0103", error, 3))?;
    fs::write(&object, bytes).map_err(|error| io_error("write", &object, error))?;
    if matches!(link, Link::Object) {
        return Ok(object);
    }

    let executable = directory.0.join("program");
    let linker = env::var_os("FANG_LLD").unwrap_or_else(|| "ld.lld".into());
    let extra = link_objects
        .iter()
        .map(|path| {
            path.canonicalize()
                .map_err(|error| io_error("open", path, error))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut command = Command::new(linker);
    command.args([
        "-m",
        program.architecture.target().linker_emulation,
        "-static",
        "--gc-sections",
        "-z",
        "noexecstack",
    ]);
    match link {
        Link::Object => unreachable!(),
        Link::Hosted(_) => {
            command.arg("--entry=_start");
        }
        Link::Freestanding { entry, script } => {
            let mut entry_option = OsString::from("--entry=");
            entry_option.push(entry);
            command.arg(entry_option).arg("--fatal-warnings");
            if let Some(path) = script {
                let script = path
                    .canonicalize()
                    .map_err(|error| io_error("open", path, error))?;
                command.arg("--script").arg(script);
            }
        }
    }
    let result = command
        .arg("-o")
        .arg(&executable)
        .arg(object)
        .args(extra)
        .output()
        .map_err(|error| Diagnostic::driver("FNG0104", format!("could not run LLD: {error}"), 3))?;
    if !result.status.success() {
        let details = String::from_utf8_lossy(&result.stderr);
        return Err(Diagnostic::driver(
            "FNG0104",
            format!("LLD failed ({}): {}", result.status, details.trim_end()),
            1,
        ));
    }
    Ok(executable)
}

struct Scratch(PathBuf);

impl Scratch {
    fn create(parent: &Path) -> Result<Self, Diagnostic> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        // Canonical paths also keep an LLD input path from being read as an option.
        let parent = parent
            .canonicalize()
            .map_err(|error| io_error("open", parent, error))?;
        loop {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".fang-{}-{sequence}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error("create", &path, error)),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn usage(message: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::driver("FNG0101", format!("{message}\n{USAGE}"), 2)
}

fn io_error(action: &str, path: &Path, error: io::Error) -> Diagnostic {
    Diagnostic::driver(
        "FNG0102",
        format!("could not {action} {}: {error}", path.display()),
        3,
    )
}

fn report(error: Diagnostic, source: Option<&Sources>, json: bool) -> ExitCode {
    eprintln!("{}", error.render(|span| source?.location(span), json));
    ExitCode::from(error.exit)
}
