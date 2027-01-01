//! JNI calls are synchronous on the owning IO coroutine. The platform
//! callback checks cancellation at each potentially blocking operation.
//! No JNI references escape the current stack and no array is pinned.
use crate::{
    stream::{self, Operation, Ports, CALLBACK, INVALID},
    transfer::{Flow, WORDS},
};
use jni_sys::{jbyteArray, jint, jlong, jlongArray, jmethodID, jobject, jvalue, JNIEnv};

struct Android {
    env: *mut JNIEnv,
    owner: jobject,
    method: jmethodID,
    buffer: jbyteArray,
}
impl Android {
    fn call(&self, op: i32, value: i64) -> Result<i64, i64> {
        // SAFETY: the non-static method belongs to the object that invoked
        // pump. Its exact descriptor was looked up below on this thread.
        unsafe {
            let api = &**self.env;
            let args = [jvalue { i: op }, jvalue { j: value }];
            let result = api.CallLongMethodA.ok_or(INVALID)?(
                self.env,
                self.owner,
                self.method,
                args.as_ptr(),
            );
            if api.ExceptionCheck.ok_or(INVALID)?(self.env) != 0 {
                return Err(CALLBACK);
            }
            Ok(result)
        }
    }
}
impl Ports for Android {
    fn read(&mut self, limit: usize) -> Result<i64, i64> {
        self.call(0, limit as i64)
    }
    fn write(&mut self, n: usize) -> Result<(), i64> {
        self.call(1, n as i64).map(|_| ())
    }
    fn skip(&mut self, n: i64) -> Result<i64, i64> {
        self.call(2, n)
    }
    fn progress(&mut self, n: i32) -> Result<(), i64> {
        self.call(3, i64::from(n)).map(|_| ())
    }
    fn bytes(&mut self, out: &mut [u8]) -> Result<(), i64> {
        // SAFETY: pump validates the fixed-size Java array; drive bounds
        // each request by both the read result and the scratch allocation.
        if out.len() > stream::CHUNK {
            return Err(INVALID);
        }
        unsafe {
            let api = &**self.env;
            api.GetByteArrayRegion.ok_or(INVALID)?(
                self.env,
                self.buffer,
                0,
                out.len() as i32,
                out.as_mut_ptr().cast(),
            );
            if api.ExceptionCheck.ok_or(INVALID)?(self.env) != 0 {
                return Err(CALLBACK);
            }
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriStream_pump(
    env: *mut JNIEnv,
    owner: jobject,
    mode: jint,
    offset: jlong,
    limit: jlong,
    buffer: jbyteArray,
    state: jlongArray,
    digest: jbyteArray,
) -> jlong {
    let Some(op) = Operation::parse(mode) else {
        return INVALID;
    };
    let api = unsafe { &**env };
    let (
        Some(len),
        Some(get_class),
        Some(method),
        Some(check),
        Some(read),
        Some(write),
        Some(publish),
    ) = (
        api.GetArrayLength,
        api.GetObjectClass,
        api.GetMethodID,
        api.ExceptionCheck,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
        api.SetByteArrayRegion,
    )
    else {
        return INVALID;
    };
    if buffer.is_null()
        || unsafe { len(env, buffer) } != stream::CHUNK as jint
        || op.hashing() && (digest.is_null() || unsafe { len(env, digest) } != 32)
    {
        return INVALID;
    }
    let mut flow = None;
    if !state.is_null() {
        if unsafe { len(env, state) } != WORDS as jint {
            return INVALID;
        }
        let mut words = [0i64; WORDS];
        unsafe { read(env, state, 0, WORDS as jint, words.as_mut_ptr()) }
        if unsafe { check(env) } != 0 {
            return CALLBACK;
        }
        flow = Flow::from_words(words);
        if flow.is_none() {
            return INVALID;
        }
    }
    let class = unsafe { get_class(env, owner) };
    if class.is_null() {
        return CALLBACK;
    }
    let id = unsafe { method(env, class, c"exchange".as_ptr(), c"(IJ)J".as_ptr()) };
    if id.is_null() {
        return CALLBACK;
    }
    let mut ports = Android {
        env,
        owner,
        method: id,
        buffer,
    };
    match stream::drive(&mut ports, op, offset, limit, flow.as_mut()) {
        Ok((n, hash)) => {
            if let Some(hash) = hash {
                unsafe { publish(env, digest, 0, 32, hash.as_ptr().cast()) }
            }
            if let Some(flow) = flow {
                unsafe { write(env, state, 0, WORDS as jint, flow.words().as_ptr()) }
            }
            n
        }
        // If a Java I/O call failed, leave the exception pending and make
        // no more VM calls. The original IOException/cancellation propagates.
        Err(reason) => reason,
    }
}
