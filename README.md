# Ferro Browser (`rustbro`)

Ultra-lightweight dual-engine desktop web browser for Windows written in pure Rust (`windows` Win32 API + `webview2-com`).

ออกแบบมาให้ **เบา เร็ว กิน RAM ≤ 40 MB (Lite Mode) และกินพื้นที่ดิสก์ไม่เกิน 100 MB** โดยยังคงเปิดเว็บยุคใหม่ได้จริง 100%

📱 **Android: [ดาวน์โหลด APK ล่าสุด](https://github.com/ninkld804-dev/rustbro/releases/download/android-latest/ferro-android.apk)** (~0.5 MB, Android 5.0+) · [รายละเอียด](#android-apk)

## Architecture (Dual-Engine)

1. **Zero-Bloat Native Win32 Chrome Shell**
   - Written directly on Windows Win32 + GDI ClearType (no Electron, no Tauri HTML toolbar WebView).
   - Multi-tab bar, dark-slate toolbar, omnibox (URL + search), bookmarks (`Ctrl+D`), history, popup menu, and live RAM/Disk/AdBlock HUD in the status bar.

2. **Engine 1 — ⚡ Pure-Rust Lite Engine (≤ 40 MB Total RAM)**
   - **Zero `msedgewebview2.exe` processes spawned.**
   - Fetches pages natively via Windows `WinHTTP` (TLS 1.3, HTTP/2, gzip/deflate, Thai UTF-8 & Windows-874/TIS-620 support, 2.5 MB response safety cap).
   - Pure-Rust streaming HTML5 parser + entity decoder + interactive search forms + clickable links + smooth scrolling GDI double-buffered renderer.
   - Ideal for DuckDuckGo Lite, Wikipedia, documentation, news, blogs, Hacker News, and instant startup.

3. **Engine 2 — 🌐 Ultra-Tuned WebView2 Full Engine (100% Real Modern Web)**
   - Uses Windows' pre-installed Microsoft Edge WebView2 Runtime (0 MB bundled Chromium download).
   - Lazily initialized **only** when a Full tab is opened (closing all Full tabs releases the environment and drops RAM back below 20 MB).
   - Single shared `CoreWebView2Environment` tuned for **full native speed (0% JS/GPU throttling)**:
     - `--enable-gpu-rasterization --enable-zero-copy --enable-quic --in-process-gpu --process-per-site`
     - `BackForwardCache` kept enabled, full native V8 heap (no 64 MB cap, no low-end-device RGB565 throttle)
     - Strips Chrome startup/background bloat (`--disable-extensions --disable-background-networking --disable-sync --disable-component-update --disable-default-apps` + disabled telemetry/Translate/MediaRouter)
     - Capped `--disk-cache-size=20971520` (20 MB) & `--media-cache-size=10485760` (10 MB)
   - **Targeted Native Rust Ad & Tracker Blocker** via `WebResourceRequested`: registers only high-impact ad/tracker host filters so Chromium filters natively in C++ NetworkService with **0 ms COM IPC overhead** on legitimate HTML/CSS/JS/images.
   - **Automatic Tab Suspension & Hibernation**:
     - Switching away from a Full tab immediately hides it, sets `COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW`, and calls `TrySuspend`.
     - Inactive background Full tabs automatically hibernate (closing the renderer controller while preserving URL/title) after 60s, or instantly via `🧹 Trim` (`Ctrl+Shift+M`).

4. **Strict ≤ 100 MB Disk Footprint Guarantee**
   - Single standalone executable (`opt-level = "z"`, `lto = "fat"`, `strip = true`, embedded WebView2 loader staged lazily on Full mode) is **`0.592 MB`** — zero external DLL required beside the `.exe`.
   - Auto-prunes bulky Chromium cache folders (`Cache`, `Code Cache`, `GPUCache`, `Dawn*Cache`, `Service Worker\CacheStorage`) whenever total app + profile disk usage crosses 55 MB while preserving bookmarks, history, and cookies.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+T` | New Lite tab |
| `Ctrl+W` | Close active tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Switch next / previous tab |
| `Ctrl+L` / `Alt+D` | Focus address bar |
| `Ctrl+Shift+E` | Toggle `⚡ Lite` / `🌐 Full` engine for current tab |
| `Ctrl+Shift+M` | Trim RAM & hibernate all background tabs |
| `Alt+Left` / `Alt+Right` | Back / Forward |
| `F5` / `Ctrl+R` | Reload / Stop |
| `Ctrl+D` | Toggle bookmark |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset (Full mode) |

## CLI Flags

```powershell
ferro-browser.exe                           # Start at ferro://home in Lite mode
ferro-browser.exe https://en.wikipedia.org  # Open URL
ferro-browser.exe --full https://youtube.com
ferro-browser.exe --lite https://example.com
```

## Agent Mode (`--dump`) — ให้ AI อ่านเว็บแบบประหยัด token

ดึงหน้าเว็บด้วย Lite Engine แล้วพิมพ์เป็น Markdown กะทัดรัดออก stdout โดยไม่เปิดหน้าต่าง (ไม่มี screenshot, ไม่มี DOM) เหมาะให้ AI agent เรียกผ่าน shell:

```powershell
ferro-browser.exe --dump https://pypi.org/project/requests/              # หน้า 1
ferro-browser.exe --dump https://pypi.org/project/requests/ --page 2     # หน้าถัดไป
ferro-browser.exe --dump rust async book --budget 4000                   # คำค้น → DuckDuckGo Lite
```

- ลิงก์เป็นแบบ `[ข้อความ][n]` และรายการ `[n]: url` ท้ายแต่ละหน้า เลข `n` เหมือนกันทุกหน้า
- ฟอร์มค้นหาเป็น `[search: ...] https://.../?q=<query>` ให้ agent เติมคำค้นเอง
- `--budget` คือจำนวนตัวอักษรต่อหน้า (ค่าเริ่มต้น 8000 ≈ 2K token ภาษาอังกฤษ)
- Exit code: `0` สำเร็จ, `1` โหลดไม่สำเร็จ, `2` argument ผิดหรือเลขหน้าเกิน
- ใช้ได้เฉพาะเว็บที่ไม่ต้องรัน JavaScript; ถ้าหน้าต้องใช้ JS จะมีบรรทัด `note:` เตือน
- ตัวอย่างที่วัดจริง: หน้า PyPI ของ `requests` HTML ดิบ 334,233 ตัวอักษร → agent text ทั้งหน้า 61,890 ตัวอักษร (8 หน้า)
- เรียกจาก `cmd`/PowerShell โดยตรง: ข้อความจะขึ้นใน console แต่ prompt อาจขึ้นมาก่อน เพราะ release build เป็น GUI app; ถ้า pipe (`| more`, `> out.md`) หรือเรียกจากโปรแกรมอื่นจะไม่มีปัญหานี้

## Build from Source

Requires Rust 1.85+ on Windows 10/11 (with Edge WebView2 Runtime, pre-installed on Windows 10/11).

```powershell
cargo test -p ferro-core      # shared Lite engine tests (run on any OS)
cargo build --release
```

Output is a single standalone binary at `target/release/ferro-browser.exe` (`0.592 MB`, zero external DLLs needed).

## Android (APK)

แอป Android เปิดด้วย **Full (Chromium WebView ของระบบ)** เป็นค่าเริ่มต้น เพราะความเร็วและความเข้ากันได้ของเว็บสำคัญกว่า RAM: ไอคอนและลิงก์ http/https เข้า Full ตรงๆ ทำงานใน process `:full` ของตัวเองที่ถูกเก็บไว้ให้อุ่นอยู่ตลอด (cache และ Chromium ไม่ถูกทิ้งระหว่างหน้า) พร้อมตัวบล็อกโฆษณา/ตัวติดตามจาก Rust list เดียวกัน ส่วน **Lite** (Rust Engine ตัวเดียวกับ Windows, crate `core/`) เป็นโหมดอ่าน/ประหยัดดาต้าที่เลือกเปิดเองด้วยปุ่ม engine และไม่โหลด WebView เลย UI เป็น Java เล็กๆ ที่ใช้แค่ class ของ Android เอง (ไม่มี AndroidX, ไม่มี Kotlin runtime)

| ส่วน | Windows | Android |
|---|---|---|
| Lite (โหมดอ่าน, ทางเลือก): โหลดหน้าเว็บ | WinHTTP | `HttpURLConnection` ของระบบ (TLS/cert/proxy ของระบบ ไม่มี TLS ชุดที่สองใน RAM) |
| Lite: แปลง HTML | Rust `ferro-core` | Rust `ferro-core` ผ่าน JNI (`android/rust`) |
| Lite: แสดงผล | GDI | `ListView` ที่สร้าง view เฉพาะแถวที่อยู่บนจอ |
| Full (ค่าเริ่มต้น) | WebView2 (อยู่นอก process อยู่แล้ว) สร้างเมื่อเปิด Full เท่านั้น | WebView ใน process แยก `:full` ที่อยู่ต่อไม่ถูกปิดทิ้ง (เริ่มเร็ว, HTTP cache ค้างไว้, หน้าเริ่มต้นฝังในแอป); ตอนซ่อนแอประบบเก็บ renderer คืนได้ (Android 8+) |
| Ad blocker | Rust list เดียวกัน | Rust list เดียวกัน (`shouldInterceptRequest`) |

ขนาด APK ประมาณ 0.5 MB (รวม `.so` 3 ABI: arm64-v8a, armeabi-v7a, x86_64) รองรับ Android 5.0 (API 21) ขึ้นไป

**Build** (ต้องมี JDK 17+, Android SDK, NDK, `cargo install cargo-ndk`, และ `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`):

```bash
cd android
./gradlew assembleRelease     # Gradle เรียก cargo ndk ให้เอง
# ได้ไฟล์ app/build/outputs/apk/release/app-release.apk
```

ถ้าไม่ได้ตั้ง `FERRO_KEYSTORE`, `FERRO_KEYSTORE_PASSWORD`, `FERRO_KEY_ALIAS`, `FERRO_KEY_PASSWORD` ตัว release จะ sign ด้วย debug key (ติดตั้งเองได้ แต่ APK ที่ build จากเครื่องต่างกันจะอัปเดตทับกันไม่ได้ ต้องถอนก่อน)

**ดาวน์โหลด:** [`ferro-android.apk`](https://github.com/ninkld804-dev/rustbro/releases/download/android-latest/ferro-android.apk) ลิงก์นี้ชี้ไปที่ build ล่าสุดของ `main` เสมอ (release [`android-latest`](https://github.com/ninkld804-dev/rustbro/releases/tag/android-latest) ถูกอัปเดตทุกครั้ง) เปิดลิงก์บนมือถือแล้วแตะไฟล์เพื่อติดตั้ง (ครั้งแรกระบบจะถามให้อนุญาต "ติดตั้งแอปที่ไม่รู้จัก")

GitHub Actions (`.github/workflows/android.yml`) build APK ทุกครั้งที่ push แล้วเปิดใน emulator (Android 10 และ 15) เพื่อทดสอบหน้าเว็บจริงและวัด RAM; build ของ `main` ที่ผ่านแล้วเท่านั้นจึงถูกปล่อยเป็น Release

ยังไม่มีบน Android: หลายแท็บ, bookmarks/history, `--dump`

## Verified Benchmarks (Windows 10 Pro x64, `--release`)

Binary footprint (`dist/`):
- `ferro-browser.exe`: **0.592 MB** (621 KB — single standalone executable, zero external DLL required)
- **0.6% of the 100 MB disk ceiling**

| Scenario | Engine | Verified Page Title | Private RAM (Host + Engine) | Working Set RAM | Child Procs | Total Disk |
|---|---|---|---:|---:|---:|---:|
| Startup (`ferro://home`) | ⚡ Lite | `Ferro Home` | **5.05 MB** (5.05 + 0.00) | **18.58 MB** | 0 | **0.59 MB** |
| `https://example.com` | ⚡ Lite | `Example Domain` | **6.32 MB** (6.32 + 0.00) | **20.42 MB** | 0 | **0.59 MB** |
| `en.wikipedia.org/wiki/Rust_(programming_language)` | ⚡ Lite | `Rust (programming language) - Wikipedia` | **7.36 MB** (7.36 + 0.00) | **22.00 MB** | 0 | **0.59 MB** |
| `th.wikipedia.org/wiki/ประเทศไทย` | ⚡ Lite | `ประเทศไทย - วิกิพีเดีย` | **8.33 MB** (8.33 + 0.00) | **23.84 MB** | 0 | **7.05 MB** |
| `lite.duckduckgo.com/lite/?q=rust+lang` | ⚡ Lite | `rust lang at DuckDuckGo` | **6.12 MB** (6.12 + 0.00) | **20.38 MB** | 0 | **7.05 MB** |
| `https://example.com` | 🌐 Full (WebView2) | `Example Domain` | **112.66 MB** (5.97 + 106.70) | 271.15 MB (incl. shared `msedge.dll`) | 5 | **6.98 MB** |
| `https://www.youtube.com/` (auto-routed, 4 ads blocked) | 🌐 Full (WebView2) | `YouTube` | **361.03 MB** (6.00 + 355.02) | 596.23 MB (incl. shared `msedge.dll`) | 7 | **4.96 MB** |

> **Engineering Note on 40 MB RAM:** Chromium/WebView2 cannot stay under 40 MB across all its sandboxed helper processes for heavy JS apps, so Ferro Browser uses a **Dual-Engine architecture**: **Lite Mode** runs 100% in native Rust + WinHTTP + Win32 GDI at **5–22 MB total RAM** (0 Chromium processes), while **Full Mode** lazily attaches an ultra-tuned Edge WebView2 instance with native Ad/Tracker blocking, `TrySuspend`, `MemoryUsageTargetLevel::Low`, and auto-hibernating tabs — and releases WebView2 completely when no Full tabs remain.
