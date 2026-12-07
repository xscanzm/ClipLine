use std::path::PathBuf;
use windows::core::{implement, Error, HRESULT, PCWSTR};
use windows::Win32::Foundation::{BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, HANDLE, HGLOBAL, S_OK};
use windows::Win32::System::Com::{
    IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT, FORMATETC,
    STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, CF_DIB, CF_HDROP, CF_TEXT, CF_UNICODETEXT,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::SHCreateStdEnumFmtEtc;

use crate::clipboard::{build_hdrop_bytes, build_unicode_text_bytes};

#[implement(IDropSource)]
struct ClipDropSource;

impl IDropSource_Impl for ClipDropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

struct FormatPayload {
    cf: u16,
    bytes: Vec<u8>,
}

#[implement(IDataObject)]
struct ClipDataObject {
    payloads: Vec<FormatPayload>,
}

impl ClipDataObject {
    fn find_payload(&self, pformatetc: *const FORMATETC) -> Option<&FormatPayload> {
        let fmt = unsafe { pformatetc.as_ref()? };
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return None;
        }
        if fmt.dwAspect != DVASPECT_CONTENT.0 {
            return None;
        }
        self.payloads.iter().find(|p| p.cf == fmt.cfFormat)
    }
}

unsafe fn alloc_hglobal_medium(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
    let hg: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?;
    let ptr = GlobalLock(hg) as *mut u8;
    if ptr.is_null() {
        return Err(Error::from_win32());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    let _ = GlobalUnlock(hg);
    Ok(STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: hg },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    })
}

impl IDataObject_Impl for ClipDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let Some(payload) = self.find_payload(pformatetcin) else {
            return Err(Error::from(DV_E_FORMATETC));
        };
        unsafe { alloc_hglobal_medium(&payload.bytes) }
    }

    fn GetDataHere(&self, _pformatetc: *const FORMATETC, _pmedium: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        if self.find_payload(pformatetc).is_some() {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        unsafe {
            if let (Some(in_ref), Some(out_ref)) = (pformatectin.as_ref(), pformatetcout.as_mut()) {
                *out_ref = *in_ref;
                out_ref.ptd = std::ptr::null_mut();
            }
        }
        HRESULT(0x0004_0130) // DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> windows::core::Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dwdirection != 1 {
            // DATADIR_GET = 1
            return Err(Error::from(E_NOTIMPL));
        }
        let fmts: Vec<FORMATETC> = self
            .payloads
            .iter()
            .map(|p| FORMATETC {
                cfFormat: p.cf,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            })
            .collect();
        unsafe { SHCreateStdEnumFmtEtc(&fmts) }
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Option<&windows::Win32::System::Com::IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(Error::from(E_NOTIMPL))
    }
}

pub fn start_text_drag(text: &str) -> bool {
    let mut ansi_bytes = text.as_bytes().to_vec();
    ansi_bytes.push(0);
    let payloads = vec![
        FormatPayload {
            cf: CF_UNICODETEXT.0,
            bytes: build_unicode_text_bytes(text),
        },
        FormatPayload {
            cf: CF_TEXT.0,
            bytes: ansi_bytes,
        },
    ];
    run_drag(payloads)
}

pub fn start_file_drag(path: PathBuf, dib_bytes: Option<Vec<u8>>) -> bool {
    let mut payloads = vec![
        FormatPayload {
            cf: CF_HDROP.0,
            bytes: build_hdrop_bytes(std::slice::from_ref(&path)),
        },
        FormatPayload {
            cf: CF_UNICODETEXT.0,
            bytes: build_unicode_text_bytes(&path.to_string_lossy()),
        },
    ];
    if let Some(dib) = dib_bytes {
        payloads.push(FormatPayload { cf: CF_DIB.0, bytes: dib });
    }
    run_drag(payloads)
}

fn run_drag(payloads: Vec<FormatPayload>) -> bool {
    let data_obj: IDataObject = ClipDataObject { payloads }.into();
    let drop_src: IDropSource = ClipDropSource.into();
    let mut effect = DROPEFFECT(0);
    unsafe {
        DoDragDrop(
            &data_obj,
            &drop_src,
            DROPEFFECT_COPY | DROPEFFECT_MOVE,
            &mut effect,
        ) == windows::Win32::Foundation::DRAGDROP_S_DROP
    }
}

#[allow(dead_code)]
fn _unused(_: HANDLE, _: PCWSTR) {}
