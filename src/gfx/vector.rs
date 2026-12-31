//! Векторные значки: разбор `pathData` и дерево VectorDrawable.
use skia_safe::*;
use std::sync::{Arc, Mutex};

/// Команды пути: буква и числа к ней.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct PathData(pub Vec<(u8, Vec<f32>)>);
impl PathData {
    pub fn parse(s: &str) -> Result<PathData, String> {
        let b = s.trim().as_bytes();
        let mut v = vec![];
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if !c.is_ascii_alphabetic() { return Err(format!("Path string cannot be parsed: {s}")); }
            i += 1;
            let mut n = vec![];
            loop {
                while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') { i += 1; }
                let from = i;
                let (mut dot, mut exp) = (false, false);
                while i < b.len() {
                    match b[i] {
                        b'0'..=b'9' => {}
                        b'.' if !dot && !exp => dot = true,
                        b'-' | b'+' if i == from || matches!(b[i - 1], b'e' | b'E') => {}
                        b'e' | b'E' if !exp && i > from => exp = true,
                        _ => break,
                    }
                    i += 1;
                }
                if i == from { break; }
                n.push(std::str::from_utf8(&b[from..i]).unwrap().parse().map_err(|_| format!("Float parse error in path: {s}"))?);
            }
            if i < b.len() && !b[i].is_ascii_alphabetic() { return Err(format!("Path string cannot be parsed: {s}")); }
            v.push((c, n));
        }
        Ok(PathData(v))
    }
    pub fn can_morph(&self, o: &PathData) -> bool { self.0.len() == o.0.len() && self.0.iter().zip(&o.0).all(|(a, b)| a.0 == b.0 && a.1.len() == b.1.len()) }
    pub fn mix(&self, o: &PathData, f: f32) -> PathData { PathData(self.0.iter().zip(&o.0).map(|(a, b)| (a.0, a.1.iter().zip(&b.1).map(|(x, y)| x + (y - x) * f).collect())).collect()) }
    pub fn path(&self) -> Path {
        let mut p = PathBuilder::new();
        let (mut x, mut y, mut cx, mut cy, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
        let mut prev = b'm';
        for (c, n) in &self.0 {
            let k = match c.to_ascii_lowercase() { b'm' | b'l' | b't' => 2, b'h' | b'v' => 1, b'c' => 6, b's' | b'q' => 4, b'a' => 7, b'z' => { p.close(); x = sx; y = sy; cx = x; cy = y; p.move_to((x, y)); prev = b'z'; continue; } _ => continue };
            let rel = c.is_ascii_lowercase();
            for (j, a) in n.chunks_exact(k).enumerate() {
                let (ox, oy) = if rel { (x, y) } else { (0., 0.) };
                let low = c.to_ascii_lowercase();
                match low {
                    b'm' => { x = a[0] + ox; y = a[1] + oy; if j == 0 { p.move_to((x, y)); sx = x; sy = y; } else { p.line_to((x, y)); } cx = x; cy = y; }
                    b'l' => { x = a[0] + ox; y = a[1] + oy; p.line_to((x, y)); cx = x; cy = y; }
                    b'h' => { x = a[0] + ox; p.line_to((x, y)); cx = x; cy = y; }
                    b'v' => { y = a[0] + oy; p.line_to((x, y)); cx = x; cy = y; }
                    b'c' => { let q = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy, a[4] + ox, a[5] + oy]; p.cubic_to((q[0], q[1]), (q[2], q[3]), (q[4], q[5])); cx = q[2]; cy = q[3]; x = q[4]; y = q[5]; }
                    b's' => { let (rx, ry) = if matches!(prev, b'c' | b's') { (2. * x - cx, 2. * y - cy) } else { (x, y) }; let q = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy]; p.cubic_to((rx, ry), (q[0], q[1]), (q[2], q[3])); cx = q[0]; cy = q[1]; x = q[2]; y = q[3]; }
                    b'q' => { let q = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy]; p.quad_to((q[0], q[1]), (q[2], q[3])); cx = q[0]; cy = q[1]; x = q[2]; y = q[3]; }
                    b't' => { let (rx, ry) = if matches!(prev, b'q' | b't') { (2. * x - cx, 2. * y - cy) } else { (x, y) }; let e = (a[0] + ox, a[1] + oy); p.quad_to((rx, ry), e); cx = rx; cy = ry; x = e.0; y = e.1; }
                    _ => {
                        let e = (a[5] + ox, a[6] + oy);
                        p.arc_to_radius((a[0].abs(), a[1].abs()), a[2], if a[3] != 0. { path_builder::ArcSize::Large } else { path_builder::ArcSize::Small }, if a[4] != 0. { PathDirection::CW } else { PathDirection::CCW }, e);
                        x = e.0; y = e.1; cx = x; cy = y;
                    }
                }
                prev = low;
            }
        }
        p.detach()
    }
}

#[derive(Clone)]
pub struct Shape { pub stroke_w: f32, pub stroke: u32, pub stroke_a: f32, pub fill: u32, pub fill_a: f32, pub trim: [f32; 3], pub miter: f32, pub cap: i32, pub join: i32, pub rule: i32, pub fill_sh: Option<Shader>, pub stroke_sh: Option<Shader> }
impl Default for Shape { fn default() -> Shape { Shape { stroke_w: 0., stroke: 0, stroke_a: 1., fill: 0, fill_a: 1., trim: [0., 1., 0.], miter: 4., cap: 0, join: 0, rule: 0, fill_sh: None, stroke_sh: None } } }
#[derive(Clone)]
pub enum Kind { Group { v: [f32; 7], kids: Vec<Arc<Item>> }, Full(Box<Shape>), Clip }
pub struct Item { pub name: Mutex<String>, pub data: Mutex<PathData>, path: Mutex<Option<Path>>, pub kind: Mutex<Kind> }
unsafe impl Send for Item {}
unsafe impl Sync for Item {}
impl Item {
    pub fn new(kind: Kind) -> Arc<Item> { Arc::new(Item { name: Mutex::default(), data: Mutex::default(), path: Mutex::default(), kind: Mutex::new(kind) }) }
    pub fn copy(&self) -> Arc<Item> {
        let k = match &*self.kind.lock().unwrap() { Kind::Group { v, .. } => Kind::Group { v: *v, kids: vec![] }, k => k.clone() };
        Arc::new(Item { name: Mutex::new(self.name.lock().unwrap().clone()), data: Mutex::new(self.data.lock().unwrap().clone()), path: Mutex::default(), kind: Mutex::new(k) })
    }
    pub fn set(&self, d: PathData) { *self.data.lock().unwrap() = d; *self.path.lock().unwrap() = None; }
    fn path(&self) -> Path { self.path.lock().unwrap().get_or_insert_with(|| self.data.lock().unwrap().path()).clone() }
    fn draw(&self, c: &Canvas, m: &Matrix, scale: f32, aa: bool) {
        match &*self.kind.lock().unwrap() {
            Kind::Group { v: [rot, px, py, sx, sy, tx, ty], kids } => {
                let mut l = Matrix::translate((-px, -py));
                l.post_scale((*sx, *sy), None).post_rotate(*rot, None).post_translate((tx + px, ty + py));
                let m = Matrix::concat(m, &l);
                c.save();
                for k in kids { k.draw(c, &m, scale, aa); }
                c.restore();
            }
            Kind::Clip => { c.clip_path(&self.path().make_transform(m), None, aa); }
            Kind::Full(s) => {
                let mut p = self.path();
                if s.trim[0] != 0. || s.trim[1] != 1. {
                    let (mut a, mut b) = ((s.trim[0] + s.trim[2]).rem_euclid(1.), (s.trim[1] + s.trim[2]).rem_euclid(1.));
                    if b == 0. && s.trim[1] > s.trim[0] { b = 1.; }
                    let mut pm = PathMeasure::new(&p, false, None);
                    let len = pm.length();
                    a *= len; b *= len;
                    let mut o = PathBuilder::new();
                    if a > b { pm.get_segment(a, len, &mut o, true); pm.get_segment(0., b, &mut o, true); } else { pm.get_segment(a, b, &mut o, true); }
                    p = o.detach();
                }
                let mut p = p.make_transform(m);
                let k = { let a = m.map_vector((0., 1.)); let b = m.map_vector((1., 0.)); let (la, lb) = (a.length(), b.length()); let x = la.max(lb); if x > 0. { (a.x * b.y - a.y * b.x).abs() / x } else { 0. } };
                let col = |c: u32, a: f32| Color::new(c & 0xffffff | (((c >> 24) as f32 * a) as u32) << 24);
                if s.fill != 0 || s.fill_sh.is_some() {
                    p.set_fill_type(if s.rule == 1 { PathFillType::EvenOdd } else { PathFillType::Winding });
                    let mut q = Paint::default();
                    q.set_anti_alias(aa).set_color(col(s.fill, s.fill_a));
                    if let Some(g) = &s.fill_sh { q.set_shader(g.with_local_matrix(m)).set_color(col(0xff000000, s.fill_a)); }
                    c.draw_path(&p, &q);
                }
                if (s.stroke != 0 || s.stroke_sh.is_some()) && s.stroke_w > 0. {
                    let mut q = Paint::default();
                    q.set_anti_alias(aa).set_style(paint::Style::Stroke).set_color(col(s.stroke, s.stroke_a)).set_stroke_width(s.stroke_w * k).set_stroke_miter(s.miter)
                        .set_stroke_cap([paint::Cap::Butt, paint::Cap::Round, paint::Cap::Square][s.cap.clamp(0, 2) as usize]).set_stroke_join([paint::Join::Miter, paint::Join::Round, paint::Join::Bevel][s.join.clamp(0, 2) as usize]);
                    if let Some(g) = &s.stroke_sh { q.set_shader(g.with_local_matrix(m)).set_color(col(0xff000000, s.stroke_a)); }
                    c.draw_path(&p, &q);
                }
            }
        }
    }
}
pub struct Tree { pub root: Arc<Item>, pub view: Mutex<(f32, f32)>, pub alpha: Mutex<f32>, pub aa: Mutex<bool> }
impl Tree {
    pub fn draw(&self, c: &Canvas, b: IRect, mirror: bool, cf: Option<&ColorFilter>) {
        let a = *self.alpha.lock().unwrap();
        let (vw, vh) = *self.view.lock().unwrap();
        if a <= 0. || b.is_empty() || vw <= 0. || vh <= 0. { return; }
        let (w, h) = (b.width() as f32, b.height() as f32);
        let all = Rect::from_wh(w, h);
        let n = c.save();
        c.translate((b.left as f32, b.top as f32));
        if mirror { c.translate((w, 0.)); c.scale((-1., 1.)); }
        c.clip_rect(all, None, false);
        if a < 1. || cf.is_some() {
            let mut p = Paint::default();
            p.set_alpha_f(a).set_color_filter(cf.cloned());
            c.save_layer(&canvas::SaveLayerRec::default().bounds(&all).paint(&p));
        }
        let m = Matrix::scale((w / vw, h / vh));
        self.root.draw(c, &m, (w / vw).min(h / vh), *self.aa.lock().unwrap());
        c.restore_to_count(n);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers() {
        let d = PathData::parse("M12,17.27L18.18,21l-1.64-7.03 .5.5 1e-1,2z").unwrap();
        assert_eq!(d.0, vec![(b'M', vec![12., 17.27]), (b'L', vec![18.18, 21.]), (b'l', vec![-1.64, -7.03, 0.5, 0.5, 0.1, 2.]), (b'z', vec![])]);
        assert!(PathData::parse("M1,2 #").is_err());
        assert_eq!(*PathData::parse("M0 0h10v5h-10z").unwrap().path().bounds(), Rect::from_wh(10., 5.));
    }
}
