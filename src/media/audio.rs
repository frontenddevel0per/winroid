//! Звук приложения (`AudioTrack`): кольцевой буфер и поток, который отдаёт его системе порциями по 10 мс.
use super::*;
use crate::natives::Table;

struct Buf { data: VecDeque<i16>, playing: bool, stopping: bool, closed: bool, vol: (f32, f32), speed: f32, taken: u64, base: u64, at: Option<(u64, i64)>, silent: u32,
    /// Режим «загрузил и играй»: весь звук, место в нём и сколько ещё повторов.
    whole: Option<(Vec<i16>, usize, i32)> }
pub struct Track { b: Mutex<Buf>, cv: Condvar, rate: i32, ch: usize, enc: i32, cap: usize }

/// Куда уходит звук. `put` ждёт, пока освободится место; `queued` — сколько отсчётов отдано, но ещё не прозвучало.
trait Out { fn put(&mut self, d: &[i16]) -> bool; fn queued(&mut self) -> usize; fn reset(&mut self) {} }
/// Звуковой карты нет: время идёт, звука нет.
struct Mute { end: Instant, rate: i32, ch: usize }
impl Out for Mute {
    fn put(&mut self, d: &[i16]) -> bool { let now = Instant::now(); if self.end < now { self.end = now } self.end += Duration::from_secs_f64(d.len() as f64 / self.ch as f64 / self.rate as f64); std::thread::sleep(self.end.saturating_duration_since(now + Duration::from_millis(30))); true }
    fn queued(&mut self) -> usize { (self.end.saturating_duration_since(Instant::now()).as_secs_f64() * self.rate as f64) as usize }
}
#[cfg(windows)]
mod wave {
    use super::*;
    use windows_sys::Win32::{Foundation::{CloseHandle, HANDLE}, Media::Audio::*, System::Threading::{CreateEventW, WaitForSingleObject}};
    const N: usize = 5;
    pub struct Wave { h: HWAVEOUT, ev: HANDLE, v: Vec<(Box<WAVEHDR>, Vec<i16>)>, i: usize, ch: usize }
    impl Wave {
        pub fn open(rate: i32, ch: usize) -> Option<Wave> {
            unsafe {
                let ev = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()); let mut h = std::ptr::null_mut(); let f = WAVEFORMATEX { wFormatTag: 1, nChannels: ch as u16, nSamplesPerSec: rate as u32, nAvgBytesPerSec: (rate as usize * ch * 2) as u32, nBlockAlign: (ch * 2) as u16, wBitsPerSample: 16, cbSize: 0 };
                let r = waveOutOpen(&mut h, WAVE_MAPPER, &f, ev as usize, 0, CALLBACK_EVENT); if r != 0 { eprintln!("звук: устройство не открылось ({r})"); CloseHandle(ev); return None }
                Some(Wave { h, ev, v: (0..N).map(|_| (Box::new(std::mem::zeroed()), vec![])).collect(), i: 0, ch })
            }
        }
        fn busy(h: &WAVEHDR) -> bool { let f = unsafe { std::ptr::addr_of!(h.dwFlags).read_unaligned() }; f & WHDR_PREPARED != 0 && f & WHDR_DONE == 0 }
        fn done(&mut self, i: usize) { let (h, _) = &mut self.v[i]; if h.dwFlags & WHDR_PREPARED != 0 { unsafe { waveOutUnprepareHeader(self.h, &mut **h, size_of::<WAVEHDR>() as u32); } h.dwFlags = 0; } }
    }
    impl Out for Wave {
        fn put(&mut self, d: &[i16]) -> bool {
            let i = self.i; self.i = (i + 1) % N; let end = Instant::now() + Duration::from_secs(2);
            while Self::busy(&self.v[i].0) { unsafe { WaitForSingleObject(self.ev, 50); } if Instant::now() > end { return false } } // устройство выдернули
            self.done(i); let (h, b) = &mut self.v[i]; b.clear(); b.extend_from_slice(d); **h = unsafe { std::mem::zeroed() }; h.lpData = b.as_mut_ptr().cast(); h.dwBufferLength = (b.len() * 2) as u32;
            unsafe { waveOutPrepareHeader(self.h, &mut **h, size_of::<WAVEHDR>() as u32) == 0 && waveOutWrite(self.h, &mut **h, size_of::<WAVEHDR>() as u32) == 0 }
        }
        fn queued(&mut self) -> usize { self.v.iter().filter(|(h, _)| Self::busy(h)).map(|(_, b)| b.len() / self.ch).sum() }
        fn reset(&mut self) { unsafe { waveOutReset(self.h); } for i in 0..N { self.done(i) } }
    }
    impl Drop for Wave { fn drop(&mut self) { self.reset(); unsafe { waveOutClose(self.h); CloseHandle(self.ev); } } }
}
fn out(rate: i32, ch: usize) -> Box<dyn Out> {
    #[cfg(windows)] if let Some(w) = wave::Wave::open(rate, ch) { return Box::new(w) }
    Box::new(Mute { end: Instant::now(), rate, ch })
}
impl Track {
    fn new(rate: i32, ch: usize, enc: i32, bytes: usize, whole: bool) -> Arc<Track> {
        let t = Arc::new(Track { b: Mutex::new(Buf { data: VecDeque::new(), playing: false, stopping: false, closed: false, vol: (1., 1.), speed: 1., taken: 0, base: 0, at: None, silent: 0, whole: whole.then(|| (vec![], 0, 0)) }), cv: Condvar::new(), rate, ch, enc, cap: bytes / Self::size(enc) });
        let me = t.clone(); let _ = std::thread::Builder::new().name("audio".into()).spawn(move || me.play()); t
    }
    fn size(enc: i32) -> usize { match enc { 3 => 1, 4 => 4, _ => 2 } }
    fn play(&self) {
        let step = (self.rate as usize / 100).max(1) * self.ch; let mut o: Option<Box<dyn Out>> = None; let out_ch = self.ch.min(2);
        loop {
            let mut v: Vec<i16>; let vol;
            {
                let mut b = self.b.lock().unwrap();
                loop {
                    if b.closed { return }
                    let ready = b.playing && match &b.whole { Some((d, at, _)) => *at < d.len(), None => b.data.len() >= step || b.stopping && !b.data.is_empty() }; if ready { break }
                    if b.stopping { b.playing = false; b.stopping = false; }
                    // остановились или нечего играть: через секунду отпускаем устройство
                    let (g, w) = self.cv.wait_timeout(b, Duration::from_millis(if o.is_some() { 20 } else { 60_000 })).unwrap(); b = g;
                    if w.timed_out() { if let Some(x) = &mut o { b.silent += 1; if x.queued() == 0 { let n = b.taken; b.at = None; b.base = n; } if b.silent > 50 { o = None } } }
                }
                b.silent = 0; let n = ((step as f32 * b.speed) as usize / self.ch).max(1) * self.ch;
                v = match &mut b.whole { Some((d, at, again)) => { let e = (*at + n).min(d.len()); let v = d[*at..e].to_vec(); *at = e; if e == d.len() && *again != 0 { *at = 0; if *again > 0 { *again -= 1 } } v } None => { let k = b.data.len().min(n); b.data.drain(..k).collect() } };
                b.taken += (v.len() / self.ch) as u64; vol = b.vol;
            }
            self.cv.notify_all();
            if v.len() > step { let f = v.len() / self.ch; let m = step / self.ch; v = (0..m).flat_map(|i| { let k = i * f / m; v[k * self.ch..][..self.ch].to_vec() }).collect(); }
            else if self.b.lock().unwrap().speed < 1. { let f = v.len() / self.ch; let m = (f as f32 / self.b.lock().unwrap().speed) as usize; v = (0..m).flat_map(|i| { let k = i * f / m; v[k * self.ch..][..self.ch].to_vec() }).collect(); }
            // больше двух каналов: левые и центр — влево, правые и центр — вправо
            if self.ch > 2 { v = v.chunks_exact(self.ch).flat_map(|c| { let s = |k: usize| c.get(k).copied().unwrap_or(0) as f32; let m = s(2) * 0.7; [(s(0) + m + s(4) * 0.7), (s(1) + m + s(5) * 0.7)].map(|x| (x * 0.6).clamp(-32768., 32767.) as i16) }).collect(); }
            if vol != (1., 1.) { for (i, x) in v.iter_mut().enumerate() { *x = (*x as f32 * if out_ch == 2 && i % 2 == 1 { vol.1 } else { vol.0 }).clamp(-32768., 32767.) as i16; } }
            let d = o.get_or_insert_with(|| out(self.rate, out_ch)); if !d.put(&v) { eprintln!("звук: устройство пропало"); o = Some(Box::new(Mute { end: Instant::now(), rate: self.rate, ch: out_ch })); }
            let q = o.as_mut().unwrap().queued() as u64; let mut b = self.b.lock().unwrap(); if !b.playing { if let Some(x) = &mut o { x.reset(); } } let h = b.taken.saturating_sub(q).max(b.base); b.base = h; b.at = Some((h, crate::natives::android::os::now_nanos()));
        }
    }
    /// Сколько отсчётов прозвучало: последняя точка плюс прошедшее время.
    fn head(&self) -> u64 { let b = self.b.lock().unwrap(); match b.at { Some((h, t)) if b.playing => (h + ((crate::natives::android::os::now_nanos() - t).max(0) as f64 / 1e9 * self.rate as f64 * b.speed as f64) as u64).min(b.taken), Some((h, _)) => h, None => b.base } }
    fn write(&self, t: &mut Thread, d: Vec<i16>, wait: bool) -> usize {
        { let mut b = self.b.lock().unwrap(); if let Some(w) = &mut b.whole { w.0.extend(&d); return d.len() } }
        t.safe(|| { let mut done = 0; let mut b = self.b.lock().unwrap(); loop { let k = self.cap.max(self.ch * 64).saturating_sub(b.data.len()).min(d.len() - done) / self.ch * self.ch; b.data.extend(&d[done..done + k]); done += k; if k > 0 { self.cv.notify_all(); } if d.len() - done < self.ch || !wait || !b.playing || b.closed { return done } b = self.cv.wait_timeout(b, Duration::from_millis(200)).unwrap().0; } })
    }
    fn pcm(&self, b: &[u8]) -> Vec<i16> { match self.enc { 3 => b.iter().map(|&x| (x as i16 - 128) << 8).collect(), 4 => b.chunks_exact(4).map(|x| (f32::from_le_bytes(x.try_into().unwrap()) * 32767.).clamp(-32768., 32767.) as i16).collect(), _ => b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]])).collect() } }
}
#[test]
fn track_plays_in_time() {
    crate::vm::bare(); let t = Track::new(48000, 2, 2, 48000 * 4, false); { let mut b = t.b.lock().unwrap(); b.data.extend(vec![0i16; 48000 * 2 / 5]); b.playing = true; b.stopping = true; } t.cv.notify_all(); let s = Instant::now();
    while t.b.lock().unwrap().playing && s.elapsed() < Duration::from_secs(2) { std::thread::sleep(Duration::from_millis(5)); } std::thread::sleep(Duration::from_millis(60)); assert!((9000..=9600).contains(&t.head()), "{}", t.head()); assert!(s.elapsed() > Duration::from_millis(150)); t.b.lock().unwrap().closed = true; t.cv.notify_all();
}

const P: &str = "mNativeTrackInJavaObj";
/// Чтение адреса со взятием ссылки и освобождение — под одним замком: их зовут из разных потоков.
static HOLD: Mutex<()> = Mutex::new(());
fn tr(t: &mut Thread, a: A) -> R<Arc<Track>> { let o = joff!(t, "Landroid/media/AudioTrack;", P, "J"); let _g = HOLD.lock().unwrap(); let p = heap::get::<i64>(a.r(0), o); if p == 0 { return Err(t.throw("Ljava/lang/IllegalStateException;", "Unable to retrieve AudioTrack pointer")) } unsafe { Arc::increment_strong_count(p as usize as *const Track); Ok(Arc::from_raw(p as usize as *const Track)) } }
fn neg(v: i32) -> R<u64> { Ok(v as u32 as u64) }
fn free(t: &mut Thread, a: A) -> R<u64> { let o = joff!(t, "Landroid/media/AudioTrack;", P, "J"); let g = HOLD.lock().unwrap(); let p = heap::get::<i64>(a.r(0), o); if p != 0 { heap::put(a.r(0), o, 0i64); drop(g); let x = unsafe { Arc::from_raw(p as usize as *const Track) }; x.b.lock().unwrap().closed = true; x.cv.notify_all(); } Ok(0) }
macro_rules! at { ($n:literal, $f:expr) => { (concat!("Landroid/media/AudioTrack;->", $n), $f) }; }
pub static TRACK: Table = &[
    at!("native_get_output_sample_rate(I)I", |_, _| Ok(48000)), at!("native_get_min_buff_size(III)I", |_, a| { let k = match a.i(2) { 3 => 1, 4 => 4, 2 => 2, _ => return neg(-2) }; if !(4000..=192000).contains(&a.i(0)) { return neg(-2) } Ok((a.u(0) / 20 * a.u(1).clamp(1, 8) * k) as u64) }),
    at!("native_setup(Ljava/lang/Object;Ljava/lang/Object;[IIIIII[IJZILjava/lang/Object;)I", |t, a| {
        let r = array::<i32>(a.r(3))[0]; let rate = if r <= 0 { 48000 } else { r }; let ch = if a.i(5) != 0 { a.i(5).count_ones() } else { (a.i(4) & 0x3ffffffc).count_ones() }.max(1) as usize; let enc = a.i(6); if !matches!(enc, 2 | 3 | 4) || a.b(12) { return neg(-18) }
        let x = Track::new(rate, ch, enc, a.i(7).max(0) as usize, a.i(8) == 0); if a.r(9) != 0 { for s in array_mut::<i32>(a.r(9)).iter_mut().take(1).filter(|s| **s == 0) { *s = 9 } } if r <= 0 { array_mut::<i32>(a.r(3))[0] = rate } heap::put(a.r(0), joff!(t, "Landroid/media/AudioTrack;", P, "J"), Arc::into_raw(x) as i64); Ok(0)
    }),
    at!("native_release()V", free), at!("native_finalize()V", free),
    at!("native_start()V", |t, a| { let x = tr(t, a)?; { let mut b = x.b.lock().unwrap(); b.playing = true; b.stopping = false; } x.cv.notify_all(); Ok(0) }),
    at!("native_pause()V", |t, a| { let x = tr(t, a)?; let h = x.head(); { let mut b = x.b.lock().unwrap(); b.playing = false; b.at = Some((h, 0)); } x.cv.notify_all(); Ok(0) }),
    at!("native_stop()V", |t, a| { let x = tr(t, a)?; { let mut b = x.b.lock().unwrap(); if b.whole.is_some() { b.playing = false; if let Some(w) = &mut b.whole { w.1 = 0 } } else if b.playing { b.stopping = true } } x.cv.notify_all(); Ok(0) }),
    at!("native_flush()V", |t, a| { let x = tr(t, a)?; { let mut b = x.b.lock().unwrap(); b.data.clear(); b.taken = 0; b.base = 0; b.at = None; } x.cv.notify_all(); Ok(0) }),
    at!("native_setVolume(FF)V", |t, a| { tr(t, a)?.b.lock().unwrap().vol = (a.f(1), a.f(2)); Ok(0) }), at!("native_get_position()I", |t, a| Ok(tr(t, a)?.head() as u32 as u64)), at!("native_get_latency()I", |_, _| Ok(50)),
    at!("native_get_timestamp([J)I", |t, a| { let x = tr(t, a)?; let h = x.head(); let b = x.b.lock().unwrap(); if b.at.is_none() || !b.playing { return neg(-38) } let v = array_mut::<i64>(a.r(1)); v[0] = h as i64; v[1] = crate::natives::android::os::now_nanos(); Ok(0) }),
    at!("native_get_buffer_size_frames()I", |t, a| { let x = tr(t, a)?; Ok((x.cap / x.ch) as u64) }), at!("native_get_buffer_capacity_frames()I", |t, a| { let x = tr(t, a)?; Ok((x.cap / x.ch) as u64) }), at!("native_set_buffer_size_frames(I)I", |t, a| { let x = tr(t, a)?; Ok((x.cap / x.ch) as u64) }),
    at!("native_get_playback_rate()I", |t, a| { let x = tr(t, a)?; let s = x.b.lock().unwrap().speed; Ok((x.rate as f32 * s) as u64) }), at!("native_set_playback_rate(I)I", |t, a| { let x = tr(t, a)?; x.b.lock().unwrap().speed = (a.i(1) as f32 / x.rate as f32).clamp(0.25, 4.); Ok(0) }),
    at!("native_get_underrun_count()I", |_, _| Ok(0)), at!("native_get_flags()I", |_, _| Ok(0)), at!("native_getRoutedDeviceId()I", |_, _| Ok(2)), at!("native_getPortId()I", |_, _| Ok(1)), at!("native_set_marker_pos(I)I", |_, _| Ok(0)), at!("native_set_pos_update_period(I)I", |_, _| Ok(0)), at!("native_is_direct_output_supported(IIIIIII)Z", |_, _| Ok(0)),
    at!("native_reload_static()I", |t, a| { if let Some(w) = &mut tr(t, a)?.b.lock().unwrap().whole { w.1 = 0 } Ok(0) }), at!("native_set_position(I)I", |t, a| { let x = tr(t, a)?; let k = x.ch; if let Some(w) = &mut x.b.lock().unwrap().whole { w.1 = (a.i(1).max(0) as usize * k).min(w.0.len()) } Ok(0) }), at!("native_set_loop(III)I", |t, a| { if let Some(w) = &mut tr(t, a)?.b.lock().unwrap().whole { w.2 = a.i(3) } Ok(0) }),
    at!("native_write_byte([BIIIZ)I", |t, a| { let x = tr(t, a)?; let b = x.pcm(&array::<u8>(a.r(1))[a.i(2) as usize..][..a.i(3) as usize]); Ok((x.write(t, b, a.b(5)) * Track::size(x.enc)) as u64) }),
    at!("native_write_short([SIIIZ)I", |t, a| { let x = tr(t, a)?; let b = array::<i16>(a.r(1))[a.i(2) as usize..][..a.i(3) as usize].to_vec(); Ok(x.write(t, b, a.b(5)) as u64) }),
    at!("native_write_float([FIIIZ)I", |t, a| { let x = tr(t, a)?; let b = array::<f32>(a.r(1))[a.i(2) as usize..][..a.i(3) as usize].iter().map(|f| (f * 32767.).clamp(-32768., 32767.) as i16).collect(); Ok(x.write(t, b, a.b(5)) as u64) }),
    at!("native_write_native_bytes(Ljava/nio/ByteBuffer;IIIZ)I", |t, a| { let x = tr(t, a)?; let p = heap::get::<i64>(a.r(1), joff!(t, "Ljava/nio/Buffer;", "address", "J")) as u64; let b = x.pcm(unsafe { std::slice::from_raw_parts((p + a.i(2) as u64) as *const u8, a.i(3) as usize) }); Ok((x.write(t, b, a.b(5)) * Track::size(x.enc)) as u64) }),
];
