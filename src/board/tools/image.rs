//! Images: the image tool's file picker, files dropped on the canvas and
//! pasted pictures (scene files dropped too), after Excalidraw `App.tsx`'s `onImageToolbarButtonClick`,
//! `insertImages` and `handleAppOnDrop` @ 3a317b5. Files are copied into
//! the library's `.assets` as document images are (`editor::image`), and
//! the scene's `files` keep their library-relative path. As upstream's
//! `initializeImage`, an image is scaled down to `maxWidthOrHeight` (1440)
//! first (`resizeImageFile`; its id is the original's) and one still over
//! `maxFileSizeBytes` (4 MiB) is refused with a toast. Differs: a GIF keeps
//! its size (and its animation); WebP and BMP shrink to a PNG.

use super::super::BoardView;
use super::super::clipboard::{DropContent, DroppedFile, route_drop};
use super::super::history::CaptureUpdateAction;
use super::super::image::{generate_id_from_file, initialize_image_element, new_image_placeholder, normalize_file_mime_type, position_elements_on_grid};
use super::super::consts::{MAX_IMAGE_FILE_SIZE_BYTES, MAX_IMAGE_WIDTH_OR_HEIGHT};
use super::super::types::{FileData, ImageStatus};
use gpui::{Context, PathPromptOptions, Window};
use std::path::PathBuf;

/// The image tool: pick files, insert them at the view's center.
pub fn pick_images(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let picked = crate::devtools::take_pick();
    let rx = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(crate::settings::text("插入图片").into()), extensions: None }));
    let _ = me;
    cx.spawn_in(window, async move |this, cx| {
        let paths = match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked };
        let _ = this.update_in(cx, |me, window, cx| {
            let c = me.canvas();
            let at = me.scene_point(gpui::point(gpui::px((c.offset_left + c.width / 2.) as f32), gpui::px((c.offset_top + c.height / 2.) as f32)));
            insert_files(me, paths.unwrap_or_default(), at, window, cx);
        });
    }).detach();
}

/// Files dropped on the canvas (`handleAppOnDrop` → core's `route_drop`):
/// a `.excalidraw` file, or a lone PNG / SVG with a scene in it, puts its
/// elements in where it fell (upstream replaces the scene with a dropped
/// file; inside a document we add to it instead); images go in as images; a
/// library file goes into the library (`library::import_json`).
pub fn drop_files(me: &mut BoardView, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<BoardView>) {
    // where it was let go: a file drag moves no mouse, so `pointer` is where the mouse last was
    let at = me.scene_point(window.mouse_position());
    let read: Vec<(String, Vec<u8>)> = paths.iter().filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), fdl_core::vfs::read(p).ok()?))).collect();
    let files: Vec<DroppedFile> = read.iter().map(|(n, b)| DroppedFile { name: n, mime_type: "", bytes: b }).collect();
    match route_drop(&files, Some(&me.scene)) {
        DropContent::Scene(s) | DropContent::SceneFile(s) => {
            me.finish_pending(window, cx);
            super::super::run::insert_scene(me, &s.elements, Some(&s.files), at, true, cx);
        }
        DropContent::Images(ix) => {
            let picked: Vec<PathBuf> = ix.into_iter().filter_map(|i| paths.get(i).cloned()).collect();
            insert_files(me, picked, at, window, cx);
        }
        // a `.excalidrawlib` (`loadSceneOrLibraryFromBlob`'s library branch): merged into the library
        DropContent::Error(super::super::restore::LoadError::Library) => { if let Some((_, b)) = read.first() { super::super::library::import_json(me, &String::from_utf8_lossy(b), cx); } }
        DropContent::Error(_) | DropContent::Nothing => {}
    }
}

/// Reads, stores and inserts image files (others are skipped).
pub fn insert_files(me: &mut BoardView, paths: Vec<PathBuf>, at: [f64; 2], window: &mut Window, cx: &mut Context<BoardView>) {
    let images: Vec<(Vec<u8>, String, Option<String>)> = paths.iter().filter_map(|p| {
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        let bytes = fdl_core::vfs::read(p).ok()?;
        Some((bytes, ext, p.file_stem().and_then(|s| s.to_str()).map(str::to_owned)))
    }).collect();
    insert_images(me, images, at, window, cx);
}

/// `insertImages`: (bytes, extension, name) laid out on a grid at `at`.
pub fn insert_images(me: &mut BoardView, images: Vec<(Vec<u8>, String, Option<String>)>, at: [f64; 2], window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    let mut units = vec![];
    let (mut too_big, mut err) = (false, None);
    for (bytes, ext, name) in images {
        // the id is the original's, so the same picture inserted again is the same file
        let id = generate_id_from_file(&bytes);
        let (bytes, ext) = resize_image_file(bytes, ext);
        if bytes.len() > MAX_IMAGE_FILE_SIZE_BYTES { too_big = true; continue; }
        let path = match store_bytes(&bytes, &ext, name.as_deref()) { Ok(p) => p, Err(e) => { err = Some(e); continue } };
        let rel = fdl_core::paths::portable_in(&path, &crate::store::Store::active_dir()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        let mime = normalize_file_mime_type(&format!("x.{ext}"), "", &bytes);
        let natural = if ext == "svg" { crate::editor::image::svg_pixels(&bytes, 64).map(|(_, w, h)| (w as f64, h as f64)) }
            else { image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok()).map(|(w, h)| (w as f64, h as f64)) };
        let now = super::super::mutate::get_updated_timestamp();
        me.files.entry(id.clone()).or_insert(FileData { id: id.clone(), mime_type: mime, data_url: None, path: Some(rel), created: now, last_retrieved: Some(now), version: None, extra: Default::default() });
        let frame = me.top_frame_at(at, &Default::default());
        let ph = new_image_placeholder(&me.app, at[0], at[1], me.grid(Default::default()), frame);
        let mut e = initialize_image_element(&ph, &id, natural, me.canvas().height, me.app.zoom);
        if let Some(i) = e.image_mut() { i.status = ImageStatus::Saved; }
        units.push(vec![e]);
    }
    if too_big {
        // `errors.fileTooBig`
        cx.emit(super::super::BoardEvent::Toast(crate::design::ToastTone::Error, crate::settings::tr("文件过大。最大允许的大小为 4MB。", "File is too big. Maximum allowed size is 4MB.").into()));
    } else if let Some(e) = err {
        // an unknown format, unreadable: said as the document says it, the rest still come
        let msg = if e == "svg" { crate::settings::tr("无法插入图像。请稍后再试……", "Couldn't insert image. Try again later...") } else { crate::settings::text(e) };
        cx.emit(super::super::BoardEvent::Toast(crate::design::ToastTone::Error, msg.to_string()));
    }
    if units.is_empty() {
        me.app.active_tool = super::super::actions::update_active_tool(&me.app, super::super::app_state::ToolType::Selection);
        cx.notify();
        return;
    }
    let placed = position_elements_on_grid(&units, at[0], at[1], 50. / me.app.zoom);
    let ids: Vec<String> = placed.iter().map(|e| e.id.clone()).collect();
    me.scene.insert_elements_at_index(placed, None);
    super::selection::select_only(me, &ids, false);
    me.app.active_tool = super::super::actions::update_active_tool(&me.app, super::super::app_state::ToolType::Selection);
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
}

/// Pictures a scene brings inline (`dataURL`: a paste or drop from
/// excalidraw.com or another library, the Mermaid dialog's picture) go into
/// the library's `.assets` as the image tool's do, and the scene's `files`
/// keep the path (documents store no data URLs). A file whose path is in
/// this library already (a copy from one of our boards keeps it) only drops
/// the inline copy. `name`: what the stored file is named after.
pub fn store_inline_files(files: &mut std::collections::BTreeMap<String, FileData>, name: Option<&str>) {
    use fdl_core::vfs::PathExt as _;
    let root = crate::store::Store::active_dir();
    for f in files.values_mut() {
        let Some(url) = f.data_url.as_deref() else { continue };
        if f.path.as_deref().and_then(|p| crate::store::image_path_in(&root, p)).is_some_and(|p| p.fs_exists()) { f.data_url = None; continue; }
        let Some((bytes, ext)) = fdl_core::whiteboard::data_url_bytes(url) else { continue };
        let Ok(path) = store_bytes(&bytes, ext, name) else { continue };
        f.path = Some(fdl_core::paths::portable_in(&path, &root).unwrap_or_else(|| path.to_string_lossy().into_owned()));
        f.data_url = None;
    }
}

/// A board picture's bytes written into `.assets`: raster images as the
/// document's are (`store_image_named`); an SVG (which documents don't take)
/// as it is, once it parses.
pub fn store_bytes(bytes: &[u8], ext: &str, name: Option<&str>) -> Result<PathBuf, &'static str> {
    if ext != "svg" { return crate::editor::image::store_image_named(bytes, ext, name); }
    if crate::editor::image::svg_pixels(bytes, 64).is_none() { return Err("svg"); }
    let dir = crate::store::Store::assets_dir();
    let _ = fdl_core::vfs::create_dir_all(&dir);
    let id = uuid::Uuid::new_v4().to_string();
    let path = dir.join(match name { Some(n) => format!("{}-{n}.svg", &id[..8]), None => format!("{id}.svg") });
    fdl_core::vfs::write(&path, bytes).map_err(|_| "svg")?;
    Ok(path)
}

/// `resizeImageFile` (`maxWidthOrHeight`): a raster image with a side over
/// `MAX_IMAGE_WIDTH_OR_HEIGHT` scaled down to it, as shown (a photo's EXIF
/// orientation applied, as the re-encoded file has none); a JPEG stays a
/// JPEG (quality 92, the browsers' default), others become a PNG. An SVG, a
/// GIF, a small image or one that won't decode comes back as it was.
pub fn resize_image_file(bytes: Vec<u8>, ext: String) -> (Vec<u8>, String) {
    use image::{ImageDecoder, ImageFormat};
    let max = MAX_IMAGE_WIDTH_OR_HEIGHT as u32;
    let shrunk = (|| {
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?;
        let format = reader.format()?;
        if matches!(format, ImageFormat::Gif) { return None; }
        let (w, h) = reader.into_dimensions().ok()?;
        if w.max(h) <= max { return None; }
        let mut dec = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
        let orientation = dec.orientation().ok();
        let mut im = image::DynamicImage::from_decoder(dec).ok()?;
        if let Some(o) = orientation { im.apply_orientation(o); }
        let im = im.resize(max, max, image::imageops::FilterType::Lanczos3);
        let mut out = vec![];
        if format == ImageFormat::Jpeg {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&im.to_rgb8()).ok()?;
            Some((out, if ext.eq_ignore_ascii_case("jpeg") { ext.clone() } else { "jpg".to_string() }))
        } else {
            im.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png).ok()?;
            Some((out, "png".to_string()))
        }
    })();
    shrunk.unwrap_or((bytes, ext))
}

#[cfg(test)]
mod tests {
    use super::resize_image_file;

    fn encode(w: u32, h: u32, f: image::ImageFormat) -> Vec<u8> {
        let im = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])));
        let mut out = vec![];
        im.write_to(&mut std::io::Cursor::new(&mut out), f).unwrap();
        out
    }
    fn dims(b: &[u8]) -> (u32, u32) { image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().unwrap().into_dimensions().unwrap() }

    /// Upstream's `maxWidthOrHeight`: the long side to 1440, the aspect kept, the format kept for a JPEG.
    #[test]
    fn large_images_shrink_to_1440() {
        let (b, ext) = resize_image_file(encode(2880, 1000, image::ImageFormat::Png), "png".into());
        assert_eq!((dims(&b), ext.as_str()), ((1440, 500), "png"));
        let (b, ext) = resize_image_file(encode(1000, 2000, image::ImageFormat::Jpeg), "jpeg".into());
        assert_eq!((dims(&b), ext.as_str()), ((720, 1440), "jpeg"));
        assert_eq!(image::guess_format(&b).unwrap(), image::ImageFormat::Jpeg);
        // small ones, and what isn't a picture, are left as they are
        let small = encode(1440, 300, image::ImageFormat::Png);
        assert_eq!(resize_image_file(small.clone(), "png".into()), (small, "png".to_string()));
        assert_eq!(resize_image_file(b"<svg/>".to_vec(), "svg".into()), (b"<svg/>".to_vec(), "svg".to_string()));
    }
}
