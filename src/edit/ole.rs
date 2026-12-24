//! A process-lifetime IRichEditOleCallback for the read-only preview.
//! Rich Edit needs backing storage to keep pictures from RTF streams.
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{E_NOINTERFACE, E_NOTIMPL},
        System::Com::{
            StructuredStorage::StgCreateDocfile, STGM_CREATE, STGM_DELETEONRELEASE, STGM_READWRITE,
            STGM_SHARE_EXCLUSIVE,
        },
    },
};
type Ptr = *mut c_void;
#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> i32,
    add: extern "system" fn(Ptr) -> u32,
    release: extern "system" fn(Ptr) -> u32,
    storage: unsafe extern "system" fn(Ptr, *mut Ptr) -> i32,
    context: extern "system" fn(Ptr, Ptr, Ptr, Ptr) -> i32,
    show: extern "system" fn(Ptr, i32) -> i32,
    insert: extern "system" fn(Ptr, Ptr, Ptr, i32) -> i32,
    delete: extern "system" fn(Ptr, Ptr) -> i32,
    accept: extern "system" fn(Ptr, Ptr, Ptr, u32, i32, Ptr) -> i32,
    help: extern "system" fn(Ptr, i32) -> i32,
    clip: extern "system" fn(Ptr, Ptr, u32, Ptr) -> i32,
    drag: extern "system" fn(Ptr, i32, u32, Ptr) -> i32,
    menu: extern "system" fn(Ptr, u16, Ptr, Ptr, Ptr) -> i32,
}
unsafe extern "system" fn query(this: Ptr, id: *const GUID, out: *mut Ptr) -> i32 {
    let guid = &*id;
    if [0x00000000, 0x00020d03].contains(&guid.data1)
        && guid.data2 == 0
        && guid.data3 == 0
        && guid.data4 == [192, 0, 0, 0, 0, 0, 0, 70]
    {
        *out = this;
        0
    } else {
        *out = null_mut();
        E_NOINTERFACE
    }
}
extern "system" fn count(_: Ptr) -> u32 {
    1
}
unsafe extern "system" fn storage(_: Ptr, out: *mut Ptr) -> i32 {
    StgCreateDocfile(
        null(),
        STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE,
        0,
        out,
    )
}
extern "system" fn context(_: Ptr, _: Ptr, _: Ptr, _: Ptr) -> i32 {
    E_NOTIMPL
}
extern "system" fn show(_: Ptr, _: i32) -> i32 {
    E_NOTIMPL
}
extern "system" fn insert(_: Ptr, _: Ptr, _: Ptr, _: i32) -> i32 {
    0
}
extern "system" fn delete(_: Ptr, _: Ptr) -> i32 {
    0
}
extern "system" fn accept(_: Ptr, _: Ptr, _: Ptr, _: u32, _: i32, _: Ptr) -> i32 {
    E_NOTIMPL
}
extern "system" fn clip(_: Ptr, _: Ptr, _: u32, _: Ptr) -> i32 {
    E_NOTIMPL
}
extern "system" fn drag(_: Ptr, _: i32, _: u32, _: Ptr) -> i32 {
    E_NOTIMPL
}
extern "system" fn menu(_: Ptr, _: u16, _: Ptr, _: Ptr, _: Ptr) -> i32 {
    E_NOTIMPL
}
static CALLBACK: &Methods = &Methods {
    query,
    add: count,
    release: count,
    storage,
    context,
    show,
    insert,
    delete,
    accept,
    help: show,
    clip,
    drag,
    menu,
};
pub fn install(ed: super::Edit) {
    ed.send(
        super::WM_USER + 70,
        0,
        (&CALLBACK as *const &Methods) as isize,
    );
}
