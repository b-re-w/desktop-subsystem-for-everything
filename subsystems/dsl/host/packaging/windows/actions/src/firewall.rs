//! The rules of Windows' firewall for the program that distributions' processes run as.
//!
//! A server in a distribution listens with a socket of its own host process, so the firewall
//! knows it by that program (`dsx-process-host.exe`). Where no rule covers the program, Windows
//! asks the user the first time one listens for other computers, and names the program rather
//! than the server. Setup decides instead: connections from private networks are allowed, and
//! those from public and domain networks are blocked. No other program of DSL's listens where
//! other computers reach it.
//!
//! The rules are the user's from then on. They are made once: a value in the registry says so,
//! and an update or a repair that finds it changes nothing, so a rule the user changed stays
//! changed and one the user removed stays away. A removal takes every rule of the program,
//! whatever its name is by then.

use std::path::Path;

use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, INetFwRules, NetFwPolicy2, NetFwRule, NET_FW_ACTION,
    NET_FW_ACTION_ALLOW, NET_FW_ACTION_BLOCK, NET_FW_IP_PROTOCOL_ANY, NET_FW_PROFILE2_DOMAIN,
    NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NET_FW_PROFILE_TYPE2, NET_FW_RULE_DIR_IN,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::VARIANT;

use dsl_host_core::updating::KEY;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, REG_OPTION_NON_VOLATILE};

use crate::registry::Key;

/// The program each process of a distribution runs as.
pub const PROGRAM: &str = "dsx-process-host.exe";

/// The value of DSL's registry key that says the rules were made.
pub const MADE: &str = "FirewallRules";

fn was_made() -> bool {
    let key = Key::open_to_read(HKEY_LOCAL_MACHINE, KEY).ok().flatten();
    key.is_some_and(|key| key.text(MADE).is_some())
}

fn say_made() -> Result<(), String> {
    Key::make(HKEY_LOCAL_MACHINE, KEY, REG_OPTION_NON_VOLATILE)?.set_text(MADE, "1")
}

fn forget_made() -> Result<(), String> {
    match Key::open(HKEY_LOCAL_MACHINE, KEY)? {
        Some(key) => key.remove_own_value(MADE),
        None => Ok(()),
    }
}

/// What the firewall does with connections from one kind of network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    /// The rule's name in Windows' list of rules.
    pub name: &'static str,
    pub profile: NET_FW_PROFILE_TYPE2,
    pub action: NET_FW_ACTION,
}

/// A rule for each kind of network, so that the user changes one without the others. Every kind
/// has one: where a program has no rule for the network the computer is on, Windows asks.
pub const NETWORKS: [Network; 3] = [
    Network {
        name: "Desktop Subsystem for Linux (private networks)",
        profile: NET_FW_PROFILE2_PRIVATE,
        action: NET_FW_ACTION_ALLOW,
    },
    Network {
        name: "Desktop Subsystem for Linux (public networks)",
        profile: NET_FW_PROFILE2_PUBLIC,
        action: NET_FW_ACTION_BLOCK,
    },
    Network {
        name: "Desktop Subsystem for Linux (domain networks)",
        profile: NET_FW_PROFILE2_DOMAIN,
        action: NET_FW_ACTION_BLOCK,
    },
];

/// What the rules say of themselves.
const DESCRIPTION: &str = "Whether other computers reach the servers in your Linux distributions.";

/// Whether `rule`, the program a rule names, is `program`. A rule may name it with a variable
/// (Windows' own console writes `%ProgramFiles%`) and in any case.
pub fn names_program(rule: &str, program: &Path) -> bool {
    let plain = |text: &str| text.replace('/', "\\").to_lowercase();
    !rule.is_empty() && plain(&expanded(rule)) == plain(&program.to_string_lossy())
}

/// `text` with its environment variables filled in, or as it is when Windows cannot.
fn expanded(text: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut buffer = vec![0u16; 32768];
    // SAFETY: NUL-terminated text and a buffer of the length given.
    let length = unsafe {
        ExpandEnvironmentStringsW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
    } as usize;
    // The length counts the NUL at the end; 0 is a failure.
    match length {
        1.. if length <= buffer.len() => String::from_utf16_lossy(&buffer[..length - 1]),
        _ => text.to_string(),
    }
}

/// What [`make`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    /// The rules are there now.
    Rules,
    /// They were made before, and are the user's to change.
    Before,
    /// The program had rules already: the user answered Windows' question before setup made rules.
    /// The answer stays.
    Answered,
}

/// Makes the rules for the program in `program_folder`, once.
pub fn make(program_folder: &Path) -> Result<Made, String> {
    if was_made() {
        return Ok(Made::Before);
    }
    with_com(|| {
        let program = program_folder.join(PROGRAM);
        let rules = rules()?;
        if !rules_of(&rules, &program)?.is_empty() {
            return Ok(Made::Answered);
        }
        let made = NETWORKS
            .iter()
            .try_for_each(|network| add(&rules, network, &program))
            .and_then(|()| say_made());
        // All of them, or none: with a part of them Windows would still ask.
        if let Err(why) = made {
            let left = remove_all(&rules, &program);
            return Err(match left {
                Ok(()) => why,
                Err(left) => format!("{why}; {left}"),
            });
        }
        Ok(Made::Rules)
    })
}

/// Removes every rule of the program in `program_folder`: the ones [`make`] made, as the user
/// left them, and any that Windows or the user added for it.
pub fn remove(program_folder: &Path) -> Result<(), String> {
    let removed = with_com(|| remove_all(&rules()?, &program_folder.join(PROGRAM)));
    forget_made()?;
    removed
}

/// Takes back what [`make`] did in an installation that fails. Setup runs it only where no
/// earlier installation had made the rules. Rules the program had before that are not touched:
/// [`make`] left them, and recorded nothing.
pub fn undo(program_folder: &Path) -> Result<(), String> {
    match was_made() {
        true => remove(program_folder),
        false => Ok(()),
    }
}

/// Runs `work` with COM started on this thread for it, and stopped after.
fn with_com<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    // SAFETY: COM for this thread only; it is stopped below, once `work` has dropped every
    // object it made.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if started.is_err() {
        return Err(format!("COM did not start on this thread: {started}"));
    }
    let done = work();
    // SAFETY: matches the start above.
    unsafe { CoUninitialize() };
    done
}

/// This computer's own rules.
fn rules() -> Result<INetFwRules, String> {
    // SAFETY: plain COM calls on this thread's apartment.
    unsafe {
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("Windows' firewall is not available: {e}"))?;
        policy.Rules()
    }
    .map_err(|e| format!("reading the firewall's rules: {e}"))
}

/// The rules that name `program`, for connections in and out.
fn rules_of(rules: &INetFwRules, program: &Path) -> Result<Vec<INetFwRule>, String> {
    let failed = |e: windows::core::Error| format!("listing the firewall's rules: {e}");
    let mut found = Vec::new();
    // SAFETY: plain COM calls; each VARIANT is this function's and clears itself.
    unsafe {
        let each: IEnumVARIANT = rules
            ._NewEnum()
            .and_then(|each| each.cast())
            .map_err(failed)?;
        loop {
            let mut next = [VARIANT::default()];
            let mut count = 0;
            each.Next(&mut next, &mut count).ok().map_err(failed)?;
            if count == 0 {
                return Ok(found);
            }
            let rule: INetFwRule = IDispatch::try_from(&next[0])
                .and_then(|rule| rule.cast())
                .map_err(failed)?;
            // A rule for every program names none.
            let named = rule.ApplicationName().unwrap_or_default().to_string();
            if names_program(&named, program) {
                found.push(rule);
            }
        }
    }
}

fn add(rules: &INetFwRules, network: &Network, program: &Path) -> Result<(), String> {
    let make = || -> windows::core::Result<()> {
        // SAFETY: plain COM calls on a rule that is no part of the firewall until it is added.
        unsafe {
            let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
            rule.SetName(&BSTR::from(network.name))?;
            rule.SetDescription(&BSTR::from(DESCRIPTION))?;
            rule.SetApplicationName(&BSTR::from(program.to_string_lossy().as_ref()))?;
            // Every protocol, port and address: a server listens with TCP and UDP, over IPv4 and
            // IPv6, on ports of its own choice.
            rule.SetProtocol(NET_FW_IP_PROTOCOL_ANY.0)?;
            rule.SetDirection(NET_FW_RULE_DIR_IN)?;
            rule.SetProfiles(network.profile.0)?;
            rule.SetAction(network.action)?;
            // What comes from the internet through a tunnel (Teredo) is dropped without a question:
            // it is not from the private network.
            rule.SetEdgeTraversal(VARIANT_FALSE)?;
            rule.SetEnabled(VARIANT_TRUE)?;
            rules.Add(&rule)
        }
    };
    make().map_err(|e| format!("adding the rule {}: {e}", network.name))
}

/// Removes every rule of `program`, going on past one that cannot be removed.
fn remove_all(rules: &INetFwRules, program: &Path) -> Result<(), String> {
    let mut failed = Vec::new();
    for (index, rule) in rules_of(rules, program)?.iter().enumerate() {
        // The firewall removes a rule by its name, which other programs' rules may share, so
        // the rule first gets a name that no other has.
        let name = BSTR::from(format!("dsl-remove-{}-{index}", std::process::id()));
        // SAFETY: plain COM calls on a rule of the firewall's.
        let removed = unsafe { rule.SetName(&name).and_then(|()| rules.Remove(&name)) };
        if let Err(why) = removed {
            failed.push(format!("removing a rule of {}: {why}", program.display()));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}
