//! One synchronous Responses.forward call runs to completion on a single
//! Java worker. Keep the translator on that thread, with no pointer or handle
//! exposed to Java. The finally block clears even cancelled or rejected calls.
use codex_link::completions::mobile::ChatStream;
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass, JString},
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
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_voiceWithPath(
    mut env: JNIEnv,
    _: JClass,
    input: JByteArray,
    path: JString,
    mime: JString,
) -> jbyteArray {
    let convert = || {
        let bytes = env.convert_byte_array(input).ok()?;
        let path: String = env.get_string(&path).ok()?.into();
        let mime: String = env.get_string(&mime).ok()?.into();
        let mut body = serde_json::from_slice(&bytes).ok()?;
        if !codex_link::voice::restore_from_path(&mut body, &path, Some(&mime)) {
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
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_adaptResponses(
    env: JNIEnv,
    _: JClass,
    input: JByteArray,
    mode: jint,
) -> jbyteArray {
    let convert = || {
        let bytes = env.convert_byte_array(input).ok()?;
        let mut body = serde_json::from_slice(&bytes).ok()?;
        let changed = match mode {
            1 => codex_link::voice::flatten_responses_lite(&mut body),
            2 => codex_link::voice::to_nested_input_audio(&mut body),
            3 => codex_link::voice::to_flat_input_audio(&mut body),
            _ => false,
        };
        if !changed {
            return None;
        }
        env.byte_array_from_slice(&serde_json::to_vec(&body).ok()?)
            .ok()
            .map(|v| v.into_raw())
    };
    convert().unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_replaceAudioFileId(
    mut env: JNIEnv,
    _: JClass,
    input: JByteArray,
    file_id: JString,
) -> jbyteArray {
    let convert = || {
        let bytes = env.convert_byte_array(input).ok()?;
        let id: String = env.get_string(&file_id).ok()?.into();
        let mut body = serde_json::from_slice(&bytes).ok()?;
        if !codex_link::voice::replace_latest_audio_file_id(&mut body, &id) {
            return None;
        }
        env.byte_array_from_slice(&serde_json::to_vec(&body).ok()?)
            .ok()
            .map(|v| v.into_raw())
    };
    convert().unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_injectVideoFileId(
    mut env: JNIEnv,
    _: JClass,
    input: JByteArray,
    frames: jint,
    file_id: JString,
) -> jbyteArray {
    let convert = || {
        if frames <= 0 {
            return None;
        }
        let bytes = env.convert_byte_array(input).ok()?;
        let id: String = env.get_string(&file_id).ok()?.into();
        let mut body = serde_json::from_slice(&bytes).ok()?;
        if !codex_link::video::inject_user_frames_file_id(&mut body, frames as usize, &id) {
            return None;
        }
        env.byte_array_from_slice(&serde_json::to_vec(&body).ok()?)
            .ok()
            .map(|v| v.into_raw())
    };
    convert().unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_injectVideoInline(
    mut env: JNIEnv,
    _: JClass,
    input: JByteArray,
    frames: jint,
    mime: JString,
    video_bytes: JByteArray,
) -> jbyteArray {
    let convert = || {
        if frames <= 0 {
            return None;
        }
        let bytes = env.convert_byte_array(input).ok()?;
        let media_type: String = env.get_string(&mime).ok()?.into();
        let raw_video = env.convert_byte_array(video_bytes).ok()?;
        let mut body = serde_json::from_slice(&bytes).ok()?;
        if !codex_link::video::inject_user_frames_inline(
            &mut body,
            frames as usize,
            &media_type,
            &raw_video,
        ) {
            return None;
        }
        env.byte_array_from_slice(&serde_json::to_vec(&body).ok()?)
            .ok()
            .map(|v| v.into_raw())
    };
    convert().unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_ChatWire_supportsVideo(
    mut env: JNIEnv,
    _: JClass,
    model: JString,
    responses_api: jboolean,
) -> jboolean {
    let ok = env.get_string(&model).ok().is_some_and(|s| {
        let name: String = s.into();
        if responses_api != 0 {
            codex_link::video::supports_responses_video_read(&name)
        } else {
            codex_link::video::supports_inline_video(&name)
        }
    });
    ok as jboolean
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
