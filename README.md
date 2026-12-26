# OpenCode-SparkProxy — M2026201206 · M656a2

OpenCode + SparkProxy VPN avtomatikası — Windows üçün **tək tray + GUI tətbiqi** (Rust, əlavə heç bir runtime tələb etmir).

> Müəllif: **Amin İsmayılov** &lt;a1000.ism@gmail.com&gt; · Qrup: M656a2 · Tələbə ID: M2026201206
> Lisenziya: MIT

OpenCode-un pulsuz gündəlik limiti dolanda tətbiq:

1. **bütün** OpenCode proseslərini/pəncərələrini bağlayır (adında `opencode` olan bütün proseslər: `OpenCode.exe`, `opencode-cli.exe`, `opencode-pty.exe`, renderer/helper-lər),
2. SparkProxy VPN-i **birbaşa tunnel idarəetmə portu** ilə **növbəti istifadə olunmamış ölkəyə** keçirir (siçan göstəricisi/UI klikləri istifadə olunmur),
3. OpenCode-u yenidən başladır,
4. **eyni söhbətə** (session-a) avtomatik `continue` göndərir.

Bütün bunlar sistem treyndəki ikon və ya tam **Win32 GUI pəncərəsi** ilə idarə olunur. **OpenCode bağlananda** izləmə dayanır, VPN ayrılır, SparkProxy VPN tapşırıqları sonlandırılır və OpenCode-SparkProxy özü də çıxır.

---

## Xüsusiyyətlər

- **Tray ikonu** (3 vəziyyət): yaşıl = aktiv izləmə, boz = OpenCode bağlıdır / dayandırılıb, qırmızı = xəta.
- **Tray menyusu** (sağ klik) və **sol klik / iki klik → GUI pəncərəsi**:
  - canlı vəziyyət (avtomatika, OpenCode prosesi/servisi, VPN ölkəsi, son hadisə),
  - **bu gün istifadə olunan ölkələr (N/125)** və **işləməyən ölkələr — sıranın sonunda** siyahıları,
  - **Pəncərəni aç**, **Avtomatikanı dayandır / başlat**, **VPN-i ayır**, **Yeniləməni yoxla**, **Watcher logunu aç**, **Haqqında**, **Çıxış**.
- **GUI pəncərəsi** (`OpenCode-SparkProxy <versiya> — M2026201206 · M656a2`):
  - vəziyyət, OpenCode, VPN, son hadisə və yeniləmə statusu,
  - bu gün istifadə olunan və işləməyən ölkələrin siyahıları,
  - canlı `watcher.log` quyruğu,
  - düymələr: **Avtomatikanı dayandır/başlat**, **VPN-i ayır**, **İşləməyən ölkələri təmizlə**, **Log faylını aç**, **Yeniləməni yoxla**, **Gizlət**, **Çıxış**.
  - Pəncərəni bağlamaq (X) tətbiqi tray-a gizlədir; **Çıxış** tam sonlandırır.
- **Pause/Stop VPN-i ayırmır**: avtomatika dayandırılanda yalnız izləmə dayanır, VPN qoşulu qalır (istifadəçi işləməyə davam edə bilər). **VPN-i ayır** ayrıca əmrdir və əl ilə ayrılmış sayılır.
- **VPN OpenCode işləyərkən qoşulu saxlanılır**: adapter aşağı düşərsə və istifadəçi əl ilə ayırmayıbsa, tətbiq növbəti uyğun ölkə ilə avtomatik qoşulmağa çalışır (8 saniyəlik fasilə ilə).
- **Geniş OpenCode aşkarlanması**: proses adında `opencode` olan (amma `sparkproxy` olmayan) istənilən proses, açıq pəncərələrin sahibləri və bütün OpenCode proseslərinin dinlədiyi portlar yoxlanılır; `opencode` servisi `GET /api/info` ilə təsdiqlənir. Bu, fərqli quraşdırma yolları/adları olan kompüterlərdə də işləyir.
- **Limitin aşkarlanması iki mənbədən**: OpenCode SSE axını (`/api/event`, strukturlaşdırılmış `data.error`) və `opencode.log` quyruğu (`level=ERROR` + `Free usage limit reached` + `Failed to drain Session` / `AI.Error.QuotaExceeded`).
- **Bütün OpenCode sessiyaları bağlanır**, sonra təkrar limit hadisələri (SSE + log eyni xətanı iki dəfə verir) 4 saniyəlik sakitləşmə pəncərəsi və "floor" məntiqi ilə süzülür — dövrə yalnız bir dəfə işləyir.
- **OpenCode bağlananda** (əl ilə və ya crash): izləmə dayanır, VPN ayrılır, **SparkProxy VPN tapşırıqları** (`SparkProxy.exe`, `spark-agent.exe`, `spark-client.exe`, istifadəçiyə məxsus `spark-tunnel.exe`) sonlandırılır (tunnel Windows xidməti `SparkProxyTunnel` növbəti iş üçün işlək saxlanılır) və **OpenCode-SparkProxy özü çıxır**. Limit emalı zamanı OpenCode-un müvəqqəti bağlanması bu təmizləməni tetikləmir.
- **Gündəlik ölkə hesabatı** `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json` faylında saxlanılır və **00:00 UTC**-də (Bakı vaxtı ilə 04:00) avtomatik sıfırlanır. Hər ölkə gündə ən çox bir dəfə istifadə olunur.
- **İşləməyən ölkələr yadda saxlanılır**: qoşulmaq alınmayan, `continue`-dan sonra limit dərhal (≤ 20 san) yenidən gələn və ya OpenCode başlamayan ölkə `bad` siyahısına yazılır və **növbəti dəfə sıranın ən sonunda** sınanılır. Siyahı gün dəyişəndə silinmir; ölkə sonradan limiti keçəndə avtomatik siyahıdan çıxarılır. Əl ilə təmizləmək üçün: `--forget-bad` və ya GUI-də **İşləməyən ölkələri təmizlə**.
- **Bütün ölkələr bitibsə** və ya 3 ardıcıl qoşulma cəhdi uğursuz olubsa: OpenCode yenə də açılır, `continue` göndərilmir və izahedici popup göstərilir.
- **GitHub əsaslı avtomatik yeniləmə**: açılışdan ~6 saniyə sonra və **Yeniləməni yoxla** düyməsi/menyusu/`--check-update` ilə `Amin2414/opencode-sparkproxy` repo-sunun ən son release-i yoxlanılır; yeni versiya varsa `OpenCode-SparkProxy-Setup.exe` yüklənib səssiz (`/S`) işə salınır və tətbiq yenilənir.
- **Yüksək hüquq tələb etmir** (per-user quraşdırma, `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy`). Yalnız SparkProxy-nin rəsmi quraşdırıcısı işə düşəndə UAC pəncərəsi çıxa bilər.
- **Statik CRT** (`+crt-static`): Visual C++ redistributable tələb olunmur; Windows 10/11 x64.
- OpenCode servis parolu yalnız `~/.config/opencode/service.json` faylından oxunur; SparkProxy cihaz tokeni yalnız DPAPI ilə qorunan `flutter_secure_storage.dat`-dən oxunur. Heç biri log-a yazılmır və ya fayllarda saxlanılmır.

---

## Quraşdırma

### A) Quraşdırıcı (tövsiyə olunur)

1. `OpenCode-SparkProxy-Setup.exe` faylını işə salın (SmartScreen xəbərdarlığı çıxsa: *More info → Run anyway*).
2. Quraşdırıcı:
   - əvvəlcə köhnə tray nüsxəsini və işləyən SparkProxy tapşırıqlarını dayandırır,
   - **həmişə** paketə daxil edilmiş rəsmi `SparkProxy-Windows-x64-Setup.exe`-i səssiz (`/S`) işə salır — SparkProxy VPN quraşdırılır və ya yenilənir (xidmət üçün UAC təsdiqi tələb oluna bilər),
   - tray tətbiqini `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe` qovluğuna köçürür,
   - **Masaüstü** və **Başlat menyusu (Proqramlar)** qovluqlarında `OpenCode-SparkProxy.lnk` qısayollarını yaradır,
   - `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` açarına `OpenCodeSparkProxy = "<exe>" --autostart` yazır (Windows açılanda avtomatik başlayır),
   - `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCode-SparkProxy` qeydini yaradır ("Proqramlar və xüsusiyyətlər" siyahısında görünür),
   - tətbiqi dərhal başladır.
3. Səssiz quraşdırma: `OpenCode-SparkProxy-Setup.exe /S` (və ya `--silent`).

**Silinməsi:** "Proqramlar və xüsusiyyətlər" → *OpenCode-SparkProxy* → Sil, və ya:
```
"%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe" --uninstall
```
(Sonra tray ikonu, qısayollar, `state.json`/`watcher.log` və Run/Uninstall qeydləri silinir; SparkProxy VPN-in özü quraşdırılmış qalır.)

### B) Portable

`OpenCode-SparkProxy-portable-win64.zip` arxivini istənilən qovluğa açın və `opencode-sparkproxy.exe`-i işə salın.
Portable versiya autostart, Uninstall qeydləri və qısayollar yazmır. SparkProxy VPN əvvəlcədən quraşdırılmış olmalıdır.

---

## İstifadə

- **Sol klik / iki klik** tray ikonuna → GUI pəncərəsi açılır. **Sağ klik** → menyu. GUI-də **Gizlət** və ya X pəncərəni tray-a gizlədir.
- **Avtomatikanı dayandır**: izləmə dayanır, **VPN qoşulu qalır**. **Avtomatikanı başlat**: izləmə yenidən başlayır.
- **VPN-i ayır**: yalnız VPN-i ayırır, izləmə davam edir (növbəti limitdə yenidən qoşulacaq). Bu, əl ilə ayrılma sayılır; avtomatik qoşulma başlatılana qədər işləmir.
- **Çıxış**: tətbiqi bağlayır, izləməni dayandırır, VPN-i ayırır və SparkProxy VPN tapşırıqlarını sonlandırır.
- OpenCode-u əl ilə bağlasanız: izləmə dayanır, VPN ayrılır, SparkProxy VPN tapşırıqları sonlandırılır və OpenCode-SparkProxy tətbiqi çıxır (tray ikonu da itir). Yenidən izləmək üçün OpenCode-SparkProxy-ni işə salın (Windows girişində autostart avtomatik başladır).
- Açılışda avtomatik yeniləmə yoxlanılır; istənilən vaxt **Yeniləməni yoxla** ilə əl ilə yoxlamaq olar.

### Limit zamanı nə baş verir (addım-addım)

1. Bağlı olduğunuz ölkə "bu gün istifadə olunmuş" kimi qeyd edilir.
2. Bütün OpenCode prosesləri (adında `opencode` olan, `sparkproxy` olmayan) bağlanır və getmələri gözlənilir.
3. Ölkə sırası: əvvəlcə bu gün istifadə olunmamış və işləməyən kimi qeyd edilməmiş ölkələr (siyahı sırası ilə), ən sonda isə işləməyən kimi yadda saxlanılan ölkələr (ən son uğursuz olan lap sonda). İlk uyğun ölkə seçilir. Qoşulma alınmasa, həmin ölkə işləməyən kimi yadda saxlanılır və növbəti ölkə sınanılır (ardıcıl maksimum 3 cəhd; hər sınanan ölkə istifadə olunmuş kimi qeyd edilir).
4. OpenCode yenidən başladılır (yol əvvəlki prosesdən və ya `%LOCALAPPDATA%\Programs` skanından götürülür və `state.json`-da `opencode_exe` kimi saxlanılır), servis və **eyni session** gözlənilir (maksimum ~90 saniyə). OpenCode başlamırsa ölkə işləməyən sayılır.
5. Session sakitləşdikdən sonra `POST /api/session/<sid>/prompt {"text":"continue"}` göndərilir (3 cəhd; 400/404-də dayanır). Bu ölkə və `continue` vaxtı qeyd edilir; növbəti limit 20 saniyə içində gəlsə, ölkə işləməyən sayılır (`bad`-a yazılır), gec gəlsə işləyən sayılıb `bad`-dan çıxarılır.
6. Yeni OpenCode servisinə izləmə avtomatik qoşulur.

---

## Fayllar və qeydlər

| Nə | Yer |
| --- | --- |
| Gündəlik istifadə olunmuş ölkələr | `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json` (`used`; işləməyənlər `bad` — gün dəyişəndə silinmir) |
| Log | `%LOCALAPPDATA%\OpenCode-SparkProxy\watcher.log` (2 MB-da `watcher.log.1`-ə rotasiya) |
| Quraşdırılmış tətbiq | `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe` |
| Qısayollar | Masaüstü və Başlat menyusu (Proqramlar): `OpenCode-SparkProxy.lnk` |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\OpenCodeSparkProxy` |
| Uninstall qeydi | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCode-SparkProxy` |
| OpenCode servis parolu (yalnız oxunur) | `%USERPROFILE%\.config\opencode\service.json` |
| OpenCode logu (yalnız oxunur) | `%USERPROFILE%\.local\share\opencode\log\opencode.log` |
| SparkProxy parametrləri (yalnız oxunur) | `%LOCALAPPDATA%\SparkProxy\settings.json` |
| SparkProxy cihaz tokeni (yalnız DPAPI ilə oxunur, loglanmır) | `%APPDATA%\com.sparkproxy\SparkProxy\flutter_secure_storage.dat` |
| SparkProxy tunnel xidməti | `SparkProxyTunnel` (`C:\Program Files\SparkProxy Tunnel\spark-tunnel.exe`), idarəetmə portu `HKLM\Software\SparkProxy Tunnel\ControlPort` (default 49672) |

### CLI açarları

```
opencode-sparkproxy [--autostart] [--console]     # tray + GUI tətbiqi
opencode-sparkproxy --status                      # JSON vəziyyət və aşkarlama diaqnostikası
opencode-sparkproxy --watch                       # canlı OpenCode/SparkProxy aşkarlanması (2 san)
opencode-sparkproxy --disconnect                  # VPN-i ayır
opencode-sparkproxy --forget-bad                  # İşləməyən ölkələr yaddaşını təmizlə
opencode-sparkproxy --spark-connect <CODE> [--hold <san>]  # birbaşa VPN qoşulması (test, default 30 san)
opencode-sparkproxy --check-update                # GitHub yeniləməsini yoxla və quraşdır
opencode-sparkproxy --test-limit <ses_...> --exit-after-test [--allow-multi]
opencode-sparkproxy --uninstall [--silent]
opencode-sparkproxy --version
```

`--test-limit` real OpenCode sessiyasını bağlayıb yenidən başladır — canlı söhbət üzərində ehtiyatla istifadə edin.

---

## Necə işləyir (texniki qeydlər)

- **SparkProxy VPN idarəetməsi (siçansız, birbaşa)**: SparkProxy desktop tətbiqi tunnel-i özünə məxsus daimi idarəetmə bağlantısı ilə idarə edir və kənar `start` əmrlərinə qarşı öz seçdiyi ölkəni bərpa edir. Ona görə tətbiq tunnel-i tam ələ alır:
  1. `SparkProxy.exe` / `spark-agent.exe` dayandırılır (tunnel Windows xidməti `SparkProxyTunnel` işlək qalır),
  2. `127.0.0.1:<ControlPort>` ünvanına öz daimi TCP bağlantısı açılır,
  3. `{"op":"hello"}` göndərilir və `{"event":"hello"}` cavabı gözlənilir,
  4. `{"op":"start","token":<device_token>,"country":"XX"}` göndərilir və `{"event":"ready"}` + adapterin qalxması gözlənilir,
  5. bağlantı VPN istifadə olunduğu müddətdə açıq saxlanılır (bağlananda tunnel dayanır). Ölkə dəyişərkən əvvəlcə **yeni** bağlantı açılıb `ready` alınır, sonra köhnə bağlantı bağlanır (xidmət yalnız cari runner-i dayandırır).
  - `ControlPort` yoxdursa və ya port cavab vermirsə, `SparkProxyTunnel` xidməti `StartServiceW` ilə başladılır və qısa müddət gözlənilir.
  - Loglarda yalnız hadisə adları (`hello`, `ready`, `stopped`, `error`) yazılır; token və xam cavab heç vaxt loglanmır.
- **Cihaz tokeni**: `%APPDATA%\com.sparkproxy\SparkProxy\flutter_secure_storage.dat` faylı bütöv halda Windows DPAPI (`CryptUnprotectData`, əlavə entropy olmadan) ilə açılır, JSON-dan `consumer_device_token` oxunur, düz mətn buferi sıfırlanır. Token heç bir faylda saxlanılmır, çap edilmir və log-a yazılmır.
- **VPN-in qorunması**: İşləyən SparkProxy tətbiqi açılışda qovulmur (bu, mövcud VPN-i qıra bilər); qovulma yalnız real qoşulma/dəyişdirmə zamanı olur. Pause zamanı VPN ayrılmır. `disconnect` əvvəlcə idarəetmə protokolu ilə `stop` göndərir və adapterin enməsini gözləyir; adapter 3–8 saniyə ərzində düşməzsə, SparkProxy tətbiqi dayandırılıb yenidən `stop` göndərilir.
- **OpenCode servisinin tapılması**: adında `opencode` olan bütün proseslər (adında `sparkproxy` olmayan) siyahılanır; kök proseslər (valideyni OpenCode olmayan) və top-level pəncərə sahibləri müəyyən edilir; hər OpenCode prosesinin dinlədiyi TCP portu `GET /api/info` (Basic auth) ilə yoxlanılır. Beləliklə `OpenCode.exe`, `opencode-cli.exe`, `opencode-pty.exe` və fərqli adlı launcher-lər də tapılır. `--status` və `--watch` bütün bu diaqnostikanı göstərir.
- **Limit hadisəsi** yalnız etibarlı yerlərdən qəbul edilir: SSE-də `session.step.failed`, `session.execution.failed`, `session.retry.scheduled`, `session.compaction.failed` tiplərində `data.error` daxilində `Free usage limit reached` / `Free models work in OpenCode` / `free-limit`; logda isə `level=ERROR` + `Free usage limit reached` + (`Failed to drain Session` və ya `AI.Error.QuotaExceeded`). Adi mətn/`delta`/`reasoning` hadisələri və ya `Rate limit exceeded` limit sayılmır.
- **Tək nüsxə**: tray rejimi `Local\OpenCodeSparkProxyTray` mutex-i ilə qorunur.
- **Yeniləmə**: `curl.exe` ilə `https://api.github.com/repos/Amin2414/opencode-sparkproxy/releases/latest` sorğusu edilir, semver rəqəmsal müqayisə olunur, `OpenCode-SparkProxy-Setup.exe` asseti temp qovluğa endirilib `/S` ilə başladılır. Yeniləmə zamanı tətbiq öz VPN/proses təmizliyini etmir (quraşdırıcı bunu özü edir).

---

## Mənbədən qurulması

Tələblər: Rust (msvc toolchain, x64) və Windows SDK (`rc.exe` manifest/resurslar üçün).

```powershell
# testlər
cargo test --workspace

# release + paketləmə (dist\OpenCode-SparkProxy-Setup.exe və portable ZIP)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
```

- `scripts\make-setup.ps1` rəsmi SparkProxy quraşdırıcısını `payload\SparkProxy-Windows-x64-Setup.exe`-də keşləyir (yoxdursa `Downloads`-dan götürür və ya `https://downloads.sparkproxy.io/SparkProxy-Windows-x64-Setup.exe` ünvanından yükləyir).
- Setup faylının quruluşu: `[stub exe][app exe][SparkProxy setup exe][manifest JSON][manifest_len u64 LE]["OCSP_SETUP_PAYLOAD_V1"]`.
- Layihə quruluşu: `crates/app` (tray + GUI tətbiqi), `crates/setup` (per-user quraşdırıcı stub-u), `assets/` (ikonlar, manifestlər, resurs köməkçisi), `scripts/`.

---

## Məhdudiyyətlər

- Yalnız **Windows 10/11 x64**.
- `continue` göndərmək üçün OpenCode-da ən azı bir açıq söhbət (session) olmalıdır; yeni OpenCode açılanda həmin session mövcud olmalıdır.
- Birbaşa idarəetmə SparkProxy-nin `SparkProxy Tunnel` xidmətinin `Version=9` idarəetmə protokoluna əsaslanır. SparkProxy bu protokolu dəyişsə, `crates/app/src/spark.rs` yenilənməlidir.
- SparkProxy hesabına giriş və ən azı bir dəfə cihaz tokeninin yaradılması tələb olunur (token DPAPI ilə cari Windows istifadəçisinə bağlıdır).
- `--uninstall` SparkProxy VPN-in özünü silmir.
