//! The optional typeface lives only in this app's private directory. Never
//! accept a font via Link, a workspace path, a model or a download URL.
use super::*;
use ab_glyph::{Font, FontRef};
use std::path::Path;

fn definition(path: &Path, index: u32, preferred: bool) -> Option<FontDefinitions> {
    if !path.is_absolute()
        || !path.is_file()
        || std::fs::metadata(path).ok()?.len() > 32 * 1024 * 1024
    {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let face = FontRef::try_from_slice_and_index(&bytes, index).ok()?;
    if face.height_unscaled() <= 0.
        || ['中', '文', 'A', '1']
            .iter()
            .any(|&c| face.glyph_id(c).0 == 0)
    {
        return None;
    }
    let mut fonts = FontDefinitions::default();
    let mut f = FontData::from_owned(bytes);
    f.index = index;
    let name = "pocket-cjk".to_owned();
    fonts.font_data.insert(name.clone(), Arc::new(f));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = fonts.families.entry(family.clone()).or_default();
        if preferred {
            let position = if family == FontFamily::Proportional {
                0
            } else {
                1.min(list.len())
            };
            list.insert(position, name.clone());
        } else {
            list.push(name.clone());
        }
    }
    Some(fonts)
}

fn fallback() -> FontDefinitions {
    [
        ("/system/fonts/msyh.ttc", 0, true),
        ("/system/fonts/msyh.ttf", 0, true),
        ("/system/fonts/MicrosoftYaHei.ttf", 0, true),
        ("/system/fonts/NotoSansCJK-Regular.ttc", 2, false),
        ("/system/fonts/NotoSansSC-Regular.otf", 0, false),
        ("/system/fonts/DroidSansFallback.ttf", 0, false),
    ]
    .into_iter()
    .find_map(|(p, index, first)| definition(Path::new(p), index, first))
    .unwrap_or_default()
}

pub(super) fn installed(path: &str) -> FontDefinitions {
    definition(Path::new(path), 0, true).unwrap_or_else(fallback)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_icu_demacia1314_codex_LocalTypeface_select(
    mut env: jni::JNIEnv,
    _: jni::objects::JClass,
    path: JString,
) -> jni::sys::jboolean {
    let Ok(value) = env.get_string(&path) else {
        return 0;
    };
    let file = String::from(value);
    let Some(ctx) = REPAINT.lock().ok().and_then(|g| g.clone()) else {
        return 0;
    };
    let faces = if file.is_empty() {
        fallback()
    } else if let Some(f) = definition(Path::new(&file), 0, true) {
        f
    } else {
        return 0;
    };
    ctx.set_fonts(faces);
    ctx.request_repaint();
    1
}
