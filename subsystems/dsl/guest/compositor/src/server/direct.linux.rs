//! The GPU itself, where the host is Linux: the guest's own drivers have its render node, so
//! nothing goes through a renderer of the host. An app's GPU buffer is shown by the host's
//! desktop as it is. What an app drew with the CPU, and windows of several surfaces, become
//! such buffers here, drawn with the distribution's OpenGL ES.
//!
//! The buffers go to the host's window manager over a link of their own, each with its
//! descriptor; the host says when its desktop is done with one.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;

use dsx_protocol::renderer::types::{envelope::Body, Envelope, GpuFrame, GpuImage};
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::{Buffer as _, Format, Fourcc};
use smithay::backend::egl::{ffi::egl as ffi_egl, EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{
    Bind, Color32F, Frame, ImportDma, ImportMem, Offscreen, Renderer,
};
use smithay::utils::{Buffer as BufferSpace, Physical, Rectangle, Size, Transform};

use super::link::{dial, give};
use super::pictures::{Rows, Screen};
use crate::gfx::{Blend, ComposeLayer, Composed, Rect, Turn};

/// The host's program that takes the buffers; only a host whose GPU the guest has serves it.
pub const LINK: &str = "dsl-buffers";

struct Picture {
    texture: GlesTexture,
    /// The buffer the host shows; an image that is only drawn from has none until it is posted.
    buffer: Option<Dmabuf>,
}

pub struct Direct {
    renderer: GlesRenderer,
    link: File,
    device: Option<libc::dev_t>,
    formats: Vec<Format>,
    images: HashMap<u32, Picture>,
    next: u32,
    /// The images each window's host has, by display.
    known: HashSet<(u32, u32)>,
    /// The images the host's desktop may read now.
    shown: HashSet<u32>,
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// One plane is all the host's windows take, so a buffer of more is drawn over first.
fn showable(buffer: &Dmabuf) -> bool {
    buffer.num_planes() == 1 && !buffer.y_inverted()
}

impl Direct {
    pub fn open() -> io::Result<Direct> {
        let link = File::from(dial(LINK)?);
        let device = EGLDevice::enumerate()
            .map_err(other)?
            .find(|device| !device.is_software() && device.render_device_path().is_ok())
            .ok_or_else(|| other("no GPU that programs may draw with"))?;
        let number = device
            .render_device_path()
            .ok()
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|about| about.rdev());
        // SAFETY: the display of a device is this program's alone; nothing else ends it.
        let display = unsafe { EGLDisplay::new(device) }.map_err(other)?;
        let context = EGLContext::new(&display).map_err(other)?;
        // SAFETY: the context was made just now and is current nowhere else.
        let renderer = unsafe { GlesRenderer::new(context) }.map_err(other)?;
        let formats = renderer.dmabuf_formats().iter().copied().collect();
        Ok(Direct {
            renderer,
            link,
            device: number,
            formats,
            images: HashMap::new(),
            next: 1,
            known: HashSet::new(),
            shown: HashSet::new(),
        })
    }

    /// Sends one message of the renderer's, as the host's own renderer does, with a buffer's
    /// descriptor when it has one.
    fn tell(&mut self, body: Body, descriptor: Option<RawFd>) -> io::Result<()> {
        let message = dsx_protocol::renderer::encode(&Envelope { body: Some(body) });
        let mut framed = Vec::with_capacity(4 + message.len());
        framed.extend_from_slice(&(message.len() as u32).to_le_bytes());
        framed.extend_from_slice(&message);
        match descriptor {
            Some(descriptor) => give(&self.link, descriptor, &framed),
            None => self.link.write_all(&framed),
        }
    }

    /// The buffer behind an image this program drew.
    fn export(&mut self, image: u32) -> io::Result<Dmabuf> {
        let picture = self
            .images
            .get(&image)
            .ok_or_else(|| other("an image that is not there"))?;
        if let Some(buffer) = &picture.buffer {
            return Ok(buffer.clone());
        }
        let texture = picture.texture.clone();
        let size = smithay::backend::renderer::Texture::size(&texture);
        let context = self.renderer.egl_context();
        let display = context.display().clone();
        let handle = display.get_display_handle();
        const ATTRIBUTES: [ffi_egl::types::EGLint; 1] = [ffi_egl::NONE as _];
        // SAFETY: the texture is a complete one of this context's, made by it.
        let shared = unsafe {
            ffi_egl::CreateImageKHR(
                **handle,
                context.get_context_handle(),
                ffi_egl::GL_TEXTURE_2D,
                texture.tex_id() as usize as ffi_egl::types::EGLClientBuffer,
                ATTRIBUTES.as_ptr(),
            )
        };
        if shared == ffi_egl::NO_IMAGE_KHR {
            return Err(other("the driver shares no texture"));
        }
        let made = display.create_dmabuf_from_image(shared, size, false);
        // SAFETY: made above, and the buffer holds the memory by itself.
        unsafe { ffi_egl::DestroyImageKHR(**handle, shared) };
        let buffer = made.map_err(other)?;
        if !showable(&buffer) {
            return Err(other("the driver shares a texture in several planes"));
        }
        if let Some(picture) = self.images.get_mut(&image) {
            picture.buffer = Some(buffer.clone());
        }
        Ok(buffer)
    }

    fn name(&mut self) -> u32 {
        let name = self.next;
        // The upper half names the apps' own buffers.
        self.next = (self.next + 1) & 0x7fff_ffff;
        self.next = self.next.max(1);
        name
    }
}

fn transform(turn: Turn) -> Transform {
    match turn {
        Turn::None => Transform::Normal,
        Turn::FlipX => Transform::Flipped,
        Turn::FlipY => Transform::Flipped180,
        Turn::Half => Transform::_180,
        Turn::Quarter => Transform::_270,
        Turn::FlipXQuarter => Transform::Flipped90,
        Turn::FlipYQuarter => Transform::Flipped270,
        Turn::ThreeQuarters => Transform::_90,
    }
}

fn physical(rect: Rect) -> Rectangle<i32, Physical> {
    Rectangle::new(
        (rect.left, rect.top).into(),
        (rect.width() as i32, rect.height() as i32).into(),
    )
}

impl Screen for Direct {
    fn formats(&self) -> Vec<Format> {
        self.formats.clone()
    }

    fn device(&self) -> Option<libc::dev_t> {
        self.device
    }

    fn create(&mut self, size: (u32, u32), _drm: Option<u32>) -> io::Result<u32> {
        let size = Size::<i32, BufferSpace>::from((size.0 as i32, size.1 as i32));
        let texture: GlesTexture = self
            .renderer
            .create_buffer(Fourcc::Abgr8888, size)
            .map_err(other)?;
        let image = self.name();
        self.images.insert(
            image,
            Picture {
                texture,
                buffer: None,
            },
        );
        Ok(image)
    }

    fn takes(&mut self, buffer: &Dmabuf) -> bool {
        self.renderer.import_dmabuf(buffer, None).is_ok()
    }

    fn open(&mut self, image: u32, buffer: &Dmabuf) -> io::Result<()> {
        let texture = self.renderer.import_dmabuf(buffer, None).map_err(other)?;
        self.images.insert(
            image,
            Picture {
                texture,
                buffer: showable(buffer).then(|| buffer.clone()),
            },
        );
        Ok(())
    }

    fn close(&mut self, image: u32) -> io::Result<()> {
        self.images.remove(&image);
        let told: Vec<(u32, u32)> = self
            .known
            .iter()
            .copied()
            .filter(|(_, known)| *known == image)
            .collect();
        for place in told {
            self.known.remove(&place);
            // An image of no size: the host lets go of its descriptor once it shows another.
            self.tell(
                Body::GpuImage(GpuImage {
                    display_id: place.0,
                    slot: image,
                    ..Default::default()
                }),
                None,
            )?;
        }
        self.renderer.cleanup_texture_cache().map_err(other)
    }

    fn update(&mut self, image: u32, rect: Rect, drm: u32, rows: &mut Rows) -> io::Result<()> {
        let mut pixels = Vec::with_capacity(rect.width() as usize * rect.height() as usize * 4);
        rows(&mut |piece| {
            pixels.extend_from_slice(piece);
            Ok(())
        })?;
        let format = Fourcc::try_from(drm).map_err(other)?;
        let size = Size::<i32, BufferSpace>::from((rect.width() as i32, rect.height() as i32));
        // The driver swizzles where the format is not the texture's own.
        let part = self
            .renderer
            .import_memory(&pixels, format, size, false)
            .map_err(other)?;
        let picture = self
            .images
            .get_mut(&image)
            .ok_or_else(|| other("an image that is not there"))?;
        let mut texture = picture.texture.clone();
        let whole = smithay::backend::renderer::Texture::size(&texture);
        let mut target = self.renderer.bind(&mut texture).map_err(other)?;
        let mut frame = self
            .renderer
            .render(&mut target, (whole.w, whole.h).into(), Transform::Normal)
            .map_err(other)?;
        let place = physical(rect);
        let all = Rectangle::from_size(place.size);
        frame
            .clear(Color32F::TRANSPARENT, &[place])
            .map_err(other)?;
        frame
            .render_texture_from_to(
                &part,
                Rectangle::from_size(size.to_f64()),
                place,
                &[all],
                &[all],
                Transform::Normal,
                1.0,
                None,
                &[],
            )
            .map_err(other)?;
        frame.finish().map(drop).map_err(other)
    }

    fn compose(
        &mut self,
        target: u32,
        layers: &[ComposeLayer],
        _changed: Rect,
    ) -> io::Result<Composed> {
        if self.shown.contains(&target) {
            return Ok(Composed::TargetBusy);
        }
        let Some(picture) = self.images.get(&target) else {
            return Err(other("a frame to be drawn nowhere"));
        };
        let mut texture = picture.texture.clone();
        let textures: Vec<GlesTexture> = layers
            .iter()
            .map(|layer| {
                self.images
                    .get(&layer.image)
                    .map(|picture| picture.texture.clone())
                    .ok_or_else(|| other("a layer whose image is not there"))
            })
            .collect::<io::Result<_>>()?;
        let whole = smithay::backend::renderer::Texture::size(&texture);
        let mut bound = self.renderer.bind(&mut texture).map_err(other)?;
        let mut frame = self
            .renderer
            .render(&mut bound, (whole.w, whole.h).into(), Transform::Normal)
            .map_err(other)?;
        // The target holds an older frame than the last one, so all of it is drawn.
        frame
            .clear(
                Color32F::TRANSPARENT,
                &[Rectangle::from_size((whole.w, whole.h).into())],
            )
            .map_err(other)?;
        for (layer, texture) in layers.iter().zip(&textures) {
            let place = physical(layer.place);
            let all = [Rectangle::from_size(place.size)];
            let [left, top, right, bottom] = layer.crop.map(f64::from);
            let opaque: &[_] = if layer.blend == Blend::Opaque {
                &all
            } else {
                &[]
            };
            frame
                .render_texture_from_to(
                    texture,
                    Rectangle::new((left, top).into(), (right - left, bottom - top).into()),
                    place,
                    &all,
                    opaque,
                    transform(layer.turn),
                    1.0,
                    None,
                    &[],
                )
                .map_err(other)?;
        }
        // What was drawn is submitted here; the driver has whoever reads the buffer wait for it.
        frame.finish().map(|_| Composed::Done).map_err(other)
    }

    fn size_display(&mut self, _: u32, _: (u32, u32), _: bool) -> io::Result<()> {
        Ok(())
    }

    fn destroy_display(&mut self, display: u32) -> io::Result<()> {
        // The host's window is gone, and what it showed with it.
        let shown = &mut self.shown;
        self.known.retain(|(of, image)| {
            if *of == display {
                shown.remove(image);
            }
            *of != display
        });
        Ok(())
    }

    fn post(
        &mut self,
        display: u32,
        image: u32,
        size: (u32, u32),
        changed: Option<Rect>,
    ) -> io::Result<()> {
        let buffer = self.export(image)?;
        if self.known.insert((display, image)) {
            let descriptor = buffer
                .handles()
                .next()
                .map(|handle| handle.as_raw_fd())
                .ok_or_else(|| other("a buffer without memory"))?;
            let whole = buffer.size();
            let about = GpuImage {
                display_id: display,
                slot: image,
                width: whole.w as u32,
                height: whole.h as u32,
                stride: buffer.strides().next().unwrap_or(0),
                offset: buffer.offsets().next().unwrap_or(0),
                fourcc: buffer.format().code as u32,
                modifier: buffer.format().modifier.into(),
            };
            self.tell(Body::GpuImage(about), Some(descriptor))?;
        }
        self.shown.insert(image);
        let damage = changed.unwrap_or_default();
        self.tell(
            Body::GpuFrame(GpuFrame {
                display_id: display,
                slot: image,
                width: size.0,
                height: size.1,
                has_damage: changed.is_some(),
                damage_left: damage.left,
                damage_top: damage.top,
                damage_right: damage.right,
                damage_bottom: damage.bottom,
            }),
            None,
        )
    }

    fn released(&mut self, _display: u32, image: u32) {
        self.shown.remove(&image);
    }

    fn busy(&self, image: u32) -> bool {
        self.shown.contains(&image)
    }
}
