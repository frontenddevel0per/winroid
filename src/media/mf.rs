//! Кодеки Windows (Media Foundation). Какие есть — спрашиваем у системы: HEVC и AV1 ставятся из магазина отдельно.
use super::{Body, Dec, Pic, Setup};
use std::{mem::ManuallyDrop, sync::OnceLock};
use windows::{core::GUID, Win32::{Media::MediaFoundation::*, System::Com::*}};

fn start() -> bool { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.inspect_err(|e| eprintln!("Media Foundation: {e}")).is_ok()) }
const KINDS: &[(&str, GUID)] = &[("video/avc", MFVideoFormat_H264), ("video/hevc", MFVideoFormat_HEVC), ("video/x-vnd.on2.vp9", MFVideoFormat_VP90), ("video/x-vnd.on2.vp8", MFVideoFormat_VP80), ("video/av01", MFVideoFormat_AV1), ("video/mp4v-es", MFVideoFormat_MP4V), ("audio/mp4a-latm", MFAudioFormat_AAC), ("audio/mpeg", MFAudioFormat_MP3), ("audio/opus", MFAudioFormat_Opus)];
fn find(mime: &str) -> Option<(GUID, IMFTransform)> {
    let sub = KINDS.iter().find(|k| k.0 == mime)?.1; let video = mime.starts_with("video/"); let want = MFT_REGISTER_TYPE_INFO { guidMajorType: if video { MFMediaType_Video } else { MFMediaType_Audio }, guidSubtype: sub }; let (mut v, mut n) = (std::ptr::null_mut(), 0u32);
    unsafe {
        MFTEnumEx(if video { MFT_CATEGORY_VIDEO_DECODER } else { MFT_CATEGORY_AUDIO_DECODER }, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER, Some(&want), None, &mut v, &mut n).ok()?;
        let all: Vec<Option<IMFActivate>> = (0..n as usize).map(|i| std::ptr::read(v.add(i))).collect(); CoTaskMemFree(Some(v as *const _)); let t = all.iter().flatten().find_map(|a| a.ActivateObject::<IMFTransform>().ok())?; Some((sub, t))
    }
}
pub fn types() -> Vec<&'static str> { static T: OnceLock<Vec<&'static str>> = OnceLock::new(); T.get_or_init(|| std::thread::spawn(|| if start() { KINDS.iter().filter(|k| find(k.0).is_some()).map(|k| k.0).collect() } else { vec![] }).join().unwrap_or_default()).clone() }

struct Mf { t: IMFTransform, video: bool, own: bool, size: u32, pic: (usize, usize, [i32; 4], bool, bool), pcm: (i32, i32), last: i64 }
fn e(w: &str) -> impl Fn(windows::core::Error) -> String + '_ { move |x| format!("{w}: {x}") }
pub fn open(s: &Setup) -> Option<Box<dyn Dec>> { if !start() { return None } make(s).inspect_err(|x| eprintln!("кодек {}: {x}", s.mime)).ok().map(|d| Box::new(d) as _) }
fn make(s: &Setup) -> Result<Mf, String> {
    let (sub, t) = find(&s.mime).ok_or("в системе его нет")?; let video = s.mime.starts_with("video/");
    unsafe {
        let y = MFCreateMediaType().map_err(e("тип"))?; let set = |k: &GUID, v: u32| y.SetUINT32(k, v); y.SetGUID(&MF_MT_MAJOR_TYPE, if video { &MFMediaType_Video } else { &MFMediaType_Audio }).and_then(|_| y.SetGUID(&MF_MT_SUBTYPE, &sub)).map_err(e("тип"))?;
        (|| -> windows::core::Result<()> { if video { if s.w > 0 && s.h > 0 { y.SetUINT64(&MF_MT_FRAME_SIZE, (s.w as u64) << 32 | s.h as u64)?; } set(&MF_MT_INTERLACE_MODE, MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32) } else {
            set(&MF_MT_AUDIO_SAMPLES_PER_SECOND, s.rate as u32)?; set(&MF_MT_AUDIO_NUM_CHANNELS, s.ch as u32)?; set(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            if s.mime == "audio/mp4a-latm" { // хвост HEAACWAVEINFO и описание потока
                set(&MF_MT_AAC_PAYLOAD_TYPE, s.adts as u32)?; let mut b = vec![s.adts as u8, 0, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0]; b.extend(&s.csd); y.SetBlob(&MF_MT_USER_DATA, &b)?;
            } Ok(()) } })().map_err(e("тип"))?;
        t.SetInputType(0, &y, 0).map_err(e("вход"))?; let mut m = Mf { t, video, own: false, size: 0, pic: (0, 0, [0; 4], false, false), pcm: (s.rate, s.ch), last: 0 }; m.output()?;
        for x in [MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM] { let _ = m.t.ProcessMessage(x, 0); } Ok(m)
    }
}
impl Mf {
    /// Выбрать вид ответа и запомнить его размеры.
    fn output(&mut self) -> Result<(), String> {
        unsafe {
            for i in 0.. {
                let y = self.t.GetOutputAvailableType(0, i).map_err(e("ответ"))?; let g = y.GetGUID(&MF_MT_SUBTYPE).map_err(e("ответ"))?; if g != if self.video { MFVideoFormat_NV12 } else { MFAudioFormat_PCM } { continue }
                self.t.SetOutputType(0, &y, 0).map_err(e("ответ"))?; let i = self.t.GetOutputStreamInfo(0).map_err(e("ответ"))?; self.own = i.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0; self.size = i.cbSize;
                if self.video {
                    let z = y.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0); let (w, h) = ((z >> 32) as usize, z as u32 as usize); let stride = y.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w, |x| (x as i32).unsigned_abs() as usize); let mut a = [0u8; 16]; let mut crop = [0, 0, w as i32, h as i32];
                    if y.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut a, None).is_ok() { let s = |k: usize| i16::from_le_bytes([a[k], a[k + 1]]) as i32; let n = |k: usize| i32::from_le_bytes(a[k..k + 4].try_into().unwrap()); let c = [s(2), s(6), s(2) + n(8), s(6) + n(12)]; if c[0] >= 0 && c[1] >= 0 && c[2] <= w as i32 && c[3] <= h as i32 && c[2] > c[0] && c[3] > c[1] { crop = c } }
                    let hd = match y.GetUINT32(&MF_MT_YUV_MATRIX) { Ok(1) => true, Ok(2) => false, _ => crop[3] >= 720 }; self.pic = (stride, h, crop, hd, y.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) == Ok(1));
                } else { self.pcm = (y.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(48000) as i32, y.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(2) as i32); if y.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(16) != 16 { return Err("звук не 16 бит".into()) } }
                return Ok(());
            } unreachable!()
        }
    }
    fn sample(data: Option<&[u8]>, size: u32) -> windows::core::Result<IMFSample> {
        unsafe { let s = MFCreateSample()?; let b = MFCreateMemoryBuffer(size)?; if let Some(d) = data { let mut p = std::ptr::null_mut(); b.Lock(&mut p, None, None)?; std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len()); b.Unlock()?; b.SetCurrentLength(d.len() as u32)?; } s.AddBuffer(&b)?; Ok(s) }
    }
    fn pull(&mut self, out: &mut Vec<(i64, Body)>) -> Result<(), String> {
        loop {
            unsafe {
                let mine = if self.own { None } else { Some(Self::sample(None, self.size.max(4096)).map_err(e("память"))?) }; let mut o = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(mine), dwStatus: 0, pEvents: ManuallyDrop::new(None) }]; let mut st = 0;
                let r = self.t.ProcessOutput(0, &mut o, &mut st); let s = ManuallyDrop::take(&mut o[0].pSample); drop(ManuallyDrop::take(&mut o[0].pEvents));
                match r { Ok(()) => {} Err(x) if x.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()), Err(x) if x.code() == MF_E_TRANSFORM_STREAM_CHANGE => { self.output()?; continue } Err(x) => return Err(e("ответ")(x)) }
                let Some(s) = s else { continue }; let pts = s.GetSampleTime().map_or(self.last, |x| x / 10); let b = s.ConvertToContiguousBuffer().map_err(e("ответ"))?; let (mut p, mut n) = (std::ptr::null_mut(), 0); b.Lock(&mut p, None, Some(&mut n)).map_err(e("ответ"))?; let data = std::slice::from_raw_parts(p, n as usize).to_vec(); let _ = b.Unlock(); if data.is_empty() { continue }
                self.last = pts; out.push((pts, if self.video { let (stride, h, crop, hd, full) = self.pic; if data.len() < stride * h * 3 / 2 { return Err(format!("кадр {} байт при {stride}×{h}", data.len())) } Body::Pic(Pic { stride, h, crop, hd, full, data }) } else { self.last += data.len() as i64 / 2 / self.pcm.1.max(1) as i64 * 1_000_000 / self.pcm.0.max(1) as i64; Body::Pcm { rate: self.pcm.0, ch: self.pcm.1, data } }));
            }
        }
    }
}
impl Dec for Mf {
    fn push(&mut self, data: &[u8], pts: i64, out: &mut Vec<(i64, Body)>) -> Result<(), String> {
        let s = Self::sample(Some(data), data.len() as u32).and_then(|s| unsafe { s.SetSampleTime(pts * 10)?; Ok(s) }).map_err(e("память"))?;
        for _ in 0..8 { match unsafe { self.t.ProcessInput(0, &s, 0) } { Ok(()) => return self.pull(out), Err(x) if x.code() == MF_E_NOTACCEPTING => self.pull(out)?, Err(x) => { eprintln!("кодек: кадр пропущен: {x}"); return Ok(()) } } } Ok(())
    }
    fn drain(&mut self, out: &mut Vec<(i64, Body)>) -> Result<(), String> { unsafe { let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0); self.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0).map_err(e("конец"))?; } self.pull(out)?; self.flush(); Ok(()) }
    fn flush(&mut self) { unsafe { let _ = self.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0); let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0); } }
}
