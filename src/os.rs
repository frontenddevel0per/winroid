//! Всё, что зависит от системы: память, файлы, время. Остальной код о системе не знает.
use std::{fs::File, io};

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::fd::AsRawFd;

    /// Зарезервировать адреса; страницы появляются при первом обращении.
    /// Система сама даёт адреса ниже 2^39 (см. вариант для Windows).
    pub fn reserve_low(len: usize) -> *mut u8 { reserve(len) }
    pub fn reserve(len: usize) -> *mut u8 {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE, -1, 0) };
        assert!(p != libc::MAP_FAILED, "нет адресов: {}", io::Error::last_os_error());
        p as *mut u8
    }
    /// Память под готовый машинный код: (исполнять, писать) — два вида одного куска, права разные.
    #[cfg(target_arch = "x86_64")]
    pub fn code(len: usize) -> (*mut u8, *mut u8) {
        unsafe {
            unsafe extern "C" { fn mach_vm_remap(to: u32, at: *mut u64, size: u64, mask: u64, flags: i32, from: u32, src: u64, copy: i32, cur: *mut i32, max: *mut i32, inherit: u32) -> i32; static mach_task_self_: u32; }
            let w = reserve(len); let (mut x, mut cur, mut max) = (0, 0, 0);
            assert_eq!(mach_vm_remap(mach_task_self_, &mut x, len as u64, 0, 1, mach_task_self_, w as u64, 0, &mut cur, &mut max, 1), 0, "нет места под код");
            assert_eq!(libc::mprotect(x as _, len, libc::PROT_READ | libc::PROT_EXEC), 0, "{}", io::Error::last_os_error()); (x as *mut u8, w)
        }
    }
    pub fn commit(_p: *mut u8, _len: usize) -> bool { true }
    pub fn unmap(p: *mut u8, len: usize) { unsafe { libc::munmap(p as _, len); } }
    /// Отдать содержимое страниц системе (при следующем чтении — нули либо старое: вызывающий обнуляет сам).
    pub fn discard(p: *mut u8, len: usize) {
        #[cfg(target_os = "macos")]
        unsafe { libc::madvise(p as _, len, libc::MADV_FREE); }
        #[cfg(not(target_os = "macos"))]
        unsafe { libc::madvise(p as _, len, libc::MADV_DONTNEED); }
    }
    /// Зарезервированные адреса снова пусты: память возвращена, при следующем обращении — нули.
    pub fn fresh(p: *mut u8, len: usize) {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let (a, e) = (p as usize, p as usize + len); let (x, y) = (a.next_multiple_of(page), e & !(page - 1));
        unsafe {
            if x >= y { std::ptr::write_bytes(p, 0, len); return }
            std::ptr::write_bytes(p, 0, x - a); std::ptr::write_bytes(y as *mut u8, 0, e - y);
            libc::mmap(x as _, y - x, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE | libc::MAP_FIXED, -1, 0);
        }
    }
    /// Общее с файлом отображение: записи попадают в файл.
    pub fn share_file(f: &File, off: u64, len: usize, write: bool) -> io::Result<*mut u8> {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | if write { libc::PROT_WRITE } else { 0 }, libc::MAP_SHARED, f.as_raw_fd(), off as _) };
        if p == libc::MAP_FAILED { Err(io::Error::last_os_error()) } else { Ok(p as *mut u8) }
    }
    pub fn unshare(p: *mut u8, len: usize) { unmap(p, len) }
    pub fn sync(p: *mut u8, len: usize) { unsafe { libc::msync(p as _, len, libc::MS_SYNC); } }
    pub fn map_file(f: &File) -> io::Result<&'static [u8]> {
        let len = f.metadata()?.len() as usize;
        if len == 0 { return Ok(&[]); }
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED { return Err(io::Error::last_os_error()); }
        Ok(unsafe { std::slice::from_raw_parts(p as *const u8, len) })
    }
    /// Верхняя граница стека текущего потока.
    pub fn stack_hi() -> usize {
        #[cfg(target_os = "macos")]
        unsafe { libc::pthread_get_stackaddr_np(libc::pthread_self()) as usize }
        #[cfg(not(target_os = "macos"))]
        unsafe {
            let mut a: libc::pthread_attr_t = std::mem::zeroed();
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            libc::pthread_getattr_np(libc::pthread_self(), &mut a);
            libc::pthread_attr_getstack(&a, &mut p, &mut n);
            libc::pthread_attr_destroy(&mut a);
            p as usize + n
        }
    }
    pub fn rss() -> u64 {
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        u.ru_maxrss as u64 * if cfg!(target_os = "macos") { 1 } else { 1024 }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::{Memory::*, ProcessStatus::*, Threading::GetCurrentProcess};

    pub fn reserve(len: usize) -> *mut u8 {
        let p = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_READWRITE) };
        assert!(!p.is_null(), "нет адресов: {}", io::Error::last_os_error());
        p as *mut u8
    }
    /// То же, но ниже 2^39: у Android на ARM64 адреса 39-битные, и приложения бывают на это завязаны.
    pub fn reserve_low(len: usize) -> *mut u8 {
        for g in (64usize..448).step_by(16) { let p = unsafe { VirtualAlloc((g << 30) as *const _, len, MEM_RESERVE, PAGE_READWRITE) }; if !p.is_null() { return p as *mut u8 } }
        reserve(len)
    }
    #[cfg(target_arch = "x86_64")]
    pub fn code(len: usize) -> (*mut u8, *mut u8) {
        unsafe {
            // место занимается по мере записи (`commit`)
            let h = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_EXECUTE_READWRITE | SEC_RESERVE, (len >> 32) as u32, len as u32, std::ptr::null()); assert!(!h.is_null(), "нет места под код: {}", io::Error::last_os_error());
            let map = |a| { let p = MapViewOfFile(h, a, 0, 0, len).Value; assert!(!p.is_null(), "нет места под код: {}", io::Error::last_os_error()); p as *mut u8 };
            let r = (map(FILE_MAP_READ | FILE_MAP_EXECUTE), map(FILE_MAP_READ | FILE_MAP_WRITE)); CloseHandle(h); r
        }
    }
    pub fn commit(p: *mut u8, len: usize) -> bool { unsafe { !VirtualAlloc(p as _, len, MEM_COMMIT, PAGE_READWRITE).is_null() } }
    pub fn unmap(p: *mut u8, _len: usize) { unsafe { VirtualFree(p as _, 0, MEM_RELEASE); } }
    pub fn discard(p: *mut u8, len: usize) { unsafe { DiscardVirtualMemory(p as _, len); } }
    pub fn fresh(p: *mut u8, len: usize) { unsafe { VirtualFree(p as _, len, MEM_DECOMMIT); } }
    pub fn share_file(f: &File, off: u64, len: usize, write: bool) -> io::Result<*mut u8> {
        unsafe {
            let h = CreateFileMappingW(f.as_raw_handle() as _, std::ptr::null(), if write { PAGE_READWRITE } else { PAGE_READONLY }, 0, 0, std::ptr::null());
            if h.is_null() { return Err(io::Error::last_os_error()); }
            let v = MapViewOfFile(h, if write { FILE_MAP_READ | FILE_MAP_WRITE } else { FILE_MAP_READ }, (off >> 32) as u32, off as u32, len);
            let e = io::Error::last_os_error();
            CloseHandle(h);
            if v.Value.is_null() { Err(e) } else { Ok(v.Value as *mut u8) }
        }
    }
    pub fn unshare(p: *mut u8, _len: usize) { unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: p as _ }); } }
    pub fn sync(p: *mut u8, len: usize) { unsafe { FlushViewOfFile(p as _, len); } }
    pub fn map_file(f: &File) -> io::Result<&'static [u8]> {
        let len = f.metadata()?.len() as usize;
        if len == 0 { return Ok(&[]); }
        unsafe {
            let h = CreateFileMappingW(f.as_raw_handle() as _, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
            if h.is_null() { return Err(io::Error::last_os_error()); }
            let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
            let e = io::Error::last_os_error();
            CloseHandle(h);
            if v.Value.is_null() { return Err(e); }
            Ok(std::slice::from_raw_parts(v.Value as *const u8, len))
        }
    }
    pub fn stack_hi() -> usize {
        let (mut lo, mut hi) = (0, 0);
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits(&mut lo, &mut hi) };
        hi
    }
    pub fn rss() -> u64 {
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of_val(&c) as u32);
            c.PeakWorkingSetSize as u64
        }
    }
}
pub use imp::*;

/// Массив нулей, занимающий память только там, где в него писали.
pub fn zeroed<T>(n: usize) -> &'static [T] {
    if n == 0 { return &[]; }
    let len = n * std::mem::size_of::<T>();
    let p = reserve(len);
    assert!(commit(p, len), "нет памяти");
    unsafe { std::slice::from_raw_parts(p as *const T, n) }
}

/// Точное ожидание. Обычное в Windows идёт шагами до 15,6 мс: на мониторе 390 Гц это сотня кадров вместо четырёх.
#[cfg(windows)]
pub struct Alarm { ring: usize, timer: usize }
#[cfg(windows)]
impl Alarm {
    /// None — система такого таймера не умеет (Windows 10 до 1803): ждём как раньше.
    pub fn new() -> Option<Alarm> {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
        unsafe {
            let timer = CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS); if timer.is_null() { return None }
            let ring = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()); if ring.is_null() { CloseHandle(timer); return None }
            Some(Alarm { ring: ring as usize, timer: timer as usize })
        }
    }
    /// Разбудить; звонок до начала ожидания не теряется.
    pub fn ring(&self) { unsafe { windows_sys::Win32::System::Threading::SetEvent(self.ring as _); } }
    /// Ждать звонка, но не дольше `d`. false — таймер не завёлся.
    pub fn wait(&self, d: std::time::Duration) -> bool {
        use windows_sys::Win32::System::Threading::*;
        let due = -((d.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
        unsafe {
            if SetWaitableTimer(self.timer as _, &due, 0, None, std::ptr::null(), 0) == 0 { return false }
            WaitForMultipleObjects(2, [self.ring as _, self.timer as _].as_ptr(), 0, INFINITE) != windows_sys::Win32::Foundation::WAIT_FAILED
        }
    }
}
#[cfg(windows)]
impl Drop for Alarm { fn drop(&mut self) { unsafe { for h in [self.ring, self.timer] { windows_sys::Win32::Foundation::CloseHandle(h as _); } } } }
