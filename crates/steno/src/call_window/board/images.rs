//! The images on a board: how they get there, and what the window paints for them.
use super::{BoardPane, Spot, new_id};
use crate::picture;
use gpui_kit::*;
use std::{cell::RefCell, collections::HashMap, fs, path::PathBuf, rc::Rc, sync::Arc};
use steno_board::{Drawing, Kind, Step, Thing};

/// Between images that come at once.
const APART: f64 = 24.;

/// What the window paints, by the names of the files in the board. `None` for one that can't be read.
#[derive(Clone, Default)]
pub struct Images {
    loaded: HashMap<String, Option<Arc<RenderImage>>>,
    /// Those that are turned or inside out, with how.
    turned: Rc<RefCell<AllTurned>>,
}

type AllTurned = HashMap<String, (Turned, Arc<RenderImage>)>;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Turned {
    size: [u32; 2],
    crop: [f64; 4],
    flips: [bool; 2],
    angle: f64,
}

/// An image that is ready to paint: the pixels, and the part of the place that they fill when only a part of them shows.
pub struct Ready {
    pub image: Arc<RenderImage>,
    pub crop: [f64; 4],
    /// It has all of its box around it when it is turned.
    pub is_turned: bool,
}

/// Which part of the image shows, as parts of all of it: left, top, width and height.
fn crop(thing: &Thing) -> [f64; 4] {
    let number = |field: &str| thing.get("crop").and_then(|crop| crop.get(field)?.as_f64());
    let fields = ["x", "y", "width", "height", "naturalWidth", "naturalHeight"].map(number);
    match fields {
        [Some(x), Some(y), Some(w), Some(h), Some(width), Some(height)] if width > 0. && height > 0. => {
            [x / width, y / height, w / width, h / height]
        }
        _ => [0., 0., 1., 1.],
    }
}

impl Images {
    /// What to paint for this image at this scale. `None` while it isn't there yet.
    pub fn get(&mut self, thing: &Thing, scale: f64) -> Option<Ready> {
        /// A larger one would only cost time.
        const MOST: f64 = 1_200.;
        let image = self.loaded.get(thing.text_of("fileId"))?.clone()?;
        let crop = crop(thing);
        let flips =
            [0, 1].map(|at| thing.get("scale").and_then(|scale| scale.get(at)?.as_f64()).is_some_and(|it| it < 0.));
        if thing.angle() == 0. && flips == [false; 2] {
            return Some(Ready { image, crop, is_turned: false });
        }
        let size = thing.rect().size().map(|side| (side * scale * 2.).clamp(1., MOST).round() as u32);
        let how = Turned { size, crop, flips, angle: thing.angle() };
        let there =
            self.turned.borrow().get(thing.id()).filter(|(other, _)| *other == how).map(|(_, image)| image.clone());
        let image = match there {
            Some(image) => image,
            None => {
                let new = Arc::new(how.draw(&image)?);
                self.turned.borrow_mut().insert(thing.id().into(), (how, new.clone()));
                new
            }
        };
        Some(Ready { image, crop: [0., 0., 1., 1.], is_turned: true })
    }
}

impl Turned {
    /// The box around it in pixels, when it is turned.
    fn draw(&self, image: &RenderImage) -> Option<RenderImage> {
        let pixels = image.as_bytes(0)?;
        let [wide, high] = [image.size(0).width, image.size(0).height].map(|side| i32::from(side) as usize);
        let (sin, cos) = self.angle.sin_cos();
        let [width, height] = self.size.map(f64::from);
        let around = [width * cos.abs() + height * sin.abs(), width * sin.abs() + height * cos.abs()];
        let [out_width, out_height] = around.map(|side| side.ceil().max(1.) as u32);
        // Mixes the four pixels around a place, each by how clear it is.
        let mix = |x: f64, y: f64| {
            let (left, top) = (x.floor(), y.floor());
            let mut sum = [0.; 4];
            for (dx, dy) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
                let share = (1. - (x - left - dx).abs()) * (1. - (y - top - dy).abs());
                let column = (left + dx).clamp(0., wide as f64 - 1.) as usize;
                let row = (top + dy).clamp(0., high as f64 - 1.) as usize;
                let pixel = &pixels[(row * wide + column) * 4..][..4];
                let share = share * f64::from(pixel[3]) / 255.;
                (0..3).for_each(|at| sum[at] += f64::from(pixel[at]) * share);
                sum[3] += share;
            }
            let color = |at: usize| (sum[at] / sum[3].max(1e-6)).round() as u8;
            image::Rgba([color(0), color(1), color(2), (sum[3] * 255.).round() as u8])
        };
        let turned = image::RgbaImage::from_fn(out_width, out_height, |x, y| {
            let [x, y] = [f64::from(x) + 0.5 - around[0] / 2., f64::from(y) + 0.5 - around[1] / 2.];
            let place = [(x * cos + y * sin) / width + 0.5, (y * cos - x * sin) / height + 0.5];
            if place.iter().any(|part| !(0. ..=1.).contains(part)) {
                return image::Rgba([0; 4]);
            }
            let part = |at: usize| {
                let part = if self.flips[at] { 1. - place[at] } else { place[at] };
                self.crop[at] + part * self.crop[at + 2]
            };
            mix(part(0) * wide as f64 - 0.5, part(1) * high as f64 - 0.5)
        });
        Some(RenderImage::new(vec![image::Frame::new(turned)]))
    }
}

/// What to do with each image: a name, and how to get its bytes. Nothing is read before it is needed, and never on the thread
/// that draws the window.
enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// What came of Copy or Cut.
enum Copied {
    Nothing,
    /// One of the images can't be read.
    NoImage,
    /// For the clipboard, and what goes away with Cut.
    Text(String, Step),
}

impl BoardPane {
    /// Gets the images that the board has since the last time. The rest of the board doesn't wait for them.
    pub(super) fn load_images(&mut self, cx: &mut Context<Self>) {
        for (file, id) in self.new_images() {
            let (drawing, svg) = (self.shown.clone(), cx.svg_renderer());
            let (images, call, name) = (self.steno.images.clone(), self.page.read(cx).id, file.clone());
            let load =
                cx.background_spawn(async move { decode(&images.put_into(call, &drawing, Some(&name)), &id, svg) });
            cx.spawn(async move |this, cx| {
                let image = load.await;
                let _ = this.update(cx, |this, cx| {
                    this.images.loaded.insert(file, image);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The files that nobody loads yet, each once and with something that shows it.
    pub(super) fn new_images(&mut self) -> Vec<(String, String)> {
        let mut new = Vec::new();
        for thing in self.shown.things().filter(|thing| thing.kind() == Kind::Picture) {
            let file = thing.text_of("fileId");
            if !self.images.loaded.contains_key(file) {
                self.images.loaded.insert(file.to_owned(), None);
                new.push((file.to_owned(), thing.id().to_owned()));
            }
        }
        new
    }

    pub(super) fn choose_images(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
        let paths = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let _ = this.update(cx, |this, cx| {
                let middle = this.middle();
                this.add_files(paths, middle, cx);
            });
        })
        .detach();
    }

    /// Puts what is selected on the clipboard, with its images. Those can be somewhere else, so that takes a moment.
    pub(super) fn copy(&mut self, is_cut: bool, cx: &mut Context<Self>) {
        let ids = self.selected.clone();
        if ids.is_empty() {
            return;
        }
        let (drawing, images, call) = (self.drawing.clone(), self.steno.images.clone(), self.page.read(cx).id);
        (self.has_no_copy, self.has_no_image) = (false, false);
        let copy = cx.background_spawn(async move {
            let mut whole = images.put_into(call, &drawing, None);
            let text = whole.copy(&ids)?;
            // Paste would bring back an empty place for an image that can't be read now.
            let is_in = |id: &str| text.as_ref().is_some_and(|text| text.contains(&format!("\"fileId\":\"{id}\"")));
            if is_cut && whole.missing_files().into_iter().any(is_in) {
                return Ok(Copied::NoImage);
            }
            let text = if is_cut { whole.cut(&ids)? } else { text };
            Ok(text.map_or(Copied::Nothing, |text| Copied::Text(text, Step::between(&drawing, &whole))))
        });
        cx.spawn(async move |this, cx| {
            let copied: steno_board::Result<Copied> = copy.await;
            let _ = this.update(cx, |this, cx| {
                match copied {
                    Err(_) => this.has_no_copy = true,
                    Ok(Copied::NoImage) => this.has_no_image = true,
                    // Whatever goes away has to be on the clipboard as it is now.
                    Ok(Copied::Text(text, step)) if !is_cut || step.fits(&this.drawing) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        if is_cut {
                            this.act(step, cx);
                        }
                    }
                    Ok(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts what is on the clipboard where the pointer is, or in the middle.
    pub(super) fn paste(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let pointer = window.mouse_position();
        let at = if self.bounds.contains(&pointer) { self.spot(pointer) } else { self.middle() };
        let (mut sources, mut text) = (Vec::new(), None);
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::Image(image) => sources.push(("Image".to_owned(), Source::Bytes(image.bytes))),
                ClipboardEntry::ExternalPaths(paths) => sources.extend(files(paths.paths().to_vec())),
                ClipboardEntry::String(there) => text = Some(there.text),
            }
        }
        match text.filter(|_| sources.is_empty()) {
            Some(text) => {
                let mut after = self.drawing.clone();
                let new = after.paste(&text, at, &new_id());
                self.has_no_paste = new.is_err();
                if let Some(new) = new.ok().filter(|new| !new.is_empty()) {
                    self.act(Step::between(&self.drawing, &after), cx);
                    (self.selected, self.tool) = (new, super::Tool::Select);
                }
                cx.notify();
            }
            None => self.add_images(sources, at, cx),
        }
    }

    pub(super) fn add_files(&mut self, paths: Vec<PathBuf>, at: Spot, cx: &mut Context<Self>) {
        self.add_images(files(paths), at, cx);
    }

    fn add_images(&mut self, sources: Vec<(String, Source)>, at: Spot, cx: &mut Context<Self>) {
        if sources.is_empty() {
            return;
        }
        let count = sources.len();
        let read = cx.background_spawn(async move {
            let read = |(name, source)| {
                let bytes = match source {
                    Source::File(path) => fs::read(path).ok()?,
                    Source::Bytes(bytes) => bytes,
                };
                picture::image(&bytes).map(|(bytes, size)| (name, bytes, size))
            };
            sources.into_iter().filter_map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let images = read.await;
            let _ = this.update(cx, |this, cx| {
                let mut after = this.drawing.clone();
                let mut ids = Vec::new();
                for (number, (name, bytes, size)) in images.into_iter().enumerate() {
                    let id = format!("{}-{number}", new_id());
                    let place = at.map(|at| at + number as f64 * APART);
                    if after.draw_image(&id, &name, &bytes, size, place).is_ok() {
                        ids.push(id);
                    }
                }
                this.has_no_image = ids.len() < count;
                this.act(Step::between(&this.drawing, &after), cx);
                if !ids.is_empty() {
                    (this.selected, this.tool) = (ids, super::Tool::Select);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn files(paths: Vec<PathBuf>) -> Vec<(String, Source)> {
    let name = |path: &PathBuf| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    paths.into_iter().map(|path| (name(&path), Source::File(path))).collect()
}

fn decode(drawing: &Drawing, id: &str, svg: SvgRenderer) -> Option<Arc<RenderImage>> {
    let (kind, bytes) = drawing.image(id)?;
    let format = match kind.as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        // Excalidraw can have others, and macOS knows most of those.
        _ => return Image::from_bytes(ImageFormat::Png, picture::image(&bytes)?.0).to_image_data(svg).ok(),
    };
    Image::from_bytes(format, bytes).to_image_data(svg).ok()
}
