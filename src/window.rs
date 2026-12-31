//! Окно приложения на рабочем столе: кадр, мышь как палец, колесо, клавиатура, буфер обмена.
//! Живёт на главном потоке процесса; движок работает на своём и стучится сюда через `send`.
use crate::screen;
use skia_safe::{surfaces, AlphaType, Color, ColorType, ImageInfo};
use std::{num::NonZeroU32, sync::{atomic::{AtomicBool, Ordering::*}, Arc, OnceLock}, time::{Duration, Instant}};
use winit::{application::ApplicationHandler, dpi::PhysicalSize, event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent}, event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy}, keyboard::{KeyCode, ModifiersState, NamedKey, PhysicalKey, Key}, window::{Window, WindowId}};

enum Cmd { Front, Close, Draw, Hide, Gone, Copied(String), Fps(String) }
static LOOP: OnceLock<EventLoopProxy<Cmd>> = OnceLock::new();
static ASKED: AtomicBool = AtomicBool::new(false);
fn send(c: Cmd) { if let Some(l) = LOOP.get() { let _ = l.send_event(c); } }
/// Кадр изменился. Пока окно не перерисовалось, второй раз не просим.
pub fn draw() { if LOOP.get().is_some() && !ASKED.swap(true, SeqCst) { send(Cmd::Draw) } }
/// Приложение ушло в фон («Назад» с главного экрана).
pub fn hide() { send(Cmd::Hide) }
/// Экранов у приложения больше нет.
pub fn gone() { if LOOP.get().is_some() { send(Cmd::Gone) } else { crate::vm::exit(0) } }
pub fn copied(s: String) { send(Cmd::Copied(s)) }
pub fn front() { send(Cmd::Front) }
pub fn ask_close() { if LOOP.get().is_some() { send(Cmd::Close) } else if !screen::close() { crate::vm::exit(0) } }

struct App {
    title: String, w: f32, h: f32, win: Option<Arc<Window>>, soft: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    at: (f64, f64), held: bool, mods: ModifiersState, wheel: (f32, f32), closing: Option<Instant>, clip: Option<arboard::Clipboard>,
}
impl App {
    /// Куда ложится экран телефона: масштаб и отступы.
    fn place(&self) -> (f32, f32, f32) { let s = self.win.as_ref().unwrap().inner_size(); let k = (s.width as f32 / self.w).min(s.height as f32 / self.h).max(0.05); (k, (s.width as f32 - self.w * k) / 2., (s.height as f32 - self.h * k) / 2.) }
    fn point(&self) -> (f32, f32) { let (k, x, y) = self.place(); (((self.at.0 as f32 - x) / k).clamp(0., self.w - 1.), ((self.at.1 as f32 - y) / k).clamp(0., self.h - 1.)) }
    fn paint(&mut self) {
        let start = Instant::now(); let (k, x, y) = self.place(); let Some(w) = self.win.clone() else { return }; let size = w.inner_size(); let (whole, phone) = ((size.width as i32, size.height as i32), (self.w as i32, self.h as i32));
        if cfg!(windows) && crate::gpu::on() && whole.0 > 0 && whole.1 > 0 { self.soft = None; if crate::gpu::present(whole, (k, x, y), phone, || ASKED.store(false, SeqCst), |s| send(Cmd::Fps(s))) { return } }
        ASKED.store(false, SeqCst);
        if self.soft.is_none() { let c = softbuffer::Context::new(w.clone()).expect("рисование в окне"); self.soft = Some(softbuffer::Surface::new(&c, w.clone()).expect("рисование в окне")); }
        let s = self.soft.as_mut().unwrap();
        let (Some(a), Some(b)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return }; if s.resize(a, b).is_err() { return }
        let Ok(mut buf) = s.buffer_mut() else { return };
        {
            let px = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 4) }; let i = ImageInfo::new((size.width as i32, size.height as i32), ColorType::BGRA8888, AlphaType::Opaque, None);
            let Some(mut o) = surfaces::wrap_pixels(&i, px, size.width as usize * 4, None) else { return }; let c = o.canvas(); let card = crate::gpu::on() && { let mut v = vec![0u8; size.width as usize * size.height as usize * 4]; crate::gpu::pixels(whole, (k, x, y), phone, &mut v) && c.write_pixels(&i.with_alpha_type(AlphaType::Premul), &v, size.width as usize * 4, (0, 0)) };
            if !card { c.clear(Color::BLACK); c.translate((x, y)); c.scale((k, k)); screen::compose(c, self.w as i32, self.h as i32); }
            if let Some(f) = std::env::var_os("WR_WINSHOT") { if let Some(d) = o.image_snapshot().encode(None, skia_safe::EncodedImageFormat::PNG, None) { if let Err(e) = std::fs::write(&f, d.as_bytes()) { eprintln!("{f:?}: {e}") } } }
        }
        w.pre_present_notify(); let _ = buf.present();
        if let Some(f) = crate::fps::painted(start) { w.set_title(&format!("{} · {f}", self.title)) }
    }
    fn close(&mut self, l: &ActiveEventLoop) {
        // приложению — пара секунд на сохранение; второе нажатие закрывает сразу
        if self.closing.is_some() || !screen::close() { crate::vm::exit(0) }
        let t = Instant::now() + Duration::from_secs(3); self.closing = Some(t); l.set_control_flow(ControlFlow::WaitUntil(t)); if let Some(w) = &self.win { w.set_visible(false) }
    }
    fn key(&mut self, code: i32, meta: i32) { screen::key(0, code, meta); screen::key(1, code, meta); }
    fn typed(&mut self, e: winit::event::KeyEvent) {
        if e.state != ElementState::Pressed { return }
        let ctrl = if cfg!(target_os = "macos") { self.mods.super_key() } else { self.mods.control_key() && !self.mods.alt_key() };
        if ctrl { // по месту клавиши, а не по букве: раскладка бывает русская
            match e.physical_key {
                PhysicalKey::Code(KeyCode::KeyV) => if let Some(s) = self.clip.as_mut().and_then(|c| c.get_text().ok()) { screen::typed(&s.replace("\r\n", "\n")) },
                PhysicalKey::Code(KeyCode::KeyC) => self.key(278, 0), PhysicalKey::Code(KeyCode::KeyX) => self.key(277, 0), PhysicalKey::Code(KeyCode::KeyA) => self.key(29, 0x3000), PhysicalKey::Code(KeyCode::KeyZ) => self.key(54, 0x3000), _ => {}
            }
            return
        }
        let shift = if self.mods.shift_key() { 0x41 } else { 0 };
        let code = match e.logical_key {
            Key::Named(n) => match n { NamedKey::Backspace => 67, NamedKey::Enter => 66, NamedKey::Tab => 61, NamedKey::Delete => 112, NamedKey::ArrowUp => 19, NamedKey::ArrowDown => 20, NamedKey::ArrowLeft => 21, NamedKey::ArrowRight => 22, NamedKey::Home => 122, NamedKey::End => 123, NamedKey::PageUp => 92, NamedKey::PageDown => 93, NamedKey::Escape | NamedKey::BrowserBack => 4, _ => 0 },
            _ => 0,
        };
        // счётчик кадров
        if matches!(e.logical_key, Key::Named(NamedKey::F8)) { let on = !crate::fps::ON.fetch_xor(true, SeqCst); if let Some(w) = &self.win { w.set_title(&if on { format!("{} · к/с", self.title) } else { self.title.clone() }) } return }
        if code != 0 { return self.key(code, shift) }
        if let Some(s) = e.text { if !s.chars().any(char::is_control) { screen::typed(&s) } }
    }
}
impl ApplicationHandler<Cmd> for App {
    fn resumed(&mut self, l: &ActiveEventLoop) {
        if self.win.is_some() { return }
        // телефон целиком, но не выше экрана
        let room = l.primary_monitor().or_else(|| l.available_monitors().next()).map_or(1080., |m| m.size().height as f32) * 0.86; let place = PLACE.get().copied(); let f = l.primary_monitor().map_or(1., |m| m.scale_factor() as f32);
        // Хозяин раскладывает окна рядом друг с другом; высота — вместе с рамкой
        let k = place.map_or(room, |p| (p.2 * f).min(room.max(p.2 * f * 0.9)).min(room / 0.86 * 0.94)) / self.h; let k = k.min(1.5);
        let a = Window::default_attributes().with_title(&self.title).with_inner_size(PhysicalSize::new((self.w * k) as u32, (self.h * k) as u32)).with_min_inner_size(PhysicalSize::new(180, 320)).with_active(std::env::var_os("WR_QUIET").is_none());
        let a = match place { Some((x, y, _)) => a.with_position(winit::dpi::LogicalPosition::new(x, y)), None => a };
        #[cfg(windows)]
        let a = { use winit::platform::windows::WindowAttributesExtWindows; a.with_drag_and_drop(false) }; // в песочнице перетаскивание закрыто, и окно падало бы на старте
        let w = Arc::new(l.create_window(a).expect("окно не создалось"));
        // место от хозяина — это верх картинки, а не заголовка: иначе низ уезжает под панель задач
        if let (Some((x, y, _)), Ok(i), Ok(o)) = (place, w.inner_position(), w.outer_position()) { let f = w.scale_factor(); w.set_outer_position(winit::dpi::PhysicalPosition::new((x as f64 * f) as i32, (y as f64 * f) as i32 - (i.y - o.y))) } 
        // места не дали — посередине, целиком над панелью задач (Windows сама ставит как придётся)
        if let (None, Some(m)) = (place, w.current_monitor()) { let (m, p, o) = (m.size(), m.position(), w.outer_size()); w.set_outer_position(winit::dpi::PhysicalPosition::new(p.x + (m.width as i32 - o.width as i32) / 2, p.y + ((m.height as f32 * 0.95) as i32 - o.height as i32).max(0) / 2)) }
        // видеокарта — до первого рисования процессором: после него формат пикселей окна уже не поменять
        #[cfg(windows)]
        let handle = { use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle}; match w.window_handle().map(|h| h.as_raw()) { Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(), _ => 0 } };
        #[cfg(not(windows))]
        let handle = 0;
        crate::gpu::start(handle);
        if let Some(hz) = w.current_monitor().and_then(|m| m.refresh_rate_millihertz()) { crate::fps::monitor(hz) }
        w.request_redraw(); self.win = Some(w); self.clip = arboard::Clipboard::new().ok();
    }
    fn user_event(&mut self, l: &ActiveEventLoop, c: Cmd) {
        match c {
            Cmd::Draw => if let Some(w) = &self.win { if w.is_minimized() == Some(true) { ASKED.store(false, SeqCst) } else { w.request_redraw() } },
            Cmd::Front => if let Some(w) = &self.win { w.set_minimized(false); w.focus_window() }, Cmd::Close => self.close(l),
            Cmd::Hide => if let Some(w) = &self.win { w.set_minimized(true) }, Cmd::Copied(s) => if let Some(c) = &mut self.clip { let _ = c.set_text(s); },
            Cmd::Fps(s) => if let (true, Some(w)) = (crate::fps::on(), &self.win) { w.set_title(&format!("{} · {s}", self.title)) },
            Cmd::Gone => { l.exit(); crate::vm::exit(0) }
        }
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) { if self.closing.is_some_and(|t| Instant::now() >= t) { crate::vm::exit(0) } }
    fn window_event(&mut self, l: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
        match e {
            WindowEvent::RedrawRequested => self.paint(),
            // сдвиг — тоже: часть окна за краем экрана Windows не рисует
            WindowEvent::Resized(_) | WindowEvent::Moved(_) => if let Some(w) = &self.win { if let Some(hz) = w.current_monitor().and_then(|m| m.refresh_rate_millihertz()) { crate::fps::monitor(hz) } w.request_redraw() },
            WindowEvent::CloseRequested => self.close(l),
            WindowEvent::CursorMoved { position: p, .. } => { self.at = (p.x, p.y); if self.held { let (x, y) = self.point(); screen::pointer(2, x, y) } }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => { let (x, y) = self.point(); self.held = state == ElementState::Pressed; screen::pointer(if self.held { 0 } else { 1 }, x, y) }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right | MouseButton::Back, .. } => self.key(4, 0),
            WindowEvent::MouseWheel { delta, .. } => {
                // щелчок колеса — единица; трекпад шлёт точки
                let (x, y) = match delta { MouseScrollDelta::LineDelta(x, y) => (x, y), MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 100., p.y as f32 / 100.) };
                self.wheel.0 += x; self.wheel.1 += y; if self.wheel.0.abs() + self.wheel.1.abs() < 0.02 { return } let d = std::mem::take(&mut self.wheel); let (x, y) = self.point(); screen::wheel(x, y, (-d.0, d.1))
            }
            WindowEvent::Focused(true) => screen::back(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => self.typed(event),
            _ => {}
        }
    }
}
/// Где встать окну: x, y и высота в точках экрана (не в пикселях).
pub static PLACE: OnceLock<(f32, f32, f32)> = OnceLock::new();
/// Показать окно и работать, пока его не закроют.
pub fn run(title: &str, w: i32, h: i32) {
    let mut b = EventLoop::<Cmd>::with_user_event();
    // проверка на маке: не выскакивать поверх чужой работы
    #[cfg(target_os = "macos")]
    if std::env::var_os("WR_QUIET").is_some() { use winit::platform::macos::*; b.with_activation_policy(ActivationPolicy::Accessory).with_activate_ignoring_other_apps(false); }
    if std::env::var_os("WR_FPS").is_some() { crate::fps::ON.store(true, SeqCst) }
    let l = b.build().expect("окно"); let _ = LOOP.set(l.create_proxy());
    let mut a = App { title: title.into(), w: w as f32, h: h as f32, win: None, soft: None, at: (0., 0.), held: false, mods: ModifiersState::empty(), wheel: (0., 0.), closing: None, clip: None };
    l.run_app(&mut a).expect("окно"); crate::vm::exit(0)
}
