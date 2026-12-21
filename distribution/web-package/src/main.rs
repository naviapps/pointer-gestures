use pointer_gestures_web_packaging::{
    Result, VerifiedFiles, compare_provenance, inspect_files, inventory,
};
use serde::Serialize;
use serde_json::value::RawValue;
use std::{
    env,
    ffi::OsString,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
mod acceptance;
#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
mod consumer;

const USAGE: &str = concat!(
    "Usage: pointer-gestures-web-packaging inventory DIRECTORY | ",
    "verify DIRECTORY ",
    "[SOURCE_REVISION_OR_DASH [PROVENANCE_SHA256_OR_DASH]] | ",
    "compare FIRST_DIRECTORY SECOND_DIRECTORY"
);

#[derive(Serialize)]
struct Report<'a> {
    provenance: &'a RawValue,
    summary: Summary<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary<'a> {
    source_revision: &'a str,
    provenance_sha256: &'a str,
    file_count: usize,
}

impl<'a> Report<'a> {
    fn new(verified: &'a VerifiedFiles) -> Result<Self> {
        Ok(Self {
            provenance: serde_json::from_slice(&verified.provenance)?,
            summary: Summary {
                source_revision: &verified.source_revision,
                provenance_sha256: &verified.provenance_sha256,
                file_count: verified.file_count,
            },
        })
    }
}

fn optional_pin(pin: Option<&OsString>) -> Result<Option<&str>> {
    match pin {
        None => Ok(None),
        Some(pin) if pin == "-" => Ok(None),
        Some(pin) => pin.to_str().map(Some).ok_or_else(|| USAGE.into()),
    }
}

fn run() -> Result<()> {
    let arguments = env::args_os().skip(1).collect::<Vec<_>>();
    #[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "producer"))]
    if let Some((command, options)) = arguments.split_first() {
        match command.to_str() {
            Some("build") => return acceptance::build(options),
            Some("consumer") => return acceptance::consumer(options),
            Some("browser") => return acceptance::browser(options),
            Some("reproduce") => return acceptance::reproduce(options),
            _ => {}
        }
    }
    let [command, directory, pins @ ..] = arguments.as_slice() else {
        return Err(USAGE.into());
    };
    let directory = Path::new(directory);
    let mut stdout = io::stdout().lock();
    match command.to_str() {
        Some("inventory") if pins.is_empty() => {
            serde_json::to_writer(&mut stdout, &inventory(directory)?)?;
        }
        Some("compare") if pins.len() == 1 => {
            serde_json::to_writer(
                &mut stdout,
                &compare_provenance(directory, Path::new(&pins[0]))?,
            )?;
        }
        Some("verify") if pins.len() <= 2 => {
            let verified = inspect_files(
                directory,
                optional_pin(pins.first())?,
                optional_pin(pins.get(1))?,
                |_| false,
            )?;
            serde_json::to_writer(&mut stdout, &Report::new(&verified)?)?;
        }
        _ => return Err(USAGE.into()),
    }
    stdout.write_all(b"\n")?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Web SDK: {error}");
            ExitCode::FAILURE
        }
    }
}
