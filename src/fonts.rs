//! Windows fonts are immutable for the lifetime of the UI. Borrow their
//! read-only views directly: epaint copies bytes passed to FontData::from_owned.
use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use std::fs::{File, OpenOptions};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::sync::OnceLock;
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY},
};

// Keep the read handle (deny write sharing) and the mapping for as long
// as egui can have references to the font. Only four fixed paths are used.
struct FontView {
    _file: File,
    bytes: &'static [u8],
}

fn map_font(path: &std::path::Path) -> Option<FontView> {
    // FILE_SHARE_READ | FILE_SHARE_DELETE lets Windows replace the file
    // while existing views continue to reference the original file.
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1 | 4)
        .open(path)
        .ok()?;
    let size = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if size == 0 || size > isize::MAX as usize {
        return None;
    }
    // SAFETY: this is a read-only mapping of exactly the open file's length.
    // The view outlives its mapping handle. It is never unmapped before
    // process exit, and the static cache holds the non-writable file open.
    unsafe {
        let mapping = CreateFileMappingW(
            file.as_raw_handle(),
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        );
        if mapping.is_null() {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, size);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        Some(FontView {
            _file: file,
            bytes: std::slice::from_raw_parts(view.Value.cast::<u8>(), size),
        })
    }
}
fn load(file: &str) -> Option<FontData> {
    static VIEWS: [OnceLock<Option<FontView>>; 4] = [const { OnceLock::new() }; 4];
    let index = match file {
        "segoeui.ttf" => 0,
        "seguisb.ttf" => 1,
        "msyh.ttc" => 2,
        "seguisym.ttf" => 3,
        _ => return None,
    };
    let path = std::path::Path::new(r"C:\Windows\Fonts").join(file);
    if let Some(view) = VIEWS[index].get_or_init(|| map_font(&path)) {
        return Some(FontData::from_static(view.bytes));
    }
    std::fs::read(path).ok().map(FontData::from_owned)
}
pub(super) fn install(ctx: &Context) {
    ctx.tessellation_options_mut(|o| o.prerasterized_discs = false);
    ctx.options_mut(|o| o.preload_font_glyphs = false);
    let mut fonts = FontDefinitions::default();
    for (key, file) in [
        ("segoe", "segoeui.ttf"),
        ("zh", "msyh.ttc"),
        ("symbol", "seguisym.ttf"),
    ] {
        if let Some(data) = load(file) {
            fonts.font_data.insert(key.into(), data.into());
            let list = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
            if key == "segoe" {
                list.insert(0, key.into())
            } else {
                list.push(key.into())
            }
        }
    }
    let mut headings = fonts.families[&FontFamily::Proportional].clone();
    if let Some(data) = load("seguisb.ttf") {
        fonts.font_data.insert("semibold".into(), data.into());
        headings.insert(0, "semibold".into());
    }
    fonts
        .families
        .insert(FontFamily::Name("strong".into()), headings);
    ctx.set_fonts(fonts);
}
