//! The camera itself, as Windows' camera service sees it (ADR 0073): a Media Foundation source with one 1280x720 NV12
//! stream at 30 pictures a second, copied from `ring`. The service makes it through `Activate`, which carries the
//! owner's identifier from the program that added the camera. Without a fresh picture it shows black, as a physical
//! camera with its shutter closed does.
use crate::ring::{self, Reader};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::{
    implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR, PWSTR,
};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, ERROR_SET_NOT_FOUND, E_INVALIDARG, E_POINTER,
    S_FALSE, S_OK,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsControl_Impl, KSIDENTIFIER, PINNAME_VIDEO_CAPTURE,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory, IClassFactory_Impl};

/// This camera's class, registered machine-wide by the installer.
pub const CLASS: GUID = GUID::from_u128(0x7e1a3c52_64d9_4b0f_9a57_2f8c0d6be413);
/// The attribute with the owner's security identifier, set by the program that adds the camera.
pub const OWNER: GUID = GUID::from_u128(0x3b8f5d10_92ce_47a6_8e34_c15a7f09d2b8);
const RATE: u32 = 30;

/// Objects of this DLL still in use: Windows unloads it only at none.
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
struct Alive;
impl Alive {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::AcqRel);
    }
}
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn attributes() -> Result<IMFAttributes> {
    let mut made = None;
    unsafe { MFCreateAttributes(&mut made, 8)? };
    made.ok_or_else(|| E_POINTER.into())
}

/// The picture the stream offers.
fn format() -> Result<IMFMediaType> {
    let pair = |high: usize, low: usize| ((high as u64) << 32) | low as u64;
    unsafe {
        let media = MFCreateMediaType()?;
        media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        media.SetUINT64(&MF_MT_FRAME_SIZE, pair(ring::WIDTH, ring::HEIGHT))?;
        media.SetUINT64(&MF_MT_FRAME_RATE, pair(RATE as usize, 1))?;
        media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        media.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
        media.SetUINT32(&MF_MT_SAMPLE_SIZE, ring::PICTURE as u32)?;
        media.SetUINT32(&MF_MT_DEFAULT_STRIDE, ring::WIDTH as u32)?;
        Ok(media)
    }
}

/// A request's token, handed back with its picture. Media Foundation's objects may be used from any thread.
struct Token(Option<IUnknown>);
unsafe impl Send for Token {}
struct Events(IMFMediaEventQueue);
unsafe impl Send for Events {}

/// Answers the stream's requests, one picture each and never faster than the camera's rate, until `requests` ends.
fn deliver(requests: Receiver<Token>, events: Events, memory: Option<Reader>) {
    let events = events; // The whole wrapper moves here, not only what is inside it.
    let step = Duration::from_secs(1) / RATE;
    let mut next = Instant::now();
    let mut picture = ring::black();
    while let Ok(token) = requests.recv() {
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
        next = next.max(now) + step;
        if !memory
            .as_ref()
            .is_some_and(|memory| memory.read(&mut picture))
        {
            picture = ring::black();
        }
        let sent = sample(&picture, token.0).and_then(|sample| unsafe {
            events
                .0
                .QueueEventParamUnk(MEMediaSample.0 as u32, &GUID::zeroed(), S_OK, &sample)
        });
        if sent.is_err() {
            break; // The stream was shut down.
        }
    }
}

fn sample(picture: &[u8], token: Option<IUnknown>) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(picture.len() as u32)?;
        let mut memory = std::ptr::null_mut();
        buffer.Lock(&mut memory, None, None)?;
        // The buffer was made with exactly this length.
        std::ptr::copy_nonoverlapping(picture.as_ptr(), memory, picture.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(picture.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(MFGetSystemTime())?;
        sample.SetSampleDuration(10_000_000 / i64::from(RATE))?;
        sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
        if let Some(token) = token {
            sample.SetUnknown(&MFSampleExtension_Token, &token)?;
        }
        Ok(sample)
    }
}

struct Running {
    requests: Sender<Token>,
    thread: std::thread::JoinHandle<()>,
}

#[implement(IMFMediaStream2)]
struct Stream {
    owner: String,
    events: IMFMediaEventQueue,
    descriptor: IMFStreamDescriptor,
    /// Cleared on shutdown: the source holds the stream too.
    source: Mutex<Option<IMFMediaSource>>,
    running: Mutex<Option<Running>>,
    _alive: Alive,
}
impl Stream {
    fn start(&self) -> Result<()> {
        let mut running = lock(&self.running);
        if running.is_none() {
            let (requests, incoming) = channel();
            let events = Events(self.events.clone());
            // Without the memory the camera is still a camera, and black.
            let memory = Reader::create(&ring::name(&self.owner), &self.owner).ok();
            let thread = std::thread::Builder::new()
                .name("beacon-camera".into())
                .spawn(move || deliver(incoming, events, memory))
                .map_err(|_| windows::core::Error::from(E_POINTER))?;
            *running = Some(Running { requests, thread });
        }
        self.tell(MEStreamStarted)
    }
    fn halt(&self) {
        let running = lock(&self.running).take();
        if let Some(Running { requests, thread }) = running {
            drop(requests);
            let _ = thread.join();
        }
    }
    fn tell(&self, event: MF_EVENT_TYPE) -> Result<()> {
        unsafe {
            self.events.QueueEventParamVar(
                event.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &PROPVARIANT::default(),
            )
        }
    }
    fn shut(&self) {
        self.halt();
        lock(&self.source).take();
        let _ = unsafe { self.events.Shutdown() };
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.halt();
    }
}

/// `IMFMediaEventGenerator`, which both the source and the stream are, over their own queue.
macro_rules! event_generator {
    ($of:ident) => {
        impl IMFMediaEventGenerator_Impl for $of {
            fn GetEvent(
                &self,
                flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
            ) -> Result<IMFMediaEvent> {
                unsafe { self.events.GetEvent(flags.0) }
            }
            fn BeginGetEvent(
                &self,
                callback: Ref<IMFAsyncCallback>,
                state: Ref<IUnknown>,
            ) -> Result<()> {
                unsafe { self.events.BeginGetEvent(callback.as_ref(), state.as_ref()) }
            }
            fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
                unsafe { self.events.EndGetEvent(result.as_ref()) }
            }
            fn QueueEvent(
                &self,
                kind: u32,
                extended: *const GUID,
                status: HRESULT,
                value: *const PROPVARIANT,
            ) -> Result<()> {
                unsafe {
                    self.events
                        .QueueEventParamVar(kind, extended, status, value)
                }
            }
        }
    };
}
event_generator!(Stream_Impl);
event_generator!(Source_Impl);

impl IMFMediaStream_Impl for Stream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        lock(&self.source)
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }
    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        Ok(self.descriptor.clone())
    }
    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        if lock(&self.source).is_none() {
            return Err(MF_E_SHUTDOWN.into());
        }
        lock(&self.running)
            .as_ref()
            .and_then(|running| running.requests.send(Token(token.cloned())).ok())
            .ok_or_else(|| MF_E_INVALIDREQUEST.into())
    }
}
impl IMFMediaStream2_Impl for Stream_Impl {
    fn SetStreamState(&self, state: MF_STREAM_STATE) -> Result<()> {
        if lock(&self.source).is_none() {
            return Err(MF_E_SHUTDOWN.into());
        }
        match state {
            MF_STREAM_STATE_RUNNING => self.start(),
            MF_STREAM_STATE_STOPPED => {
                self.halt();
                self.tell(MEStreamStopped)
            }
            _ => Err(MF_E_INVALID_STATE_TRANSITION.into()),
        }
    }
    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        Ok(match *lock(&self.running) {
            Some(_) => MF_STREAM_STATE_RUNNING,
            None => MF_STREAM_STATE_STOPPED,
        })
    }
}

#[derive(Default)]
struct State {
    /// None once shut down.
    stream: Option<IMFMediaStream2>,
    announced: bool,
}

#[implement(IMFMediaSourceEx, IMFGetService, IKsControl)]
struct Source {
    events: IMFMediaEventQueue,
    attributes: IMFAttributes,
    stream_attributes: IMFAttributes,
    presentation: IMFPresentationDescriptor,
    state: Mutex<State>,
    _alive: Alive,
}

/// The camera for `owner`, with the attributes Windows gave its activation.
pub fn open(owner: &str, given: Option<&IMFAttributes>) -> Result<IMFMediaSourceEx> {
    if !ring::valid_sid(owner) {
        return Err(E_INVALIDARG.into());
    }
    unsafe {
        let kept = attributes()?;
        if let Some(given) = given {
            given.CopyAllItems(&kept)?;
        }
        let stream_attributes = attributes()?;
        stream_attributes.SetGUID(&MF_DEVICESTREAM_STREAM_CATEGORY, &PINNAME_VIDEO_CAPTURE)?;
        stream_attributes.SetUINT32(&MF_DEVICESTREAM_STREAM_ID, 0)?;
        stream_attributes.SetUINT32(&MF_DEVICESTREAM_FRAMESERVER_SHARED, 1)?;
        stream_attributes.SetUINT32(
            &MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES,
            MFFrameSourceTypes_Color.0 as u32,
        )?;
        let format = format()?;
        let descriptor = MFCreateStreamDescriptor(0, &[Some(format.clone())])?;
        descriptor
            .GetMediaTypeHandler()?
            .SetCurrentMediaType(&format)?;
        stream_attributes.CopyAllItems(&descriptor.cast::<IMFAttributes>()?)?;
        let presentation = MFCreatePresentationDescriptor(Some(&[Some(descriptor.clone())]))?;
        presentation.SelectStream(0)?;
        let stream = Stream {
            owner: owner.to_owned(),
            events: MFCreateEventQueue()?,
            descriptor,
            source: Mutex::default(),
            running: Mutex::default(),
            _alive: Alive::new(),
        };
        let stream: IMFMediaStream2 = stream.into();
        let source: IMFMediaSourceEx = Source {
            events: MFCreateEventQueue()?,
            attributes: kept,
            stream_attributes,
            presentation,
            state: Mutex::new(State {
                stream: Some(stream.clone()),
                announced: false,
            }),
            _alive: Alive::new(),
        }
        .into();
        *lock(&stream.cast_object_ref::<Stream>()?.source) = Some(source.cast()?);
        Ok(source)
    }
}

impl Source {
    fn stream(&self) -> Result<IMFMediaStream2> {
        lock(&self.state)
            .stream
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }
}
impl IMFMediaSource_Impl for Source_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        self.stream()?;
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }
    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        self.stream()?;
        unsafe { self.presentation.Clone() }
    }
    fn Start(
        &self,
        presentation: Ref<IMFPresentationDescriptor>,
        format: *const GUID,
        position: *const PROPVARIANT,
    ) -> Result<()> {
        // A live camera starts now; the only time format is the default one.
        if !format.is_null() && unsafe { *format } != GUID::zeroed() {
            return Err(MF_E_UNSUPPORTED_TIME_FORMAT.into());
        }
        let stream = self.stream()?;
        let (mut selected, mut descriptor) = (BOOL(0), None);
        unsafe {
            presentation
                .ok()?
                .GetStreamDescriptorByIndex(0, &mut selected, &mut descriptor)?;
            let running = stream.cast_object_ref::<Stream>()?;
            if selected.as_bool() {
                let known = std::mem::replace(&mut lock(&self.state).announced, true);
                let event = if known { MEUpdatedStream } else { MENewStream };
                self.events
                    .QueueEventParamUnk(event.0 as u32, &GUID::zeroed(), S_OK, &stream)?;
                running.start()?;
            } else {
                running.halt();
            }
            let now = PROPVARIANT::default();
            let position = if position.is_null() { &now } else { &*position };
            self.events.QueueEventParamVar(
                MESourceStarted.0 as u32,
                &GUID::zeroed(),
                S_OK,
                position,
            )
        }
    }
    fn Stop(&self) -> Result<()> {
        let stream = self.stream()?;
        let running = stream.cast_object_ref::<Stream>()?;
        running.halt();
        running.tell(MEStreamStopped)?;
        unsafe {
            self.events.QueueEventParamVar(
                MESourceStopped.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &PROPVARIANT::default(),
            )
        }
    }
    fn Pause(&self) -> Result<()> {
        Err(MF_E_INVALID_STATE_TRANSITION.into()) // A live source cannot pause.
    }
    fn Shutdown(&self) -> Result<()> {
        let stream = lock(&self.state).stream.take();
        let stream = stream.ok_or_else(|| windows::core::Error::from(MF_E_SHUTDOWN))?;
        stream.cast_object_ref::<Stream>()?.shut();
        unsafe { self.events.Shutdown() }
    }
}
impl IMFMediaSourceEx_Impl for Source_Impl {
    fn GetSourceAttributes(&self) -> Result<IMFAttributes> {
        self.stream()?;
        Ok(self.attributes.clone())
    }
    fn GetStreamAttributes(&self, stream: u32) -> Result<IMFAttributes> {
        self.stream()?;
        if stream != 0 {
            return Err(MF_E_INVALIDSTREAMNUMBER.into());
        }
        Ok(self.stream_attributes.clone())
    }
    fn SetD3DManager(&self, _: Ref<IUnknown>) -> Result<()> {
        Ok(()) // Pictures are handed over in ordinary memory.
    }
}
impl IMFGetService_Impl for Source_Impl {
    fn GetService(&self, _: *const GUID, _: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if !object.is_null() {
            unsafe { *object = std::ptr::null_mut() };
        }
        Err(MF_E_UNSUPPORTED_SERVICE.into())
    }
}
/// No camera controls (zoom, exposure, ...): "not found" is how a camera says so.
impl IKsControl_Impl for Source_Impl {
    fn KsProperty(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.into())
    }
    fn KsMethod(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.into())
    }
    fn KsEvent(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.into())
    }
}

/// What Windows makes from this DLL's class: it holds the camera's attributes and opens the source from them.
#[implement(IMFActivate)]
struct Activate {
    attributes: IMFAttributes,
    source: Mutex<Option<IMFMediaSourceEx>>,
    _alive: Alive,
}
impl IMFActivate_Impl for Activate_Impl {
    fn ActivateObject(&self, interface: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        let mut source = lock(&self.source);
        if source.is_none() {
            let owner = unsafe {
                let (mut text, mut length) = (PWSTR::null(), 0);
                self.attributes
                    .GetAllocatedString(&OWNER, &mut text, &mut length)?;
                let owner = text.to_string();
                CoTaskMemFree(Some(text.0.cast()));
                owner.map_err(|_| windows::core::Error::from(E_INVALIDARG))?
            };
            *source = Some(open(&owner, Some(&self.attributes))?);
        }
        let source = source.as_ref().expect("opened above");
        unsafe { source.query(interface, object) }.ok()
    }
    fn ShutdownObject(&self) -> Result<()> {
        if let Some(source) = lock(&self.source).take() {
            let _ = unsafe { source.Shutdown() }; // The service may have shut it down itself.
        }
        Ok(())
    }
    fn DetachObject(&self) -> Result<()> {
        lock(&self.source).take();
        Ok(())
    }
}

/// Passes one attribute call on unchanged.
macro_rules! pass {
    ($self:ident.$method:ident($($argument:expr),*)) => {
        unsafe {
            (Interface::vtable(&$self.attributes).$method)(Interface::as_raw(&$self.attributes) $(, $argument)*).ok()
        }
    };
}
impl IMFAttributes_Impl for Activate_Impl {
    fn GetItem(&self, key: *const GUID, value: *mut PROPVARIANT) -> Result<()> {
        pass!(self.GetItem(key, value.cast()))
    }
    fn GetItemType(&self, key: *const GUID) -> Result<MF_ATTRIBUTE_TYPE> {
        unsafe { self.attributes.GetItemType(key) }
    }
    fn CompareItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<BOOL> {
        unsafe { self.attributes.CompareItem(key, value) }
    }
    fn Compare(&self, theirs: Ref<IMFAttributes>, kind: MF_ATTRIBUTES_MATCH_TYPE) -> Result<BOOL> {
        unsafe { self.attributes.Compare(theirs.as_ref(), kind) }
    }
    fn GetUINT32(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attributes.GetUINT32(key) }
    }
    fn GetUINT64(&self, key: *const GUID) -> Result<u64> {
        unsafe { self.attributes.GetUINT64(key) }
    }
    fn GetDouble(&self, key: *const GUID) -> Result<f64> {
        unsafe { self.attributes.GetDouble(key) }
    }
    fn GetGUID(&self, key: *const GUID) -> Result<GUID> {
        unsafe { self.attributes.GetGUID(key) }
    }
    fn GetStringLength(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attributes.GetStringLength(key) }
    }
    fn GetString(&self, key: *const GUID, value: PWSTR, size: u32, length: *mut u32) -> Result<()> {
        pass!(self.GetString(key, value, size, length))
    }
    fn GetAllocatedString(
        &self,
        key: *const GUID,
        value: *mut PWSTR,
        length: *mut u32,
    ) -> Result<()> {
        pass!(self.GetAllocatedString(key, value, length))
    }
    fn GetBlobSize(&self, key: *const GUID) -> Result<u32> {
        unsafe { self.attributes.GetBlobSize(key) }
    }
    fn GetBlob(&self, key: *const GUID, value: *mut u8, size: u32, length: *mut u32) -> Result<()> {
        pass!(self.GetBlob(key, value, size, length))
    }
    fn GetAllocatedBlob(
        &self,
        key: *const GUID,
        value: *mut *mut u8,
        length: *mut u32,
    ) -> Result<()> {
        pass!(self.GetAllocatedBlob(key, value, length))
    }
    fn GetUnknown(
        &self,
        key: *const GUID,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        pass!(self.GetUnknown(key, interface, object))
    }
    fn SetItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<()> {
        unsafe { self.attributes.SetItem(key, value) }
    }
    fn DeleteItem(&self, key: *const GUID) -> Result<()> {
        unsafe { self.attributes.DeleteItem(key) }
    }
    fn DeleteAllItems(&self) -> Result<()> {
        unsafe { self.attributes.DeleteAllItems() }
    }
    fn SetUINT32(&self, key: *const GUID, value: u32) -> Result<()> {
        unsafe { self.attributes.SetUINT32(key, value) }
    }
    fn SetUINT64(&self, key: *const GUID, value: u64) -> Result<()> {
        unsafe { self.attributes.SetUINT64(key, value) }
    }
    fn SetDouble(&self, key: *const GUID, value: f64) -> Result<()> {
        unsafe { self.attributes.SetDouble(key, value) }
    }
    fn SetGUID(&self, key: *const GUID, value: *const GUID) -> Result<()> {
        unsafe { self.attributes.SetGUID(key, value) }
    }
    fn SetString(&self, key: *const GUID, value: &PCWSTR) -> Result<()> {
        unsafe { self.attributes.SetString(key, *value) }
    }
    fn SetBlob(&self, key: *const GUID, value: *const u8, size: u32) -> Result<()> {
        pass!(self.SetBlob(key, value, size))
    }
    fn SetUnknown(&self, key: *const GUID, value: Ref<IUnknown>) -> Result<()> {
        unsafe { self.attributes.SetUnknown(key, value.as_ref()) }
    }
    fn LockStore(&self) -> Result<()> {
        unsafe { self.attributes.LockStore() }
    }
    fn UnlockStore(&self) -> Result<()> {
        unsafe { self.attributes.UnlockStore() }
    }
    fn GetCount(&self) -> Result<u32> {
        unsafe { self.attributes.GetCount() }
    }
    fn GetItemByIndex(&self, index: u32, key: *mut GUID, value: *mut PROPVARIANT) -> Result<()> {
        pass!(self.GetItemByIndex(index, key, value.cast()))
    }
    fn CopyAllItems(&self, target: Ref<IMFAttributes>) -> Result<()> {
        unsafe { self.attributes.CopyAllItems(target.as_ref()) }
    }
}

#[implement(IClassFactory)]
struct Factory(Alive);
impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let made: IMFActivate = Activate {
            attributes: attributes()?,
            source: Mutex::default(),
            _alive: Alive::new(),
        }
        .into();
        unsafe { made.query(interface, object) }.ok()
    }
    fn LockServer(&self, on: BOOL) -> Result<()> {
        if on.as_bool() {
            OBJECTS.fetch_add(1, Ordering::AcqRel);
        } else {
            OBJECTS.fetch_sub(1, Ordering::AcqRel);
        }
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    if *class != CLASS {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory(Alive::new()).into();
    factory.query(interface, object)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::{Writer, HEIGHT, PICTURE, WIDTH};
    use windows::core::HSTRING;

    /// The brightness of the next picture a program using the camera gets.
    fn next(reader: &IMFSourceReader) -> u8 {
        for _ in 0..10 {
            let (mut sample, mut flags) = (None, 0);
            unsafe {
                reader
                    .ReadSample(0, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .unwrap();
                let Some(sample) = sample else { continue };
                let buffer = sample.ConvertToContiguousBuffer().unwrap();
                let (mut memory, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut memory, None, Some(&mut length)).unwrap();
                assert_eq!(length as usize, PICTURE);
                let middle = *memory.add(HEIGHT / 2 * WIDTH + WIDTH / 2);
                buffer.Unlock().unwrap();
                return middle;
            }
        }
        panic!("the camera gave no picture");
    }

    /// The whole way Windows takes: the DLL's class, its activation with the owner's identifier, and a program reading.
    /// Only the camera service itself and the registration are missing.
    #[test]
    fn a_program_sees_the_pictures_then_black_and_nothing_stays_behind() {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap() };
        let everyone = "S-1-1-0";
        {
            let mut factory: Option<IClassFactory> = None;
            unsafe {
                DllGetClassObject(&CLASS, &IClassFactory::IID, (&raw mut factory).cast())
                    .ok()
                    .unwrap();
            }
            let activate: IMFActivate = unsafe { factory.unwrap().CreateInstance(None) }.unwrap();
            // Without an owner there is no camera.
            assert!(unsafe { activate.ActivateObject::<IMFMediaSourceEx>() }.is_err());
            unsafe { activate.SetString(&OWNER, &HSTRING::from(everyone)) }.unwrap();
            let source: IMFMediaSourceEx = unsafe { activate.ActivateObject() }.unwrap();
            let reader = unsafe { MFCreateSourceReaderFromMediaSource(&source, None) }.unwrap();
            assert_eq!(next(&reader), 16, "black before the first picture");

            let mut writer = Writer::new(ring::name(everyone));
            assert!(writer.show(WIDTH, HEIGHT, &vec![200; PICTURE]));
            assert_eq!(next(&reader), 200);
            assert!(writer.show(640, 480, &[90; 640 * 480 * 3 / 2]));
            // At the camera's own rate, not as fast as the program can ask.
            let start = Instant::now();
            for _ in 0..15 {
                assert_eq!(next(&reader), 90);
            }
            let took = start.elapsed().as_millis();
            assert!((400..900).contains(&took), "15 pictures in {took} ms");
            // The viewer's camera goes off: black, not the last picture for ever.
            std::thread::sleep(Duration::from_millis(ring::FRESH_MS + 100));
            next(&reader); // One may have been read before the pause.
            assert_eq!(next(&reader), 16);
            unsafe { activate.ShutdownObject() }.unwrap();
            assert!(unsafe { source.GetCharacteristics() }.is_err());
        }
        // Windows lets go of the last pictures on its own threads, a moment later on a busy machine.
        let released = Instant::now();
        while DllCanUnloadNow() != S_OK && released.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(DllCanUnloadNow(), S_OK, "Windows can unload the DLL");
        unsafe { MFShutdown().unwrap() };
    }
}
