//! The real icons Windows shows for programs and files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    ExtractIconExW, IShellItemImageFactory, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON, SHGetFileInfoW, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::HSTRING;

use crate::apps::STORE_ICON;

type Loaded = (PathBuf, Option<ColorImage>);

/// Loads icons on one thread of their own. The Windows shell gives wrong or missing icons
/// when it is asked from several threads at once.
pub struct Icons {
    wanted: Sender<PathBuf>,
    loaded: Receiver<Loaded>,
    /// None while loading, and for files without an icon.
    known: HashMap<PathBuf, Option<TextureHandle>>,
    loading: usize,
}

impl Icons {
    pub fn new(ctx: Context) -> Self {
        let (wanted, requests) = channel::<PathBuf>();
        let (done, loaded) = channel();
        std::thread::spawn(move || {
            // SAFETY: this thread belongs to the shell calls below and to nothing else.
            unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
            for path in requests {
                let image = read(&path);
                if done.send((path, image)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { wanted, loaded, known: HashMap::new(), loading: 0 }
    }

    /// Returns the icon if it is ready, and starts loading it if not.
    pub fn get(&mut self, ctx: &Context, path: &Path) -> Option<TextureId> {
        while let Ok((path, image)) = self.loaded.try_recv() {
            let texture = image.map(|i| ctx.load_texture("icon", i, TextureOptions::LINEAR));
            self.known.insert(path, texture);
            self.loading -= 1;
        }
        if let Some(known) = self.known.get(path) {
            return known.as_ref().map(TextureHandle::id);
        }
        self.known.insert(path.into(), None);
        self.loading += 1;
        let _ = self.wanted.send(path.into());
        None
    }

    pub fn is_loading(&self) -> bool {
        self.loading > 0
    }
}

fn read(path: &Path) -> Option<ColorImage> {
    if let Some(app) = path.to_str().filter(|p| p.starts_with(STORE_ICON)) {
        return store_icon(app);
    }
    let icon = find(path)?;
    let image = to_image(icon);
    // SAFETY: `find` handed over the icon, and nothing uses it any more.
    unsafe { let _ = DestroyIcon(icon); }
    image
}

fn find(path: &Path) -> Option<HICON> {
    let name = HSTRING::from(path);
    // SAFETY: every pointer is to a local that outlives the call.
    unsafe {
        // Programs carry their own icon, which can be read directly.
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            let mut large = HICON::default();
            if ExtractIconExW(&name, 0, Some(&mut large), None, 1) != u32::MAX && !large.is_invalid() {
                return Some(large);
            }
        }
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(&name, FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON);
        (!info.hIcon.is_invalid()).then_some(info.hIcon)
    }
}

/// The icon of a Store app, which the shell draws from pictures inside the app.
fn store_icon(name: &str) -> Option<ColorImage> {
    // SAFETY: standard shell objects, used on this thread only. The bitmap is deleted after copying.
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
        let bitmap = item.GetImage(SIZE { cx: 48, cy: 48 }, SIIGBF_ICONONLY).ok()?;
        let read = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        let (width, height, mut bytes) = read?;
        bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2)); // Windows stores blue first
        Some(ColorImage::from_rgba_premultiplied([width, height], &bytes))
    }
}

fn to_image(icon: HICON) -> Option<ColorImage> {
    let mut parts = ICONINFO::default();
    // SAFETY: Windows makes copies of both bitmaps, which are deleted below.
    unsafe {
        GetIconInfo(icon, &mut parts).ok()?;
        let color = pixels(parts.hbmColor);
        let mask = pixels(parts.hbmMask);
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());

        let (width, height, mut bytes) = color?; // icons without colors date from the 1990s
        // Old icons have no transparency of their own. For those, white in the mask means see-through.
        if bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            let mask = mask.map(|(_, _, m)| m).unwrap_or_default();
            for (i, p) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                p[3] = if mask.get(i * 4).is_some_and(|&m| m != 0) { 0 } else { 255 };
            }
        }
        for p in bytes.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // Windows stores blue first
        }
        Some(ColorImage::from_rgba_unmultiplied([width, height], &bytes))
    }
}

/// The bitmap as four bytes per pixel, top row first.
unsafe fn pixels(bitmap: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    let mut size = BITMAP::default();
    // SAFETY: the buffer has room for every row that is asked for.
    unsafe {
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut size).cast())) == 0 {
            return None;
        }
        let (width, height) = (size.bmWidth, size.bmHeight);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bytes = vec![0u8; width as usize * height as usize * 4];
        let screen = GetDC(None);
        let rows = GetDIBits(screen, bitmap, 0, height as u32, Some(bytes.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        (rows == height).then_some((width as usize, height as usize, bytes))
    }
}
