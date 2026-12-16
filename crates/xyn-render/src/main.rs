mod export;

use std::{
    env,
    error::Error,
    ffi::OsString,
    io::{self, Write},
    ops::Range,
    path::PathBuf,
    process::ExitCode,
};

use xyn_media::WavEncoding;
use xyn_render::compare::{self, Profile};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Options {
    plan: PathBuf,
    output: PathBuf,
    encoding: WavEncoding,
    rate: Option<u32>,
    allow_clip: bool,
    selection: ExportSelection,
}

#[derive(Default)]
struct ExportSelection {
    range: Option<Range<usize>>,
    tail: bool,
    tail_threshold_db: Option<f32>,
    tail_hold: Option<usize>,
    tail_max: Option<usize>,
    stems: Vec<String>,
}

const USAGE: &str = "Usage: xyn-render plan.json out.wav [--format 16|24|32] [--rate HZ] [--allow-clip]\n\
    [--range START:END] [--tail cut|until-silent] [--tail-threshold-db DB]\n\
    [--tail-hold-frames N] [--tail-max-frames N] [--stems ID,ID,...] [--stem ID]\n\
    With --stems, use a bundle directory as the output.";

fn argument(value: Option<OsString>) -> Result<String> {
    value
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| "expected a text option value".into())
}

fn options(mut args: impl Iterator<Item = OsString>) -> Result<Options> {
    let plan = args.next().ok_or(USAGE)?.into();
    let output = args.next().ok_or(USAGE)?.into();
    let mut options = Options {
        plan,
        output,
        encoding: WavEncoding::Int24,
        rate: None,
        allow_clip: false,
        selection: ExportSelection::default(),
    };
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--format") => {
                options.encoding = match argument(args.next())?.as_str() {
                    "16" => WavEncoding::Int16,
                    "24" => WavEncoding::Int24,
                    "32" => WavEncoding::Float32,
                    _ => return Err("WAV format must be 16, 24 or 32 (float)".into()),
                }
            }
            Some("--rate") => options.rate = Some(argument(args.next())?.parse()?),
            Some("--allow-clip") => options.allow_clip = true,
            Some("--range") => {
                let span = argument(args.next())?;
                let (start, end) = span.split_once(':').ok_or("range must be START:END")?;
                options.selection.range = Some(start.parse()?..end.parse()?);
            }
            Some("--tail") => {
                options.selection.tail = match argument(args.next())?.as_str() {
                    "cut" => false,
                    "until-silent" => true,
                    _ => return Err("tail must be cut or until-silent".into()),
                };
            }
            Some("--tail-threshold-db") => {
                options.selection.tail_threshold_db = Some(argument(args.next())?.parse()?)
            }
            Some("--tail-hold-frames") => {
                options.selection.tail_hold = Some(argument(args.next())?.parse()?)
            }
            Some("--tail-max-frames") => {
                options.selection.tail_max = Some(argument(args.next())?.parse()?)
            }
            Some("--stem") => options.selection.stems.push(argument(args.next())?),
            Some("--stems") => {
                let list = argument(args.next())?;
                if list.split(',').any(str::is_empty) {
                    return Err("stems must list nonempty track or bus IDs".into());
                }
                options
                    .selection
                    .stems
                    .extend(list.split(',').map(str::to_owned));
            }
            _ => return Err(format!("unknown option {flag:?}").into()),
        }
    }
    Ok(options)
}

const COMPARE_USAGE: &str = "Usage: xyn-render compare REFERENCE CANDIDATE [--profile bit-exact|float|resampled] [--max-offset-frames N]";

fn run_compare(mut args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let reference = args.next().ok_or(COMPARE_USAGE)?;
    if reference == "--help" || reference == "-h" {
        println!("{COMPARE_USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let candidate = args.next().ok_or(COMPARE_USAGE)?;
    let mut options = compare::Options::default();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--profile") => {
                options.profile = match argument(args.next())?.as_str() {
                    "bit-exact" => Profile::BitExact,
                    "float" => Profile::Float,
                    "resampled" => Profile::Resampled,
                    _ => return Err(COMPARE_USAGE.into()),
                };
            }
            Some("--max-offset-frames") => {
                options.max_offset_frames = argument(args.next())?.parse()?
            }
            _ => return Err(COMPARE_USAGE.into()),
        }
    }
    let report =
        compare::compare_files(PathBuf::from(reference), PathBuf::from(candidate), options)?;
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &report)?;
    writeln!(out)?;
    Ok(if report.within_tolerance {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn main() -> ExitCode {
    let tokens: Vec<_> = env::args_os().skip(1).collect();
    let mut args = tokens.iter().cloned().peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{USAGE}\n{COMPARE_USAGE}");
        return ExitCode::SUCCESS;
    }
    let compare_command = match tokens.as_slice() {
        [verb, flag, ..] if verb == "compare" && (flag == "--help" || flag == "-h") => true,
        [verb, _, candidate, ..] if verb == "compare" => {
            !candidate.as_encoded_bytes().starts_with(b"-")
        }
        _ => false,
    };
    if compare_command {
        args.next();
        return match run_compare(args) {
            Ok(status) => status,
            Err(error) => {
                eprintln!("xyn-render compare: {error}");
                ExitCode::from(2)
            }
        };
    }
    match options(args).and_then(export::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xyn-render: {error}");
            ExitCode::FAILURE
        }
    }
}
