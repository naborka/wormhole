//! The last narrowing before the agent runs: a seccomp filter over the
//! kernel surface an assumed-hostile agent can reach.
//!
//! A denylist, not an allowlist: the box runs an autonomous agent, and a
//! filter that broke `git` or a build on an unlisted syscall would be paid
//! for every hour. It denies what buys a new namespace (a new user
//! namespace starts with every capability again) or a known escalation
//! primitive, and nothing an ordinary tool needs.
//!
//! A denied call returns ENOSYS, not EPERM: callers fall back on it, and
//! `clone3` requires it. Its flags sit behind a pointer the filter cannot
//! read, and ENOSYS sends glibc to `clone`, whose flags it can.
//!
//! Inherited across `execve` and by every child. The build box is left
//! unfiltered: it installs as root-in-userns and holds nothing of the host.

use nix::libc;
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, sock_filter,
};

const CLONE_NAMESPACE_FLAGS: [libc::c_int; 7] = [
    libc::CLONE_NEWNS,
    libc::CLONE_NEWCGROUP,
    libc::CLONE_NEWUTS,
    libc::CLONE_NEWIPC,
    libc::CLONE_NEWUSER,
    libc::CLONE_NEWPID,
    libc::CLONE_NEWNET,
];

/// Denied whatever the arguments.
const DENIED: &[libc::c_long] = &[
    // A new namespace undoes the empty capability bounding set.
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_clone3,
    // The largest kernel-LPE surface Linux has.
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    // The kernel keyring is not namespaced.
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    // Persistent kernel programs and host-wide profiling.
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    // A page-fault handler in userspace.
    libc::SYS_userfaultfd,
    // Replacing or extending the running kernel.
    libc::SYS_kexec_load,
    libc::SYS_kexec_file_load,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    // A file handle sidesteps the mount namespace.
    libc::SYS_open_by_handle_at,
];

/// The box holds the terminal it was started from. These two requests put
/// input into it as if typed, and so into the shell that started the box.
const TIOCSTI: u64 = 0x5412;
const TIOCLINUX: u64 = 0x541C;

const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS.unsigned_abs();

pub fn filter() -> Result<BpfProgram, String> {
    let mut rules: std::collections::BTreeMap<i64, Vec<SeccompRule>> = DENIED
        .iter()
        .map(|syscall| (*syscall, Vec::new()))
        .collect();
    // One rule per value, ORed by the filter.
    rules.insert(
        libc::SYS_clone,
        CLONE_NAMESPACE_FLAGS
            .iter()
            .map(|flag| {
                let bit = u64::from(flag.unsigned_abs());
                when(0, SeccompCmpArgLen::Qword, SeccompCmpOp::MaskedEq(bit), bit)
            })
            .collect::<Result<_, _>>()?,
    );
    rules.insert(
        libc::SYS_ioctl,
        [TIOCSTI, TIOCLINUX]
            .iter()
            .map(|request| when(1, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, *request))
            .collect::<Result<_, _>>()?,
    );

    let program: BpfProgram = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::ENOSYS.unsigned_abs()),
        target_arch()?,
    )
    .and_then(TryInto::try_into)
    .map_err(|e| format!("cannot build the seccomp filter: {e}"))?;
    Ok(without_x32(program))
}

fn when(
    arg: u8,
    len: SeccompCmpArgLen,
    op: SeccompCmpOp,
    value: u64,
) -> Result<SeccompRule, String> {
    SeccompCondition::new(arg, len, op, value)
        .and_then(|condition| SeccompRule::new(vec![condition]))
        .map_err(|e| format!("cannot build a seccomp rule: {e}"))
}

/// An x32 call carries the native number plus one bit, under the same
/// architecture word, so a filter of native numbers lets every one
/// through. Nothing in a box speaks x32: all of them are denied first.
#[cfg(target_arch = "x86_64")]
fn without_x32(program: BpfProgram) -> BpfProgram {
    const X32_SYSCALL_BIT: u32 = 0x4000_0000;
    const LOAD_SYSCALL_NUMBER: u16 = 0x20;
    const JUMP_IF_AT_LEAST: u16 = 0x35;
    const RETURN: u16 = 0x06;
    let step = |code, jt, jf, k| sock_filter { code, jt, jf, k };
    let mut guarded = vec![
        step(LOAD_SYSCALL_NUMBER, 0, 0, 0),
        step(JUMP_IF_AT_LEAST, 0, 1, X32_SYSCALL_BIT),
        step(RETURN, 0, 0, DENY),
    ];
    guarded.extend(program);
    guarded
}

#[cfg(not(target_arch = "x86_64"))]
fn without_x32(program: BpfProgram) -> BpfProgram {
    program
}

/// Installs the filter on the calling thread and every thread it later
/// spawns.
pub fn narrow() -> Result<(), String> {
    let program = filter()?;
    seccompiler::apply_filter(&program).map_err(|e| format!("cannot apply the seccomp filter: {e}"))
}

fn target_arch() -> Result<seccompiler::TargetArch, String> {
    #[cfg(target_arch = "x86_64")]
    {
        Ok(seccompiler::TargetArch::x86_64)
    }
    #[cfg(target_arch = "aarch64")]
    {
        Ok(seccompiler::TargetArch::aarch64)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        Err("wormhole has no seccomp filter for this architecture".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;

    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;

    /// Runs the filter the way the kernel does, over one syscall.
    fn verdict(nr: i64, args: [u64; 6]) -> u32 {
        let program = filter().expect("the filter builds");
        let word = |offset: u32| -> u32 {
            let low = |value: u64| u32::try_from(value & 0xFFFF_FFFF).expect("masked");
            match offset {
                0 => low(u64::try_from(nr).expect("a syscall number")),
                4 => ARCH,
                8 | 12 => 0,
                _ => {
                    let arg = args[usize::try_from((offset - 16) / 8).expect("an argument")];
                    if (offset - 16).is_multiple_of(8) {
                        low(arg)
                    } else {
                        low(arg >> 32)
                    }
                }
            }
        };
        let (mut acc, mut pc) = (0u32, 0usize);
        loop {
            let step = &program[pc];
            pc += 1;
            let jump = |taken: bool| usize::from(if taken { step.jt } else { step.jf });
            match step.code {
                0x20 => acc = word(step.k),
                0x54 => acc &= step.k,
                0x05 => pc += usize::try_from(step.k).expect("a jump"),
                0x15 => pc += jump(acc == step.k),
                0x25 => pc += jump(acc > step.k),
                0x35 => pc += jump(acc >= step.k),
                0x45 => pc += jump(acc & step.k != 0),
                0x06 => return step.k,
                other => panic!("the test does not run opcode {other:#x}"),
            }
        }
    }

    fn call(nr: libc::c_long) -> u32 {
        verdict(nr, [0; 6])
    }

    #[test]
    fn an_ordinary_syscall_is_allowed() {
        assert_eq!(call(libc::SYS_read), ALLOW);
        assert_eq!(call(libc::SYS_execve), ALLOW);
    }

    #[test]
    fn every_listed_syscall_is_denied_as_missing() {
        for nr in DENIED {
            assert_eq!(call(*nr), DENY, "syscall {nr}");
        }
    }

    #[test]
    fn clone_is_denied_only_when_it_asks_for_a_namespace() {
        let clone = |flags: libc::c_int| {
            let flags = u64::try_from(flags).expect("flags");
            verdict(libc::SYS_clone, [flags, 0, 0, 0, 0, 0])
        };
        assert_eq!(clone(libc::CLONE_VM | libc::CLONE_THREAD), ALLOW);
        for flag in CLONE_NAMESPACE_FLAGS {
            assert_eq!(clone(flag | libc::CLONE_VM), DENY, "flag {flag:#x}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn an_x32_call_cannot_carry_a_denied_syscall_past_the_filter() {
        for nr in [libc::SYS_unshare, libc::SYS_read] {
            assert_eq!(call(nr | 0x4000_0000), DENY, "syscall {nr}");
        }
    }

    #[test]
    fn a_terminal_cannot_be_fed_input_by_the_box() {
        let ioctl = |request: u64| verdict(libc::SYS_ioctl, [0, request, 0, 0, 0, 0]);
        assert_eq!(ioctl(TIOCSTI), DENY);
        assert_eq!(ioctl(TIOCLINUX), DENY);
        // The kernel reads the request as 32 bits.
        assert_eq!(ioctl(TIOCSTI | 1 << 40), DENY);
        assert_eq!(ioctl(0x5401), ALLOW);
    }
}
