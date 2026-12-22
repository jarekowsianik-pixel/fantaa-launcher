# FANTAA Launcher

**[⬇️ Pobierz instalator](https://github.com/owsian-pl/fantaa-launcher/releases/latest/download/FANTAA-Setup.exe)** · **[📦 Wszystkie wydania](https://github.com/owsian-pl/fantaa-launcher/releases)** · **[💬 Discord FANTAA](https://discord.gg/NWCSrueDg)**

FANTAA Launcher to launcher i silnik do uruchamiania gry z wersji na Xbox Series na komputerze z Windows x64. Skupia się na wysokim FPS, stabilnym VRAM i prostej konfiguracji: sam pobiera potrzebne komponenty, dobiera ustawienia do karty graficznej i sam się aktualizuje.

> [!IMPORTANT]
> Pobieraj FANTAA tylko z [wydań tego repozytorium](https://github.com/owsian-pl/fantaa-launcher/releases). Przed uruchomieniem porównaj sumę kontrolną z plikiem `SHA256SUMS.txt` z tego samego wydania.

**Repozytorium i paczki nie zawierają plików gry, jej kodu, zasobów, zapisów ani pamięci podręcznych.** Potrzebujesz własnej kopii gry w wersji na Xbox Series. Projekt nie jest powiązany z twórcą ani wydawcą gry.

## Wymagania

- Karta **NVIDIA RTX** lub **AMD Radeon RX 6000+ (RDNA 2+)** z co najmniej **8 GB VRAM**. Najlepiej przetestowane są karty NVIDIA RTX. Obsługa kart AMD jest eksperymentalna: zacznij z wyłączonym FSR i generowaniem klatek.
- Windows 10 lub 11 x64 i procesor z AVX2 (x86-64-v3).
- Karta i sterownik z Direct3D 12, Shader Model 6.6 i Resource Binding Tier 3. Ray tracing wymaga DXR.
- Microsoft Edge WebView2 Runtime (zwykle jest już w Windows).

## Instalacja

1. Pobierz [`FANTAA-Setup.exe`](https://github.com/owsian-pl/fantaa-launcher/releases/latest/download/FANTAA-Setup.exe) i `SHA256SUMS.txt` z tego samego wydania.
2. Sprawdź sumę kontrolną w PowerShell: `Get-FileHash -Algorithm SHA256 .\FANTAA-Setup.exe`.
3. Uruchom instalator. Launcher instaluje się dla Twojego konta, bez uprawnień administratora.
4. W **Ustawienia → Launcher → Foldery** wskaż folder gry i kliknij **Graj**.

Launcher sam pobiera komponenty zalecane dla Twojej karty (DLSS, FSR, Streamline, Agility SDK). Nowe wersje instalują się automatycznie po zamknięciu gry. Wcześniejszą wersję wybierzesz w **Ustawienia → Launcher → Wersja**. Zapisy, ustawienia i shadery zostają na miejscu.

## Co potrafi

- **Generowanie klatek DLSS 2x, 3x i 4x** na kartach RTX 20/30/40/50. Na RTX 40 mnożnik 3x i 4x przełączysz w trakcie gry pod **F10**.
- **DLSS, FSR i XeSS** z wyborem trybu, filtra wyostrzania i modelu DLSS.
- **Licznik FPS i statystyki** pod **F9** (naciśnij dwa razy po szczegóły: GPU, CPU, RAM, VRAM).
- **Ustawienia na żywo** pod **F10** i ostrzeżenia o wydajności pod **F11**.
- **Profile konsoli** Series S, Series X i PS5 Pro oraz gotowe presety jakości z podglądem zużycia VRAM.
- **Przygotowanie shaderów** przed grą, które zmniejsza przycięcia przy pierwszej wizycie w nowych miejscach.
- **Import zapisów** z PS5 i Xbox, kopie zapasowe i przywracanie.
- **Ultrawide** i dowolna rozdzielczość ze skalowanym HUD, HDR, tryb pierwszoosobowy.
- **Mysz, klawiatura i pady** z edycją klawiszy, w tym obsługa kontrolerów PlayStation.
- **Mody** z osobnego folderu i **Benchmark** do porównywania ustawień.
- Launcher w 13 językach, w tym po polsku.

## Budowanie ze źródeł

Potrzebujesz Rusta (rustup), Visual Studio Build Tools z C++ x64 i Windows SDK, kompilatora DirectX Shader Compiler (x64), Node.js 24, pnpm oraz NSIS do instalatora.

```powershell
.\scripts\check.ps1          # testy silnika i launchera
.\scripts\build-release.ps1  # paczka, instalator i sumy kontrolne w dist\
```

Każde wydanie jest budowane automatycznie przez GitHub Actions z kodu w tym repozytorium.

## Licencja i podziękowania

FANTAA Launcher jest objęty licencją **GPL-3.0-or-later** (zobacz [LICENSE](LICENSE)). Kod źródłowy każdego wydania jest dostępny w tym repozytorium. Fragmenty od innych autorów zachowują swoje licencje i informacje o autorach.

FANTAA powstał na bazie **[VODKA](https://github.com/skuza-oss/vodka)** autorstwa **skuza**. Dziękujemy autorom VODKA i wszystkim projektom, z których korzysta:

- **Cola**, autor **Grzesiuu7** (GPL-3.0), dał dopasowanie alokatora pamięci do ilości RAM i optymalizacje kompilacji. [Grzesiuu7/Cola](https://github.com/Grzesiuu7/Cola).
VODKA is licensed under **GPL-3.0-or-later**. Third-party source retains its upstream notices. Publish each binary release alongside equivalent access to the complete corresponding source for that exact build at no additional charge, including its build scripts, shader sources, and launcher sources when applicable. See [LICENSE](LICENSE) and [GPLv3 section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6).

- **VIctory**, by Marvisak and contributors, provides the original Xbox Series compatibility layer. [VIctory](https://github.com/Marvisak/VIctory).
- **XCL**, by ivall and contributors, served as a reference for title behavior. The resulting fixes were written in VIctory's code. [XCL](https://github.com/ivall/xcl).
- **[@frizzynero](https://github.com/nerofrizzy)** (GitHub nerofrizzy) contributed the ideas and implementation behind the shader cache write fallback and opt-in sun-shadow tile packing adapted from [Whiskey v0.1.1](https://github.com/nerofrizzy/Whiskey/releases/tag/v0.1.1).
- **[oVolkra](https://github.com/skuza-oss/vodka/pull/991)** corrected the layout of 3D texture mip levels across depth blocks in VODKA and [LarpCity](https://github.com/larpcity/larp/pull/4123).
- **[wh0am-i](https://github.com/skuza-oss/vodka/pull/1314)** contributed the design for retaining warm pipeline lists across configurations.
- **[borxR](https://github.com/skuza-oss/vodka/pull/1324)** contributed save read size checks.
- **[YCX81](https://github.com/skuza-oss/vodka/pull/1327)** contributed launcher diagnostics for fatal missing imports.
- **[CreativeNa](https://github.com/skuza-oss/vodka/issues/1323)** reported a compiler compatibility problem in two replacement shaders.
- **[VGLALALA](https://github.com/VGLALALA/vodka-rdna/pull/63)** identified five pixel shaders for the optional Radeon discard workaround.
- **[joshdude/PengVIn](https://git.gtahub.st/joshdude/PengVIn)** (GPL-3.0-or-later) provided the basis for Linux PCIe and Resizable BAR diagnostics, log search that ignores ANSI escape sequences, and the sharded texture layout cache.
- **[larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0-or-later): **EmanuelErnesto** provided single-pass mip-0 detiling and direct plain-file DirectStorage reads (larp-more-better PR #219).
- **[geektechniquestudios](https://github.com/larpcity/larp/pull/2998)** developed the fog tile bounds fix, ported to VODKA by **[rinsrevenge](https://github.com/skuza-oss/vodka/pull/404)**.
- **Darner**, by TrustNo1 and contributors, provided mouse and keyboard bindings, 1:1 mouse look, map and menu hooks, and post-processing shader/hook strips (`depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, originally by way of VIda and ZiZc3's VI-Patch) ported from `v2026.12.04.01`. Darner also provided the benchmark baseline. [Darner](https://git.gtahub.st/TrustNo1/Darner).
- **larp (CNF build)** and its contributors provided the direct source base for this fork. [CNF-larp-GTA-6](https://github.com/roystonfernz21/CNF-larp-GTA-6).
- **Community Enhanced larp** (`gamingwithhomie/larp`) and its contributors provided several ported correctness, stability, performance, and screen-effect toggles (save recovery, indirect-record validation, BC7 dictionary decoding, GPU buffer sync/readback, `Wait32BitValueX` mask, Chapter 1 hang fix, upload deduplication, VRAM/RT/query optimizations, and PR #591 screen-effect wiring). [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp).
- **Save to Anything**, by Noamb15 (MIT), provided the console save conversion that the import from PS5 and Xbox is based on. The save format was worked out by [alfizari](https://github.com/alfizari/GTA-6-Save-decrypt). [gta6-save-to-anything](https://github.com/Noamb15/gta6-save-to-anything), [license](third-party/save-to-anything/LICENSE).
- **VI-Ultrawide**, by outcome, provides ultrawide and any-resolution support with a scaled HUD (v0.1.9, built in as `crates/larp-ultrawide`). [outcome/VI-Ultrawide](https://github.com/outcome/VI-Ultrawide).
- **Universal MFG-Unlocker** (`dashdogy/MFG-Unlocker`), downloaded on demand with pinned SHA-256 verification by the launcher and `scripts/get-runtimes.ps1`, unlocks native Streamline DLSS Frame Generation on RTX 20/30/40 GPUs. [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker).
- **OceanDrive**, by SpaYco and contributors (GPL-3.0), provided async depth-tested geometry / depth-only / shadow / quad-mask PSO compilation, slow PSO stall diagnostics, Series S native TAAU upscaler fallback, and automatic NVIDIA shader-heap profile setup. [OceanDrive](https://oceanport.site/SpaYco/OceanDrive).
- **Upstream `larpcity/larp`** contributors (GPL-3.0-or-later) provided dozens of ported CPU/GPU/DXR/shader/correctness improvements integrated across `v0.3.0`–`v0.4.0` (including `#930`, `#1017`, `#1092`, `#1127`, `#1140`, `#1400`, `#1403`, `#1418`, `#1432`, `#1436`, `#1437`, `#1444`, `#1447`, `#1459`, `#1465`, `#1477`, `#1526`, `#1549`, `#1585`, `#1640`, `#1679`, `#1684`, `#1700`, `#1712`, `#1713`, `#1716`, `#1717`, `#1719`, `#1735`, `#1755`, `#1769`, `#1774`, `#1818`, `#1820`, `#1837`, `#1860`, `#1864`, `#1874`, `#1965`, `#2458`, `#3096`, `#3121`, `#3145`, `#3251`, `#3531`). [larpcity/larp](https://github.com/larpcity/larp).
- **GIMZZY** (`GimzzyLarpSrcV3.0.0`, GPL-3.0-or-later) provided the audio crackling fix suite (MMCSS `"Pro Audio"` + `THREAD_PRIORITY_TIME_CRITICAL`, x86_64 MXCSR FTZ+DAZ denormal flushing, 60 ms XMA decoded-ahead lead buffer, pooled XMA/Opus buffers, non-blocking refill, 50 ms dry-hold), RAM/VRAM leak & settle-hitch cures (`drivercache` NVIDIA DXCache working-set trimmer, `sweepfree`, `cardwait`, placed-view shape ring & descriptor normalization), GPU overlap/RT improvements (`sendprep`, `placeline`, `cullfirst`, `LARP_RT_FAST_TRACE`), and `larp-shader` passes (`meshexact`, `interphigh`, `f16native`).
- **DropItLikeItsHot** (`RicerBoy/DropItLikeItsHot`, GPL-3.0-or-later), **MiniXS** (`Androtim/MiniXS`, GPL-3.0-or-later), and **Boxon** (`CaullenOmdahl/Boxon`, GPL-3.0-or-later) provided `LARP_FILLED_LEVELS` (`#764`), the `descriptor::remake` / `with_host_or_pending` fixes (`#469`/`#471`), 64-way address-striped `watch.rs` + 4 KiB dirty tracking + 2 MiB `cold_skip` + hybrid `frame.rs` spin-sleep + dynamic MMCSS `"Games"` worker boost (`MiniXS #482`).
