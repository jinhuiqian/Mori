//! JNI surface for MoriMirror.kt. It uses private direct byte buffers, not
//! native heap handles. A Java object owns its allocation for its full lifetime
//! and serializes access. Nothing borrowed from a JNI call escapes that call.
#![allow(non_snake_case)]

use crate::mirror_io::{self, PointerLane};
use crate::{
    video_queue::Queue,
    video_timing::{self as video, Cadence, RateControl, Recovery, Timings},
};
use jni_sys::{jboolean, jbyteArray, jdouble, jfloat, jint, jlong, jobject, JNIEnv};
use std::mem::{align_of, size_of};

/// Safety: all bits must be valid (notably all zeroes), no Drop, no references.
unsafe trait Record: Sized {
    const ID: i32;
}
unsafe impl Record for Queue {
    const ID: i32 = 1;
}
unsafe impl Record for Timings {
    const ID: i32 = 2;
}
unsafe impl Record for Cadence {
    const ID: i32 = 3;
}
unsafe impl Record for Recovery {
    const ID: i32 = 4;
}
unsafe impl Record for RateControl {
    const ID: i32 = 5;
}
unsafe impl Record for PointerLane {
    const ID: i32 = 6;
}

#[repr(C)]
struct Storage<T> {
    tag: u64,
    state: T,
}
fn bytes<T: Record>() -> i32 {
    (size_of::<Storage<T>>() + align_of::<Storage<T>>() - 1) as i32
}
unsafe fn reject(env: *mut JNIEnv) {
    // SAFETY: called synchronously while the VM's JNIEnv is live.
    let api = unsafe { &**env };
    if let (Some(find), Some(throw)) = (api.FindClass, api.ThrowNew) {
        let class = unsafe { find(env, c"java/lang/IllegalArgumentException".as_ptr()) };
        if !class.is_null() {
            unsafe {
                throw(env, class, c"Invalid Mori mirror storage".as_ptr());
            }
        }
    }
}

/// The caller passes only the private, writable ByteBuffer.allocateDirect()
/// storage of the receiver while holding its monitor. The buffer is zeroed by
/// the VM. Its backing address may require padding for a platform ABI.
unsafe fn access<T: Record, R: Default>(
    env: *mut JNIEnv,
    storage: jobject,
    init: bool,
    operation: impl FnOnce(&mut T) -> R,
) -> R {
    // SAFETY: these are JNI-provided pointers for the duration of this call.
    let api = unsafe { &**env };
    let (Some(capacity), Some(address)) = (api.GetDirectBufferCapacity, api.GetDirectBufferAddress)
    else {
        unsafe { reject(env) };
        return R::default();
    };
    if storage.is_null() || unsafe { capacity(env, storage) } != i64::from(bytes::<T>()) {
        unsafe { reject(env) };
        return R::default();
    }
    let data = unsafe { address(env, storage) }.cast::<u8>();
    let offset = data.align_offset(align_of::<Storage<T>>());
    if data.is_null() || offset >= align_of::<Storage<T>>() {
        unsafe { reject(env) };
        return R::default();
    }
    // SAFETY: capacity includes the maximum alignment padding. Direct storage
    // is neither freed nor touched by Java concurrently with this function.
    let slot = unsafe { &mut *data.add(offset).cast::<Storage<T>>() };
    let expected = 0x4D4F524900000000 | T::ID as u64;
    if init {
        slot.tag = expected;
    } else if slot.tag != expected {
        unsafe { reject(env) };
        return R::default();
    }
    operation(&mut slot.state)
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriMirror_storageBytes(
    env: *mut JNIEnv,
    _: jobject,
    kind: jint,
) -> jint {
    match kind {
        Queue::ID => bytes::<Queue>(),
        Timings::ID => bytes::<Timings>(),
        Cadence::ID => bytes::<Cadence>(),
        Recovery::ID => bytes::<Recovery>(),
        RateControl::ID => bytes::<RateControl>(),
        PointerLane::ID => bytes::<PointerLane>(),
        _ => {
            unsafe { reject(env) };
            0
        }
    }
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriMirror_initialize(
    env: *mut JNIEnv,
    _: jobject,
    storage: jobject,
    kind: jint,
    a: jint,
    b: jint,
    c: jlong,
) {
    // SAFETY: MoriMirror allocates and initializes the direct buffer once,
    // before sharing the queue with the writer or the encoder.
    unsafe {
        match kind {
            Queue::ID => access(env, storage, true, |v| *v = Queue::new(a, b, c)),
            Timings::ID => access(env, storage, true, |v| *v = Timings::new(a)),
            Cadence::ID => access(env, storage, true, |v| *v = Cadence::new()),
            Recovery::ID => access(env, storage, true, |v| *v = Recovery::new()),
            RateControl::ID => access(env, storage, true, |v| *v = RateControl::default()),
            PointerLane::ID => access(env, storage, true, |v| *v = PointerLane::default()),
            _ => reject(env),
        }
    }
}

macro_rules! state_method {
    ($name:ident($state:ident: $ty:ty $(,$arg:ident: $typ:ty)*) -> $ret:ty $body:block) => {
        #[export_name=concat!("Java_dev_mori_MoriMirror_",stringify!($name))]
        pub unsafe extern "system" fn $name(env:*mut JNIEnv,_:jobject,storage:jobject,$($arg:$typ),*)->$ret {
            // SAFETY: the owning Kotlin adapter serializes each operation.
            unsafe{access(env,storage,false,|$state: &mut $ty| $body)}
        }
    }
}
state_method!(offer(q:Queue,kind:jint,pts:jlong,length:jint,replace:jboolean,now:jlong)->jlong{
    q.offer(kind,pts,length,replace!=0,now)
});
state_method!(retired(q:Queue)->jlong{q.retired()});
state_method!(pop(q:Queue)->jint{q.pop()});
state_method!(hasNewer(q:Queue,pts:jlong)->jboolean{q.has_newer(pts)as jboolean});
state_method!(stale(q:Queue,pts:jlong,queued:jlong,now:jlong)->jboolean{q.stale(pts,queued,now)as jboolean});
state_method!(resync(q:Queue)->jlong{q.resync()});
state_method!(suspendCapture(q:Queue,now:jlong)->jlong{q.suspend(now)});
state_method!(close(q:Queue)->(){q.close()});
state_method!(acquire(q:Queue,length:jint)->jlong{q.acquire(length)});
state_method!(release(q:Queue,generation:jlong,length:jint)->jint{q.release(generation,length)});
state_method!(add(t:Timings,ms:jlong)->(){t.add(ms)});
state_method!(clear(t:Timings)->(){t.clear()});
state_method!(read(t:Timings,percentile:jboolean)->jlong{t.read(percentile!=0)});
state_method!(frame(c:Cadence,pts:jlong,arrival:jlong)->(){c.frame(pts,arrival)});
state_method!(gap(c:Cadence,metric:jint)->jlong{c.read(metric)});
state_method!(resetCadence(c:Cadence)->(){c.reset()});
state_method!(resetStreak(r:Recovery)->(){r.reset()});
state_method!(observe(r:Recovery,age:jlong,now:jlong,suspended:jboolean)->jboolean{r.observe(age,now,suspended!=0)as jboolean});
state_method!(feedback(r:RateControl,latency:jint,fps:jdouble)->jint{r.feedback(latency,fps)});
state_method!(evaluate(r:RateControl,auto:jboolean,write_ms:jlong,dropped:jint,active:jint,nominal:jint)->jint{
    r.evaluate(auto!=0,write_ms,dropped,active,nominal)
});

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_clockOffset(
    _: *mut JNIEnv,
    _: jobject,
    sent: jlong,
    received: jlong,
    server_received: jlong,
    server_sent: jlong,
) -> jlong {
    video::clock_offset(sent, received, server_received, server_sent)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_candidate(
    _: *mut JNIEnv,
    _: jobject,
    profile: jint,
    index: jint,
    width: jint,
    height: jint,
    xalign: jint,
    yalign: jint,
) -> jlong {
    video::candidate(profile, index, width, height, xalign, yalign)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_rate(
    _: *mut JNIEnv,
    _: jobject,
    profile: jint,
    width: jint,
    height: jint,
    capture_rate: jint,
    encoder_fps: jdouble,
    low: jint,
    high: jint,
) -> jlong {
    video::rate(profile, width, height, capture_rate, encoder_fps, low, high)
}

state_method!(pushPointer(q:PointerLane,movement:jboolean,id:jlong,generation:jint,sequence:jlong)->jint{
    q.offer(movement!=0,id,generation,sequence)
});
state_method!(popPointer(q:PointerLane)->jint{q.pop()});
state_method!(closePointers(q:PointerLane)->(){q.close()});
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_mapAxis(
    _: *mut JNIEnv,
    _: jobject,
    value: jdouble,
    axis: jint,
    cross: jint,
    out_axis: jint,
    out_cross: jint,
) -> jdouble {
    mirror_io::map_axis(value, axis, cross, out_axis, out_cross)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_screenPixel(
    _: *mut JNIEnv,
    _: jobject,
    value: jdouble,
    extent: jint,
) -> jfloat {
    mirror_io::screen_pixel(value, extent)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMirror_pcmTime(
    _: *mut JNIEnv,
    _: jobject,
    start: jlong,
    position: jlong,
    nanos: jlong,
    size: jint,
    hardware: jboolean,
) -> jlong {
    mirror_io::pcm_time(start, position, nanos, size, hardware != 0)
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriMirror_packHeader(
    env: *mut JNIEnv,
    _: jobject,
    out: jbyteArray,
    audio: jboolean,
    kind: jint,
    time: jlong,
    size: jint,
) -> jboolean {
    let Some(header) = mirror_io::packet_header(audio != 0, kind, time, size) else {
        return 0;
    };
    // SAFETY: the only Java bytes written here are the fixed wire header.
    // The JNI region function copies the stack buffer synchronously.
    let api = unsafe { &**env };
    let (Some(len), Some(write)) = (api.GetArrayLength, api.SetByteArrayRegion) else {
        return 0;
    };
    if out.is_null() || unsafe { len(env, out) } != 16 {
        return 0;
    }
    unsafe { write(env, out, 0, 16, header.as_ptr().cast()) };
    1
}
