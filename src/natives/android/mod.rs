//! Нативная часть framework.jar: система, ресурсы, графика.
use super::*;

pub mod anim;
pub mod rs;
pub mod bitmap;
pub mod canvas;
pub mod extra;
pub mod geom;
pub mod looper;
pub mod misc;
pub mod node;
pub mod os;
pub mod paint;
pub mod parcel;
pub mod res;
pub mod soft;
pub mod sqlite;
pub mod view;
pub mod web;

pub fn tables() -> Vec<Table> { vec![crate::gles::JAVA, crate::media::CODEC, crate::media::TRACK, web::WEB, anim::ANIM, rs::RS, crate::pdf::PDF, misc::TABLE, os::TABLE, parcel::TABLE, looper::TABLE, res::TABLE, geom::MATRIX, geom::PATH, geom::MEASURE, geom::REGION, geom::REGION_IT, geom::PARSER, paint::PAINT, paint::SHADERS, paint::FONTS, paint::TEXT, canvas::NINE, canvas::DIRECT, canvas::RECORD, canvas::CANVAS, canvas::RECORDING, bitmap::BITMAP, bitmap::FACTORY, bitmap::DECODER,
    node::NODE, node::INTERP, node::ANIMATOR, node::CANVAS_PROP, node::AVD, node::VECTOR, node::RENDERER, view::CONTROL, view::SURFACE, view::VSYNC, view::MOTION, view::KEYS, view::VELOCITY, view::CHANNEL, view::RECEIVER, view::OURS, crate::host::HOST,
    soft::SOFT, sqlite::SQLITE, sqlite::WINDOW, extra::INTERPOLATOR, extra::CAMERA, extra::PICTURE, extra::ANIMATED, extra::REGIONS, extra::MEDIA] }

/// Освобождение объекта Rust из NativeAllocationRegistry: адрес такой функции отдают Java.
pub extern "C" fn drop_box<T>(p: usize) { if p != 0 { drop(unsafe { Box::from_raw(p as *mut T) }); } }
pub fn finalizer<T>() -> R<u64> { Ok(drop_box::<T> as extern "C" fn(usize) as usize as u64) }
pub fn boxed<T>(v: T) -> R<u64> { Ok(Box::into_raw(Box::new(v)) as u64) }
/// Объект Rust по адресу, который хранит Java.
#[inline]
pub fn obj<T>(a: A, i: usize) -> &'static mut T { unsafe { &mut *(a.j(i) as usize as *mut T) } }
#[inline]
pub fn opt<T>(a: A, i: usize) -> Option<&'static mut T> { unsafe { (a.j(i) as usize as *mut T).as_mut() } }
#[inline]
pub fn fl(v: f32) -> R<u64> { Ok(v.to_bits() as u64) }
pub fn iae(t: &mut Thread, m: &str) -> Exc { t.throw("Ljava/lang/IllegalArgumentException;", m) }
