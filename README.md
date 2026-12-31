# Winroid

Run Android apps on Windows **without an emulator**. One app is one ordinary Windows process: no virtual machine, no Android kernel, no Hyper-V.

[По-русски](README.ru.md)

An emulator boots a whole phone to show you one app. Winroid does not: it takes the Java libraries of Android 11 and runs them, together with the app, on an engine written from scratch in Rust. Everything below them — the virtual machine, system services, graphics, network, files — is replaced with a thin layer over Windows.

## What it costs

The same heavy commercial app (ARM64 native code, web pages, animations), the same screen, Ryzen 5 5600X, RTX 5070, Windows 10. CPU is in percent of **one** core.

| | Google emulator | Winroid |
|---|---|---|
| Memory (working set) | ~3700 MB | ~450 MB |
| Memory (committed) | ~4600 MB | ~1050 MB |
| CPU, screen is still | ~10 % | ~0.4 % |
| CPU, constant scrolling | ~33 % | ~2 % |
| Start of the app | tens of seconds | ~3 s |
| System on disk | several GB | 183 MB |

One machine and one app, so read it as an order of magnitude and not as a benchmark.

## How it works

- **Java** — our own DEX interpreter, JIT for x86-64 (`src/jit.rs`) and garbage collector.
- **ARM64 libraries of the app** — our own ARM64 → x86-64 translator (`src/arm/`), with a syscall layer under the unmodified Bionic.
- **Android services** (activities, windows, packages, alarms, clipboard, keystore…) — reimplemented inside the process in Java (`support/app/droid/`).
- **Graphics** — Skia on OpenGL, with a CPU fallback; the app's own OpenGL ES goes to the video card as well.
- **Video and sound** — Windows codecs (Media Foundation). **PDF** — Windows. **WebView** — WebView2 (Edge).
- **Sandbox** — in host mode the app lives in an AppContainer: no network of its own, no processes, no files except its folder (`src/jail.rs`).

## State

Works: complex commercial apps with login, feeds, maps, video, web pages, file pickers, sharing and animated images. Mouse wheel, keyboard and Windows display scaling are supported.

Does not work, on purpose or yet:

- camera, microphone, location, Bluetooth, NFC, sensors: the app is told there are none;
- Google Play services;
- apps with 32-bit libraries only, or without ARM64/pure-Java code; most 3D games;
- APK is expected to be a single file, not a bundle of splits;
- Windows 11, weak and hybrid video cards are not tested.

Winroid does not patch apps and does not hide from device checks. An app that refuses to work here has the right to.

macOS (Apple Silicon) builds and runs for development only: no sandbox, no web pages, no codecs.

## Build

Rust (stable), CMake, NASM, Ninja, and on Windows the Visual Studio C++ build tools with Clang.

```
cargo build --release --bin droid
```

The program needs the [Visual C++ runtime](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) and, for web pages, the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/); most PCs have both. A ready `droid.exe` is attached to every CI run.

`support/support.dex`, the Java part, is already built. To rebuild it you need a JDK, `r8.jar` and class signatures made from your own copy of the system: see `support/build.sh`.

## Run

1. Get the Android 11 system. It is **not** included here and must not be: download the official image yourself and accept its terms — `sys-img/android/x86_64-30_r11.zip`, the "Android 11, x86_64, no Google APIs" system image of Android Studio's SDK Manager.
2. Take out the 183 MB that are needed:
   ```
   droid -unpack x86_64-30_r11.zip C:\winroid\system
   ```
3. Start an app:
   ```
   set WR_ROOT=C:\winroid\system
   set WR_DATA=C:\winroid\data\myapp
   droid -apk myapp.apk
   ```

> **`-apk` has no sandbox.** The app's native code runs with your rights and your network. Use it only for apps you trust. For anything else use host mode.

### Host mode

`droid -host` is meant to be started by another program. Settings come as the first line of stdin, then both sides exchange JSON lines (`src/host.rs`):

```json
{"root":"…","data":"…","apk":"…","cert":"<sha256 of the signing certificate>","title":"My app","proxy":{"port":5000,"user":"…","pass":"…"},"props":{"persist.sys.timezone":"Europe/London"}}
```

The APK signature is checked against `cert`, the app starts in an AppContainer, and its only way out is the HTTP proxy of the host on 127.0.0.1. Links, file requests and saved files come to the host as messages, and it decides what to do with them. **Treat every message as untrusted**: it comes from the app.

### Debugging

| | |
|---|---|
| `WR_LOG`, `WR_THROW`, `WR_CAUGHT` | app log, exceptions, exceptions swallowed by the app |
| `WR_MISSING` | native methods that are not implemented |
| `WR_WATCH=<class>` | every call of a class with its arguments |
| `WR_TAP=@file` | commands while it runs: `tap`, `swipe`, `key`, `shot`, `stacks` |
| `WR_FPS=1`, or F8 in the window | frame counter |
| `WR_JAVA_JIT=0`, `WR_JIT=0`, `WR_GPU=0` | turn off the Java JIT, the ARM64 JIT, the video card |

Comments in the code are in Russian.

## License

[Apache License 2.0](LICENSE): free for any use, commercial included. Keep the [NOTICE](NOTICE) file — it names the author, and the license requires that you pass it on. A link to this repository where your users can see it is appreciated.
