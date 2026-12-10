//! Linux scanner sandbox protocol. A single-threaded launcher starts a trusted
//! namespace init, which reaps the configured worker and any adopted children.

mod process_isolation;

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{IntoRawFd, OwnedFd, RawFd},
        unix::{
            fs::MetadataExt,
            net::UnixStream,
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, ExitStatus, Stdio},
};

use landlock::{
    ABI, Access, AccessFs, LandlockStatus, PathBeneath, PathFd, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetStatus,
};
use rustix::{
    fs::{FileType, Mode, OFlags, fstat, openat},
    process::{Resource, Rlimit, geteuid, getrlimit, setrlimit},
};
use serde::{Deserialize, Serialize};

use crate::{Failure, discovery::open_directory, valid_path};

pub(crate) const PREFIX: &[u8] = b"xyn-sandbox-v3 ";
pub(crate) const MAX_REPORT_BYTES: usize = 768;
const LAUNCH: &str = "--xyn-sandbox-v3";
const EXEC_ERROR: u8 = b'E';
const WORKER_STATUS: u8 = b'S';
pub use process_isolation::ProcessIsolation;

// Carry a private launcher channel as fd 0. The launcher transfers it to a
// CLOEXEC descriptor, then gives the scanner ordinary null stdin.
pub(crate) fn spawn(mut command: Command) -> Result<(Child, UnixStream), Failure> {
    let start_error = |error: io::Error| Failure::StartChild(error.kind());
    let (reader, writer) = UnixStream::pair().map_err(start_error)?;
    reader.set_nonblocking(true).map_err(start_error)?;
    let child = command
        .stdin(Stdio::from(OwnedFd::from(writer)))
        .spawn()
        .map_err(start_error)?;
    Ok((child, reader))
}

// O(1). Authorize the same launcher only after it announces this protocol.
pub(crate) fn authorize(mut channel: &UnixStream) -> Result<bool, Failure> {
    let mut version = [0];
    match channel.read(&mut version) {
        Ok(1) if version == [3] => {
            channel
                .write_all(&[3])
                .map_err(|e| Failure::ProcessIo(e.kind()))?;
            Ok(true)
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(false)
        }
        // The launcher may close its socket before publishing its setup error.
        // The supervisor classifies missing authorization after reaping it.
        Ok(0) => Ok(false),
        _ => Err(Failure::SandboxSetup),
    }
}

fn handshake() -> io::Result<()> {
    let mut channel = File::from(rustix::io::fcntl_dupfd_cloexec(io::stdin(), 3)?);
    channel.write_all(&[3])?;
    let mut version = [0];
    channel.read_exact(&mut version)?;
    if version != [3] {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

// O(1). Only the launcher and reaper can write here. An exec errno precedes
// the reaper's wait status, which is available even if exec failed.
pub(crate) fn worker_status(mut reader: &UnixStream) -> Result<(ExitStatus, Option<i32>), Failure> {
    let mut read = || {
        let mut record = [0; 5];
        reader
            .read_exact(&mut record)
            .map_err(|_| Failure::SandboxSetup)?;
        Ok((
            record[0],
            i32::from_ne_bytes(record[1..].try_into().unwrap()),
        ))
    };
    match read()? {
        (WORKER_STATUS, raw) => Ok((ExitStatus::from_raw(raw), None)),
        (EXEC_ERROR, errno) => match read()? {
            (WORKER_STATUS, raw) => Ok((ExitStatus::from_raw(raw), Some(errno))),
            _ => Err(Failure::SandboxSetup),
        },
        _ => Err(Failure::SandboxSetup),
    }
}

fn send_control(mut control: File, kind: u8, value: i32) -> io::Result<()> {
    let mut record = [kind; 5];
    record[1..].copy_from_slice(&value.to_ne_bytes());
    control.write_all(&record)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLimits {
    pub address_space_bytes: u64,
    pub cpu_seconds: u64,
    pub open_files: u64,
    pub file_size_bytes: u64,
    pub processes: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            address_space_bytes: 2 * 1024 * 1024 * 1024,
            cpu_seconds: 5,
            open_files: 64,
            file_size_bytes: 32 * 1024 * 1024,
            processes: 32,
        }
    }
}

impl ResourceLimits {
    fn as_values(self) -> [u64; 5] {
        [
            self.address_space_bytes,
            self.cpu_seconds,
            self.open_files,
            self.file_size_bytes,
            self.processes,
        ]
    }

    fn valid(self) -> bool {
        self.as_values()
            .iter()
            .all(|&limit| limit > 0 && limit != u64::MAX)
            && self.open_files >= 3
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Trusted installed xyn-scan-sandbox executable.
    pub launcher: PathBuf,
    pub resources: ResourceLimits,
    /// Trusted read/execute paths for the loader and library closure.
    pub library_paths: Vec<PathBuf>,
}

impl Config {
    /// Construct a policy for conventional Linux library locations.
    pub fn system(launcher: PathBuf) -> Self {
        let library_paths = [
            "/lib",
            "/lib64",
            "/usr/lib",
            "/usr/lib64",
            "/etc/ld.so.cache",
        ]
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect();
        Self {
            launcher,
            resources: ResourceLimits::default(),
            library_paths,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        valid_path(&self.launcher)
            && self.resources.valid()
            && self.library_paths.len() <= 128
            && self.library_paths.iter().all(|path| valid_path(path))
    }

    pub(crate) fn command(
        &self,
        scanner: &Path,
        plugin: Option<&Path>,
        args: &[OsString],
        work: &Path,
    ) -> Command {
        let mut command = Command::new(&self.launcher);
        command
            .env_clear()
            .current_dir(work)
            .arg(LAUNCH)
            .args(self.resources.as_values().map(|value| value.to_string()))
            .arg(scanner)
            .arg(plugin.map_or(OsStr::new(""), Path::as_os_str))
            .args(&self.library_paths)
            .arg("--")
            .args(args);
        command
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Enforcement {
    #[default]
    Unverified,
    Applied,
    Partial,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Arguments,
    Paths,
    Descriptors,
    NoNewPrivileges,
    CoreDumps,
    Resources,
    Filesystem,
    ProcessIsolation,
    Seccomp,
    Protocol,
}

/// Applied soft/hard limits, in the units of ResourceLimits. Earlier platform hard
/// limits can be lower than requested.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedLimits {
    pub address_space_bytes: Option<u64>,
    pub cpu_seconds: Option<u64>,
    pub open_files: Option<u64>,
    pub file_size_bytes: Option<u64>,
    pub processes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    #[serde(default)]
    pub process_isolation: ProcessIsolation,
    pub filesystem: Enforcement,
    pub landlock_abi: Option<i32>,
    pub network: Enforcement,
    pub no_new_privileges: bool,
    pub descriptors_closed: bool,
    pub environment_scrubbed: bool,
    pub private_working_directory: bool,
    pub core_dumps_disabled: bool,
    /// Linux exempts privileged callers from RLIMIT_NPROC.
    pub process_limit_enforced: bool,
    pub resources: AppliedLimits,
    pub setup_error: Option<Stage>,
}

struct Launch {
    scanner: PathBuf,
    plugin: Option<PathBuf>,
    args: Vec<OsString>,
    libraries: Vec<PathBuf>,
    work: PathBuf,
    resources: ResourceLimits,
}

impl Launch {
    fn read(mut args: impl Iterator<Item = OsString>) -> Result<Self, Stage> {
        let mut next = || {
            args.next()
                .and_then(|value| value.to_str()?.parse::<u64>().ok())
                .ok_or(Stage::Arguments)
        };
        let resources = ResourceLimits {
            address_space_bytes: next()?,
            cpu_seconds: next()?,
            open_files: next()?,
            file_size_bytes: next()?,
            processes: next()?,
        };
        let scanner: PathBuf = args.next().ok_or(Stage::Arguments)?.into();
        let plugin = args.next().ok_or(Stage::Arguments)?;
        let plugin = (!plugin.is_empty()).then(|| PathBuf::from(plugin));
        let mut libraries = Vec::new();
        loop {
            let value = args.next().ok_or(Stage::Arguments)?;
            if value == "--" {
                break;
            }
            libraries.push(PathBuf::from(value));
        }
        let args = args.collect();
        if !resources.valid()
            || !valid_path(&scanner)
            || plugin.as_deref().is_some_and(|path| !valid_path(path))
            || libraries.len() > 128
            || !libraries.iter().all(|path| valid_path(path))
        {
            return Err(Stage::Arguments);
        }
        let work = std::env::current_dir().map_err(|_| Stage::Paths)?;
        let metadata = fs::metadata(&work).map_err(|_| Stage::Paths)?;
        if !metadata.is_dir()
            || metadata.mode() & 0o077 != 0
            || metadata.uid() != geteuid().as_raw()
        {
            return Err(Stage::Paths);
        }
        // The configured scanner is trusted. Canonicalizing it lets Landlock grant
        // execute access to the target even if its installation exposes a symlink.
        let scanner = scanner.canonicalize().map_err(|_| Stage::Paths)?;
        Ok(Self {
            scanner,
            plugin,
            args,
            libraries,
            work,
            resources,
        })
    }

    fn confine(&self, report: &mut Report) -> Result<(), Stage> {
        rustix::thread::set_no_new_privs(true).map_err(|_| Stage::NoNewPrivileges)?;
        report.no_new_privileges = true;
        set_cap(Resource::Core, 0).map_err(|_| Stage::CoreDumps)?;
        report.core_dumps_disabled = true;

        // Pin paths and prepare kernel policies before lowering descriptor and
        // address-space limits. The loaded scanner inherits all resulting limits.
        report.network = Enforcement::Unavailable;
        install_seccomp()?;
        report.network = Enforcement::Applied;
        (report.filesystem, report.landlock_abi) =
            filesystem(self).map_err(|_| Stage::Filesystem)?;
        let caps = self.resources;
        let limit = |resource, value| {
            set_cap(resource, value)
                .map(Some)
                .map_err(|_| Stage::Resources)
        };
        report.resources.address_space_bytes = limit(Resource::As, caps.address_space_bytes)?;
        report.resources.cpu_seconds = limit(Resource::Cpu, caps.cpu_seconds)?;
        report.resources.open_files = limit(Resource::Nofile, caps.open_files)?;
        report.resources.file_size_bytes = limit(Resource::Fsize, caps.file_size_bytes)?;
        report.resources.processes = limit(Resource::Nproc, caps.processes)?;
        report.process_limit_enforced = !geteuid().is_root();
        Ok(())
    }
}

fn set_cap(resource: Resource, limit: u64) -> rustix::io::Result<u64> {
    let inherited = getrlimit(resource);
    let limit = limit
        .min(inherited.maximum.unwrap_or(u64::MAX))
        .min(inherited.current.unwrap_or(u64::MAX));
    setrlimit(
        resource,
        Rlimit {
            current: Some(limit),
            maximum: Some(limit),
        },
    )?;
    Ok(limit)
}

fn close_inherited() -> io::Result<()> {
    // The launcher has not acquired any Rust-owned descriptors other than this
    // iterator, which is dropped before closing the inherited descriptor numbers.
    let mut fds = Vec::new();
    for entry in fs::read_dir("/proc/self/fd")? {
        if let Ok(number) = entry?.file_name().to_string_lossy().parse::<RawFd>()
            && number > 2
        {
            fds.push(number);
        }
    }
    for fd in fds {
        struct InheritedFd(RawFd);
        impl IntoRawFd for InheritedFd {
            fn into_raw_fd(self) -> RawFd {
                self.0
            }
        }
        match nix::unistd::close(InheritedFd(fd)) {
            Ok(()) | Err(nix::errno::Errno::EBADF) => {}
            Err(error) => return Err(io::Error::from_raw_os_error(error as i32)),
        }
    }
    Ok(())
}

fn install_seccomp() -> Result<(), Stage> {
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|_| Stage::Seccomp)?;
    let calls = [
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_io_uring_setup,
        libc::SYS_pidfd_getfd,
        libc::SYS_setpgid,
        libc::SYS_setsid,
        libc::SYS_unshare,
        libc::SYS_setns,
    ];
    let mut rules = calls
        .into_iter()
        .map(|number| (number, Vec::new()))
        .collect::<std::collections::BTreeMap<_, _>>();
    #[cfg(target_arch = "x86_64")]
    rules.extend(
        calls
            .into_iter()
            .map(|number| (number | 0x40000000, Vec::new())),
    );
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        arch,
    )
    .map_err(|_| Stage::Seccomp)?;
    let program: BpfProgram = filter.try_into().map_err(|_| Stage::Seccomp)?;
    seccompiler::apply_filter(&program).map_err(|_| Stage::Seccomp)
}

fn plugin_rule(path: &Path) -> io::Result<(OwnedFd, bool)> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = open_directory(parent)?;
    let file = openat(
        &dir,
        name,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    match FileType::from_raw_mode(fstat(&file)?.st_mode) {
        FileType::Directory => Ok((file, true)),
        FileType::RegularFile => {
            if let Some(bundle) = parent
                .ancestors()
                .find(|part| part.extension().is_some_and(|ext| ext == "vst3"))
            {
                return Ok((open_directory(bundle)?, true));
            }
            Ok((file, false))
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn filesystem(launch: &Launch) -> Result<(Enforcement, Option<i32>), Box<dyn std::error::Error>> {
    // Ruleset::default probes the kernel's ABI before preparing the rules. ABI 3
    // includes truncation control. Older ABIs report a partial policy.
    let abi = ABI::V3;
    let all = AccessFs::from_all(abi);
    let readable = AccessFs::ReadFile | AccessFs::ReadDir;
    let rules = Ruleset::default().handle_access(all)?.create()?;
    let mut rules = rules
        .add_rule(PathBeneath::new(
            PathFd::new(&launch.scanner)?,
            AccessFs::ReadFile | AccessFs::Execute,
        ))?
        .add_rule(PathBeneath::new(
            PathFd::new(&launch.work)?,
            all & !AccessFs::Execute,
        ))?;
    if let Some(plugin) = &launch.plugin {
        let (plugin, directory) = plugin_rule(plugin)?;
        let access = if directory {
            readable
        } else {
            AccessFs::ReadFile.into()
        };
        rules = rules.add_rule(PathBeneath::new(plugin, access))?;
    }
    for path in &launch.libraries {
        let mut access = AccessFs::ReadFile | AccessFs::Execute;
        if fs::metadata(path)?.is_dir() {
            access |= AccessFs::ReadDir;
        }
        rules = rules.add_rule(PathBeneath::new(PathFd::new(path)?, access))?;
    }
    let status = rules.restrict_self()?;
    let version = match status.landlock {
        LandlockStatus::Available {
            effective_abi,
            kernel_abi,
        } => Some(kernel_abi.unwrap_or(effective_abi as i32)),
        LandlockStatus::NotEnabled | LandlockStatus::NotImplemented => None,
    };
    let enforcement = match status.ruleset {
        RulesetStatus::FullyEnforced => Enforcement::Applied,
        RulesetStatus::PartiallyEnforced => Enforcement::Partial,
        RulesetStatus::NotEnforced => Enforcement::Unavailable,
    };
    Ok((enforcement, version))
}

// The first stderr line is written by the trusted launcher before scanner exec.
fn send_report(report: &Report) -> io::Result<()> {
    let bytes = serde_json::to_vec(report)?;
    if bytes.len() + PREFIX.len() + 1 > MAX_REPORT_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut stderr = io::stderr().lock();
    stderr.write_all(PREFIX)?;
    stderr.write_all(&bytes)?;
    stderr.write_all(b"\n")?;
    stderr.flush()
}

fn setup_failed(mut report: Report, stage: Stage) -> ExitCode {
    report.setup_error = Some(stage);
    let _ = send_report(&report);
    ExitCode::from(125)
}

fn launch_worker(launch: Launch, mut report: Report) -> ExitCode {
    let prepared = (|| {
        let control = rustix::io::fcntl_dupfd_cloexec(io::stdin(), 3)
            .map(File::from)
            .map_err(|_| Stage::Descriptors)?;
        let null = File::open("/dev/null").map_err(|_| Stage::Descriptors)?;
        launch.confine(&mut report)?;
        Ok((control, null))
    })();
    let (control, null) = match prepared {
        Ok(prepared) => prepared,
        Err(stage) => return setup_failed(report, stage),
    };
    if send_report(&report).is_err() {
        return ExitCode::from(125);
    }
    let error = Command::new(launch.scanner)
        .args(launch.args)
        .stdin(Stdio::from(null))
        .env_clear()
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("TMPDIR", ".")
        .exec();
    let errno = error.raw_os_error().unwrap_or(libc::EIO);
    let _ = send_control(control, EXEC_ERROR, errno);
    ExitCode::from(126)
}

/// Entrypoint for the bundled xyn-scan-sandbox executable. The scanner launcher
/// parses O(argument bytes) and closes O(inherited descriptors) before setup.
#[doc(hidden)]
pub fn launcher_main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let mut report = Report {
        environment_scrubbed: std::env::vars_os().next().is_none(),
        ..Report::default()
    };
    if args
        .peek()
        .is_some_and(|arg| arg == process_isolation::INIT)
    {
        args.next();
        return process_isolation::reap(args, report);
    }
    let is_worker = args
        .peek()
        .is_some_and(|arg| arg == process_isolation::WORKER);
    if is_worker {
        args.next();
        if rustix::process::getppid() != Some(rustix::process::Pid::INIT) {
            return process_isolation::failed(report, libc::EINVAL);
        }
        report.process_isolation = ProcessIsolation::Applied;
    } else if !args.next().is_some_and(|arg| arg == LAUNCH) {
        return setup_failed(report, Stage::Arguments);
    }
    let args: Vec<_> = args.collect();
    let launch = match Launch::read(args.iter().cloned()) {
        Ok(launch) => launch,
        Err(stage) => return setup_failed(report, stage),
    };
    report.private_working_directory = true;
    if close_inherited().is_err() {
        return setup_failed(report, Stage::Descriptors);
    }
    report.descriptors_closed = true;
    if is_worker {
        return launch_worker(launch, report);
    }
    if handshake().is_err() {
        return setup_failed(report, Stage::Protocol);
    }
    match process_isolation::start(&args) {
        Ok(exit) => exit,
        Err(isolation) => {
            report.process_isolation = isolation;
            setup_failed(report, Stage::ProcessIsolation)
        }
    }
}
