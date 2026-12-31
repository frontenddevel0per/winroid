//! Мелкие системные методы, каждому хватает строки.
use super::*;
use crate::{natives::{io, lang::nop}, posix};

fn empty_bytes(_: &mut Thread, _: A) -> R<u64> { Ok(0) }
fn one(_: &mut Thread, _: A) -> R<u64> { Ok(1) }
fn minus(_: &mut Thread, _: A) -> R<u64> { Ok(u32::MAX as u64) }

pub static TABLE: Table = &[
    ("Landroid/os/incremental/IncrementalManager;->nativeUnsafeGetFileSignature(Ljava/lang/String;)[B", empty_bytes),
    ("Landroid/os/incremental/IncrementalManager;->nativeIsEnabled()Z", nop), ("Landroid/os/incremental/IncrementalManager;->nativeIsIncrementalPath(Ljava/lang/String;)Z", nop),
    ("Landroid/app/ActivityThread;->nInitZygoteChildHeapProfiling()V", nop), ("Landroid/app/ActivityThread;->nPurgePendingResources()V", nop), ("Landroid/app/ActivityThread;->nDumpGraphicsInfo(Ljava/io/FileDescriptor;)V", nop),
    ("Landroid/ddm/DdmHandleAppName;->registerDdm()V", nop),
    ("Landroid/util/MemoryIntArray;->nativeClose(IJZ)V", nop),
    ("Lcom/android/internal/util/ArrayUtils;->nop()V", nop),
    ("Landroid/net/NetworkUtils;->bindProcessToNetwork(I)Z", one), ("Landroid/net/NetworkUtils;->getBoundNetworkForProcess()I", nop), ("Landroid/net/NetworkUtils;->bindSocketToNetwork(II)I", nop), ("Landroid/net/NetworkUtils;->bindProcessToNetworkForHostResolution(I)Z", one),
    ("Landroid/net/NetworkUtils;->protectFromVpn(I)Z", one), ("Landroid/net/NetworkUtils;->queryUserAccess(II)Z", one),
    ("Landroid/net/TrafficStats;->nativeGetTotalStat(I)J", nop), ("Landroid/net/TrafficStats;->nativeGetIfaceStat(Ljava/lang/String;I)J", nop), ("Landroid/net/TrafficStats;->nativeGetUidStat(II)J", nop),
    ("Lcom/android/internal/net/NetworkStatsFactory;->nativeReadNetworkStatsDetail(Landroid/net/NetworkStats;Ljava/lang/String;I[Ljava/lang/String;I)I", minus),
    ("Lcom/android/server/NetworkManagementSocketTagger;->native_tagSocketFd(Ljava/io/FileDescriptor;II)I", nop), ("Lcom/android/server/NetworkManagementSocketTagger;->native_untagSocketFd(Ljava/io/FileDescriptor;)I", nop),
    ("Lcom/android/server/NetworkManagementSocketTagger;->native_setCounterSet(II)I", nop), ("Lcom/android/server/NetworkManagementSocketTagger;->native_deleteTagData(II)I", nop),
    ("Landroid/view/autofill/Helper;->nop()V", nop),
    ("Landroid/os/storage/StorageManager;->setQuotaProjectId(Ljava/lang/String;J)Z", one),
    // общая память: безымянный файл
    ("Landroid/os/SharedMemory;->nCreate(Ljava/lang/String;I)Ljava/io/FileDescriptor;", |t, a| {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let p = format!("/data/local/tmp/ashmem-{}-{}", std::process::id(), N.fetch_add(1, Relaxed));
        let _ = std::fs::create_dir_all(posix::host("/data/local/tmp"));
        let r = posix::open(&p, 0o102 | 0o1000, 0o600).and_then(|fd| { posix::ftruncate(fd, a.i(1) as i64)?; let _ = posix::unlink(&p); Ok(fd) });
        match r { Ok(fd) => Ok(io::new_fd(t, fd)? as u64), Err(e) => Err(t.throw("Ljava/io/IOException;", posix::error_name(e))) }
    }),
    ("Landroid/os/SharedMemory;->nGetSize(Ljava/io/FileDescriptor;)I", |t, a| { let fd = io::fd_num(t, a.r(0))?; Ok(posix::fstat(fd).map_or(-1, |s| s.size as i32) as u32 as u64) }),
    ("Landroid/os/SharedMemory;->nSetProt(Ljava/io/FileDescriptor;I)I", nop),
];
