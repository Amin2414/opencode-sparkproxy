# OpenCode-SparkProxy

OpenCode + SparkProxy VPN avtomatikası — Windows üçün **tək tray tətbiqi** (Rust, əlavə heç bir runtime tələb etmir).

OpenCode-un pulsuz gündəlik limiti dolanda tətbiq:

1. **bütün** OpenCode proseslərini/pəncərələrini bağlayır (`OpenCode.exe`, `opencode-cli.exe`, `opencode-pty.exe`),
2. SparkProxy VPN-i **növbəti istifadə olunmamış ölkəyə** keçirir (və ya qoşulur),
3. OpenCode-u yenidən başladır,
4. **eyni söhbətə** (session-a) avtomatik `continue` göndərir.

Bütün bunlar sistem treydəki ikondan idarə olunur: vəziyyət, bu gün istifadə olunan ölkələr, dayandır/başlat, VPN-i ayır, log, çıxış. **OpenCode bağlananda** izləmə dayanır, SparkProxy VPN tapşırıqları sonlandırılır və OpenCode-SparkProxy tətbiqi özü də çıxır.

> Müəllif: **Amin İsmayılov** &lt;a1000.ism@gmail.com&gt; · Qrup: M656a2 · Tələbə ID: M2026201206
> Lisenziya: MIT

---

## Xüsusiyyətlər

- **Tray ikonu** (3 vəziyyət): yaşıl = aktiv izləmə, boz = OpenCode bağlıdır / dayandırılıb, qırmızı = xəta.
- **Tray menyusu** (sağ və ya sol klik):
  - OpenCode və SparkProxy VPN vəziyyəti (qoşulu ölkə, seçilmiş ölkə, cari əməliyyat),
  - **Bu gün istifadə olunan ölkələr (N/125)** alt menyusu,
  - **İşləməyən ölkələr — sıranın sonunda** alt menyusu (yadda saxlanılan işləməyən ölkələr),
  - **Avtomatikanı dayandır / başlat**,
  - **VPN-i ayır**,
  - **Watcher logunu aç** (Notepad-də `watcher.log`),
  - **Haqqında**, **Çıxış**.
- **Limitin aşkarlanması iki mənbədən**: OpenCode SSE axını (`/api/event`, strukturlaşdırılmış `data.error`) və `opencode.log` quyruğu (`level=ERROR` + `Free usage limit reached` + `Failed to drain Session` / `AI.Error.QuotaExceeded`).
- **Bütün OpenCode sessiyaları bağlanır**, sonra təkrar limit hadisələri (SSE + log eyni xətanı iki dəfə verir) 4 saniyəlik sakitləşmə pəncərəsi və "floor" məntiqi ilə süzülür — dövrə yalnız bir dəfə işləyir.
- **OpenCode bağlananda** (əl ilə və ya crash): izləmə dayanır, VPN ayrılır, **bütün SparkProxy VPN tapşırıqları** (`SparkProxy.exe`, `spark-agent.exe`, `spark-client.exe`, `spark-tunnel.exe`; xidməti dayandırmaq cəhdi də edilir) sonlandırılır və **OpenCode-SparkProxy tətbiqi özü çıxır**. Limit emalı zamanı OpenCode-un müvəqqəti bağlanması bu təmizləməni tetikləmir. Növbəti dəfə OpenCode-SparkProxy-ni işə salın (və ya Windows-a yenidən giriş edin — autostart işə salır).
- **Gündəlik ölkə hesabatı** `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json` faylında saxlanılır və **00:00 UTC**-də (Bakı vaxtı ilə 04:00) avtomatik sıfırlanır. Hər ölkə gündə ən çox bir dəfə istifadə olunur.
- **İşləməyən ölkələr yadda saxlanılır**: qoşulmaq alınmayan və ya `continue` göndərildikdən sonra limit dərhal (≤ 20 san) yenidən gələn ölkə `bad` siyahısına yazılır və **növbəti dəfə ölkə dəyişmə sırasının ən sonunda** sınanılır. Siyahı gün dəyişəndə silinmir; ölkə sonradan limiti keçəndə avtomatik siyahıdan çıxarılır. Əl ilə təmizləmək üçün: `--forget-bad`.
- **Bütün ölkələr bitibsə** və ya 3 ardıcıl qoşulma cəhdi uğursuz olubsa: OpenCode yenə də açılır, `continue` göndərilmir və izahedici popup göstərilir.
- **Yüksək hüquq tələb etmir** (per-user quraşdırma, `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy`). Yalnız SparkProxy-nin rəsmi quraşdırıcısı işə düşəndə UAC pəncərəsi çıxa bilər.
- **Statik CRT** (`+crt-static`): Visual C++ redistributable tələb olunmur; Windows 10/11 x64.
- OpenCode servis parolu yalnız `~/.config/opencode/service.json` faylından oxunur; heç bir yerdə saxlanılmır, log-a yazılmır.

---

## Quraşdırma

### A) Quraşdırıcı (tövsiyə olunur)

1. `OpenCode-SparkProxy-Setup.exe` faylını işə salın (SmartScreen xəbərdarlığı çıxsa: *More info → Run anyway*).
2. Quraşdırıcı:
   - əvvəlcə köhnə tray nüsxəsini və işləyən SparkProxy tapşırıqlarını dayandırır,
   - **həmişə** paketə daxil edilmiş rəsmi `SparkProxy-Windows-x64-Setup.exe`-i səssiz (`/S`) işə salır — SparkProxy VPN quraşdırılır və ya yenilənir (xidmət üçün UAC təsdiqi tələb oluna bilər),
   - tray tətbiqini `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe` qovluğuna köçürür,
   - `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` açarına `OpenCodeSparkProxy = "<exe>" --autostart` yazır (Windows açılanda avtomatik başlayır),
   - `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCode-SparkProxy` qeydini yaradır ("Proqramlar və xüsusiyyətlər" siyahısında görünür),
   - tətbiqi dərhal başladır.
3. Səssiz quraşdırma: `OpenCode-SparkProxy-Setup.exe /S` (ve ya `--silent`).

**Silinməsi:** "Proqramlar və xüsusiyyətlər" → *OpenCode-SparkProxy* → Sil, və ya:
```
"%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe" --uninstall
```
(Sonra tray ikonu və `watcher.log`/`state.json` silinir; SparkProxy VPN-in özü quraşdırılmış qalır.)

### B) Portable

`OpenCode-SparkProxy-portable-win64.zip` arxivini istənilən qovluğa açın və `opencode-sparkproxy.exe`-i işə salın.
Portable versiya autostart və Uninstall qeydləri yazmır. SparkProxy VPN əvvəlcədən quraşdırılmış olmalıdır.

---

## İstifadə

- Tray ikonuna **sağ və ya sol klik** → menyu.
- **Avtomatikanı dayandır**: izləmə dayanır və VPN ayrılır. **Avtomatikanı başlat**: yenidən başlayır.
- **VPN-i ayır**: yalnız VPN-i ayırır, izləmə davam edir (növbəti limitdə yenidən qoşulacaq).
- **Çıxış**: tətbiqi bağlayır, izləməni dayandırır, VPN-i ayırır və SparkProxy VPN tapşırıqlarını sonlandırır.
- OpenCode-u əl ilə bağlasanız: izləmə dayanır, VPN ayrılır, SparkProxy VPN tapşırıqları sonlandırılır və OpenCode-SparkProxy tətbiqi çıxır (tray ikonu da itir). Yenidən izləmək üçün OpenCode-SparkProxy-ni işə salın (Windows girişində autostart avtomatik başladır).
- Limit gələndə tray-da qısa status görünür: OpenCode sessiyaları bağlanır → VPN dəyişdirilir → OpenCode başladılır → `continue` göndərilir.

### Limit zamanı nə baş verir (addım-addım)

1. Bağlı olduğunuz ölkə "bu gün istifadə olunmuş" kimi qeyd edilir.
2. `OpenCode.exe` (bütün main/renderer/GPU/crashpad prosesləri), `opencode-cli.exe`, `opencode-pty.exe` bağlanır və proseslərin getməsi gözlənilir.
3. Ölkə sırası: əvvəlcə bu gün istifadə olunmamış və işləməyən kimi qeyd edilməmiş ölkələr (siyahı sırası ilə), ən sonda isə əvvəl işləməyən kimi yadda saxlanılan ölkələr (ən son uğursuz olan lap sonda). İlk uyğun ölkə seçilir. Qoşulma alınmasa, həmin ölkə işləməyən kimi yadda saxlanılır və növbəti ölkə sınanılır (ardıcıl maksimum 3 cəhd; hər sınanan ölkə istifadə olunmuş kimi qeyd edilir).
4. OpenCode yenidən başladılır (yol əvvəlki prosesdən götürülür və `state.json`-da `opencode_exe` kimi yadda saxlanılır), servis və **eyni session** gözlənilir (maksimum ~90 saniyə).
5. Session sakitləşdikdən sonra `POST /api/session/<sid>/prompt {"text":"continue"}` göndərilir (3 cəhd; 400/404-də dayanır). Bu ölkə və `continue` vaxtı qeyd edilir; növbəti limit 20 saniyə içində gəlsə, ölkə işləməyən sayılır (`bad`-a yazılır), gec gəlsə işləyən sayılıb `bad`-dan çıxarılır.
6. Yeni OpenCode servisinə izləmə avtomatik qoşulur.

---

## Fayllar və qeydlər

| Nə | Yer |
| --- | --- |
| Gündəlik istifadə olunmuş ölkələr | `%LOCALAPPDATA%\OpenCode-SparkProxy\state.json` (`used`; işləməyənlər `bad` — gün dəyişəndə silinmir) |
| Log | `%LOCALAPPDATA%\OpenCode-SparkProxy\watcher.log` (2 MB-da `watcher.log.1`-ə rotasiya) |
| Quraşdırılmış tətbiq | `%LOCALAPPDATA%\Programs\OpenCode-SparkProxy\opencode-sparkproxy.exe` |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\OpenCodeSparkProxy` |
| Uninstall qeydi | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenCode-SparkProxy` |
| OpenCode servis parolu (yalnız oxunur) | `%USERPROFILE%\.config\opencode\service.json` |
| OpenCode logu (yalnız oxunur) | `%USERPROFILE%\.local\share\opencode\log\opencode.log` |
| SparkProxy parametrləri (yalnız oxunur) | `%LOCALAPPDATA%\SparkProxy\settings.json` |

### CLI açarları

```
opencode-sparkproxy [--autostart] [--console]     # tray tətbiqi
opencode-sparkproxy --status                      # JSON vəziyyət
opencode-sparkproxy --disconnect                  # VPN-i ayır
opencode-sparkproxy --forget-bad                  # İşləməyən ölkələr yaddaşını təmizlə
opencode-sparkproxy --spark-select <CODE>         # SparkProxy-də ölkə seç (test)
opencode-sparkproxy --test-limit <ses_...> --exit-after-test [--allow-multi]
opencode-sparkproxy --uninstall [--silent]
opencode-sparkproxy --version
```

`--test-limit` real OpenCode sessiyasını bağlayıb yenidən başladır — canlı söhbət üzərində ehtiyatla istifadə edin.

---

## Necə işləyir (texniki qeydlər)

- **SparkProxy idarəetməsi**: SparkProxy GUI-də etibarlı CLI/UIA yoxdur, ona görə tətbiq pəncərəni gizli/alçaq-şəffaflıqlı (`WS_EX_TOOLWINDOW`, alpha=1, topmost, `(12,12)`) edib **sintetik pen** (`CreateSyntheticPointerDevice` + `InjectSyntheticPointerInput`) ilə klikləyir. Bu üsul pəncərəni fokuslamadan/aktivləşdirmədən işləyir. Hər klikdən sonra pen əvvəlki kursor mövqeyinə "park" edilir və kursor bərpa olunur — ona görə **siçan göstəricisi hər klikdə qısa müddətə (~0,1 saniyə) tıklama nöqtəsinə sıçrayıb yerinə qayıdır**. Bu zaman siz kompüterdə işləməyə davam edə bilərsiniz; uzun sürən siçan hərəkəti yoxdur. Əməliyyat bitəndə SparkProxy pəncərəsinin əvvəlki vəziyyəti (gizli/ölçü/mövqət/z-order) bərpa olunur.
- **OpenCode servisinin tapılması**: `OpenCode.exe` main prosesi (valideyni `OpenCode.exe` olmayan) → onun `opencode-cli.exe serve --service` prosesi → TCP listener portu → `GET /api/info` (Basic auth) yoxlanışı.
- **Limit hadisəsi** yalnız etibarlı yerlərdən qəbul edilir: SSE-də `session.step.failed`, `session.execution.failed`, `session.retry.scheduled`, `session.compaction.failed` tiplərində `data.error` daxilində `Free usage limit reached` / `Free models work in OpenCode` / `free-limit`; logda isə `level=ERROR` + `Free usage limit reached` + (`Failed to drain Session` və ya `AI.Error.QuotaExceeded`). Adi mətn/`delta`/`reasoning` hadisələri və ya `Rate limit exceeded` limit sayılmır.
- **Tək nüsxə**: tray rejimi `Local\OpenCodeSparkProxyTray` mutex-i ilə qorunur.

---

## Mənbədən qurulması

Tələblər: Rust (msvc toolchain, x64) və Windows SDK (`rc.exe` manifest/resurslar üçün).

```powershell
# testlər
cargo test

# release + paketləmə (dist\OpenCode-SparkProxy-Setup.exe və portable ZIP)
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
```

- `scripts\make-setup.ps1` rəsmi SparkProxy quraşdırıcısını `payload\SparkProxy-Windows-x64-Setup.exe`-də keşləyir (yoxdursa `Downloads`-dan götürür və ya `https://downloads.sparkproxy.io/SparkProxy-Windows-x64-Setup.exe` ünvanından yükləyir).
- Setup faylının quruluşu: `[stub exe][app exe][SparkProxy setup exe][manifest JSON][manifest_len u64 LE]["OCSP_SETUP_PAYLOAD_V1"]`.
- Layihə quruluşu: `crates/app` (tray tətbiqi), `crates/setup` (per-user quraşdırıcı stub-u), `assets/` (ikonlar, manifestlər, resurs köməkçisi), `scripts/`.

---

## Məhdudiyyətlər

- Yalnız **Windows 10/11 x64**.
- `continue` göndərmək üçün OpenCode-da ən azı bir açıq söhbət (session) olmalıdır; yeni OpenCode açılanda həmin session mövcud olmalıdır.
- OpenCode və SparkProxy interfeysləri yeniləndikdə SparkProxy pəncərəsinin ölçüsü/koordinatları dəyişə bilər — bu halda `crates/app/src/spark.rs` sabitlərini yeniləmək lazımdır (tətbiq ölçünü pəncərə eninə görə avtomatik miqyaslayır).
- Quraşdırıcı SparkProxy-ni yalnız quraşdırılmadıqda quraşdırır; SparkProxy hesabına giriş tələb olunur (tətbiq yalnız qoşulma/seçmə düymələrini idarə edir).
- `--uninstall` SparkProxy VPN-in özünü silmir.
