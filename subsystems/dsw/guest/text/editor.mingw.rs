//! Reading and changing the text where the user types, inside of a session that the app grants for it (`ec` is its number).

use std::mem::ManuallyDrop;

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT};
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

use crate::words::{Change, Editor, Kind, BESIDE};

fn number(number: i32) -> VARIANT {
    let mut value = VARIANT::default();
    // SAFETY: an empty value, which has a number from here on and nothing that is to be given back.
    unsafe {
        let inside = &mut *value.Anonymous.Anonymous;
        inside.vt = VT_I4;
        inside.Anonymous.lVal = number;
    }
    value
}

/// The number in the compartment `name` of `context`, where there is one.
fn compartment(context: &ITfContext, name: &windows::core::GUID) -> Option<i32> {
    let all: ITfCompartmentMgr = context.cast().ok()?;
    // SAFETY: Windows' own objects, on their thread, and a number only where the value says that it is one.
    unsafe {
        let value = all.GetCompartment(name).ok()?.GetValue().ok()?;
        let inside = &value.Anonymous.Anonymous;
        (inside.vt == VT_I4).then(|| inside.Anonymous.lVal)
    }
}

/// Says that this input method is on. Windows gives an app of the older way nothing of one that is off.
pub fn is_on(manager: &ITfThreadMgr, client: u32) -> Result<()> {
    let all: ITfCompartmentMgr = manager.cast()?;
    // SAFETY: Windows' own objects, on their thread, and a number.
    unsafe {
        let open = all.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
        let value = open.GetValue()?;
        let inside = &value.Anonymous.Anonymous;
        match inside.vt == VT_I4 && inside.Anonymous.lVal != 0 {
            true => Ok(()),
            false => open.SetValue(client, &number(1)),
        }
    }
}

/// The selection, and whether its first end is the one that moves.
fn selection(ec: u32, context: &ITfContext) -> Result<(ITfRange, bool)> {
    let mut all = [TF_SELECTION::default()];
    let mut count = 0;
    // SAFETY: room for one, whose range is this one's then.
    unsafe {
        context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut all, &mut count)?;
        let [one] = &mut all;
        let range = ManuallyDrop::take(&mut one.range);
        let is_backwards = one.style.ase == TF_AE_START;
        let range = range.filter(|_| count == 1);
        range
            .map(|range| (range, is_backwards))
            .ok_or(E_FAIL.into())
    }
}

/// Puts the cursor at the end of `range`, or so many units behind its beginning.
fn put_cursor(ec: u32, context: &ITfContext, range: &ITfRange, at: Option<u32>) -> Result<()> {
    // SAFETY: Windows' own objects, in a session for writing.
    unsafe {
        let cursor = range.Clone()?;
        match at {
            None => cursor.Collapse(ec, TF_ANCHOR_END)?,
            Some(at) => {
                cursor.Collapse(ec, TF_ANCHOR_START)?;
                let mut moved = 0;
                cursor.ShiftEnd(ec, at as i32, &mut moved, std::ptr::null())?;
                cursor.Collapse(ec, TF_ANCHOR_END)?;
            }
        }
        let mut one = [TF_SELECTION {
            range: ManuallyDrop::new(Some(cursor)),
            style: TF_SELECTIONSTYLE {
                ase: TF_AE_NONE,
                fInterimChar: false.into(),
            },
        }];
        let done = context.SetSelection(ec, &one);
        ManuallyDrop::drop(&mut one[0].range);
        done
    }
}

/// What is composed in an app, until it is typed or taken back.
#[derive(Default)]
pub struct Composed(Option<(ITfContext, ITfComposition)>);

impl Composed {
    /// The app ended it itself.
    pub fn is_over(&mut self) {
        self.0 = None;
    }

    /// Its place in `context`, where it is in that one.
    fn range(&self, context: &ITfContext) -> Option<ITfRange> {
        let (of, composition) = self.0.as_ref()?;
        // SAFETY: Windows' own object, on its thread.
        let range = unsafe { composition.GetRange() };
        (of == context).then(|| range.ok()).flatten()
    }

    /// Begins it where the selection is, in whose place it comes, if none is there yet.
    fn begun(
        &mut self,
        ec: u32,
        context: &ITfContext,
        sink: &ITfCompositionSink,
    ) -> Result<ITfRange> {
        if let Some(range) = self.range(context) {
            return Ok(range);
        }
        // SAFETY: Windows' own objects, in a session for writing.
        unsafe {
            let at: ITfInsertAtSelection = context.cast()?;
            let range = at.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
            let makes: ITfContextComposition = context.cast()?;
            // An app that wants none now says so with nothing, which is an error here.
            let composition = makes.StartComposition(ec, &range, sink)?;
            let range = composition.GetRange()?;
            self.0 = Some((context.clone(), composition));
            Ok(range)
        }
    }

    /// Ends it with what it has.
    fn end(&mut self, ec: u32, context: &ITfContext) -> Result<()> {
        let Some((_, composition)) = self.0.take() else {
            return Ok(());
        };
        // SAFETY: as above.
        unsafe {
            if let Ok(range) = composition.GetRange() {
                // What is typed looks as the rest of the text.
                let _ = context
                    .GetProperty(&GUID_PROP_ATTRIBUTE)
                    .and_then(|looks| looks.Clear(ec, &range));
            }
            composition.EndComposition(ec)
        }
    }

    /// Does `change`. `look` is Windows' number for how it is shown while it is composed.
    pub fn change(
        &mut self,
        ec: u32,
        context: &ITfContext,
        sink: &ITfCompositionSink,
        look: u32,
        change: &Change,
    ) -> Result<()> {
        match change {
            Change::Composes { text, .. } if text.is_empty() && self.0.is_none() => Ok(()),
            Change::Composes { text, cursor } => {
                let range = self.begun(ec, context, sink)?;
                // SAFETY: as above.
                unsafe { range.SetText(ec, 0, text)? };
                if text.is_empty() {
                    return self.end(ec, context);
                }
                // SAFETY: as above. An app that shows it in no way of its own has it all the same.
                let _ = unsafe {
                    context
                        .GetProperty(&GUID_PROP_ATTRIBUTE)
                        .and_then(|looks| looks.SetValue(ec, &range, &number(look as i32)))
                };
                put_cursor(ec, context, &range, Some(*cursor))
            }
            Change::Types { text } => {
                // As a composition that ends at once: that is how every app takes text of an input method.
                let range = self.begun(ec, context, sink)?;
                // SAFETY: as above.
                unsafe { range.SetText(ec, 0, text)? };
                put_cursor(ec, context, &range, None)?;
                self.end(ec, context)
            }
            Change::Deletes { before, after } => {
                let beside = match self.range(context) {
                    Some(range) => range,
                    None => selection(ec, context)?.0,
                };
                // SAFETY: as above. What is behind goes first, so that nothing before it moves.
                unsafe {
                    for (count, side) in [(*after, TF_ANCHOR_END), (*before, TF_ANCHOR_START)] {
                        if count == 0 {
                            continue;
                        }
                        let count = i32::try_from(count).unwrap_or(i32::MAX);
                        let part = beside.Clone()?;
                        part.Collapse(ec, side)?;
                        let mut moved = 0;
                        match side == TF_ANCHOR_END {
                            true => part.ShiftEnd(ec, count, &mut moved, std::ptr::null())?,
                            false => part.ShiftStart(ec, -count, &mut moved, std::ptr::null())?,
                        }
                        part.SetText(ec, 0, &[])?;
                    }
                }
                Ok(())
            }
        }
    }
}

/// What kind of text the app says that it takes at `range`.
fn kind(ec: u32, context: &ITfContext, range: &ITfRange) -> Kind {
    // SAFETY: Windows' own objects, in a session, and a list that is given back with what it is in.
    let first = unsafe {
        let value = context
            .GetAppProperty(&GUID_PROP_INPUTSCOPE)
            .and_then(|scopes| scopes.GetValue(ec, range));
        value.ok().and_then(|value| {
            let inside = &value.Anonymous.Anonymous;
            if inside.vt != VT_UNKNOWN {
                return None;
            }
            let scopes: ITfInputScope = inside.Anonymous.punkVal.as_ref()?.cast().ok()?;
            let (mut all, mut count) = (std::ptr::null_mut(), 0);
            scopes.GetInputScopes(&mut all, &mut count).ok()?;
            let first = (count > 0 && !all.is_null()).then(|| *all);
            windows::Win32::System::Com::CoTaskMemFree(Some(all.cast()));
            first
        })
    };
    match first {
        Some(IS_PASSWORD) => Kind::Password,
        Some(IS_NUMERIC_PASSWORD | IS_NUMERIC_PIN) => Kind::Pin,
        Some(IS_NUMBER | IS_NUMBER_FULLWIDTH) => Kind::Number,
        Some(
            IS_TELEPHONE_FULLTELEPHONENUMBER
            | IS_TELEPHONE_COUNTRYCODE
            | IS_TELEPHONE_AREACODE
            | IS_TELEPHONE_LOCALNUMBER,
        ) => Kind::Phone,
        Some(IS_EMAIL_SMTPEMAILADDRESS | IS_EMAIL_USERNAME) => Kind::Email,
        Some(IS_URL) => Kind::Url,
        Some(IS_SEARCH | IS_SEARCH_INCREMENTAL) => Kind::Search,
        _ => Kind::Text,
    }
}

/// The whole window that the user is in.
pub fn window(context: Option<&ITfContext>) -> u32 {
    // SAFETY: only questions, about this thread and its windows.
    unsafe {
        let of = context
            .and_then(|context| context.GetActiveView().ok())
            .and_then(|view| view.GetWnd().ok())
            .filter(|window| !window.is_invalid());
        let of: HWND = of.unwrap_or_else(|| match GetFocus() {
            focus if !focus.is_invalid() => focus,
            _ => GetActiveWindow(),
        });
        GetAncestor(of, GA_ROOT).0 as usize as u32
    }
}

/// Where the text begins that `range` is at, in the whole. `None` for an app that has no such numbers.
fn place(range: &ITfRange) -> Option<(u32, u32)> {
    let (mut start, mut len) = (0, 0);
    let of: ITfRangeACP = range.cast().ok()?;
    // SAFETY: Windows' own object, and two places.
    unsafe { of.GetExtent(&mut start, &mut len) }.ok()?;
    Some((u32::try_from(start).ok()?, u32::try_from(len).ok()?))
}

fn text(ec: u32, range: &ITfRange, most: usize) -> Result<Vec<u16>> {
    let mut text = vec![0; most];
    let mut len = 0;
    // SAFETY: as much room as said.
    unsafe { range.GetText(ec, 0, &mut text, &mut len)? };
    text.truncate(len as usize);
    Ok(text)
}

/// The place where the user types in `context`, as it is now.
pub fn read(ec: u32, context: &ITfContext, composed: &Composed) -> Result<Editor> {
    let mut editor = Editor {
        window: window(Some(context)),
        ..Editor::default()
    };
    // A field for a password and a view that reads keys have it so that no input method is to be there.
    let is_off = |name| compartment(context, name).is_some_and(|value| value != 0);
    if is_off(&GUID_COMPARTMENT_KEYBOARD_DISABLED) || is_off(&GUID_COMPARTMENT_EMPTYCONTEXT) {
        return Ok(editor);
    }
    let (range, is_backwards) = selection(ec, context)?;
    editor.kind = kind(ec, context, &range);
    // SAFETY: Windows' own objects, in a session, and places for what is answered.
    unsafe {
        let status = context.GetStatus()?;
        let cursor = composed.range(context).unwrap_or(range.Clone()?);
        let (mut at, mut is_cut) = (RECT::default(), false.into());
        let view = context.GetActiveView()?;
        if view.GetTextExt(ec, &cursor, &mut at, &mut is_cut).is_ok() {
            // The list of an input method is beside the end of what is composed.
            let is_line = at.bottom > at.top;
            editor.cursor = is_line.then_some([at.right, at.top, at.right + 1, at.bottom]);
        }
        // An app of the older way has no text that could be read: only what is composed is there.
        if status.dwStaticFlags & TF_SS_TRANSITORY != 0 {
            return Ok(editor);
        }
        let Some((first, len)) = place(&range) else {
            return Ok(editor);
        };
        // A selection that is longer than what is told of is told by its moving end alone.
        let (from, to) = match len as usize > BESIDE {
            true if is_backwards => (first, first),
            true => (first + len, first + len),
            false => (first, first + len),
        };
        if from == to && len != 0 {
            range.Collapse(
                ec,
                if is_backwards {
                    TF_ANCHOR_START
                } else {
                    TF_ANCHOR_END
                },
            )?;
        }
        let part = range.Clone()?;
        let mut moved = 0;
        part.ShiftStart(ec, -(BESIDE as i32), &mut moved, std::ptr::null())?;
        part.ShiftEnd(ec, BESIDE as i32, &mut moved, std::ptr::null())?;
        let Some((start, _)) = place(&part) else {
            return Ok(editor);
        };
        editor.text = text(ec, &part, 3 * BESIDE)?;
        editor.start = start;
        editor.selection = if is_backwards { (to, from) } else { (from, to) };
        let end = start + editor.text.len() as u32;
        if let Some((first, len)) = composed.range(context).and_then(|range| place(&range)) {
            editor.composed = (first.clamp(start, end), (first + len).clamp(start, end));
        }
        // An app that says one thing of its text and gives another is told of as one without any.
        if from < start || to > end {
            (editor.text, editor.start) = (Vec::new(), 0);
            (editor.selection, editor.composed) = ((0, 0), (0, 0));
        }
    }
    Ok(editor)
}
