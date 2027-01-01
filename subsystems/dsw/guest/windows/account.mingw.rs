//! Makes the account of [`dsw_guest_windows::account`] in this system, by Windows' own calls for accounts.

use std::ptr::{null, null_mut};

use dsw_guest_windows::account::said;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{
    ERROR_MEMBER_IN_ALIAS, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    NetApiBufferFree, NetLocalGroupAddMembers, NetUserAdd, NetUserEnum, NetUserSetInfo,
    FILTER_NORMAL_ACCOUNT, LOCALGROUP_MEMBERS_INFO_3, MAX_PREFERRED_LENGTH, UF_ACCOUNTDISABLE,
    UF_DONT_EXPIRE_PASSWD, UF_PASSWD_NOTREQD, UF_SCRIPT, USER_INFO_0, USER_INFO_1, USER_INFO_1008,
    USER_INFO_20, USER_PRIV_USER,
};
use windows_sys::Win32::Security::{
    CreateWellKnownSid, GetTokenInformation, LookupAccountSidW, TokenElevation, TokenElevationType,
    TokenElevationTypeDefault, WinBuiltinUsersSid, SECURITY_MAX_SID_SIZE, TOKEN_ELEVATION,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

/// By which the account is known again when the user gives it another name.
const MARK: &str = "The apps of DSW run in this account";
/// The number of Windows' own administrator, whatever that one is called.
const ADMINISTRATOR: u32 = 500;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The words that this start was given.
fn words() -> Option<String> {
    let mut text = vec![0u16; 4096];
    let mut len = (text.len() * 2) as u32;
    // SAFETY: names that end with a zero, and as much room as said.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control"),
            w!("SystemStartOptions"),
            RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    text.truncate(len as usize / 2);
    let text = String::from_utf16_lossy(&text);
    Some(text.trim_end_matches('\0').to_owned())
}

/// An account of this computer.
struct Account {
    name: String,
    number: u32,
    flags: u32,
    is_ours: bool,
}

fn failed(what: &str, why: u32) -> String {
    let why = std::io::Error::from_raw_os_error(why as i32);
    format!("{what}: {why}")
}

/// # Safety
///
/// `text` ends with a zero, or is none.
unsafe fn read(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: as the caller says.
    unsafe {
        let len = (0..).take_while(|at| *text.add(*at) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

fn accounts() -> Result<Vec<Account>, String> {
    let mut all = Vec::new();
    let mut next = 0;
    loop {
        let (mut list, mut count, mut whole) = (null_mut(), 0, 0);
        // SAFETY: this very computer, and places for what comes back. The list is given back once, and nothing of it is
        // used after that.
        let got = unsafe {
            let got = NetUserEnum(
                null(),
                20,
                FILTER_NORMAL_ACCOUNT,
                &mut list,
                MAX_PREFERRED_LENGTH,
                &mut count,
                &mut whole,
                &mut next,
            );
            if !list.is_null() {
                let some = std::slice::from_raw_parts(list.cast::<USER_INFO_20>(), count as usize);
                all.extend(some.iter().map(|one| Account {
                    name: read(one.usri20_name),
                    number: one.usri20_user_id,
                    flags: one.usri20_flags,
                    is_ours: read(one.usri20_comment) == MARK,
                }));
                NetApiBufferFree(list.cast());
            }
            got
        };
        match got {
            0 => return Ok(all),
            ERROR_MORE_DATA => {}
            why => return Err(failed("asking for the accounts", why)),
        }
    }
}

fn change(name: &str, level: u32, to: *const u8, what: &str) -> Result<(), String> {
    // SAFETY: a name that ends with a zero, and what the callers below have for the level.
    match unsafe { NetUserSetInfo(null(), wide(name).as_ptr(), level, to, null_mut()) } {
        0 => Ok(()),
        why => Err(failed(what, why)),
    }
}

fn add(name: &str) -> Result<(), String> {
    let (mut name, mut mark) = (wide(name), wide(MARK));
    let account = USER_INFO_1 {
        usri1_name: name.as_mut_ptr(),
        usri1_password: null_mut(),
        usri1_password_age: 0,
        usri1_priv: USER_PRIV_USER,
        usri1_home_dir: null_mut(),
        usri1_comment: mark.as_mut_ptr(),
        usri1_flags: UF_SCRIPT | UF_PASSWD_NOTREQD | UF_DONT_EXPIRE_PASSWD,
        usri1_script_path: null_mut(),
    };
    // SAFETY: a structure of the level that is said, whose texts end with a zero.
    match unsafe { NetUserAdd(null(), 1, (&raw const account).cast(), null_mut()) } {
        0 => Ok(()),
        why => Err(failed("making the account of the apps", why)),
    }
}

/// Puts the account into the group of those who may use the computer, which has another name in each language.
fn is_user(name: &str) -> Result<(), String> {
    let failed_now = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut len = sid.len() as u32;
    let (mut group, mut domain) = ([0u16; 256], [0u16; 256]);
    let (mut group_len, mut domain_len) = (group.len() as u32, domain.len() as u32);
    let mut kind = 0;
    let mut name = wide(name);
    // SAFETY: as much room as said for each.
    unsafe {
        let whose = sid.as_mut_ptr().cast();
        if CreateWellKnownSid(WinBuiltinUsersSid, null_mut(), whose, &mut len) == 0
            || LookupAccountSidW(
                null(),
                whose,
                group.as_mut_ptr(),
                &mut group_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut kind,
            ) == 0
        {
            return Err(failed_now("finding the group of the users"));
        }
        let member = LOCALGROUP_MEMBERS_INFO_3 {
            lgrmi3_domainandname: name.as_mut_ptr(),
        };
        match NetLocalGroupAddMembers(null(), group.as_ptr(), 3, (&raw const member).cast(), 1) {
            0 | ERROR_MEMBER_IN_ALIAS => Ok(()),
            why => Err(failed("putting the account among the users", why)),
        }
    }
}

/// Has the account be there that this start names, and Windows' own administrator be off. Whether anything of it was not so
/// yet. Nothing is done for a start that names none.
pub fn settle() -> Result<bool, String> {
    let Some(name) = words().and_then(|words| said(&words)) else {
        return Ok(false);
    };
    let all = accounts()?;
    let is_new = match all.iter().find(|one| one.is_ours) {
        Some(one) if one.name == name => false,
        Some(one) => {
            let mut to = wide(&name);
            let to = USER_INFO_0 {
                usri0_name: to.as_mut_ptr(),
            };
            let what = "giving the account of the apps its other name";
            change(&one.name, 0, (&raw const to).cast(), what)?;
            true
        }
        None => {
            add(&name)?;
            true
        }
    };
    is_user(&name)?;
    // Only now: a computer that nobody can log on to is of no use.
    let administrator = all.iter().find(|one| one.number == ADMINISTRATOR);
    let is_on = administrator.filter(|one| one.flags & UF_ACCOUNTDISABLE == 0);
    if let Some(one) = is_on {
        let to = USER_INFO_1008 {
            usri1008_flags: one.flags | UF_ACCOUNTDISABLE,
        };
        let what = "turning Windows' own administrator off";
        change(&one.name, 1008, (&raw const to).cast(), what)?;
    }
    Ok(is_new || is_on.is_some())
}

/// Whether whoever `token` is of is a standard user: one with more rights, or who could get them, is none.
pub fn is_standard(token: HANDLE) -> bool {
    let (mut has_all, mut kind) = (TOKEN_ELEVATION::default(), 0);
    let mut len = 0;
    // SAFETY: an open token, and room of the sizes said.
    let is_known = unsafe {
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let to = (&raw mut has_all).cast();
        GetTokenInformation(token, TokenElevation, to, size, &mut len) != 0
            && GetTokenInformation(
                token,
                TokenElevationType,
                (&raw mut kind).cast(),
                size_of_val(&kind) as u32,
                &mut len,
            ) != 0
    };
    is_known && has_all.TokenIsElevated == 0 && kind == TokenElevationTypeDefault
}
