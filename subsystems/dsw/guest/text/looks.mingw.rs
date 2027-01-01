//! How an app shows what is composed: underlined, in the app's own colours. An app asks for it by a number that Windows has
//! for the name of it.

use std::cell::Cell;

use windows::core::{implement, Error, Result, BSTR, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, S_FALSE};
use windows::Win32::UI::TextServices::{
    IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfo_Impl, ITfDisplayAttributeInfo,
    ITfDisplayAttributeInfo_Impl, TF_ATTR_INPUT, TF_DISPLAYATTRIBUTE, TF_LS_SOLID,
};

/// What it is called.
pub const COMPOSED: GUID = GUID::from_u128(0x6b1f0c52_8f0e_4d1b_9a35_0d5f2c7be8a4);

#[implement(ITfDisplayAttributeInfo)]
pub struct Composed;

impl ITfDisplayAttributeInfo_Impl for Composed_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(COMPOSED)
    }

    fn GetDescription(&self) -> Result<BSTR> {
        Ok("DSW".into())
    }

    fn GetAttributeInfo(&self, into: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        // SAFETY: a place that Windows gives for the answer, or none.
        let into = unsafe { into.as_mut() }.ok_or_else(|| Error::from(E_INVALIDARG))?;
        // Without a colour each is the app's.
        *into = TF_DISPLAYATTRIBUTE {
            lsStyle: TF_LS_SOLID,
            bAttr: TF_ATTR_INPUT,
            ..TF_DISPLAYATTRIBUTE::default()
        };
        Ok(())
    }

    fn SetAttributeInfo(&self, _: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

/// The one there is, as a list.
#[implement(IEnumTfDisplayAttributeInfo)]
#[derive(Default)]
pub struct All {
    at: Cell<u32>,
}

impl IEnumTfDisplayAttributeInfo_Impl for All_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(All {
            at: Cell::new(self.at.get()),
        }
        .into())
    }

    fn Next(
        &self,
        count: u32,
        into: *mut Option<ITfDisplayAttributeInfo>,
        got: *mut u32,
    ) -> Result<()> {
        let has = count > 0 && self.at.get() == 0 && !into.is_null();
        // SAFETY: places that Windows gives for as many as it says, and for how many there were.
        unsafe {
            if has {
                into.write(Some(Composed.into()));
                self.at.set(1);
            }
            if let Some(got) = got.as_mut() {
                *got = has.into();
            }
        }
        match has && count == 1 {
            true => Ok(()),
            false => Err(S_FALSE.into()),
        }
    }

    fn Reset(&self) -> Result<()> {
        self.at.set(0);
        Ok(())
    }

    fn Skip(&self, count: u32) -> Result<()> {
        self.at.set(self.at.get().saturating_add(count).min(1));
        Ok(())
    }
}
