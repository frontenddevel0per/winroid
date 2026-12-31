//! Свойства системы, журнал, часы, процесс.
use super::*;
use crate::{heap, joff, natives::lang::nop, os, vm};
pub use crate::natives::lang::now_nanos;
use std::sync::{Condvar, Mutex, RwLock};

// ---- свойства ----

static PROPS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);
/// Прочитать файл build.prop: первое значение побеждает, как в init.
pub fn load_props(b: &str) {
    let mut p = PROPS.write().unwrap();
    let m = p.get_or_insert_with(HashMap::new);
    for l in b.lines().map(str::trim).filter(|l| !l.starts_with('#')) { if let Some((k, v)) = l.split_once('=') { m.entry(k.trim().into()).or_insert(v.trim().into()); } }
}
pub fn set_prop(k: &str, v: &str) { PROPS.write().unwrap().get_or_insert_with(HashMap::new).insert(k.into(), v.into()); }
pub fn props() -> Vec<(String, String)> { PROPS.read().unwrap().iter().flatten().map(|(k, v)| (k.clone(), v.clone())).collect() }
pub fn prop(k: &str) -> Option<String> { PROPS.read().unwrap().as_ref()?.get(k).cloned() }
fn key(t: &mut Thread, a: A) -> R<Option<String>> { if a.r(0) == 0 { return Err(t.npe("key == null")); } Ok(prop(&text(a.r(0))).filter(|v| !v.is_empty())) }
fn number(s: &str) -> Option<i64> {
    let (neg, s) = match s.strip_prefix('-') { Some(x) => (true, x), None => (false, s) };
    let v = if let Some(h) = s.strip_prefix("0x").or(s.strip_prefix("0X")) { i64::from_str_radix(h, 16) } else if s.len() > 1 && s.starts_with('0') { i64::from_str_radix(&s[1..], 8) } else { s.parse() }.ok()?;
    Some(if neg { -v } else { v })
}
fn yes(s: &str) -> Option<bool> { match s { "1" | "y" | "yes" | "on" | "true" => Some(true), "0" | "n" | "no" | "off" | "false" => Some(false), _ => None } }

// ---- журнал ----

/// Последние строки журнала и печать в stderr: `WR_LOG=уровень` (2 — всё, 6 — только ошибки).
fn level() -> i32 { static L: OnceLock<i32> = OnceLock::new(); *L.get_or_init(|| std::env::var("WR_LOG").map_or(9, |v| v.parse().unwrap_or(2))) }
pub fn log(prio: i32, tag: &str, msg: &str) {
    if prio < level() { return; }
    let c = *b"??VDIWEF".get(prio as usize).unwrap_or(&b'?') as char;
    let s: String = msg.lines().map(|l| format!("{:9.3} {c}/{tag}: {l}\n", now_nanos() as f64 / 1e9 - 10.0)).collect();
    eprint!("{s}");
}

// ---- процесс ----

static PRIO: Mutex<Option<HashMap<i32, i32>>> = Mutex::new(None);
fn tid(t: &Thread) -> i32 { if t.id == 1 { std::process::id() as i32 } else { std::process::id() as i32 + t.id as i32 } }
fn signal(pid: i32, sig: i32) { if pid == std::process::id() as i32 && matches!(sig, 9 | 15 | 6) { vm::exit(128 + sig); } }
/// Имена системных пользователей: android_filesystem_config.h.
fn uid(n: &str) -> i32 {
    match n {
        "root" => 0, "system" => 1000, "radio" => 1001, "bluetooth" => 1002, "graphics" => 1003, "input" => 1004, "audio" => 1005, "camera" => 1006, "log" => 1007, "wifi" => 1010, "media" => 1013, "shell" => 2000, "cache" => 2001,
        "net_bt" => 3002, "inet" => 3003, "net_raw" => 3004, "net_admin" => 3005, "nobody" => 9999, "drm" => 1019, "sdcard_rw" => 1015, "media_rw" => 1023, "nfc" => 1027, "package_info" => 1032, "everybody" => 9997,
        _ => n.strip_prefix("u0_a").and_then(|x| x.parse::<i32>().ok()).map_or(-1, |x| 10000 + x),
    }
}

pub static TABLE: Table = &[
    ("Landroid/os/SystemProperties;->native_get(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |t, a| match key(t, a)? { Some(v) => Ok(t.string(&v)? as u64), None if a.r(1) != 0 => Ok(a.r(1) as u64), None => Ok(t.string("")? as u64) }),
    ("Landroid/os/SystemProperties;->native_get_int(Ljava/lang/String;I)I", |t, a| Ok(key(t, a)?.and_then(|v| number(&v)).map_or(a.i(1), |v| v as i32) as u32 as u64)),
    ("Landroid/os/SystemProperties;->native_get_long(Ljava/lang/String;J)J", |t, a| Ok(key(t, a)?.and_then(|v| number(&v)).unwrap_or(a.j(1)) as u64)),
    ("Landroid/os/SystemProperties;->native_get_boolean(Ljava/lang/String;Z)Z", |t, a| Ok(key(t, a)?.and_then(|v| yes(&v)).unwrap_or(a.b(1)) as u64)),
    // «найденное» свойство — его имя в вечной памяти
    ("Landroid/os/SystemProperties;->native_find(Ljava/lang/String;)J", |t, a| Ok(match key(t, a)? { Some(_) => Box::into_raw(Box::new(text(a.r(0)))) as u64, None => 0 })),
    ("Landroid/os/SystemProperties;->native_get(J)Ljava/lang/String;", |t, a| { let v = prop(obj::<String>(a, 0)).unwrap_or_default(); Ok(t.string(&v)? as u64) }),
    ("Landroid/os/SystemProperties;->native_get_int(JI)I", |_, a| Ok(prop(obj::<String>(a, 0)).and_then(|v| number(&v)).map_or(a.i(2), |v| v as i32) as u32 as u64)),
    ("Landroid/os/SystemProperties;->native_get_long(JJ)J", |_, a| Ok(prop(obj::<String>(a, 0)).and_then(|v| number(&v)).unwrap_or(a.j(2)) as u64)),
    ("Landroid/os/SystemProperties;->native_get_boolean(JZ)Z", |_, a| Ok(prop(obj::<String>(a, 0)).and_then(|v| yes(&v)).unwrap_or(a.b(2)) as u64)),
    ("Landroid/os/SystemProperties;->native_set(Ljava/lang/String;Ljava/lang/String;)V", |_, a| { set_prop(&text(a.r(0)), &if a.r(1) == 0 { String::new() } else { text(a.r(1)) }); Ok(0) }),
    ("Landroid/os/SystemProperties;->native_add_change_callback()V", nop),
    ("Landroid/os/SystemProperties;->native_report_sysprop_change()V", nop),

    ("Landroid/util/Log;->isLoggable(Ljava/lang/String;I)Z", |_, a| Ok((a.i(1) >= 4) as u64)),
    ("Landroid/util/Log;->logger_entry_max_payload_native()I", |_, _| Ok(4068)),
    ("Landroid/util/Log;->println_native(IILjava/lang/String;Ljava/lang/String;)I", |t, a| {
        if a.r(3) == 0 { return Err(t.npe("println needs a message")); }
        if a.i(1) >= level() { let tag = if a.r(2) == 0 { "".into() } else { text(a.r(2)) }; log(a.i(1), &tag, &text(a.r(3))); }
        Ok(str_len(a.r(3)) as u64)
    }),
    ("Landroid/util/EventLog;->writeEvent(II)I", |_, _| Ok(4)), ("Landroid/util/EventLog;->writeEvent(IJ)I", |_, _| Ok(8)), ("Landroid/util/EventLog;->writeEvent(IF)I", |_, _| Ok(4)),
    ("Landroid/util/EventLog;->writeEvent(ILjava/lang/String;)I", |_, _| Ok(4)), ("Landroid/util/EventLog;->writeEvent(I[Ljava/lang/Object;)I", |_, _| Ok(4)),
    ("Landroid/util/EventLog;->readEvents([ILjava/util/Collection;)V", nop), ("Landroid/util/EventLog;->readEventsOnWrapping([IJLjava/util/Collection;)V", nop),

    ("Landroid/os/SystemClock;->uptimeMillis()J", |_, _| Ok(now_nanos() as u64 / 1_000_000)),
    ("Landroid/os/SystemClock;->elapsedRealtime()J", |_, _| Ok(now_nanos() as u64 / 1_000_000)),
    ("Landroid/os/SystemClock;->elapsedRealtimeNanos()J", |_, _| Ok(now_nanos() as u64)),
    ("Landroid/os/SystemClock;->currentThreadTimeMillis()J", |_, _| Ok(now_nanos() as u64 / 1_000_000)),
    ("Landroid/os/SystemClock;->currentThreadTimeMicro()J", |_, _| Ok(now_nanos() as u64 / 1000)),
    ("Landroid/os/SystemClock;->currentTimeMicro()J", |_, _| Ok(crate::natives::lang::now_millis() as u64 * 1000)),

    ("Landroid/os/Process;->getUidForName(Ljava/lang/String;)I", |_, a| Ok(uid(&text(a.r(0))) as u32 as u64)), ("Landroid/os/Process;->getGidForName(Ljava/lang/String;)I", |_, a| Ok(uid(&text(a.r(0))) as u32 as u64)),
    ("Landroid/os/Process;->setThreadPriority(II)V", |t, a| { let id = if a.i(0) == 0 { tid(t) } else { a.i(0) }; PRIO.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, a.i(1)); Ok(0) }),
    ("Landroid/os/Process;->setThreadPriority(I)V", |t, a| { PRIO.lock().unwrap().get_or_insert_with(HashMap::new).insert(tid(t), a.i(0)); Ok(0) }),
    ("Landroid/os/Process;->getThreadPriority(I)I", |t, a| { let id = if a.i(0) == 0 { tid(t) } else { a.i(0) }; Ok(PRIO.lock().unwrap().as_ref().and_then(|m| m.get(&id).copied()).unwrap_or(0) as u32 as u64) }),
    ("Landroid/os/Process;->setThreadScheduler(III)V", nop), ("Landroid/os/Process;->getThreadScheduler(I)I", |_, _| Ok(0)),
    ("Landroid/os/Process;->setThreadGroup(II)V", nop), ("Landroid/os/Process;->setThreadGroupAndCpuset(II)V", nop), ("Landroid/os/Process;->setProcessGroup(II)V", nop), ("Landroid/os/Process;->getProcessGroup(I)I", |_, _| Ok(5)),
    ("Landroid/os/Process;->setCanSelfBackground(Z)V", nop), ("Landroid/os/Process;->setSwappiness(IZ)Z", |_, _| Ok(1)), ("Landroid/os/Process;->setArgV0(Ljava/lang/String;)V", |_, a| { set_prop("droid.argv0", &text(a.r(0))); Ok(0) }),
    ("Landroid/os/Process;->setUid(I)I", |_, _| Ok(1)), ("Landroid/os/Process;->setGid(I)I", |_, _| Ok(1)),
    ("Landroid/os/Process;->getExclusiveCores()[I", |t, _| Ok(t.array_of("I", 0)? as u64)),
    ("Landroid/os/Process;->sendSignal(II)V", |_, a| { signal(a.i(0), a.i(1)); Ok(0) }), ("Landroid/os/Process;->sendSignalQuiet(II)V", |_, a| { signal(a.i(0), a.i(1)); Ok(0) }),
    ("Landroid/os/Process;->killProcessGroup(II)I", |_, a| { signal(a.i(1), 9); Ok(0) }), ("Landroid/os/Process;->removeAllProcessGroups()V", nop),
    ("Landroid/os/Process;->getElapsedCpuTime()J", |_, _| Ok((now_nanos() - 10_000_000_000).max(0) as u64 / 1_000_000)),
    ("Landroid/os/Process;->getTotalMemory()J", |_, _| Ok(4_038_920 << 10)), ("Landroid/os/Process;->getFreeMemory()J", |_, _| Ok(2_212_344 << 10)),
    ("Landroid/os/Process;->getPss(I)J", |_, _| Ok(os::rss())), ("Landroid/os/Process;->getRss(I)[J", |t, _| { let a = t.array_of("J", 4)?; let r = os::rss() as i64 / 1024; array_mut::<i64>(a).copy_from_slice(&[r, r / 2, r / 2, 0]); Ok(a as u64) }),
    ("Landroid/os/Process;->getPids(Ljava/lang/String;[I)[I", |t, _| { let a = t.array_of("I", 1)?; array_mut::<i32>(a)[0] = std::process::id() as i32; Ok(a as u64) }),
    ("Landroid/os/Process;->getPidsForCommands([Ljava/lang/String;)[I", |_, _| Ok(0)),
    ("Landroid/os/Process;->readProcFile(Ljava/lang/String;[I[Ljava/lang/String;[J[F)Z", |_, _| Ok(0)), ("Landroid/os/Process;->parseProcLine([BII[I[Ljava/lang/String;[J[F)Z", |_, _| Ok(0)),
    ("Landroid/os/Process;->readProcLines(Ljava/lang/String;[Ljava/lang/String;[J)V", nop), ("Landroid/os/Process;->nativePidFdOpen(II)I", |_, _| Ok(-38i32 as u32 as u64)),
    ("Landroid/os/Process;->enableFreezer(Z)V", nop), ("Landroid/os/Process;->setProcessFrozen(IIZ)V", nop),

    ("Landroid/os/Trace;->nativeGetEnabledTags()J", |_, _| Ok(0)), ("Landroid/os/Trace;->nativeSetAppTracingAllowed(Z)V", nop), ("Landroid/os/Trace;->nativeSetTracingEnabled(Z)V", nop),
    ("Landroid/os/Trace;->nativeTraceBegin(JLjava/lang/String;)V", nop), ("Landroid/os/Trace;->nativeTraceEnd(J)V", nop), ("Landroid/os/Trace;->nativeTraceCounter(JLjava/lang/String;J)V", nop),
    ("Landroid/os/Trace;->nativeAsyncTraceBegin(JLjava/lang/String;I)V", nop), ("Landroid/os/Trace;->nativeAsyncTraceEnd(JLjava/lang/String;I)V", nop),

    ("Landroid/os/Debug;->getNativeHeapSize()J", |_, _| Ok(os::rss())), ("Landroid/os/Debug;->getNativeHeapAllocatedSize()J", |_, _| Ok(os::rss() / 2)), ("Landroid/os/Debug;->getNativeHeapFreeSize()J", |_, _| Ok(os::rss() / 2)),
    ("Landroid/os/Debug;->getPss()J", |_, _| Ok(os::rss() >> 10)), ("Landroid/os/Debug;->getPss(I[J[J)J", |_, _| Ok(os::rss() >> 10)),
    ("Landroid/os/Debug;->getMemoryInfo(Landroid/os/Debug$MemoryInfo;)V", |t, a| { mem_info(t, a.r(0))?; Ok(0) }), ("Landroid/os/Debug;->getMemoryInfo(ILandroid/os/Debug$MemoryInfo;)Z", |t, a| { mem_info(t, a.r(1))?; Ok(1) }),
    ("Landroid/os/Debug;->getMemInfo([J)V", |_, a| { let m = array_mut::<i64>(a.r(0)); m.fill(0); if m.len() > 3 { m[0] = 4_038_920; m[1] = 812_344; m[2] = 4096; m[3] = 1_200_000; } Ok(0) }),
    ("Landroid/os/Debug;->getBinderLocalObjectCount()I", |_, _| Ok(0)), ("Landroid/os/Debug;->getBinderProxyObjectCount()I", |_, _| Ok(0)), ("Landroid/os/Debug;->getBinderDeathObjectCount()I", |_, _| Ok(0)),
    ("Landroid/os/Debug;->getBinderSentTransactions()I", |_, _| Ok(0)), ("Landroid/os/Debug;->getBinderReceivedTransactions()I", |_, _| Ok(0)),

    ("Landroid/os/FileObserver$ObserverThread;->init()I", |_, _| Ok(1)),
    ("Landroid/os/FileObserver$ObserverThread;->observe(I)V", |t, _| { static M: Mutex<()> = Mutex::new(()); static C: Condvar = Condvar::new(); t.safe(|| loop { drop(C.wait(M.lock().unwrap())); }) }),
    ("Landroid/os/FileObserver$ObserverThread;->startWatching(I[Ljava/lang/String;I[I)V", nop), ("Landroid/os/FileObserver$ObserverThread;->stopWatching(I[I)V", nop),

    ("Landroid/os/SELinux;->isSELinuxEnabled()Z", |_, _| Ok(1)), ("Landroid/os/SELinux;->isSELinuxEnforced()Z", |_, _| Ok(1)), ("Landroid/os/SELinux;->native_restorecon(Ljava/lang/String;I)Z", |_, _| Ok(1)),
    ("Landroid/os/SELinux;->getContext()Ljava/lang/String;", |t, _| Ok(t.string("u:r:untrusted_app:s0:c100,c256,c512,c768")? as u64)), ("Landroid/os/SELinux;->setFSCreateContext(Ljava/lang/String;)Z", |_, _| Ok(1)), ("Landroid/os/SELinux;->setFileContext(Ljava/lang/String;Ljava/lang/String;)Z", |_, _| Ok(1)),
    ("Landroid/os/GraphicsEnvironment;->isDebuggable()Z", |_, _| Ok(0)), ("Landroid/os/GraphicsEnvironment;->setLayerPaths(Ljava/lang/ClassLoader;Ljava/lang/String;)V", nop), ("Landroid/os/GraphicsEnvironment;->setDebugLayers(Ljava/lang/String;)V", nop),
    ("Landroid/os/GraphicsEnvironment;->setDebugLayersGLES(Ljava/lang/String;)V", nop), ("Landroid/os/GraphicsEnvironment;->hintActivityLaunch()V", nop), ("Landroid/os/GraphicsEnvironment;->setInjectLayersPrSetDumpable()Z", |_, _| Ok(0)),
    ("Landroid/os/GraphicsEnvironment;->getShouldUseAngle(Ljava/lang/String;)Z", |_, _| Ok(0)), ("Landroid/os/GraphicsEnvironment;->setDriverPathAndSphalLibraries(Ljava/lang/String;Ljava/lang/String;)V", nop),
    ("Landroid/os/GraphicsEnvironment;->setGpuStats(Ljava/lang/String;Ljava/lang/String;JJLjava/lang/String;I)V", nop), ("Landroid/os/GraphicsEnvironment;->setAngleInfo(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/io/FileDescriptor;JJ)V", nop),
    ("Lcom/android/internal/os/RuntimeInit;->nativeFinishInit()V", nop), ("Lcom/android/internal/os/RuntimeInit;->nativeSetExitWithoutCleanup(Z)V", nop), ("Lcom/android/internal/os/ZygoteInit;->nativeZygoteInit()V", nop),
    ("Lcom/android/internal/os/ClassLoaderFactory;->createClassloaderNamespace(Ljava/lang/ClassLoader;ILjava/lang/String;Ljava/lang/String;ZLjava/lang/String;)Ljava/lang/String;", nop),
];
fn mem_info(t: &mut Thread, o: Ref) -> R<()> {
    let r = (os::rss() >> 10) as i32;
    let h = ((heap::LIVE.load(Relaxed) + heap::SINCE_GC.load(Relaxed)) >> 10) as i32;
    for (off, v) in [(joff!(t, "Landroid/os/Debug$MemoryInfo;", "dalvikPss", "I"), h), (joff!(t, "Landroid/os/Debug$MemoryInfo;", "dalvikPrivateDirty", "I"), h), (joff!(t, "Landroid/os/Debug$MemoryInfo;", "nativePss", "I"), r / 2),
        (joff!(t, "Landroid/os/Debug$MemoryInfo;", "nativePrivateDirty", "I"), r / 2), (joff!(t, "Landroid/os/Debug$MemoryInfo;", "otherPss", "I"), (r / 2 - h).max(0))] { heap::put(o, off, v); }
    Ok(())
}
