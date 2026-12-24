# Некромант — печать на Canon LBP-810 в Windows 10/11 и Android 5+

Капсула для Windows и приложение для Android, которые возвращают к жизни
принтер 2007 года: современные системы его больше не поддерживают, а печатать
нужно. Программа создаёт обычный принтер, который видят
Word, Excel и браузер, забирает готовые страницы и отправляет их в LBP-810
напрямую — своим кодом, без мёртвого драйвера.

## Скачать

| Платформа | Файл | Что это |
|---|---|---|
| **Windows 10/11** | [Necromant-capsule.exe](https://github.com/ermiyaev/necromant/releases/latest/download/Necromant-capsule.exe) | капсула, работает без установки · [zip с лицензией и README](https://github.com/ermiyaev/necromant/releases/latest/download/Necromant-portable.zip) |
| **Android 5.0+** | [Necromant.apk](https://github.com/ermiyaev/necromant/releases/latest/download/Necromant.apk) | приложение, 22 МБ, 32 и 64 бита |

Все версии, изменения и старые сборки — в [Releases](https://github.com/ermiyaev/necromant/releases).
Скачал, поставил, печатаешь: установка занимает пару минут и описана ниже
(для Android — с одной оговоркой про проверку Google Play).

### Обновления без магазина

Магазина у приложения нет, но обновляться вручную не обязательно: [Obtainium](https://obtainium.imranr.dev)
следит за релизами на GitHub и сам предлагает новую версию.

1. Установить Obtainium.
2. «Добавить приложение» → вставить ссылку https://github.com/ermiyaev/necromant/releases
3. Разрешить проверку обновлений. Дальше новые версии приходят сами, без магазина и без аккаунта.


> **Не только LBP-810.** Движок рассчитан на всё семейство CAPT 1 (SCoA), и
> печать включена для **LBP-800, LBP-810, LBP-1120, LBP-1210, LBP-3200**.
> На живом принтере проверен только **LBP-810**; остальные модели печатают на
> ваш страх и риск — если у вас такая модель, напишите, добавим её в проверенные.
> Серия Hi-SCoA (**LBP-2900, LBP-3000, LBP-3010** и новее) не поддерживается:
> другой формат страницы, для неё нужен отдельный кодировщик.

<p align="center">
  <img src="art/publishing/1-phone-app.png" width="62%" alt="Некромант на телефоне рядом с принтером" />
</p>

## Почему это существует

Canon LBP-810 — профессиональный лазерный принтер, который печатает до сих пор.
Но его драйвер 2007 года — 32-битный GDI/CAPT 1, а современный спулер Windows
64-битный: система просто не может его загрузить. Драйвера под Windows 10/11
нет и не будет, а выбрасывать работающую технику — обидно.

Отсюда и название: программа занимается некромантией, оживляя мёртвое
оборудование. Не только принтеры — тот же подход годится для старых
профессиональных сканеров и другой техники, у которой остался только протокол,
но не осталось драйвера.

## Как это работает

1. Программа создаёт очередь **«Некромант»** на драйвере Windows
   `Microsoft Print To PDF`, у которой порт — это файл:
   `C:\ProgramData\Necromant-LBP810\port\job.pdf`.
2. Word, Excel, Chrome и любой просмотрщик PDF печатают в неё как в обычный
   принтер. Windows верстает страницу сама и молча кладёт готовый PDF в файл.
3. Капсула раз в полсекунды смотрит на этот файл, забирает его, рисует страницы
   в 600 dpi и отправляет в принтер по протоколу CAPT 1 — тому самому, который
   понимает прошивка.
4. Документ `.docx`, брошенный в окно, верстает сам Word (скрыто, только для
   чтения), поэтому заголовки, таблицы, картинки и поля остаются на месте.

Старая очередь `Canon LBP-810` при этом не используется для печати: в неё
задание уходит в формате CAPT 3, которого эта прошивка не понимает.

## Что умеет

- печать из Word, Excel, браузера и любого приложения через обычный диалог печати;
- перетаскивание файлов в окно;
- работа из трея и автозапуск при входе в Windows;
- русский и английский интерфейс, язык берётся из системы;
- тестовая страница, проверка подключения, журнал и диагностика без бумаги.

![Настройки](docs/screenshots/settings-ru.png)

## Требования

- Windows 10 или 11, 64-битная;
- Canon LBP-810, подключённый по USB;
- права администратора один раз — на создание принтера и установку драйвера;
- Microsoft Word — только если нужна точная вёрстка `.docx`; без него документ
  печатается простым текстом.

## Установка

1. Запустить `Necromant-Setup-0.13.0.exe` и разрешить установку.
2. Запустить «Некромант» (ярлык на рабочем столе или в меню «Пуск»).
3. Нажать **«Включить приём заданий»** и один раз подтвердить запрос Windows.
4. Проверить печать кнопкой **«Пробная страница»**.

Дальше печать обычная: `Ctrl+P` → принтер **«Некромант»**. Или перетащить файл
в окно программы.

## Сборка из исходников

```powershell
cd app
cargo build --release
cargo test --release          # 66 тестов

# установщик (нужен Inno Setup 6)
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" install\necromant.iss
```

## Диагностика без бумаги

```powershell
lbp810-capsule.exe --printer-status            # отвечает ли принтер по USB
lbp810-capsule.exe --inbox                     # что лежит в папке приёма
lbp810-capsule.exe --word-pdf файл.docx --out out.pdf
lbp810-capsule.exe --pdf-render out.pdf --dpi 600
lbp810-capsule.exe --setup-script              # выгрузить сценарий настройки
lbp810-capsule.exe --lang en                   # запустить на английском
```

## Печать по сети

- **Телефон.** «Настройки → Печать по сети» → галочка. В сети появляется принтер
  `Necromant`; Android и iPhone печатают на него как на обычный сетевой принтер.
- **Другой компьютер.** Второй «Некромант» находит первый по mDNS и, если у самого
  принтера нет, пересылает готовый PDF туда. Видно, кто в сети и у кого есть принтер;
  адрес можно ввести вручную (`192.168.1.5:6310`), если mDNS не пробился через VPN.
- **Без разрешений.** Доступ открыт всей локальной сети, пока стоит галочка: пароля нет,
  потому что стандартный IPP его не передаёт. Выключенная галочка = порт не слушается.
- Порт 6310; брандмауэр открывается настройкой (правила `Necromant IPP` и `Necromant mDNS`).

## Телефон (Android)

Приложение печатает на тот же принтер двумя путями — по сети или кабелем.
Оба режима включаются в настройках, переключаться можно когда угодно.

### Печать по Wi-Fi

Принтер стоит там, где стоит, а телефон печатает по сети — из любой комнаты.

- **через компьютер** — капсула «Некромант» в той же сети принимает готовый PDF
  и печатает его. Принтер подключён к компьютеру по USB, скорость 5–6 страниц в
  минуту.
- **через роутер** — принтер в USB-порту роутера, на роутере включён принт-сервер
  RAW/JetDirect (порт 9100) с двусторонним обменом. Скорость 2–3 страницы в
  минуту: двигатель останавливается между листами, непрерывной печати здесь нет.

### Печать по USB-кабелю (OTG)

Принтер подключается прямо к телефону через OTG-переходник USB-C → USB-A.
Ни роутер, ни компьютер не нужны: 5–6 страниц в минуту, листы идут один за
другим без остановки двигателя. Это самый быстрый способ и единственный,
который работает без сети.

### Что ещё есть в приложении

Очередь печати с миниатюрами и просмотром, допечатная подготовка (контраст,
копии, страницы, качество), сканер документов с выпрямлением по рамке и
фильтрами «Документ», «Текст», «Свет», «Без теней», «Без почерка».

**Требования:** Android **5.0** и новее, 32- и 64-битные устройства; ~60 МБ
свободного места; Canon LBP-810 и один из путей подключения из списка выше.

## Права и лицензия

Код программы — **PolyForm Noncommercial 1.0.0** ([LICENSE](LICENSE),
копия для установщика — `install/LICENSE.txt`). Простыми словами:

- пользуйтесь, изучайте, правьте и передавайте программу **бесплатно** — для
  себя, дома, в учёбе, в мастерской, в некоммерческой организации;
- **продавать** программу, её изменённые версии или встраивать её в платный
  продукт нельзя без отдельного разрешения автора;
- исходники открыты: можно проверить, что программа делает, и починить её под
  себя.

Сторонние компоненты и их лицензии — [NOTICE.md](NOTICE.md). Что приложение делает
с данными — [PRIVACY.md](PRIVACY.md) (коротко: ничего никуда не отправляет).

Автор — Евгений Ермияев (ermiyaev), Telegram [@stmatrixx](https://t.me/stmatrixx),
почта eugene.ermiyaev@gmail.com. Коммерческая лицензия — по запросу.

Canon, LBP-810 — товарные знаки Canon Inc.; проект с Canon не связан.
Формулировка «for Canon LBP-810» — указание совместимости, а не название
продукта.

Внутри программы **нет файлов Canon**: ни оригинального пакета, ни драйвера.
Принтер находится по USB-идентификаторам, страница отправляется своим кодом по
протоколу CAPT 1. Поэтому сборку можно свободно передавать другим людям;
если человеку нужен драйвер Canon для других задач — он ставит его сам,
программа к этому отношения не имеет.

## English

**Necromant** brings a Canon LBP-810 back to life on Windows 10/11 and on modern
Android — without the 2007 driver Canon stopped shipping and will never rewrite.
It is not a driver wrapper: the printer's own language is spoken directly.

![Necromant on a desk with the printer](art/publishing/2-monitor-printer.png)

### Why it exists

The LBP-810 is a host-based CAPT printer: the page is rendered on the computer
and sent to the printer as a compressed raster stream, with a short status
exchange before every page. Canon's last driver is 32-bit; a 64-bit Windows
spooler cannot load it, so a working laser printer turns into a brick. The
protocol, however, is simple and documented well enough to speak it from our own
code - for SCoA models (LBP-800/810/1120/1210/3200) the whole pipeline is
implemented and printing is enabled. Only the LBP-810 has been tested on real
hardware so far; the other SCoA models are used at your own risk.

### How the Windows capsule prints

1. It creates an ordinary queue, **«Некромант»**, on top of
   `Microsoft Print To PDF` whose port is a file:
   `C:\ProgramData\Necromant-LBP810\port\job.pdf`.
2. Word, Excel, Chrome or any PDF viewer print into it as into a normal printer.
   Windows lays the page out itself and quietly drops a finished PDF into that
   file.
3. The capsule picks the file up, renders pages at 600 dpi and streams them to
   the printer over CAPT 1, waiting for the sheet to pass before the next one.
4. A `.docx` dropped into the window is laid out by Word itself (hidden, read
   only), so headings, tables, images and margins survive.

### Android

The same engine, three ways to reach the printer:

- **through the computer** — the capsule in the same network accepts a finished
  PDF (IPP, port 6310) and prints it: 5–6 pages per minute;
- **through a router** — the printer in the router's USB port with a RAW/JetDirect
  print server (port 9100) and bidirectional exchange: 2–3 pages per minute;
- **over an OTG cable** — the printer plugged straight into the phone, the
  fastest route.

The app also has a print queue with thumbnails and a viewer, a pre-print preview
with contrast, copies, page range and quality, a document scanner (perspective
crop, «Документ», «Текст», «Свет», «Без теней», «Без почерка»), and a guide with
per-router setup steps. Android 5.0 and newer, 32- and 64-bit devices.

### Requirements

- Windows 10 or 11, 64-bit; Canon LBP-810 on USB. Administrator rights once, to
  create the queue. Microsoft Word only if exact `.docx` layout is needed.
- Android 5.0+, a printer reachable one of the three ways above.
- A router print server must pass the printer's replies back: the CAPT exchange
  is a conversation, not a one-way pipe.

### Installing the APK

Play Protect may offer to scan a build it has never seen: press **Scan** (not
"install without scanning"). The check takes a few seconds; after it the same
file is known for everyone who downloads it. A new version is a new file, so the
question repeats once per release — this is normal for any app distributed
outside a store.

Updates without a store: [Obtainium](https://obtainium.imranr.dev) can watch the
[releases page](https://github.com/ermiyaev/necromant/releases) and offer each new
version by itself — no account, no store, no manual downloading.

### What it deliberately does not do

- It contains no Canon files and no Canon driver: the printer is found by USB
  identifiers and driven by our own protocol code.
- It sends nothing outside your local network: no accounts, no analytics, no
  telemetry.
- It does not speak Hi-SCoA (LBP-2900/3000/3010/…): those models use a different
  page format and need their own encoder.

### License and contacts

Code: **PolyForm Noncommercial 1.0.0** — free for personal, educational and
non-commercial use; selling the app or embedding it into a paid product requires
the author's permission. Third-party components are listed in `NOTICE.md`, what
the app does with data is in `PRIVACY.md`. Canon and LBP-810 are trademarks of
Canon Inc.; the project is not affiliated with Canon.

Author: Evgeny Ermiyaev (ermiyaev), Telegram
[@stmatrixx](https://t.me/stmatrixx), eugene.ermiyaev@gmail.com.

### Feedback

- **Bugs and things that do not print** — [Issues](https://github.com/ermiyaev/necromant/issues),
  with the log from the capsule or the app.
- **Thanks, questions, "how do I set up my router"** — [Discussions](https://github.com/ermiyaev/necromant/discussions).
  A photo of a working LBP-810 is welcome there.

The repository is also the place where new CAPT printer models get added: if
your model is not in the list, open an issue with the model name and what the
printer answers.

## Обратная связь

- **Ошибка, не печатает, падает** — [Issues](https://github.com/ermiyaev/necromant/issues):
  приложите журнал из капсулы или приложения.
- **Спасибо, вопросы, «как настроить роутер»** — [Discussions](https://github.com/ermiyaev/necromant/discussions).
  Фотография работающего LBP-810 там приветствуется.

Там же добавляются новые модели CAPT-принтеров: если вашей нет в списке —
откройте issue с названием модели и тем, что отвечает принтер.

## Материалы для публикации

- скриншоты и фото — `art/publishing/`;
- видео 1080×1920 — `art/publishing/video/Necromant-video-v3.mp4`;
  музыка: «Life of Riley» — Kevin MacLeod (incompetech.com), CC BY 4.0;
- тексты для площадок — `docs/publishing/`.

---

**Keywords:** Canon LBP-810, LBP810, CAPT, CAPT 1.0, SCoA, старый лазерный
принтер, принтер без драйвера, драйвер для Windows 11, печать с Android,
печать через роутер, print server, JetDirect, RAW 9100, IPP, USB-принтер, OTG,
Keenetic, Zyxel, OpenWrt p910nd, оживление техники, 32-битный драйвер,
Rust, egui, «Некромант», Necromant.
