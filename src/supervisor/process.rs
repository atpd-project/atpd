use super::SupervisorError;
use crate::config::ResolvedCore;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

pub fn service_args_custom_config_path(value: &str) -> Result<Option<String>, SupervisorError> {
    if value.contains('\'') || value.contains('"') || value.contains('\\') {
        return Err(SupervisorError::ConfigValidationFailed(
            "SERVICE_ARGS does not support shell quoting or escaping".to_string(),
        ));
    }

    let mut custom = None;
    let mut expect_next = false;
    for token in value.split_ascii_whitespace() {
        if expect_next {
            custom = Some(token.to_string());
            expect_next = false;
            continue;
        }
        if token == "-c" || token == "-C" || token == "--config" {
            expect_next = true;
            if custom.is_none() {
                custom = Some(String::new());
            }
        } else if let Some(path) = token.strip_prefix("--config=") {
            if !path.is_empty() {
                custom = Some(path.to_string());
            }
        }
    }

    // A bare trailing `-c` stays Some(""): it still suppresses the default -c.
    Ok(custom)
}

pub fn service_args_have_custom_config(value: &str) -> Result<bool, SupervisorError> {
    Ok(service_args_custom_config_path(value)?.is_some())
}

pub fn build_service_args_for_core(
    core: ResolvedCore,
    bin_path: &str,
    work_dir: &str,
    conf_path: &str,
    service_args: &str,
) -> Result<Vec<String>, SupervisorError> {
    let has_custom_c = service_args_have_custom_config(service_args)?;

    let mut args = Vec::with_capacity(30);
    args.push(bin_path.to_string());
    // Both cores share the sing-box CLI shape: `<bin> run -D <work> -c <conf>`.
    // (Pre-rename honk-core took only `-c`; a legacy binary that rejects
    // `run` fails preflight visibly instead of starting half-configured.)
    let _ = core;
    args.push("run".to_string());
    if !work_dir.is_empty() {
        args.push("-D".to_string());
        args.push(work_dir.to_string());
    }

    if !has_custom_c && !conf_path.is_empty() {
        args.push("-c".to_string());
        args.push(conf_path.to_string());
    }

    if !service_args.is_empty() {
        for token in service_args.split_ascii_whitespace() {
            if args.len() < 28 {
                args.push(token.to_string());
            }
        }
    }

    Ok(args)
}

#[cfg(test)]
pub fn build_service_args(
    bin_path: &str,
    work_dir: &str,
    conf_path: &str,
    service_args: &str,
) -> Result<Vec<String>, SupervisorError> {
    build_service_args_for_core(
        ResolvedCore::SingBox,
        bin_path,
        work_dir,
        conf_path,
        service_args,
    )
}

pub fn parse_service_env(env_str: &str) -> Result<Vec<(String, String)>, SupervisorError> {
    let trimmed = env_str.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let mut env_pairs = Vec::new();
    for token in trimmed.split_ascii_whitespace() {
        let eq_pos = match token.find('=') {
            Some(pos) if pos > 0 => pos,
            _ => {
                return Err(SupervisorError::ConfigValidationFailed(format!(
                    "invalid SERVICE_ENV token '{}' (expected KEY=VALUE)",
                    token
                )));
            }
        };

        let key = &token[..eq_pos];
        let val = &token[eq_pos + 1..];

        let mut chars = key.chars();
        let first = chars.next().unwrap_or('\0');
        if !first.is_ascii_alphabetic() && first != '_' {
            return Err(SupervisorError::ConfigValidationFailed(format!(
                "invalid SERVICE_ENV key in token '{}'",
                token
            )));
        }

        for c in chars {
            if !c.is_ascii_alphanumeric() && c != '_' {
                return Err(SupervisorError::ConfigValidationFailed(format!(
                    "invalid SERVICE_ENV key in token '{}'",
                    token
                )));
            }
        }

        env_pairs.push((key.to_string(), val.to_string()));
    }

    Ok(env_pairs)
}

pub fn open_regular_file(path: &Path, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
    let oflags = rustix::fs::OFlags::from_bits_retain(flags as u32)
        | rustix::fs::OFlags::NOFOLLOW
        | rustix::fs::OFlags::CLOEXEC;
    let file_mode = rustix::fs::Mode::from_raw_mode(mode as _);
    let fd = rustix::fs::openat(rustix::fs::CWD, path, oflags, file_mode)?;
    let st = rustix::fs::fstat(&fd)?;
    if (st.st_mode as libc::mode_t & libc::S_IFMT) != libc::S_IFREG || st.st_nlink != 1 {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    Ok(File::from(fd))
}

const SERVICE_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;
const SERVICE_LOG_KEEP: usize = 3;

/// Copy an oversized log to `.1` (keeping 3 copies) and empty it in place.
/// Truncating instead of renaming lets a running sing-box keep its O_APPEND fd.
pub fn service_rotate_log(log_path: &Path) {
    let size = match std::fs::metadata(log_path) {
        Ok(m) => m.len(),
        Err(_) => return,
    };
    if size < SERVICE_LOG_MAX_BYTES {
        return;
    }
    let base = log_path.to_string_lossy();
    let tmp_path = format!("{}.tmp", base);
    if let Err(e) = std::fs::copy(log_path, &tmp_path) {
        crate::log_warn!("Service: failed to rotate log: {}", e);
        let _ = std::fs::remove_file(&tmp_path);
        return;
    }
    crate::logger::shift_backups(&base, SERVICE_LOG_KEEP);
    // Truncate only once the copy is safely in .1, or its contents are lost.
    let res = std::fs::rename(&tmp_path, format!("{}.1", base))
        .and_then(|_| std::fs::OpenOptions::new().write(true).open(log_path))
        .and_then(|f| f.set_len(0));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    match res {
        Ok(()) => crate::log_info!("Service: rotated log to {}.1 (size: {} bytes)", base, size),
        Err(e) => crate::log_warn!("Service: failed to rotate log: {}", e),
    }
}

pub fn write_pid_file(pid_path: &Path, pid: i32) -> Result<(), SupervisorError> {
    if let Some(parent) = pid_path.parent() {
        std::fs::create_dir_all(parent).map_err(SupervisorError::Io)?;
    }

    let file = open_regular_file(pid_path, libc::O_WRONLY | libc::O_CREAT, 0o644)
        .map_err(SupervisorError::Io)?;

    file.set_len(0).map_err(SupervisorError::Io)?;
    let mut writer = file;
    writeln!(writer, "{}", pid).map_err(SupervisorError::Io)?;
    writer.sync_all().map_err(SupervisorError::Io)?;
    Ok(())
}

pub fn unlink_pid_file(pid_path: &Path) {
    let _ = std::fs::remove_file(pid_path);
}

pub fn service_is_alive(pid: i32, expected_starttime: u64) -> bool {
    if pid <= 0 || expected_starttime == 0 {
        return false;
    }

    let exists = match rustix::process::Pid::from_raw(pid) {
        Some(p) => matches!(
            rustix::process::test_kill_process(p),
            Ok(()) | Err(rustix::io::Errno::PERM)
        ),
        None => false,
    };
    if !exists {
        return false;
    }

    match crate::utils::proc::process_starttime(pid) {
        Ok(st) => st == expected_starttime,
        Err(_) => false,
    }
}

#[cfg(test)]
pub fn validate_process(pid: i32, expected_starttime: u64, bin_path: &str) -> bool {
    validate_process_inner(pid, expected_starttime, bin_path, None)
}

/// Like `validate_process`, but the comm fallback only accepts names for the
/// expected core (honk-box dual-recognizes legacy `honk-core`).
pub fn validate_process_for_core(
    core: ResolvedCore,
    pid: i32,
    expected_starttime: u64,
    bin_path: &str,
) -> bool {
    validate_process_inner(pid, expected_starttime, bin_path, Some(core))
}

fn validate_process_inner(
    pid: i32,
    expected_starttime: u64,
    bin_path: &str,
    expected_core: Option<ResolvedCore>,
) -> bool {
    if pid <= 0 {
        return false;
    }

    let exists = match rustix::process::Pid::from_raw(pid) {
        Some(p) => matches!(
            rustix::process::test_kill_process(p),
            Ok(()) | Err(rustix::io::Errno::PERM)
        ),
        None => false,
    };
    if !exists {
        return false;
    }

    let current_starttime = match crate::utils::proc::process_starttime(pid) {
        Ok(st) => st,
        Err(_) => return false,
    };
    if expected_starttime != 0 && current_starttime != expected_starttime {
        return false;
    }

    let exe_path = format!("/proc/{}/exe", pid);
    if let Ok(target) = std::fs::read_link(&exe_path) {
        if let (Some(target_name), Some(bin_name)) =
            (target.file_name(), Path::new(bin_path).file_name())
        {
            if target_name == bin_name {
                return true;
            }
        }
        // bin_path may be a symlink (e.g. CORE_BIN override); /proc/<pid>/exe is always resolved.
        if let Ok(resolved) = std::fs::canonicalize(bin_path) {
            if resolved == target {
                return true;
            }
        }
    }

    let comm_path = format!("/proc/{}/comm", pid);
    if let Ok(comm_content) = std::fs::read_to_string(&comm_path) {
        let comm = comm_content.trim();
        let accepted = match expected_core {
            Some(core) => core.accepts_comm(comm),
            // No expected core: dual-recognize both current names plus the
            // legacy honk-core name during the compat window.
            None => matches!(comm, "sing-box" | "honk-box" | "honk-core"),
        };
        if accepted {
            return true;
        }
    }

    false
}

fn resolve_supplementary_groups(user: &str, gid: libc::gid_t) -> io::Result<Vec<libc::gid_t>> {
    let c_user = CString::new(user).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let mut ngroups: libc::c_int = 32;
    let mut groups: Vec<libc::gid_t> = vec![0; ngroups as usize];

    // SAFETY: getgrouplist is called in the parent before spawning.
    let ret =
        unsafe { libc::getgrouplist(c_user.as_ptr(), gid, groups.as_mut_ptr(), &mut ngroups) };
    if ret < 0 {
        groups.resize(ngroups as usize, 0);
        // SAFETY: second getgrouplist call with buffer resized to ngroups.
        let ret2 =
            unsafe { libc::getgrouplist(c_user.as_ptr(), gid, groups.as_mut_ptr(), &mut ngroups) };
        if ret2 < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    groups.truncate(ngroups as usize);
    Ok(groups)
}

pub(super) fn resolve_honk_runtime_dir(work_dir: &str, val: &str) -> String {
    if val.is_empty() || Path::new(val).is_absolute() {
        return val.to_string();
    }
    let base = if work_dir.is_empty() {
        std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf())
    } else if Path::new(work_dir).is_absolute() {
        Path::new(work_dir).to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| Path::new(".").to_path_buf())
            .join(work_dir)
    };
    base.join(val).to_string_lossy().into_owned()
}

#[allow(clippy::too_many_arguments)]
pub fn service_spawn_for_core(
    core: ResolvedCore,
    bin_path: &str,
    work_dir: &str,
    conf_path: &str,
    log_path: &str,
    pid_path: &str,
    user: &str,
    group: &str,
    service_args: &str,
    service_env: &str,
) -> Result<(i32, u64), SupervisorError> {
    if !Path::new(bin_path).is_file() {
        return Err(SupervisorError::BinaryNotFound(bin_path.to_string()));
    }

    service_rotate_log(Path::new(log_path));

    if !work_dir.is_empty() {
        let _ = std::fs::create_dir_all(work_dir);
    }
    if let Some(parent) = Path::new(pid_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let default_uid = rustix::process::getuid().as_raw();
    let default_gid = rustix::process::getgid().as_raw();
    let is_root = rustix::process::geteuid().as_raw() == 0;

    let creds = crate::supervisor::credentials::service_credentials_resolve(
        Some(user),
        Some(group),
        default_uid,
        default_gid,
    )?;

    let supp_groups = if is_root && creds.init_groups {
        resolve_supplementary_groups(&creds.user_name, creds.gid).ok()
    } else {
        None
    };

    let args = build_service_args_for_core(core, bin_path, work_dir, conf_path, service_args)?;
    let env_vars = parse_service_env(service_env)?;

    let log_path_ref = Path::new(log_path);
    let (stdout_stdio, stderr_stdio) = match open_regular_file(
        log_path_ref,
        libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
        0o640,
    ) {
        Ok(file) => {
            let err_file = file.try_clone().ok();
            (Some(Stdio::from(file)), err_file.map(Stdio::from))
        }
        Err(e) => {
            crate::log_warn!(
                "Service: cannot open {}: {}; {} output is discarded",
                log_path,
                e,
                core.display_name()
            );
            (None, None)
        }
    };

    let mut empty_sigmask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: sigemptyset initializes an empty signal set in the parent.
    unsafe { libc::sigemptyset(empty_sigmask.as_mut_ptr()) };
    // SAFETY: sigemptyset initialized empty_sigmask.
    let empty_sigmask = unsafe { empty_sigmask.assume_init() };

    let mut cmd = Command::new(bin_path);
    cmd.args(&args[1..]);

    if !work_dir.is_empty() {
        cmd.current_dir(work_dir);
    }

    cmd.env_remove("LD_PRELOAD");
    for (k, v) in env_vars {
        // TEMPORARY FALLBACK: honk-box takes data_dir from config, not
        // HONK_RUNTIME_DIR; relative-path resolution is retained only so
        // existing HONK_ENV values keep working during the compat window.
        let val = if core == ResolvedCore::Honk && k == "HONK_RUNTIME_DIR" {
            resolve_honk_runtime_dir(work_dir, &v)
        } else {
            v
        };
        cmd.env(k, val);
    }

    cmd.stdin(Stdio::null());
    if let Some(out) = stdout_stdio {
        cmd.stdout(out);
    } else {
        cmd.stdout(Stdio::null());
    }
    if let Some(err) = stderr_stdio {
        cmd.stderr(err);
    } else {
        cmd.stderr(Stdio::null());
    }

    let drop_privileges = is_root;
    let target_uid = creds.uid;
    let target_gid = creds.gid;
    // SAFETY: getpid is async-signal-safe and always succeeds.
    let parent_pid = unsafe { libc::getpid() };

    // SAFETY: pre_exec is an unsafe method on CommandExt that configures process execution before exec.
    unsafe {
        cmd.pre_exec(move || {
            // Same as service.c: files sing-box creates are not world-readable.
            libc::umask(0o027);
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }

            if libc::sigprocmask(libc::SIG_SETMASK, &empty_sigmask, std::ptr::null_mut()) < 0 {
                return Err(io::Error::last_os_error());
            }

            if drop_privileges {
                if let Some(ref groups) = supp_groups {
                    if libc::setgroups(groups.len() as libc::size_t, groups.as_ptr()) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                } else if libc::setgroups(0, std::ptr::null()) < 0 {
                    return Err(io::Error::last_os_error());
                }

                if libc::setresgid(target_gid, target_gid, target_gid) < 0 {
                    return Err(io::Error::last_os_error());
                }

                if libc::setresuid(target_uid, target_uid, target_uid) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }

            // Best-effort: ask the kernel to deliver SIGTERM if atpd is ever SIGKILLed.
            // Pass all 5 c_ulong arguments explicitly for aarch64 Bionic variadic prctl ABI safety,
            // and never fail core startup if the kernel/SELinux rejects prctl.
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) == 0
                && libc::getppid() != parent_pid
            {
                libc::_exit(1);
            }

            Ok(())
        });
    }

    let child = cmd.spawn().map_err(SupervisorError::Io)?;
    let pid = child.id() as i32;

    let starttime = match crate::utils::proc::process_starttime(pid) {
        Ok(st) => st,
        Err(_) => {
            if let Some(target) = rustix::process::Pid::from_raw(pid) {
                let _ = rustix::process::kill_process(target, rustix::process::Signal::KILL);
                while let Err(rustix::io::Errno::INTR) =
                    rustix::process::waitpid(Some(target), rustix::process::WaitOptions::empty())
                {
                }
            }
            return Err(SupervisorError::SpawnFailed(
                "failed to capture child starttime".to_string(),
            ));
        }
    };

    if let Err(e) = write_pid_file(Path::new(pid_path), pid) {
        if let Some(target) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process(target, rustix::process::Signal::KILL);
            while let Err(rustix::io::Errno::INTR) =
                rustix::process::waitpid(Some(target), rustix::process::WaitOptions::empty())
            {
            }
        }
        unlink_pid_file(Path::new(pid_path));
        return Err(e);
    }

    Ok((pid, starttime))
}

pub fn service_validate_config_for_core(
    core: ResolvedCore,
    bin_path: &str,
    work_dir: &str,
    conf_path: &str,
    service_args: &str,
) -> Result<(), SupervisorError> {
    if !Path::new(bin_path).is_file() {
        return Err(SupervisorError::BinaryNotFound(format!(
            "{} (install bin/{} or set CORE_BIN)",
            bin_path,
            core.bin_name()
        )));
    }
    rustix::fs::access(bin_path, rustix::fs::Access::EXEC_OK).map_err(|e| {
        SupervisorError::ConfigValidationFailed(format!(
            "{} binary is not executable ({}): {}",
            core.bin_name(),
            bin_path,
            io::Error::from(e)
        ))
    })?;

    // Legacy .dae configs cannot be read by honk-box (JSON only: honk.json,
    // or legacy shared config.json under compat read); fail preflight with
    // the migration steps instead of feeding the file to `check` and
    // surfacing an opaque parse error. A missing per-core file likewise
    // fails here with the expected name, not inside the core's check.
    // Note: the legacy config.json fallback is resolved before this point
    // (Supervisor::new / config load), so a missing effective path here
    // really means no readable config for this core.
    let custom_conf = service_args_custom_config_path(service_args)?;
    let effective_conf = match custom_conf.as_deref() {
        Some(p) if !p.is_empty() => p,
        _ => conf_path,
    };
    let effective_path = if Path::new(effective_conf).is_relative() && !work_dir.is_empty() {
        Path::new(work_dir).join(effective_conf)
    } else {
        Path::new(effective_conf).to_path_buf()
    };
    let legacy_dae_present = !work_dir.is_empty()
        && Path::new(work_dir)
            .join(crate::config::LEGACY_HONK_CONFIG_NAME)
            .exists();
    if effective_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dae"))
        || (core == ResolvedCore::Honk && !effective_path.exists() && legacy_dae_present)
    {
        return Err(SupervisorError::ConfigValidationFailed(format!(
            "honk-box reads JSON config only ({}; legacy shared {} is compat-read when {} \
             is absent) and cannot read {}; migrate by converting {} to sing-box-style \
             JSON as {} (shared body + honk-box fragment), then run atpd check (the legacy \
             file is left untouched for rollback)",
            crate::config::HONK_CONFIG_NAME,
            crate::config::LEGACY_SHARED_CONFIG_NAME,
            crate::config::HONK_CONFIG_NAME,
            crate::config::LEGACY_HONK_CONFIG_NAME,
            crate::config::LEGACY_HONK_CONFIG_NAME,
            crate::config::HONK_CONFIG_NAME
        )));
    }
    if !effective_path.exists() {
        let other = match core {
            ResolvedCore::Honk => crate::config::SINGBOX_CONFIG_NAME,
            ResolvedCore::SingBox => crate::config::HONK_CONFIG_NAME,
        };
        let other_present = !work_dir.is_empty() && Path::new(work_dir).join(other).exists();
        return Err(SupervisorError::ConfigValidationFailed(format!(
            "missing {} config: {} (create {} in the data dir: shared body + {} fragment{}; \
             legacy shared {} is compat-read only when {} is absent)",
            core.display_name(),
            effective_path.display(),
            core.conf_name(),
            core.display_name(),
            if other_present {
                format!(
                    "; {} exists but is the other core's file and is not read by {}",
                    other,
                    core.display_name()
                )
            } else {
                String::new()
            },
            crate::config::LEGACY_SHARED_CONFIG_NAME,
            core.conf_name()
        )));
    }

    // True preflight for both cores: `<bin> check -D <work> -c <conf>`,
    // i.e. the run argv with `run` swapped for `check`. The old honk path
    // only checked file existence/UTF-8 because honk-core had no check
    // subcommand; honk-box does, so config errors surface here, not after
    // a startup timeout.
    let mut args = build_service_args_for_core(core, bin_path, work_dir, conf_path, service_args)?;
    if args.len() > 1 {
        args[1] = "check".to_string();
    }

    let mut cmd = Command::new(bin_path);
    cmd.args(&args[1..]);
    if !work_dir.is_empty() {
        cmd.current_dir(work_dir);
    }
    cmd.env_remove("LD_PRELOAD");
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(SupervisorError::Io)?;
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(5);

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let detail = child
                    .wait_with_output()
                    .map(|out| {
                        let text = format!(
                            "{}{}",
                            String::from_utf8_lossy(&out.stdout),
                            String::from_utf8_lossy(&out.stderr)
                        );
                        let text = text.trim();
                        let excerpt: String = text.chars().take(500).collect();
                        if excerpt.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", excerpt)
                        }
                    })
                    .unwrap_or_default();
                return Err(SupervisorError::ConfigValidationFailed(format!(
                    "{} check exited with status {}{}",
                    core.display_name(),
                    status,
                    detail
                )));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SupervisorError::ConfigValidationFailed(format!(
                        "{} check timed out",
                        core.display_name()
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(SupervisorError::Io(e)),
        }
    }
}
