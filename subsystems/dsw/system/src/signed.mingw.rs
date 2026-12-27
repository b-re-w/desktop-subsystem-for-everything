//! Who signed a program of this computer's system, as Windows itself answers it.

use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    HANDLE, INVALID_HANDLE_VALUE, TRUST_E_NOSIGNATURE, TRUST_E_PROVIDER_UNKNOWN,
    TRUST_E_SUBJECT_FORM_UNKNOWN,
};
use windows_sys::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
    CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
    CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext, CATALOG_INFO,
};
use windows_sys::Win32::Security::Cryptography::{
    CertVerifyCertificateChainPolicy, CERT_CHAIN_POLICY_MICROSOFT_ROOT, CERT_CHAIN_POLICY_PARA,
    CERT_CHAIN_POLICY_STATUS,
};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE,
    WTD_DISABLE_MD2_MD4, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

/// Where Windows keeps the lists of what its maker signed: `DRIVER_ACTION_VERIFY` of the public `softpub.h`.
const OF_THE_SYSTEM: GUID = GUID::from_u128(0xF750E6C3_38EE_11D1_85E5_00C04FC295EE);

/// Nobody is there to be asked, and nothing asks the network: not whether a certificate was taken back either.
const NOBODY: HANDLE = INVALID_HANDLE_VALUE;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// Whether the system's maker signed `file`, which is open at `path` so that nobody writes to it: in the file itself, or
/// by one of the lists that the system has. Why not, when it did not.
pub fn check(file: &File, path: &Path) -> Result<(), String> {
    let name = wide(path);
    let mut own = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: null_mut(),
    };
    let own = WINTRUST_DATA_0 { pFile: &mut own };
    match verify(WTD_CHOICE_FILE, own) {
        Err(TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN) => {
            by_list(file, &name)
        }
        Err(code) => Err(refused(code)),
        Ok(signer) => signer,
    }
}

fn refused(code: i32) -> String {
    format!("Windows does not trust its signature ({code:#010x})")
}

/// What Windows says of `what`, which is a `choice`: its code when it does not trust that, and else whether the signer is
/// the system's maker. Many others are trusted by it, whom a kernel does not take drivers of.
fn verify(choice: u32, what: WINTRUST_DATA_0) -> Result<Result<(), String>, i32> {
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: choice,
        Anonymous: what,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    // SAFETY: all that `data` names is there until the state is closed below.
    let code = unsafe { WinVerifyTrust(NOBODY, &mut action, (&raw mut data).cast()) };
    let signer = (code == 0).then(|| is_makers(data.hWVTStateData));
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above, and nothing of the state is used behind this.
    unsafe { WinVerifyTrust(NOBODY, &mut action, (&raw mut data).cast()) };
    signer.ok_or(code)
}

/// Whether the certificates of the first signer in `state` lead to one of the maker's own.
fn is_makers(state: HANDLE) -> Result<(), String> {
    let mut status = CERT_CHAIN_POLICY_STATUS {
        cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
        ..Default::default()
    };
    let asked = CERT_CHAIN_POLICY_PARA {
        cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
        ..Default::default()
    };
    // SAFETY: the state is one that was verified and is not closed yet, and what it leads to is looked at only here.
    let done = unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return Err("Windows does not say who signed it".to_owned());
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, 0, 0);
        if signer.is_null() || (*signer).pChainContext.is_null() {
            return Err("Windows does not say who signed it".to_owned());
        }
        let chain = (*signer).pChainContext;
        CertVerifyCertificateChainPolicy(
            CERT_CHAIN_POLICY_MICROSOFT_ROOT,
            chain,
            &asked,
            &mut status,
        )
    };
    if done == 0 || status.dwError != 0 {
        return Err("another one than the system's maker signed it".to_owned());
    }
    Ok(())
}

/// The lists of the system, and one of them that has a file.
struct Lists(isize);

impl Drop for Lists {
    fn drop(&mut self) {
        // SAFETY: it was opened, and is closed once.
        unsafe { CryptCATAdminReleaseContext(self.0, 0) };
    }
}

struct List<'a>(isize, &'a Lists);

impl Drop for List<'_> {
    fn drop(&mut self) {
        // SAFETY: it is one of the lists that are still open.
        unsafe { CryptCATAdminReleaseCatalogContext(self.1 .0, self.0, 0) };
    }
}

fn by_list(file: &File, name: &[u16]) -> Result<(), String> {
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let mut lists = 0;
    let kind: Vec<u16> = "SHA256".encode_utf16().chain([0]).collect();
    // SAFETY: the texts end with a zero, and there is room for the handle.
    let done = unsafe {
        CryptCATAdminAcquireContext2(&mut lists, &OF_THE_SYSTEM, kind.as_ptr(), null(), 0)
    };
    if done == 0 {
        return Err(failed("the lists of what is signed"));
    }
    let lists = Lists(lists);
    let mut sum = [0u8; 64];
    let mut len = sum.len() as u32;
    // SAFETY: there is as much room as said, and the file is open.
    let done = unsafe {
        CryptCATAdminCalcHashFromFileHandle2(
            lists.0,
            file.as_raw_handle(),
            &mut len,
            sum.as_mut_ptr(),
            0,
        )
    };
    if done == 0 {
        return Err(failed("its sum"));
    }
    // SAFETY: the sum is as long as said.
    let found =
        unsafe { CryptCATAdminEnumCatalogFromHash(lists.0, sum.as_ptr(), len, 0, null_mut()) };
    if found == 0 {
        return Err("nobody signed it, and it is on no list of the system".to_owned());
    }
    let list = List(found, &lists);
    let mut about = CATALOG_INFO {
        cbStruct: size_of::<CATALOG_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the list is open, and there is room for what is said of it.
    if unsafe { CryptCATCatalogInfoFromContext(list.0, &mut about, 0) } == 0 {
        return Err(failed("the list it is on"));
    }
    let tag = sum[..len as usize].iter().map(|byte| format!("{byte:02X}"));
    let tag: Vec<u16> = tag.collect::<String>().encode_utf16().chain([0]).collect();
    let mut member = WINTRUST_CATALOG_INFO {
        cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
        pcwszCatalogFilePath: about.wszCatalogFile.as_ptr(),
        pcwszMemberTag: tag.as_ptr(),
        pcwszMemberFilePath: name.as_ptr(),
        hMemberFile: file.as_raw_handle(),
        pbCalculatedFileHash: sum.as_mut_ptr(),
        cbCalculatedFileHash: len,
        hCatAdmin: lists.0,
        ..Default::default()
    };
    let member = WINTRUST_DATA_0 {
        pCatalog: &mut member,
    };
    verify(WTD_CHOICE_CATALOG, member).unwrap_or_else(|code| Err(refused(code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_a_program_of_the_system_is_its_makers_and_one_that_is_changed_or_nobodys_is_not() {
        let folder = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let system = folder.join(r"System32\ntoskrnl.exe");
        let look = |path: &Path| check(&File::open(path).unwrap(), path);
        assert_eq!(look(&system), Ok(()));
        // One bit of its last section is another.
        let other = std::env::temp_dir().join(format!("dsw-signed-{}.sys", std::process::id()));
        let mut bytes = std::fs::read(folder.join(r"System32\drivers\null.sys")).unwrap();
        bytes[0x500] ^= 1;
        std::fs::write(&other, &bytes).unwrap();
        assert!(look(&other).is_err());
        // This one is nobody's.
        let own = std::env::current_exe().unwrap();
        assert!(look(&own).is_err());
        std::fs::remove_file(other).unwrap();
    }
}
