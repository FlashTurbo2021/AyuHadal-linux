//! Lazy system Media Foundation API bindings. A Windows N installation without
//! the feature pack can start Hadal; only the specific media operation fails.
//! ABI signatures match the windows 0.58 bindings. DLLs are loaded exclusively
//! from System32 and kept for the life of decoder COM objects.
#![allow(non_snake_case)]
use windows::{core as windows_core,Win32::Media::MediaFoundation::*};
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW,GetProcAddress,LOAD_LIBRARY_SEARCH_SYSTEM32};
use std::ptr::null_mut;
unsafe fn resolve(lib:&str,name:&[u8])->windows_core::Result<usize>{
    let dll:Vec<u16>=lib.encode_utf16().chain([0]).collect();
    let module=LoadLibraryExW(dll.as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32);
    if module.is_null(){return Err(windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))}
    GetProcAddress(module,name.as_ptr()).map(|p|p as usize).ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007f_u32 as i32)))
}
pub unsafe fn MFStartup(version: u32, dwflags: u32) -> windows_core::Result<()> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFStartup\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(u32, u32)->windows_core::HRESULT=core::mem::transmute(address);
    function(version, dwflags).ok()
}
pub unsafe fn MFShutdown() -> windows_core::Result<()> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFShutdown\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn()->windows_core::HRESULT=core::mem::transmute(address);
    function().ok()
}
pub unsafe fn MFCreateMFByteStreamOnStream<P0>(pstream: P0) -> windows_core::Result<IMFByteStream>
where
    P0: windows_core::Param<windows::Win32::System::Com::IStream>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateMFByteStreamOnStream\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(* mut core::ffi::c_void, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(pstream.param().abi(), &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateSourceResolver() -> windows_core::Result<IMFSourceResolver> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateSourceResolver\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(&mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateTopology() -> windows_core::Result<IMFTopology> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFCreateTopology\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(&mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateTopologyNode(nodetype: MF_TOPOLOGY_TYPE) -> windows_core::Result<IMFTopologyNode> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFCreateTopologyNode\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(MF_TOPOLOGY_TYPE, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(nodetype, &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateVideoRendererActivate<P0>(hwndvideo: P0) -> windows_core::Result<IMFActivate>
where
    P0: windows_core::Param<windows::Win32::Foundation::HWND>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFCreateVideoRendererActivate\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(windows::Win32::Foundation:: HWND, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(hwndvideo.param().abi(), &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateAudioRendererActivate() -> windows_core::Result<IMFActivate> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFCreateAudioRendererActivate\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(&mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateMediaSession<P0>(pconfiguration: P0) -> windows_core::Result<IMFMediaSession>
where
    P0: windows_core::Param<IMFAttributes>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFCreateMediaSession\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(* mut core::ffi::c_void, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(pconfiguration.param().abi(), &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFGetService<P0>(punkobject: P0, guidservice: *const windows_core::GUID, riid: *const windows_core::GUID, ppvobject: *mut *mut core::ffi::c_void) -> windows_core::Result<()>
where
    P0: windows_core::Param<windows_core::IUnknown>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFGetService\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(* mut core::ffi::c_void, *const windows_core::GUID, *const windows_core::GUID, *mut *mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    function(punkobject.param().abi(), guidservice, riid, ppvobject).ok()
}
pub unsafe fn MFCreateAttributes(ppmfattributes: *mut Option<IMFAttributes>, cinitialsize: u32) -> windows_core::Result<()> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateAttributes\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void, u32)->windows_core::HRESULT=core::mem::transmute(address);
    function(core::mem::transmute(ppmfattributes), cinitialsize).ok()
}
pub unsafe fn MFEnumDeviceSources(attrs: &IMFAttributes, devices:*mut *mut Option<IMFActivate>, count:*mut u32) -> windows_core::Result<()> {
    use windows_core::Interface;
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mf.dll",b"MFEnumDeviceSources\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut Option<IMFActivate>, *mut u32)->windows_core::HRESULT=core::mem::transmute(address);
    function(attrs.as_raw(), devices, count).ok()
}

pub unsafe fn MFCreateSourceReaderFromMediaSource(source:&IMFMediaSource, attrs:&IMFAttributes) -> windows_core::Result<IMFSourceReader> {
    use windows_core::Interface;
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfreadwrite.dll",b"MFCreateSourceReaderFromMediaSource\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut core::ffi::c_void, *mut core::ffi::c_void, *mut *mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut raw = core::ptr::null_mut();
    function(source.as_raw(), attrs.as_raw(), &mut raw).and_then(|| windows_core::Type::from_abi(raw))
}

pub unsafe fn MFCreateSourceReaderFromURL<P0, P1>(pwszurl: P0, pattributes: P1) -> windows_core::Result<IMFSourceReader>
where
    P0: windows_core::Param<windows_core::PCWSTR>,
    P1: windows_core::Param<IMFAttributes>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfreadwrite.dll",b"MFCreateSourceReaderFromURL\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(windows_core::PCWSTR, * mut core::ffi::c_void, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(pwszurl.param().abi(), pattributes.param().abi(), &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateMediaType() -> windows_core::Result<IMFMediaType> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateMediaType\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(&mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateSinkWriterFromURL<P0, P1, P2>(pwszoutputurl: P0, pbytestream: P1, pattributes: P2) -> windows_core::Result<IMFSinkWriter>
where
    P0: windows_core::Param<windows_core::PCWSTR>,
    P1: windows_core::Param<IMFByteStream>,
    P2: windows_core::Param<IMFAttributes>,
{
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfreadwrite.dll",b"MFCreateSinkWriterFromURL\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(windows_core::PCWSTR, * mut core::ffi::c_void, * mut core::ffi::c_void, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(pwszoutputurl.param().abi(), pbytestream.param().abi(), pattributes.param().abi(), &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateMemoryBuffer(cbmaxlength: u32) -> windows_core::Result<IMFMediaBuffer> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateMemoryBuffer\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(u32, *mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(cbmaxlength, &mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
pub unsafe fn MFCreateSample() -> windows_core::Result<IMFSample> {
    static FUNCTION:OnceLock<Option<usize>>=OnceLock::new();
    let address=*FUNCTION.get_or_init(||resolve("mfplat.dll",b"MFCreateSample\0").ok());
    let address=address.ok_or_else(||windows_core::Error::from_hresult(windows_core::HRESULT(0x8007007e_u32 as i32)))?;
    let function:unsafe extern "system" fn(*mut * mut core::ffi::c_void)->windows_core::HRESULT=core::mem::transmute(address);
    let mut result__ = core::mem::zeroed();
    function(&mut result__).and_then(|| windows_core::Type::from_abi(result__))
}
