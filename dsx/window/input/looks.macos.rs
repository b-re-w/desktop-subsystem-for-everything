//! The pointer over a window whose app says how it looks: one of the system's own, a picture of the
//! app's, or none.

use objc2::msg_send;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Sel};
use objc2::sel;

use crate::objc::{class, ns_data, CGPoint, CGSize};
use crate::window_words::{PointerLook, PointerShape};
use dsx_base::png::{encode, Rgba};

/// `NSCursorFrameResizePosition`, and all of `NSCursorFrameResizeDirections`.
const TOP: usize = 1;
const LEFT: usize = 2;
const BOTTOM: usize = 4;
const RIGHT: usize = 8;
const BOTH_WAYS: usize = 3;

/// The system's pointer for `shape`: its name among those every macOS has, and for the edges and corners of
/// a window the place of the one that macOS 15 has.
fn named(shape: PointerShape) -> (Sel, Option<usize>) {
    use PointerShape as Shape;
    let arrow = sel!(arrowCursor);
    match shape {
        Shape::Default | Shape::Help | Shape::Progress | Shape::Wait => (arrow, None),
        Shape::ContextMenu => (sel!(contextualMenuCursor), None),
        Shape::Pointer => (sel!(pointingHandCursor), None),
        Shape::Cell | Shape::Crosshair => (sel!(crosshairCursor), None),
        Shape::Text => (sel!(IBeamCursor), None),
        Shape::VerticalText => (sel!(IBeamCursorForVerticalLayout), None),
        Shape::Alias => (sel!(dragLinkCursor), None),
        Shape::Copy => (sel!(dragCopyCursor), None),
        Shape::Move | Shape::Grab | Shape::AllScroll => (sel!(openHandCursor), None),
        Shape::Grabbing => (sel!(closedHandCursor), None),
        Shape::NoDrop | Shape::NotAllowed => (sel!(operationNotAllowedCursor), None),
        Shape::EResize => (sel!(resizeRightCursor), Some(RIGHT)),
        Shape::WResize => (sel!(resizeLeftCursor), Some(LEFT)),
        Shape::NResize => (sel!(resizeUpCursor), Some(TOP)),
        Shape::SResize => (sel!(resizeDownCursor), Some(BOTTOM)),
        Shape::EwResize | Shape::ColResize => (sel!(resizeLeftRightCursor), None),
        Shape::NsResize | Shape::RowResize => (sel!(resizeUpDownCursor), None),
        Shape::NeResize | Shape::NeswResize => (arrow, Some(TOP | RIGHT)),
        Shape::SwResize => (arrow, Some(BOTTOM | LEFT)),
        Shape::NwResize | Shape::NwseResize => (arrow, Some(TOP | LEFT)),
        Shape::SeResize => (arrow, Some(BOTTOM | RIGHT)),
        Shape::ZoomIn => (sel!(zoomInCursor), None),
        Shape::ZoomOut => (sel!(zoomOutCursor), None),
    }
}

/// A picture of `size` pixels as a pointer that is as large on the screen as on the app's, at `scale`
/// pixels a point.
fn picture(
    (width, height): (u32, u32),
    hot: (u32, u32),
    rgba: Vec<u8>,
    scale: f64,
) -> Option<Retained<AnyObject>> {
    let png = encode(
        &Rgba {
            width,
            height,
            pixels: rgba,
        },
        true,
    );
    let data = ns_data(&png).ok()?;
    let points = |pixels: u32| f64::from(pixels) / scale.max(1.0);
    // SAFETY: AppKit's own classes, and objects that live through the calls.
    unsafe {
        let image: Allocated<AnyObject> = msg_send![class(c"NSImage").ok()?, alloc];
        let image: Option<Retained<AnyObject>> = msg_send![image, initWithData: &*data];
        let image = image?;
        let size = CGSize {
            width: points(width),
            height: points(height),
        };
        let _: () = msg_send![&*image, setSize: size];
        let cursor: Allocated<AnyObject> = msg_send![class(c"NSCursor").ok()?, alloc];
        let at = CGPoint {
            x: points(hot.0),
            y: points(hot.1),
        };
        msg_send![cursor, initWithImage: &*image, hotSpot: at]
    }
}

/// The pointer that looks like `look` in a window of `scale` pixels a point. `None` when AppKit
/// makes none, and the arrow stays.
pub fn cursor(look: &PointerLook, scale: f64) -> Option<Retained<AnyObject>> {
    let shape = match look {
        PointerLook::Shape(shape) => *shape,
        PointerLook::Hidden => return picture((1, 1), (0, 0), vec![0; 4], 1.0),
        PointerLook::Image(image) => {
            let mut rgba = image.straight_bgra();
            rgba.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
            return picture((image.width, image.height), image.hot, rgba, scale);
        }
    };
    let cursors = class(c"NSCursor").ok()?;
    let (name, edge) = named(shape);
    let edges = sel!(frameResizeCursorFromPosition:inDirections:);
    // SAFETY: class methods of the signatures AppKit names, each asked for first.
    unsafe {
        let has = |name: Sel| -> bool { msg_send![cursors, respondsToSelector: name] };
        if let Some(edge) = edge.filter(|_| has(edges)) {
            return msg_send![
                cursors,
                frameResizeCursorFromPosition: edge,
                inDirections: BOTH_WAYS
            ];
        }
        let name = if has(name) { name } else { sel!(arrowCursor) };
        msg_send![cursors, performSelector: name]
    }
}
