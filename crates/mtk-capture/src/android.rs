//! Android implementation: binder NDK FFI, DMA-BUF allocation, and the capture session.
//!
//! The public NDK has no service-manager API, so `AServiceManager_checkService`
//! is resolved with `dlsym` from the device's `libbinder_ndk.so`. Parcels are
//! written by hand with the C API. Field order and types must match the HAL's
//! AIDL exactly (see `docs/mediatek-tv/findings.md`); a mismatch is reported by
//! the HAL as an error code, not by binder.
//!
//! Safety invariants:
//!
//! - Each `Hal` owns one strong reference to a HAL binder, taken from
//!   `AServiceManager_checkService` and released exactly once in `Drop`.
//! - Every input parcel comes from `AIBinder_prepareTransaction` and is either
//!   consumed by `AIBinder_transact` or deleted on a marshalling error. Every
//!   reply parcel and `AStatus` is owned by a guard that deletes it.
//! - `AIBinder` class descriptors are `'static` C strings, since a class keeps
//!   the pointer for the life of the process.
//! - The DMA-BUF mapping is created with the buffer's exact length, is only read
//!   while `Capture` is alive, and is unmapped before its file descriptor closes.
//! - The HAL writes the buffer only inside `captureOnce`, which returns before
//!   the frame is copied out, so reads never race a hardware write.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::convert::{Hdr10Converter, bgra8888_to_rgb8, sdr_bt709_to_rgb8};
use crate::{CaptureOptions, CapturePoint, Error, FrameOrigin, RgbFrame, SourceEncoding};

const SERVICE: &CStr = c"vendor.mediatek.hardware.capture.ICapture/default";
const DESCRIPTOR: &CStr = c"vendor.mediatek.hardware.capture.ICapture";
static CAPTURE_CLASS: OnceLock<usize> = OnceLock::new();

// MediaTek picture-quality HAL, used only to read how the input is encoded.
const PQ_SERVICE: &CStr = c"vendor.mediatek.hardware.pq.IPq/default";
const PQ_DESCRIPTOR: &CStr = c"vendor.mediatek.hardware.pq.IPq";
static PQ_CLASS: OnceLock<usize> = OnceLock::new();
// getHdrType(int id, out EN_RETURN_VALUE[], out EN_PQ_HDR_TYPE[]).
const PQ_TX_GET_HDR_TYPE: u32 = 34;
/// `EN_PQ_HDR_TYPE` observed on the reference TV: 0 SDR, 1 Dolby Vision, 2 HDR10/HDR10+.
const PQ_HDR_TYPE_SDR: i32 = 0;
// getCapturePointInfo(int id, EN_PQ_DIP_CAPTURE_POINT point, out RetCapturePointInfo).
const PQ_TX_GET_CAPTURE_POINT_INFO: u32 = 31;
/// `enColorFormat` for RGB input. `YCbCr` inputs report non-zero values
/// (1 for the Xbox's HDR10 output on the reference TV).
const PQ_COLOR_FORMAT_RGB: i32 = 0;

/// How often the input's HDR type and encoding are re-read in source/auto mode.
const SIGNAL_REFRESH: Duration = Duration::from_secs(1);
/// How long auto mode stays on the output point after the source point failed.
const SOURCE_RETRY: Duration = Duration::from_secs(10);
const DMA_HEAP: &CStr = c"/dev/dma_heap/mtk_dip_capture_uncached";

// ICapture transaction codes (declaration order from the HAL's NDK stubs).
const TX_CAPTURE_ONCE: u32 = 1;
const TX_CLOSE: u32 = 3;
const TX_OPEN: u32 = 7;
const TX_SET_CAPTURE_INFO: u32 = 10;

// CaptureInfo values that work on the reference TV.
const HW_ENGINE: i8 = 2;
const FORMAT_BGRA8888: i32 = 4;
const FORMAT_ARGB2101010: i32 = 64;
const HAL_CAPTURE_POINT_OUTPUT: i32 = 10;
const HAL_CAPTURE_POINT_SOURCE: i32 = 0;
const NOMINAL_FPS: i32 = 60;
/// `CaptureReturn` for a protected (HDCP) source; TCL's own client treats it as
/// "source is secure, cannot be captured".
const HAL_ERROR_PROTECTED: i32 = 31;

const STATUS_OK: i32 = 0;
// _IOWR('H', 0, struct dma_heap_allocation_data) with a 24-byte argument.
const DMA_HEAP_IOCTL_ALLOC: u32 = 0xC018_4800;

#[repr(C)]
struct AIBinder {
    _opaque: [u8; 0],
}
#[repr(C)]
struct AIBinderClass {
    _opaque: [u8; 0],
}
#[repr(C)]
struct AParcel {
    _opaque: [u8; 0],
}
#[repr(C)]
struct AStatus {
    _opaque: [u8; 0],
}

type BinderStatus = i32;
type OnCreate = extern "C" fn(*mut c_void) -> *mut c_void;
type OnDestroy = extern "C" fn(*mut c_void);
type OnTransact = extern "C" fn(*mut AIBinder, u32, *const AParcel, *mut AParcel) -> BinderStatus;

#[link(name = "binder_ndk")]
unsafe extern "C" {
    fn AIBinder_Class_define(
        descriptor: *const c_char,
        on_create: OnCreate,
        on_destroy: OnDestroy,
        on_transact: OnTransact,
    ) -> *mut AIBinderClass;
    fn AIBinder_associateClass(binder: *mut AIBinder, class: *const AIBinderClass) -> bool;
    fn AIBinder_decStrong(binder: *mut AIBinder);
    fn AIBinder_prepareTransaction(binder: *mut AIBinder, input: *mut *mut AParcel)
    -> BinderStatus;
    fn AIBinder_transact(
        binder: *mut AIBinder,
        code: u32,
        input: *mut *mut AParcel,
        output: *mut *mut AParcel,
        flags: u32,
    ) -> BinderStatus;
    fn AParcel_delete(parcel: *mut AParcel);
    fn AParcel_getDataPosition(parcel: *const AParcel) -> i32;
    fn AParcel_setDataPosition(parcel: *const AParcel, position: i32) -> BinderStatus;
    fn AParcel_writeInt32(parcel: *mut AParcel, value: i32) -> BinderStatus;
    fn AParcel_writeInt64(parcel: *mut AParcel, value: i64) -> BinderStatus;
    fn AParcel_writeByte(parcel: *mut AParcel, value: i8) -> BinderStatus;
    fn AParcel_writeBool(parcel: *mut AParcel, value: bool) -> BinderStatus;
    fn AParcel_writeInt32Array(
        parcel: *mut AParcel,
        values: *const i32,
        length: i32,
    ) -> BinderStatus;
    fn AParcel_writeParcelFileDescriptor(parcel: *mut AParcel, fd: c_int) -> BinderStatus;
    fn AParcel_readInt32(parcel: *const AParcel, value: *mut i32) -> BinderStatus;
    fn AParcel_readStatusHeader(parcel: *const AParcel, status: *mut *mut AStatus) -> BinderStatus;
    fn AStatus_isOk(status: *const AStatus) -> bool;
    fn AStatus_getDescription(status: *const AStatus) -> *const c_char;
    fn AStatus_deleteDescription(description: *const c_char);
    fn AStatus_delete(status: *mut AStatus);
}

// The client-side class never receives transactions; these callbacks exist only
// because AIBinder_Class_define requires them.
extern "C" fn on_create(args: *mut c_void) -> *mut c_void {
    args
}
extern "C" fn on_destroy(_user_data: *mut c_void) {}
extern "C" fn on_transact(
    _binder: *mut AIBinder,
    _code: u32,
    _input: *const AParcel,
    _output: *mut AParcel,
) -> BinderStatus {
    // STATUS_UNKNOWN_TRANSACTION
    -74
}

/// One client class per interface descriptor, created once. The pointer is
/// stored as an address because raw pointers are not `Sync`.
fn binder_class(slot: &'static OnceLock<usize>, descriptor: &'static CStr) -> *const AIBinderClass {
    let address = *slot.get_or_init(|| {
        // SAFETY: the descriptor is 'static and the callbacks are valid for the process.
        let class = unsafe {
            AIBinder_Class_define(descriptor.as_ptr(), on_create, on_destroy, on_transact)
        };
        class as usize
    });
    address as *const AIBinderClass
}

type CheckService = unsafe extern "C" fn(*const c_char) -> *mut AIBinder;

fn check_service() -> Result<CheckService, Error> {
    // SAFETY: dlopen/dlsym are called with valid C strings. The library handle
    // is intentionally never closed, so the resolved symbol stays valid.
    unsafe {
        let library = libc::dlopen(c"libbinder_ndk.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return Err(Error::Unavailable(
                "cannot load libbinder_ndk.so".to_owned(),
            ));
        }
        let symbol = libc::dlsym(library, c"AServiceManager_checkService".as_ptr());
        if symbol.is_null() {
            return Err(Error::Unavailable(
                "AServiceManager_checkService is not exported".to_owned(),
            ));
        }
        Ok(std::mem::transmute::<*mut c_void, CheckService>(symbol))
    }
}

/// Writes into an input parcel that is still owned by the transaction.
struct Writer(*mut AParcel);

type WriteResult = Result<(), BinderStatus>;

fn check(status: BinderStatus) -> WriteResult {
    if status == STATUS_OK {
        Ok(())
    } else {
        Err(status)
    }
}

// SAFETY (all methods): self.0 is a live parcel from AIBinder_prepareTransaction.
impl Writer {
    fn i32(&mut self, value: i32) -> WriteResult {
        check(unsafe { AParcel_writeInt32(self.0, value) })
    }
    fn i64(&mut self, value: i64) -> WriteResult {
        check(unsafe { AParcel_writeInt64(self.0, value) })
    }
    fn byte(&mut self, value: i8) -> WriteResult {
        check(unsafe { AParcel_writeByte(self.0, value) })
    }
    fn bool(&mut self, value: bool) -> WriteResult {
        check(unsafe { AParcel_writeBool(self.0, value) })
    }
    fn empty_i32_array(&mut self) -> WriteResult {
        check(unsafe { AParcel_writeInt32Array(self.0, std::ptr::null(), 0) })
    }
    fn file_descriptor(&mut self, fd: c_int) -> WriteResult {
        // The parcel duplicates the descriptor; ownership stays with the caller.
        check(unsafe { AParcel_writeParcelFileDescriptor(self.0, fd) })
    }

    /// A non-null structured parcelable: marker, then size-prefixed fields.
    fn parcelable(&mut self, fields: impl FnOnce(&mut Self) -> WriteResult) -> WriteResult {
        self.i32(1)?;
        let start = unsafe { AParcel_getDataPosition(self.0) };
        self.i32(0)?;
        fields(self)?;
        let end = unsafe { AParcel_getDataPosition(self.0) };
        check(unsafe { AParcel_setDataPosition(self.0, start) })?;
        self.i32(end - start)?;
        check(unsafe { AParcel_setDataPosition(self.0, end) })
    }
}

/// Owns a reply parcel.
struct Reply(NonNull<AParcel>);

impl Reply {
    fn i32(&self, call: &'static str) -> Result<i32, Error> {
        let mut value = 0;
        // SAFETY: self.0 is a live reply parcel and `value` is a valid out-pointer.
        let status = unsafe { AParcel_readInt32(self.0.as_ptr(), &raw mut value) };
        if status == STATUS_OK {
            Ok(value)
        } else {
            Err(Error::Binder {
                call,
                detail: format!("reading reply failed with status {status}"),
            })
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        // SAFETY: the reply is owned here and deleted exactly once.
        unsafe { AParcel_delete(self.0.as_ptr()) }
    }
}

/// Reads and validates the AIDL status header of a reply.
fn read_status(reply: &Reply, call: &'static str) -> Result<(), Error> {
    let mut status: *mut AStatus = std::ptr::null_mut();
    // SAFETY: reply is live; on success `status` is an owned AStatus we delete.
    unsafe {
        let code = AParcel_readStatusHeader(reply.0.as_ptr(), &raw mut status);
        if code != STATUS_OK || status.is_null() {
            return Err(Error::Binder {
                call,
                detail: format!("status header unreadable ({code})"),
            });
        }
        let result = if AStatus_isOk(status) {
            Ok(())
        } else {
            let description = AStatus_getDescription(status);
            let detail = if description.is_null() {
                "exception without description".to_owned()
            } else {
                let text = CStr::from_ptr(description).to_string_lossy().into_owned();
                AStatus_deleteDescription(description);
                text
            };
            Err(Error::Binder { call, detail })
        };
        AStatus_delete(status);
        result
    }
}

/// A strong reference to one HAL service, associated with its client class.
/// The reference is released exactly once, in `Drop`.
struct Hal {
    binder: NonNull<AIBinder>,
}

impl Hal {
    fn connect(
        service: &'static CStr,
        descriptor: &'static CStr,
        class: &'static OnceLock<usize>,
    ) -> Result<Self, Error> {
        let check_service = check_service()?;
        // SAFETY: `service` is a valid C string; a non-null result is a strong reference.
        let binder = NonNull::new(unsafe { check_service(service.as_ptr()) }).ok_or_else(|| {
            Error::Unavailable(format!("{} is not registered", service.to_string_lossy()))
        })?;
        // From here on, `Drop` releases the reference, including on the error path.
        let hal = Self { binder };
        // SAFETY: binder is live and the class pointer is valid for the process.
        if !unsafe { AIBinder_associateClass(hal.binder.as_ptr(), binder_class(class, descriptor)) }
        {
            return Err(Error::Unavailable(format!(
                "{} has an unexpected interface descriptor",
                service.to_string_lossy()
            )));
        }
        Ok(hal)
    }

    fn transact(
        &self,
        call: &'static str,
        code: u32,
        write: impl FnOnce(&mut Writer) -> WriteResult,
    ) -> Result<Reply, Error> {
        let mut input: *mut AParcel = std::ptr::null_mut();
        // SAFETY: binder is live; `input` receives an owned parcel on success.
        let status = unsafe { AIBinder_prepareTransaction(self.binder.as_ptr(), &raw mut input) };
        if status != STATUS_OK || input.is_null() {
            return Err(Error::Binder {
                call,
                detail: format!("prepareTransaction failed ({status})"),
            });
        }
        if let Err(status) = write(&mut Writer(input)) {
            // SAFETY: the parcel was not consumed by a transaction.
            unsafe { AParcel_delete(input) };
            return Err(Error::Binder {
                call,
                detail: format!("marshalling failed ({status})"),
            });
        }
        let mut output: *mut AParcel = std::ptr::null_mut();
        // SAFETY: AIBinder_transact consumes `input` whatever the outcome.
        let status = unsafe {
            AIBinder_transact(
                self.binder.as_ptr(),
                code,
                &raw mut input,
                &raw mut output,
                0,
            )
        };
        let reply = NonNull::new(output).map(Reply);
        if status != STATUS_OK {
            return Err(Error::Binder {
                call,
                detail: format!("transact failed ({status})"),
            });
        }
        let reply = reply.ok_or_else(|| Error::Binder {
            call,
            detail: "empty reply".to_owned(),
        })?;
        read_status(&reply, call)?;
        Ok(reply)
    }

    /// Reads the input's HDR type from the PQ HAL (`getHdrType(0)`). The reply
    /// holds a return-code array and a type array; the highest type is used
    /// (unused slots report 0).
    fn hdr_type(&self) -> Result<i32, Error> {
        const CALL: &str = "getHdrType";
        // Arguments: id, then the expected lengths of the two `out` arrays.
        let reply = self.transact(CALL, PQ_TX_GET_HDR_TYPE, |w| {
            w.i32(0)?;
            w.i32(1)?;
            w.i32(1)
        })?;
        let read_array = |reply: &Reply| -> Result<Vec<i32>, Error> {
            let len = reply.i32(CALL)?;
            let len = usize::try_from(len).unwrap_or(0).min(16);
            (0..len).map(|_| reply.i32(CALL)).collect()
        };
        let codes = read_array(&reply)?;
        if let Some(&code) = codes.iter().find(|&&code| code != 0) {
            return Err(Error::Hal { call: CALL, code });
        }
        Ok(read_array(&reply)?
            .into_iter()
            .max()
            .unwrap_or(PQ_HDR_TYPE_SDR))
    }
}

impl Hal {
    /// Reads how the source capture point's components are encoded, from the
    /// PQ HAL's `getCapturePointInfo(0, 0)`.
    ///
    /// The reply is `RetCapturePointInfo { int ret; { ST_CAPTURE_POINT_INFO {
    /// width, height, enColorFormat, u8pEngine, enDataRange, enColorSpace,
    /// enTransferCharacter, enMatrixCoef, u8Aid }, ... } }`, each parcelable
    /// prefixed by a non-null marker and its size. Only the fields up to
    /// `enColorFormat` are read.
    fn source_encoding(&self) -> Result<SourceEncoding, Error> {
        const CALL: &str = "getCapturePointInfo";
        let reply = self.transact(CALL, PQ_TX_GET_CAPTURE_POINT_INFO, |w| {
            w.i32(0)?;
            w.i32(HAL_CAPTURE_POINT_SOURCE)
        })?;
        let parcelable_header = |reply: &Reply| -> Result<(), Error> {
            match reply.i32(CALL)? {
                1 => reply.i32(CALL).map(|_size| ()),
                _ => Err(Error::Binder {
                    call: CALL,
                    detail: "null capture point info".to_owned(),
                }),
            }
        };
        parcelable_header(&reply)?;
        match reply.i32(CALL)? {
            0 => {}
            code => return Err(Error::Hal { call: CALL, code }),
        }
        parcelable_header(&reply)?;
        parcelable_header(&reply)?;
        let _width = reply.i32(CALL)?;
        let _height = reply.i32(CALL)?;
        Ok(match reply.i32(CALL)? {
            PQ_COLOR_FORMAT_RGB => SourceEncoding::Rgb,
            _ => SourceEncoding::YCbCr,
        })
    }
}

/// How the input is encoded, as last read from the PQ HAL.
#[derive(Clone, Copy, Debug)]
struct InputSignal {
    hdr_type: i32,
    encoding: SourceEncoding,
}

impl Drop for Hal {
    fn drop(&mut self) {
        // SAFETY: releases the strong reference taken in `connect`, exactly once.
        unsafe { AIBinder_decStrong(self.binder.as_ptr()) };
    }
}

/// A mapped DMA-BUF from the DIP capture heap.
struct DmaBuffer {
    map: NonNull<u8>,
    len: usize,
    fd: OwnedFd,
}

impl DmaBuffer {
    fn allocate(len: usize) -> Result<Self, Error> {
        #[repr(C)]
        struct AllocationData {
            len: u64,
            fd: u32,
            fd_flags: u32,
            heap_flags: u64,
        }
        let io = |context: &'static str| Error::Io {
            context,
            source: std::io::Error::last_os_error(),
        };
        // SAFETY: DMA_HEAP is a valid C string; the returned descriptor is owned.
        let heap = unsafe { libc::open(DMA_HEAP.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if heap < 0 {
            return Err(io("open /dev/dma_heap/mtk_dip_capture_uncached"));
        }
        // SAFETY: `heap` was just opened and is not owned elsewhere.
        let heap = unsafe { OwnedFd::from_raw_fd(heap) };
        let flags = u32::try_from(libc::O_RDWR | libc::O_CLOEXEC).unwrap_or(0);
        let mut data = AllocationData {
            len: len as u64,
            fd: 0,
            fd_flags: flags,
            heap_flags: 0,
        };
        // SAFETY: `data` matches struct dma_heap_allocation_data and outlives the call.
        #[allow(clippy::cast_possible_wrap)] // ioctl request numbers are bit patterns.
        let result =
            unsafe { libc::ioctl(heap.as_raw_fd(), DMA_HEAP_IOCTL_ALLOC as _, &raw mut data) };
        if result < 0 {
            return Err(io("DMA_HEAP_IOCTL_ALLOC"));
        }
        let raw_fd = c_int::try_from(data.fd).map_err(|_| Error::Io {
            context: "DMA_HEAP_IOCTL_ALLOC",
            source: std::io::Error::other("descriptor out of range"),
        })?;
        // SAFETY: the kernel returned a new descriptor that we now own.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        // SAFETY: mapping `len` bytes of a buffer that is at least `len` long.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io("mmap capture buffer"));
        }
        let map = NonNull::new(map.cast::<u8>()).ok_or_else(|| io("mmap capture buffer"))?;
        Ok(Self { map, len, fd })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is `len` bytes, readable, and lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr(), self.len) }
    }
}

impl Drop for DmaBuffer {
    fn drop(&mut self) {
        // SAFETY: unmapping the exact region mapped in `allocate`, before `fd` closes.
        unsafe {
            libc::munmap(self.map.as_ptr().cast(), self.len);
        }
    }
}

/// An open capture session on the MediaTek capture HAL.
///
/// Deliberately neither `Send` nor `Sync`, like the KMS reader.
pub struct Capture {
    hal: Hal,
    /// PQ HAL for the input's HDR type and encoding; `None` when it isn't
    /// reachable, in which case the source point is decoded as PQ `YCbCr`.
    pq: Option<Hal>,
    session_id: i32,
    options: CaptureOptions,
    buffer: DmaBuffer,
    staging: Vec<u8>,
    hdr10: Hdr10Converter,
    /// Last input signal read from the PQ HAL and when it was read.
    signal: Option<(InputSignal, Instant)>,
    /// Auto mode: use the output point until this time after a source failure.
    source_retry_at: Option<Instant>,
}

impl std::fmt::Debug for Capture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Capture")
            .field("session_id", &format_args!("{:#x}", self.session_id))
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Capture {
    /// Connects to the HAL, opens a capture session, and allocates its buffer.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid options, a missing or unreachable HAL, a
    /// refused session, or a failed buffer allocation.
    pub fn open(options: CaptureOptions) -> Result<Self, Error> {
        options.validate()?;
        let hal = Hal::connect(SERVICE, DESCRIPTOR, &CAPTURE_CLASS)?;
        let pq = match options.point {
            CapturePoint::Output => None,
            CapturePoint::Source | CapturePoint::Auto => {
                Hal::connect(PQ_SERVICE, PQ_DESCRIPTOR, &PQ_CLASS).ok()
            }
        };

        let pixels = usize::try_from(u64::from(options.width) * u64::from(options.height))
            .map_err(|_| Error::InvalidOptions("frame too large".to_owned()))?;
        let page = 4096;
        let len = (pixels * 4).div_ceil(page) * page;
        let buffer = DmaBuffer::allocate(len)?;
        let hdr10 = Hdr10Converter::new(options.hdr_white_nits);

        let mut capture = Self {
            hal,
            pq,
            session_id: -1,
            options,
            buffer,
            staging: Vec::with_capacity(len),
            hdr10,
            signal: None,
            source_retry_at: None,
        };
        capture.session_id = capture.open_session()?;
        Ok(capture)
    }

    /// Captures and converts one frame. Blocks until the DIP has written it,
    /// which is paced by the pipeline: about 16 ms at the output point and two
    /// input frames at the source point.
    ///
    /// In auto mode the source point is preferred. When it fails (for example
    /// because a TV menu or app is in front of the input), the output point is
    /// used for a while before the source is tried again.
    ///
    /// # Errors
    ///
    /// Returns an error when the HAL rejects the configuration or the capture.
    pub fn capture(&mut self) -> Result<RgbFrame, Error> {
        match self.options.point {
            CapturePoint::Output => self.capture_output(),
            CapturePoint::Source => self.capture_source(),
            CapturePoint::Auto => {
                let now = Instant::now();
                if self.source_retry_at.is_some_and(|retry| now < retry) {
                    return self.capture_output();
                }
                match self.capture_source() {
                    Ok(frame) => {
                        self.source_retry_at = None;
                        Ok(frame)
                    }
                    Err(Error::Hal { .. } | Error::Protected) => {
                        self.source_retry_at = Some(now + SOURCE_RETRY);
                        self.capture_output()
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    fn capture_output(&mut self) -> Result<RgbFrame, Error> {
        let pixel_count = self.grab(HAL_CAPTURE_POINT_OUTPUT, FORMAT_BGRA8888)?;
        let mut pixels = Vec::new();
        bgra8888_to_rgb8(&self.staging, pixel_count, &mut pixels);
        Ok(self.frame(pixels, FrameOrigin::Output))
    }

    fn capture_source(&mut self) -> Result<RgbFrame, Error> {
        let signal = self.current_signal();
        let hdr_type = signal.hdr_type;
        // Some TCL firmware exposes HDMI packing even when PQ metadata is unavailable.
        let encoding = self.options.input_encoding.unwrap_or(signal.encoding);
        let pixel_count = self.grab(HAL_CAPTURE_POINT_SOURCE, FORMAT_ARGB2101010)?;
        let mut pixels = Vec::new();
        if hdr_type == PQ_HDR_TYPE_SDR {
            sdr_bt709_to_rgb8(&self.staging, pixel_count, encoding, &mut pixels);
            Ok(self.frame(pixels, FrameOrigin::SourceSdr { encoding }))
        } else {
            self.hdr10
                .convert(&self.staging, pixel_count, encoding, &mut pixels);
            Ok(self.frame(pixels, FrameOrigin::SourceHdr { hdr_type, encoding }))
        }
    }

    /// The input's HDR type and encoding, re-read from the PQ HAL at most once
    /// a second. Without the PQ HAL, or when a call fails, the input is
    /// treated as PQ (HDR) and `YCbCr` respectively.
    fn current_signal(&mut self) -> InputSignal {
        const ASSUME_PQ: i32 = -1;
        let Some(pq) = &self.pq else {
            return InputSignal {
                hdr_type: ASSUME_PQ,
                encoding: SourceEncoding::YCbCr,
            };
        };
        let now = Instant::now();
        if let Some((signal, read_at)) = self.signal {
            if now.duration_since(read_at) < SIGNAL_REFRESH {
                return signal;
            }
        }
        let signal = InputSignal {
            hdr_type: pq.hdr_type().unwrap_or(ASSUME_PQ),
            encoding: pq.source_encoding().unwrap_or_default(),
        };
        self.signal = Some((signal, now));
        signal
    }

    /// Arms one capture at `point`, waits for it, and copies the frame into
    /// `staging` in one bulk read from uncached memory. Returns the pixel count.
    fn grab(&mut self, point: i32, format: i32) -> Result<usize, Error> {
        // captureOnce only succeeds once per setCaptureInfo, so re-arm every frame.
        self.set_capture_info(point, format)?;
        self.call_with_id("captureOnce", TX_CAPTURE_ONCE)
            .map_err(|error| match error {
                Error::Hal {
                    code: HAL_ERROR_PROTECTED,
                    ..
                } => Error::Protected,
                other => other,
            })?;
        let pixel_count =
            usize::try_from(u64::from(self.options.width) * u64::from(self.options.height))
                .unwrap_or(0);
        self.staging.clear();
        self.staging
            .extend_from_slice(&self.buffer.bytes()[..pixel_count * 4]);
        Ok(pixel_count)
    }

    fn frame(&self, pixels: Vec<u8>, origin: FrameOrigin) -> RgbFrame {
        RgbFrame {
            width: self.options.width,
            height: self.options.height,
            pixels,
            origin,
        }
    }

    /// Sends a call that takes only the capture id and returns `CaptureReturn`.
    fn call_with_id(&self, call: &'static str, code: u32) -> Result<(), Error> {
        let session_id = self.session_id;
        let reply = self
            .hal
            .transact(call, code, |writer| writer.i32(session_id))?;
        match reply.i32(call)? {
            0 => Ok(()),
            code => Err(Error::Hal { call, code }),
        }
    }

    fn open_session(&self) -> Result<i32, Error> {
        const CALL: &str = "open";
        let reply = self.hal.transact(CALL, TX_OPEN, |_| Ok(()))?;
        // Non-null marker, parcelable size, then CaptureOpenReturn {captureId, ret}.
        let _non_null = reply.i32(CALL)?;
        let _size = reply.i32(CALL)?;
        let session_id = reply.i32(CALL)?;
        match reply.i32(CALL)? {
            0 => Ok(session_id),
            code => Err(Error::Hal { call: CALL, code }),
        }
    }

    fn set_capture_info(&self, capture_point: i32, format: i32) -> Result<(), Error> {
        const CALL: &str = "setCaptureInfo";
        let options = &self.options;
        let (source_width, source_height) = if capture_point == HAL_CAPTURE_POINT_SOURCE {
            options.input_size.unwrap_or(options.source_size)
        } else {
            options.source_size
        };
        let as_i32 = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        let fd = self.buffer.fd.as_raw_fd();
        let session_id = self.session_id;

        // CaptureInfo in wire order. Unknown fields are sent as 0, like TCL's client.
        let reply = self.hal.transact(CALL, TX_SET_CAPTURE_INFO, |w| {
            w.i32(session_id)?;
            w.parcelable(|w| {
                w.i32(capture_point)?;
                w.i64(0)?;
                w.i32(as_i32(source_width))?;
                w.i32(as_i32(source_height))?;
                w.byte(0)?; // source format
                w.byte(HW_ENGINE)?;
                w.i32(0)?;
                w.bool(false)?; // isSecure
                w.i32(NOMINAL_FPS)?;
                w.byte(0)?;
                w.byte(0)?;
                w.byte(0)?;
                w.i32(0)?;
                w.parcelable(|w| {
                    // CaptureWinInfo crop: the full source frame.
                    w.i32(0)?;
                    w.i32(0)?;
                    w.i32(as_i32(source_width))?;
                    w.i32(as_i32(source_height))
                })?;
                w.i32(as_i32(options.width))?;
                w.i32(as_i32(options.height))?;
                w.i32(0)?;
                w.i32(0)?;
                w.i32(0)?;
                w.i32(format)?;
                w.i32(0)?;
                w.i32(0)?;
                w.parcelable(|w| {
                    // android.hardware.common.NativeHandle { fds; ints }
                    w.i32(1)?;
                    w.file_descriptor(fd)?;
                    w.empty_i32_array()
                })?;
                w.parcelable(|w| {
                    // BufInfo, unused.
                    w.byte(0)?;
                    w.i32(0)?;
                    w.byte(0)?;
                    w.i32(0)?;
                    w.i64(0)?;
                    w.byte(0)
                })?;
                w.bool(false)?;
                w.byte(0)?;
                w.byte(0)?;
                w.bool(false)?;
                w.parcelable(|w| {
                    // GopDispInfo, unused.
                    w.bool(false)?;
                    w.byte(0)?;
                    w.i32(0)?;
                    w.i32(0)?;
                    w.byte(0)
                })?;
                w.bool(false)?;
                w.bool(false)?;
                w.bool(false)?;
                w.i32(0)?;
                w.bool(true)
            })
        })?;
        match reply.i32(CALL)? {
            0 => Ok(()),
            code => Err(Error::Hal { call: CALL, code }),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if self.session_id != -1 {
            // Best effort: the HAL also cleans up when the client process exits.
            let _ = self.call_with_id("close", TX_CLOSE);
        }
        // `hal` and `pq` release their binder references in their own Drop.
    }
}
