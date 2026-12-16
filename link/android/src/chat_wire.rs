//! One synchronous Responses.forward call runs to completion on a single
//! Java worker. Keep the translator on that thread, with no pointer or handle
//! exposed to Java. The finally block clears even cancelled or rejected calls.
use codex_link::completions::mobile::ChatStream;
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass},
    sys::{jboolean, jbyteArray, jint},
};
use std::{cell::RefCell, ptr};

// Match ChatWire.stream's read buffer. A read often returns one small SSE
// delta. Copy only the received bytes and reuse one buffer per active stream.
struct Wire {
    parser: ChatStream,
    bytes: [i8; 8192],
}

thread_local! {
    static STREAM:RefCell<Option<Wire>>=const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_voice(
    env: JNIEnv,
    _: JClass,
    input: JByteArray,
) -> jbyteArray {
    let convert = || {
        let bytes = env.convert_byte_array(input).ok()?;
        let mut body = serde_json::from_slice(&bytes).ok()?;
        if !codex_link::voice::restore(&mut body) {
            return None;
        }
        env.byte_array_from_slice(&serde_json::to_vec(&body).ok()?)
            .ok()
            .map(|v| v.into_raw())
    };
    convert().unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_requiresVoice(
    env: JNIEnv,
    _: JClass,
    input: JByteArray,
) -> jni::sys::jboolean {
    env.convert_byte_array(input).ok().is_some_and(|body| {
        String::from_utf8_lossy(&body)
            .contains("audio content omitted because you do not support audio input")
    }) as jni::sys::jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_begin(
    env: JNIEnv,
    _: JClass,
    input: JByteArray,
    zh: jboolean,
) -> jbyteArray {
    STREAM
        .with_borrow_mut(|slot| {
            *slot = None;
            let body = env.convert_byte_array(input).ok()?;
            let (stream, packet) = ChatStream::begin(&body, zh != 0).ok()?;
            let output = env.byte_array_from_slice(&packet).ok()?.into_raw();
            *slot = Some(Wire {
                parser: stream,
                bytes: [0; 8192],
            });
            Some(output)
        })
        .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_feed(
    env: JNIEnv,
    _: JClass,
    input: JByteArray,
    count: jint,
) -> jbyteArray {
    STREAM
        .with_borrow_mut(|slot| {
            let wire = slot.as_mut()?;
            let bytes = wire.bytes.get_mut(..count.max(0) as usize)?;
            if count > 0 {
                env.get_byte_array_region(&input, 0, bytes).ok()?;
            }
            let encoded = wire
                .parser
                .feed(bytemuck::cast_slice(bytes), count < 0, count < -1)
                .ok()?;
            Some(env.byte_array_from_slice(&encoded).ok()?.into_raw())
        })
        .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_clear(_: JNIEnv, _: JClass) {
    STREAM.with_borrow_mut(|slot| *slot = None);
}
